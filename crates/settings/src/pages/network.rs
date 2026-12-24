//! How this PC reaches the network: Wi-Fi, cables, name servers, and sharing it.
use crate::{
    admin,
    app::App,
    lane,
    pages::Page,
    reg::{self, Hive},
    ui,
};
use anyhow::{Error, Result};
use glaze_app::{
    Handle,
    glaze_ui::icons::Icon,
    kit::{SecureField, TextField},
};
use glaze_bars::flyouts::{
    controls, toggles,
    wifi::{Network, Security, WifiError, WifiLane, WifiState, valid_password},
};
use std::{cell::RefCell, net::IpAddr};
use windows::Win32::{
    NetworkManagement::{IpHelper::*, Ndis::IfOperStatusUp},
    Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6, SOCKET_ADDRESS},
};

const PROXY: &str = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings";
/// Name servers people choose, each over IPv4 and IPv6.
const SERVERS: [(&str, &[&str]); 3] = [
    ("Cloudflare", &["1.1.1.1", "1.0.0.1", "2606:4700:4700::1111", "2606:4700:4700::1001"]),
    ("Google", &["8.8.8.8", "8.8.4.4", "2001:4860:4860::8888", "2001:4860:4860::8844"]),
    ("Quad9", &["9.9.9.9", "149.112.112.112", "2620:fe::fe", "2620:fe::9"]),
];

/// A cable or a radio that is connected.
#[derive(Clone)]
struct Adapter {
    /// Its GUID.
    id: u128,
    name: String,
    hardware: String,
    wireless: bool,
    addresses: Vec<IpAddr>,
    gateway: Vec<IpAddr>,
    dns: Vec<IpAddr>,
    /// Servers the person set, in place of the network's.
    own_dns: Vec<String>,
    mac: String,
    /// Bits in a second.
    speed: u64,
    traffic: Option<(u64, u64)>,
}

#[derive(Clone, Default)]
struct Proxy {
    on: bool,
    server: String,
}

#[derive(Default)]
pub struct State {
    adapters: Option<Vec<Adapter>>,
    vpn: Option<Vec<super::vpn::Profile>>,
    proxy: Proxy,
    wifi: Option<WifiState>,
    /// The network whose password is being typed, and the password.
    joining: Option<(String, String)>,
    /// Name servers being typed, for this adapter.
    typing: Option<(u128, String)>,
}

fn ip(address: &SOCKET_ADDRESS) -> Option<IpAddr> {
    // SAFETY: the family says which structure the address is.
    unsafe {
        let family = address.lpSockaddr.as_ref()?.sa_family;
        if family == AF_INET {
            let four = &*address.lpSockaddr.cast::<SOCKADDR_IN>();
            Some(IpAddr::from(four.sin_addr.S_un.S_addr.to_ne_bytes()))
        } else if family == AF_INET6 {
            let six = &*address.lpSockaddr.cast::<SOCKADDR_IN6>();
            Some(IpAddr::from(six.sin6_addr.u.Byte))
        } else {
            None
        }
    }
}

/// Every connected adapter that leads somewhere.
fn adapters() -> Vec<Adapter> {
    let mut size = 32 << 10;
    let mut found = Vec::new();
    // SAFETY: the buffer is aligned for the structures and as large as `size` says; Windows links
    // the lists inside of it.
    unsafe {
        let mut buffer: Vec<u64> = Vec::new();
        for _ in 0..3 {
            buffer.resize(size as usize / 8 + 1, 0);
            let done = GetAdaptersAddresses(
                AF_UNSPEC.0.into(),
                GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST,
                None,
                Some(buffer.as_mut_ptr().cast()),
                &mut size,
            );
            match done {
                0 => break,
                // Another adapter came between the calls.
                111 => continue,
                _ => return found,
            }
        }
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while let Some(adapter) = next.as_ref() {
            next = adapter.Next;
            let wireless = adapter.IfType == IF_TYPE_IEEE80211;
            let cable = adapter.IfType == IF_TYPE_ETHERNET_CSMACD;
            if adapter.OperStatus != IfOperStatusUp || !(wireless || cable) || adapter.FirstGatewayAddress.is_null() {
                continue;
            }
            let id = adapter.AdapterName.to_string().unwrap_or_default();
            macro_rules! all {
                ($first:expr) => {{
                    let (mut out, mut at) = (Vec::new(), $first);
                    while let Some(one) = at.as_ref() {
                        out.extend(ip(&one.Address));
                        at = one.Next;
                    }
                    out
                }};
            }
            let own_dns = ["Tcpip", "Tcpip6"].into_iter().flat_map(|part| {
                let key = format!(r"SYSTEM\CurrentControlSet\Services\{part}\Parameters\Interfaces\{id}");
                let servers = reg::text(Hive::Machine, &key, "NameServer").unwrap_or_default();
                servers.split([',', ' ']).filter(|one| !one.is_empty()).map(str::to_owned).collect::<Vec<_>>()
            });
            let mut counters = MIB_IF_ROW2 { InterfaceLuid: adapter.Luid, ..Default::default() };
            let traffic = GetIfEntry2(&mut counters).is_ok().then_some((counters.InOctets, counters.OutOctets));
            found.push(Adapter {
                traffic,
                own_dns: own_dns.collect(),
                id: guid(&id),
                name: adapter.FriendlyName.to_string().unwrap_or_default(),
                hardware: adapter.Description.to_string().unwrap_or_default(),
                wireless,
                addresses: all!(adapter.FirstUnicastAddress),
                gateway: all!(adapter.FirstGatewayAddress),
                dns: all!(adapter.FirstDnsServerAddress),
                mac: adapter.PhysicalAddress[..(adapter.PhysicalAddressLength as usize).min(8)]
                    .iter()
                    .map(|byte| format!("{byte:02X}"))
                    .collect::<Vec<_>>()
                    .join(":"),
                speed: adapter.ReceiveLinkSpeed,
            });
        }
    }
    found
}

pub fn usage() -> serde_json::Value {
    let rows: Vec<_> = adapters().into_iter().filter_map(|a| {
        let (received, sent) = a.traffic?;
        Some(serde_json::json!({"adapter": a.name, "received_bytes": received, "sent_bytes": sent}))
    }).collect();
    serde_json::json!({"adapters": rows})
}

/// The number in `{4D36E972-E325-11CE-BFC1-08002BE10318}`.
fn guid(text: &str) -> u128 {
    let digits: String = text.chars().filter(char::is_ascii_hexdigit).collect();
    u128::from_str_radix(&digits, 16).unwrap_or(0)
}

/// Which of [`SERVERS`] is set: 0 is the network's own, and past them the person's.
fn servers(own: &[String]) -> usize {
    match own {
        [] => 0,
        [first, ..] => SERVERS.iter().position(|(_, ips)| ips.contains(&first.as_str())).map_or(SERVERS.len(), |at| at) + 1,
    }
}

fn proxy() -> Proxy {
    Proxy {
        on: reg::number(Hive::User, PROXY, "ProxyEnable") == Some(1),
        server: reg::text(Hive::User, PROXY, "ProxyServer").unwrap_or_default(),
    }
}

fn set_proxy(proxy: &Proxy) -> Result<()> {
    windows::core::link!("wininet.dll" "system" fn InternetSetOptionW(internet: *const core::ffi::c_void, option: u32, buffer: *const core::ffi::c_void, length: u32) -> windows::core::BOOL);
    reg::set_text(Hive::User, PROXY, "ProxyServer", &proxy.server)?;
    reg::set_number(Hive::User, PROXY, "ProxyEnable", proxy.on.into())?;
    // Programs that are open hear of it: "settings changed", then "read them again".
    for option in [39, 37] {
        // SAFETY: both options take no buffer.
        let _ = unsafe { InternetSetOptionW(std::ptr::null(), option, std::ptr::null(), 0) };
    }
    Ok(())
}

thread_local! {
    /// The Wi-Fi service's connection, which stays on the worker's thread.
    static WIFI: RefCell<Option<WifiLane>> = const { RefCell::new(None) };
}

/// On the worker only.
fn wifi<T>(handle: &Handle<crate::app::Message>, work: impl FnOnce(&WifiLane) -> T) -> T {
    WIFI.with_borrow_mut(|lane| {
        work(lane.get_or_insert_with(|| {
            let lane = WifiLane::new(lane::waker(handle, Page::Network));
            lane.scan();
            lane
        }))
    })
}

pub fn load(app: &mut App) {
    app.read("adapters", || (adapters(), proxy()), |app, (adapters, proxy)| {
        app.state.network.adapters = Some(adapters);
        app.state.network.proxy = proxy;
    });
    app.read("vpn", super::vpn::read, |app, result| {
        if let Err(e) = &result { app.fail(e); }
        app.state.network.vpn = result.ok();
    });
    let handle = app.handle.clone();
    app.read("wifi", move || wifi(&handle, WifiLane::read), |app, now| app.state.network.wifi = Some(now));
    app.read("controls", controls::read, |app, now| app.state.controls = Some(now));
}

fn change_wifi(app: &mut App, work: impl FnOnce(&WifiLane) -> Result<(), String> + Send + 'static) {
    let handle = app.handle.clone();
    app.change("wifi", move || wifi(&handle, work).map_err(Error::msg));
}

fn join(app: &mut App, name: &str, password: &str) {
    if !valid_password(password) {
        app.notice = Some("The password of a Wi-Fi network has 8 to 63 characters.".into());
        return;
    }
    app.state.network.joining = None;
    let (name, password) = (name.to_owned(), password.to_owned());
    change_wifi(app, move |lane| lane.connect(&name, Some(&password)));
}

fn network(app: &App, network: &Network) -> ui::V {
    let bars = match network.signal {
        0..=24 => 0,
        25..=49 => 1,
        50..=74 => 2,
        _ => 3,
    };
    let detail = match (network.connected, network.known, network.security) {
        (true, ..) => "Connected",
        (_, true, _) => "Saved",
        (_, _, Security::Open) => "Open: others can see what you send",
        _ => "",
    };
    let (name, key) = (network.ssid.clone(), format!("wifi/{}", network.ssid));
    let row = ui::Row::new(name.clone()).key(key.clone()).detail(detail).icon(Icon::Wifi(bars));
    let forget = {
        let name = name.clone();
        ui::button("Forget", move |app| {
            let own = name.clone();
            app.confirm(&format!("Forget {name}?"), "Joining it again needs its password.", "Forget", move |app| {
                let name = own.clone();
                change_wifi(app, move |lane| lane.forget(&name));
            });
        })
    };
    if network.connected {
        let leave = ui::button("Disconnect", |app| change_wifi(app, WifiLane::disconnect));
        return row.end(app, ui::buttons([forget, leave]));
    }
    if network.known {
        let join = ui::button("Connect", move |app| {
            let name = name.clone();
            change_wifi(app, move |lane| lane.connect(&name, None));
        });
        return row.end(app, ui::buttons([forget, join]));
    }
    if !network.security.joins() {
        return row.button(app, "In Windows…", |app| app.windows_page("network-wifi"));
    }
    if network.security == Security::Open {
        return row.button(app, "Connect", move |app| {
            let name = name.clone();
            change_wifi(app, move |lane| lane.connect(&name, None));
        });
    }
    match &app.state.network.joining {
        Some((asked, password)) if *asked == name => {
            let (typed, own) = (password.clone(), name.clone());
            let field = SecureField::new("")
                .placeholder("Password")
                .key(ui::control(&key))
                .value(password.clone())
                .on_input(|app: &mut App, text| {
                    if let Some((_, password)) = &mut app.state.network.joining {
                        *password = text.into();
                    }
                })
                .on_submit(move |app: &mut App, text| join(app, &own, text))
                .build()
                .w(190.0);
            row.end(
                app,
                ui::buttons([
                    field,
                    ui::button("Cancel", |app| app.state.network.joining = None),
                    ui::main_button("Join", move |app| join(app, &name, &typed)),
                ]),
            )
        }
        _ => row.button(app, "Connect", move |app| {
            app.window.focus(ui::control(&key));
            app.state.network.joining = Some((name.clone(), String::new()));
        }),
    }
}

fn speed(bits: u64) -> String {
    match bits {
        0 | u64::MAX => String::new(),
        bits if bits >= 1_000_000_000 => format!("{} Gbit/s", (bits as f64 / 1e8).round() / 10.0),
        bits => format!("{} Mbit/s", bits / 1_000_000),
    }
}

fn set_dns(app: &mut App, adapter: u128, servers: Vec<String>) {
    app.state.network.typing = None;
    app.change("dns", move || {
        let id = format!("{adapter:x}");
        let mut words = vec!["dns", &id];
        words.extend(servers.iter().map(String::as_str));
        admin::ask(&words).map(|_| ())
    });
}

fn typed_dns(app: &mut App, adapter: u128, text: &str) {
    let servers: Vec<String> = text.split([',', ' ', ';']).filter(|one| !one.is_empty()).map(str::to_owned).collect();
    if servers.is_empty() || servers.len() > 4 || servers.iter().any(|one| one.parse::<IpAddr>().is_err()) {
        app.notice = Some("Write one to four addresses, like 1.1.1.1, 1.0.0.1.".into());
        return;
    }
    set_dns(app, adapter, servers);
}

fn adapter(app: &App, one: &Adapter, many: bool) -> Option<ui::V> {
    let list = |ips: &[IpAddr]| {
        // Addresses that begin with fe80 lead nowhere outside of the cable.
        let mut ips: Vec<_> = ips.iter().filter(|ip| !ip.to_string().starts_with("fe80")).collect();
        ips.sort_by_key(|ip| ip.is_ipv6());
        ips.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
    };
    let key = |row: &str| if many { format!("{row}/{:x}", one.id) } else { row.to_owned() };
    let id = one.id;
    let at = servers(&one.own_dns);
    let names = ["The network’s own"].into_iter().chain(SERVERS.map(|(name, _)| name)).chain(["Others…"]);
    let dns = ui::Row::new("DNS servers").key(key("DNS servers"));
    let dns = match &app.state.network.typing {
        Some((asked, text)) if *asked == id => {
            let typed = text.clone();
            dns.end(
                app,
                ui::buttons([
                    TextField::new("")
                        .placeholder("Addresses, like 1.1.1.1")
                        .key("dns/typed")
                        .value(text.clone())
                        .on_input(|app: &mut App, text| {
                            if let Some((_, typed)) = &mut app.state.network.typing {
                                *typed = text.into();
                            }
                        })
                        .on_submit(move |app: &mut App, text| typed_dns(app, id, text))
                        .build()
                        .w(220.0),
                    ui::button("Cancel", |app| app.state.network.typing = None),
                    ui::main_button("Use", move |app| typed_dns(app, id, &typed)),
                ]),
            )
        }
        _ => {
            let own = one.own_dns.join(", ");
            dns.detail(list(&one.dns).replace('\n', ", ")).choice(app, names, at, move |app, at| match at {
                0 => set_dns(app, id, Vec::new()),
                at if at <= SERVERS.len() => set_dns(app, id, SERVERS[at - 1].1.iter().map(|&ip| ip.into()).collect()),
                _ => {
                    app.state.network.typing = Some((id, own.clone()));
                    app.window.focus("dns/typed");
                }
            })
        }
    };
    let fact = |name: &'static str, value: String| {
        (!value.is_empty()).then(|| ui::Row::new(name).key(key(name)).fact(app, value))
    };
    let mut rows = vec![
        ui::Row::new(one.name.clone())
            .key(key("adapter"))
            .detail(one.hardware.clone())
            .icon(if one.wireless { Icon::Wifi(3) } else { Icon::Ethernet })
            .fact(app, speed(one.speed)),
        dns,
    ];
    rows.extend(fact("Address", list(&one.addresses)));
    rows.extend(fact("Router", list(&one.gateway)));
    if let Some((received, sent)) = one.traffic {
        use glaze_app::files::size;
        rows.extend(fact("Data transferred", format!("{} received · {} sent", size(received), size(sent))));
    }
    rows.extend(fact("Hardware address", one.mac.clone()));
    ui::group("Connected", rows)
}

pub fn view(app: &App) -> Vec<ui::V> {
    let state = &app.state.network;
    let Some(adapters) = &state.adapters else { return vec![ui::waiting("Looking at the network…")] };
    let mut parts = Vec::new();
    if adapters.is_empty() {
        parts.extend(ui::group("", [ui::Row::new("Not connected").icon(Icon::Globe).plain(app)]));
    }
    let many = adapters.len() > 1;
    parts.extend(adapters.iter().filter_map(|one| adapter(app, one, many)));
    if let Some(wifi) = &state.wifi {
        let rows: Vec<_> = match wifi.error {
            Some(WifiError::NoAdapter) => Vec::new(),
            Some(WifiError::Location) => vec![
                ui::Row::new("Wi-Fi")
                    .detail("Windows shows networks only to apps that may know where you are.")
                    .icon(Icon::Wifi(3))
                    .button(app, "Allow location", |app| app.go(Page::Privacy)),
            ],
            Some(WifiError::Unavailable) => vec![ui::Row::new("Wi-Fi").detail("It is off, or Windows has no answer.").plain(app)],
            None => wifi.networks.iter().take(12).map(|one| network(app, one)).collect(),
        };
        parts.extend(ui::group("Wi-Fi", rows));
    }
    let mut more = Vec::new();
    if let Some(on) = app.state.controls.as_ref().and_then(|now| now.airplane) {
        more.push(ui::Row::new("Airplane mode").icon(Icon::Airplane).switch(app, on, |app, on| {
            if let Some(now) = &mut app.state.controls {
                now.airplane = Some(on);
            }
            app.change("airplane", move || toggles::airplane::set(on).map_err(Error::msg));
        }));
    }
    if let Some(on) = app.state.controls.as_ref().and_then(|now| now.hotspot) {
        more.push(ui::Row::new("Mobile hotspot").detail("Shares this connection over Wi-Fi.").icon(Icon::Hotspot).switch(
            app,
            on,
            |app, on| {
                if let Some(now) = &mut app.state.controls {
                    now.hotspot = Some(on);
                }
                app.change("hotspot", move || controls::set_hotspot(on).map_err(Error::msg));
            },
        ));
    }
    let proxy = ui::Row::new("Proxy").detail("Routes web traffic through another server.");
    let proxy = if state.proxy.on {
        let field = TextField::new("")
            .placeholder("Address and port, like proxy.example.com:8080")
            .key("proxy/server")
            .value(state.proxy.server.clone())
            .on_input(|app: &mut App, text| app.state.network.proxy.server = text.into())
            .on_submit(|app: &mut App, _| {
                let now = app.state.network.proxy.clone();
                app.change("proxy", move || set_proxy(&now));
            })
            .build();
        proxy.below(field)
    } else {
        proxy
    };
    more.push(proxy.switch(app, state.proxy.on, |app, on| {
        app.state.network.proxy.on = on;
        let now = app.state.network.proxy.clone();
        app.change("proxy", move || set_proxy(&now));
    }));
    parts.extend(super::vpn::group(app, state.vpn.as_deref()));
    more.push(ui::windows(app, "Hotspot name and password", "Change what other devices use to connect", "network-mobilehotspot"));
    more.push(ui::windows(app, "Adapters, sharing and data use", "", "network-advancedsettings"));
    parts.extend(ui::group("More", more));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_are_known_by_their_first() {
        let own = |ips: &[&str]| ips.iter().map(|&ip| ip.to_owned()).collect::<Vec<_>>();
        assert_eq!(servers(&[]), 0);
        assert_eq!(servers(&own(&["1.1.1.1"])), 1);
        assert_eq!(servers(&own(&["8.8.4.4", "8.8.8.8"])), 2);
        assert_eq!(servers(&own(&["192.168.1.2"])), SERVERS.len() + 1);
        assert!(SERVERS.iter().flat_map(|(_, ips)| *ips).all(|ip| ip.parse::<IpAddr>().is_ok()));
    }

    #[test]
    fn adapters_read_like_windows_writes_them() {
        assert_eq!(guid("{4D36E972-E325-11CE-BFC1-08002BE10318}"), 0x4D36E972_E325_11CE_BFC1_08002BE10318);
        assert_eq!(speed(2_500_000_000), "2.5 Gbit/s");
        assert_eq!(speed(866_000_000), "866 Mbit/s");
        for one in adapters() {
            assert!(one.id != 0 && !one.name.is_empty() && !one.gateway.is_empty());
        }
    }
}
