//! Static hardware descriptions queried once and cached: CPU topology and caches, SMBIOS
//! memory details, physical disk models/buses, network adapter metadata, and firmware boot time.
use crate::sample::Owned;
use std::collections::HashMap;
use windows::{
    Win32::{
        Foundation::*,
        NetworkManagement::IpHelper::*,
        Networking::WinSock::*,
        Storage::FileSystem::*,
        System::{
            IO::DeviceIoControl,
            Ioctl::*,
            Registry::*,
            SystemInformation::*,
            Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED},
        },
    },
    core::{HSTRING, PCWSTR, w},
};

#[derive(Clone, Debug, Default)]
pub struct CpuInfo {
    pub name: String,
    pub base_mhz: u32,
    pub sockets: u32,
    pub cores: u32,
    pub logical: u32,
    pub virtualization: Option<bool>,
    pub l1_bytes: u64,
    pub l2_bytes: u64,
    pub l3_bytes: u64,
}

#[derive(Clone, Debug, Default)]
pub struct MemoryInfo {
    pub installed: u64,
    pub speed_mts: Option<u32>,
    pub slots_used: Option<u32>,
    pub slots_total: Option<u32>,
    pub form_factor: Option<&'static str>,
    pub kind: Option<&'static str>,
}

#[derive(Clone, Debug, Default)]
pub struct DiskInfo {
    pub model: String,
    pub kind: String,
}

#[derive(Clone, Debug, Default)]
pub struct NetworkInfo {
    pub friendly: String,
    pub description: String,
    pub adapter_type: &'static str,
    pub link_speed: u64,
    pub ipv4: String,
    pub ipv6: String,
}

impl CpuInfo {
    pub fn cached() -> std::sync::Arc<Self> {
        static CPU: std::sync::OnceLock<std::sync::Arc<CpuInfo>> = std::sync::OnceLock::new();
        CPU.get_or_init(|| std::sync::Arc::new(Self::read())).clone()
    }

    pub fn read() -> Self {
        let mut info = Self::default();
        if let Some((name, mhz)) = read_cpu_registry() {
            info.name = name;
            info.base_mhz = mhz;
        }
        read_topology(&mut info);
        // SAFETY: read-only processor feature query.
        info.virtualization = Some(unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED).as_bool() });
        info
    }
}

fn read_cpu_registry() -> Option<(String, u32)> {
    let mut key = HKEY::default();
    // SAFETY: read-only query of Windows' processor description key; handle closed before return.
    unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            None,
            KEY_READ,
            &mut key,
        )
        .ok()
        .ok()?;
        let mut name_buf = [0u16; 256];
        let mut name_len = size_of_val(&name_buf) as u32;
        let name = if RegQueryValueExW(
            key,
            w!("ProcessorNameString"),
            None,
            None,
            Some(name_buf.as_mut_ptr().cast()),
            Some(&mut name_len),
        )
        .is_ok()
        {
            let slice = &name_buf[..(name_len as usize / 2).min(name_buf.len())];
            let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
            String::from_utf16_lossy(&slice[..end])
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            String::new()
        };
        let mut mhz = 0u32;
        let mut mhz_len = size_of_val(&mhz) as u32;
        let _ = RegQueryValueExW(
            key,
            w!("~MHz"),
            None,
            None,
            Some((&raw mut mhz).cast()),
            Some(&mut mhz_len),
        );
        let _ = RegCloseKey(key);
        Some((name, mhz))
    }
}

fn read_topology(info: &mut CpuInfo) {
    let mut len = 0u32;
    // SAFETY: first call queries the required byte length into a local u32.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationAll, None, &mut len) };
    if len == 0 || len > 4 << 20 {
        return;
    }
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: aligned buffer of the exact length Windows requested.
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RelationAll,
            Some(buf.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()),
            &mut len,
        )
    }
    .is_ok();
    if !ok {
        return;
    }
    let bytes = len as usize;
    let base = buf.as_ptr().cast::<u8>();
    let mut offset = 0usize;
    while offset + size_of::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>() <= bytes {
        // SAFETY: Windows returns sequential variable-size records bounded by `len`.
        let rec = unsafe { &*base.add(offset).cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>() };
        if rec.Size == 0 || offset + rec.Size as usize > bytes {
            break;
        }
        // SAFETY: union variant is selected by `rec.Relationship`.
        #[allow(non_upper_case_globals)]
        unsafe {
            match rec.Relationship {
                RelationProcessorPackage => info.sockets += 1,
                RelationProcessorCore => {
                    info.cores += 1;
                    let proc = &rec.Anonymous.Processor;
                    let groups = proc.GroupCount as usize;
                    let first = proc.GroupMask.as_ptr();
                    for g in 0..groups {
                        let mask = (*first.add(g)).Mask;
                        info.logical += mask.count_ones();
                    }
                }
                RelationCache => {
                    let cache = &rec.Anonymous.Cache;
                    let size = cache.CacheSize as u64;
                    match cache.Level {
                        1 => info.l1_bytes += size,
                        2 => info.l2_bytes += size,
                        3 => info.l3_bytes += size,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        offset += rec.Size as usize;
    }
}

impl MemoryInfo {
    pub fn cached() -> std::sync::Arc<Self> {
        static MEM: std::sync::OnceLock<std::sync::Arc<MemoryInfo>> = std::sync::OnceLock::new();
        MEM.get_or_init(|| std::sync::Arc::new(Self::read())).clone()
    }

    pub fn read() -> Self {
        let mut info = Self::default();
        let mut kb = 0u64;
        // SAFETY: read-only physical memory size query into a local u64.
        if unsafe { GetPhysicallyInstalledSystemMemory(&mut kb) }.is_ok() {
            info.installed = kb.saturating_mul(1024);
        }
        if let Some(table) = read_smbios() {
            parse_smbios_memory(&table, &mut info);
        }
        info
    }
}

fn read_smbios() -> Option<Vec<u8>> {
    const RSMB: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(0x5253_4D42);
    // SAFETY: query required size of the raw SMBIOS firmware table (readable without admin).
    let size = unsafe { GetSystemFirmwareTable(RSMB, 0, None) };
    if size < 8 || size > 4 << 20 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    // SAFETY: buffer has the exact length reported above.
    let read = unsafe { GetSystemFirmwareTable(RSMB, 0, Some(&mut buf)) };
    if read < 8 {
        return None;
    }
    buf.truncate(read as usize);
    Some(buf)
}

/// Parses SMBIOS Type 17 (Memory Device) records from a RawSMBIOSData buffer.
pub fn parse_smbios_memory(raw: &[u8], info: &mut MemoryInfo) {
    // RawSMBIOSData header: Used20CallingMethod(1), Major(1), Minor(1), DmiRevision(1), Length(4).
    if raw.len() < 8 {
        return;
    }
    let table_len = u32::from_le_bytes(raw[4..8].try_into().unwrap()) as usize;
    let data = &raw[8..raw.len().min(8 + table_len)];
    let mut i = 0usize;
    let mut total_slots = 0u32;
    let mut used_slots = 0u32;
    while i + 4 <= data.len() {
        let kind = data[i];
        let len = data[i + 1] as usize;
        if len < 4 || i + len > data.len() {
            break;
        }
        let rec = &data[i..i + len];
        if kind == 17 && len >= 0x15 {
            total_slots += 1;
            let size_raw = u16::from_le_bytes([rec[0x0C], rec[0x0D]]);
            let populated = size_raw != 0 && size_raw != 0xFFFF;
            if populated {
                used_slots += 1;
                if info.form_factor.is_none() {
                    info.form_factor = match rec[0x0E] {
                        0x09 => Some("DIMM"),
                        0x0D => Some("SODIMM"),
                        0x0B => Some("Row of chips"),
                        _ => None,
                    };
                }
                if info.kind.is_none() && len > 0x12 {
                    info.kind = match rec[0x12] {
                        0x18 => Some("DDR3"),
                        0x1A => Some("DDR4"),
                        0x1C => Some("LPDDR3"),
                        0x1D => Some("LPDDR4"),
                        0x22 => Some("DDR5"),
                        0x23 => Some("LPDDR5"),
                        _ => None,
                    };
                }
                let configured = if len >= 0x22 {
                    u16::from_le_bytes([rec[0x20], rec[0x21]]) as u32
                } else {
                    0
                };
                let nominal = if len >= 0x17 {
                    u16::from_le_bytes([rec[0x15], rec[0x16]]) as u32
                } else {
                    0
                };
                let speed = if configured > 0 && configured != 0xFFFF {
                    configured
                } else if nominal > 0 && nominal != 0xFFFF {
                    nominal
                } else {
                    0
                };
                if speed > 0 {
                    info.speed_mts = Some(info.speed_mts.map_or(speed, |cur| cur.max(speed)));
                }
            }
        }
        if kind == 127 {
            break;
        }
        // Skip the string-set terminated by two consecutive NUL bytes.
        let mut j = i + len;
        while j + 1 < data.len() {
            if data[j] == 0 && data[j + 1] == 0 {
                j += 2;
                break;
            }
            j += 1;
        }
        if j <= i + len {
            break;
        }
        i = j;
    }
    if total_slots > 0 {
        info.slots_total = Some(total_slots);
        info.slots_used = Some(used_slots);
    }
}

/// Reads physical drive model and media/bus type (e.g. `SSD (NVMe)`).
pub fn disk_info(pdh_name: &str) -> DiskInfo {
    let Some(id) = pdh_name.split_whitespace().next().and_then(|s| s.parse::<u32>().ok()) else {
        return DiskInfo {
            model: String::new(),
            kind: "Disk".into(),
        };
    };
    let mut seek = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut dev_buf = [0u8; 1024];
    let mut has_seek = false;
    let mut has_dev = false;
    // SAFETY: metadata-only open on PhysicalDrive{id} and synchronous property queries into locals.
    unsafe {
        if let Ok(raw) = CreateFileW(
            &HSTRING::from(format!(r"\\.\PhysicalDrive{id}")),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            Default::default(),
            None,
        ) {
            let file = Owned(raw);
            let q_seek = STORAGE_PROPERTY_QUERY {
                PropertyId: StorageDeviceSeekPenaltyProperty,
                QueryType: PropertyStandardQuery,
                ..Default::default()
            };
            has_seek = DeviceIoControl(
                file.0,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&raw const q_seek).cast()),
                size_of_val(&q_seek) as u32,
                Some((&raw mut seek).cast()),
                size_of_val(&seek) as u32,
                Some(&mut 0),
                None,
            )
            .is_ok();
            let q_dev = STORAGE_PROPERTY_QUERY {
                PropertyId: StorageDeviceProperty,
                QueryType: PropertyStandardQuery,
                ..Default::default()
            };
            let mut returned = 0u32;
            has_dev = DeviceIoControl(
                file.0,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&raw const q_dev).cast()),
                size_of_val(&q_dev) as u32,
                Some(dev_buf.as_mut_ptr().cast()),
                dev_buf.len() as u32,
                Some(&mut returned),
                None,
            )
            .is_ok()
                && returned as usize >= size_of::<STORAGE_DEVICE_DESCRIPTOR>();
        }
    }
    let mut model = String::new();
    let mut bus: Option<&'static str> = None;
    if has_dev {
        // SAFETY: `returned >= size_of::<STORAGE_DEVICE_DESCRIPTOR>()` checked above; bytes have no alignment.
        let desc = unsafe { dev_buf.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>().read_unaligned() };
        #[allow(non_upper_case_globals)]
        {
            bus = match desc.BusType {
                BusTypeNvme => Some("NVMe"),
                BusTypeSata => Some("SATA"),
                BusTypeUsb => Some("USB"),
                BusTypeSas => Some("SAS"),
                BusTypeScsi => Some("SCSI"),
                BusTypeSd | BusTypeMmc => Some("SD"),
                BusTypeSpaces => Some("Storage Spaces"),
                _ => None,
            };
        }
        let cstr = |off: u32| -> String {
            let off = off as usize;
            if off == 0 || off >= dev_buf.len() {
                return String::new();
            }
            let slice = &dev_buf[off..];
            let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
            String::from_utf8_lossy(&slice[..end]).trim().to_string()
        };
        let vendor = cstr(desc.VendorIdOffset);
        let product = cstr(desc.ProductIdOffset);
        model = match (vendor.is_empty(), product.is_empty()) {
            (false, false) if !product.to_ascii_lowercase().starts_with(&vendor.to_ascii_lowercase()) => {
                format!("{vendor} {product}")
            }
            (_, false) => product,
            (false, true) => vendor,
            (true, true) => String::new(),
        };
    }
    let media = if bus == Some("NVMe") {
        "SSD"
    } else if has_seek {
        if seek.IncursSeekPenalty { "HDD" } else { "SSD" }
    } else {
        "Disk"
    };
    let kind = match bus {
        Some(b) => format!("{media} ({b})"),
        None => media.into(),
    };
    DiskInfo { model, kind }
}

/// Normalizes a network adapter description the same way PDH names `\Network Interface(*)` instances.
pub fn pdh_net_key(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '(' => '[',
            ')' => ']',
            '#' | '/' | '\\' => '_',
            other => other,
        })
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Lists active network adapters keyed by their PDH-normalized description.
pub fn network_adapters() -> HashMap<String, NetworkInfo> {
    let mut out = HashMap::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut len = 32_768u32;
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: standard two-step IpHelper GetAdaptersAddresses into an owned aligned buffer.
    let status = unsafe {
        let s = GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr().cast()), &mut len);
        if s == ERROR_BUFFER_OVERFLOW.0 && len <= 4 << 20 {
            buf.resize((len as usize).div_ceil(8), 0);
            GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buf.as_mut_ptr().cast()), &mut len)
        } else {
            s
        }
    };
    if status != NO_ERROR.0 {
        return out;
    }
    let mut ptr = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !ptr.is_null() {
        // SAFETY: linked list nodes live inside `buf` for the duration of this loop.
        let a = unsafe { &*ptr };
        let friendly = unsafe { a.FriendlyName.to_string() }.unwrap_or_default();
        let description = unsafe { a.Description.to_string() }.unwrap_or_default();
        if !description.is_empty() {
            let adapter_type = match a.IfType {
                71 => "Wi-Fi",
                6 => "Ethernet",
                24 => "Loopback",
                53 | 131 => "Virtual",
                _ => "Network",
            };
            let mut ipv4 = String::new();
            let mut ipv6 = String::new();
            let mut uni = a.FirstUnicastAddress;
            while !uni.is_null() {
                // SAFETY: unicast chain lives inside `buf`.
                let u = unsafe { &*uni };
                let sa = u.Address.lpSockaddr;
                if !sa.is_null() {
                    let family = unsafe { (*sa).sa_family };
                    if family == AF_INET && ipv4.is_empty() {
                        let sin = unsafe { &*sa.cast::<SOCKADDR_IN>() };
                        let b = unsafe { sin.sin_addr.S_un.S_un_b };
                        ipv4 = format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4);
                    } else if family == AF_INET6 && ipv6.is_empty() {
                        let sin6 = unsafe { &*sa.cast::<SOCKADDR_IN6>() };
                        let bytes = unsafe { sin6.sin6_addr.u.Byte };
                        let addr = std::net::Ipv6Addr::from(bytes);
                        ipv6 = addr.to_string();
                    }
                }
                uni = u.Next;
            }
            let speed = a.TransmitLinkSpeed.max(a.ReceiveLinkSpeed);
            let link_speed = if speed == u64::MAX { 0 } else { speed };
            let key = pdh_net_key(&description);
            out.insert(
                key,
                NetworkInfo {
                    friendly: if friendly.is_empty() { description.clone() } else { friendly },
                    description,
                    adapter_type,
                    link_speed,
                    ipv4,
                    ipv6,
                },
            );
        }
        ptr = a.Next;
    }
    out
}

/// Last firmware/BIOS POST time in milliseconds, if Windows recorded it in the registry.
pub fn bios_time_ms() -> Option<u64> {
    let mut key = HKEY::default();
    // SAFETY: read-only query of Windows' firmware POST duration.
    unsafe {
        RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Power"),
            None,
            KEY_READ,
            &mut key,
        )
        .ok()
        .ok()?;
        let mut ms = 0u32;
        let mut len = size_of_val(&ms) as u32;
        let ok = RegQueryValueExW(
            key,
            PCWSTR(w!("FwPOSTTime").as_ptr()),
            None,
            None,
            Some((&raw mut ms).cast()),
            Some(&mut len),
        )
        .is_ok();
        let _ = RegCloseKey(key);
        (ok && ms > 0 && ms < 600_000).then_some(ms as u64)
    }
}

/// Formats cache sizes neatly in KB or MB (e.g. `512 KB`, `8.0 MB`).
pub fn cache_size(bytes: u64) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / (1 << 20) as f64)
    } else if bytes > 0 {
        format!("{} KB", bytes / 1024)
    } else {
        "—".into()
    }
}

/// Formats link speed in bps as Mbps / Gbps.
pub fn link_speed(bps: u64) -> String {
    if bps >= 1_000_000_000 {
        format!("{:.1} Gbps", bps as f64 / 1e9)
    } else if bps >= 1_000_000 {
        format!("{} Mbps", bps / 1_000_000)
    } else if bps > 0 {
        format!("{} Kbps", bps / 1_000)
    } else {
        "—".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_smbios_type_17_memory_devices() {
        // Two slots: one empty, one populated 16 GB DDR5 DIMM @ 6000 MT/s.
        let mut table = Vec::new();
        // Type 17 slot 1 (empty)
        let mut s1 = vec![0u8; 0x22];
        s1[0] = 17;
        s1[1] = 0x22;
        table.extend_from_slice(&s1);
        table.extend_from_slice(&[0, 0]);
        // Type 17 slot 2 (populated)
        let mut s2 = vec![0u8; 0x22];
        s2[0] = 17;
        s2[1] = 0x22;
        s2[0x0C..0x0E].copy_from_slice(&16384u16.to_le_bytes());
        s2[0x0E] = 0x09; // DIMM
        s2[0x12] = 0x22; // DDR5
        s2[0x15..0x17].copy_from_slice(&4800u16.to_le_bytes());
        s2[0x20..0x22].copy_from_slice(&6000u16.to_le_bytes());
        table.extend_from_slice(&s2);
        table.extend_from_slice(&[0, 0]);

        let mut raw = vec![0u8; 8];
        raw[4..8].copy_from_slice(&(table.len() as u32).to_le_bytes());
        raw.extend_from_slice(&table);

        let mut info = MemoryInfo::default();
        parse_smbios_memory(&raw, &mut info);
        assert_eq!(info.slots_total, Some(2));
        assert_eq!(info.slots_used, Some(1));
        assert_eq!(info.speed_mts, Some(6000));
        assert_eq!(info.form_factor, Some("DIMM"));
        assert_eq!(info.kind, Some("DDR5"));
    }

    #[test]
    fn normalizes_pdh_network_names() {
        assert_eq!(
            pdh_net_key("Intel(R) Wi-Fi 6E AX210 #2/A"),
            "intel[r] wi-fi 6e ax210 _2_a"
        );
    }

    #[test]
    fn live_cpu_and_memory_info_are_sane() {
        let cpu = CpuInfo::read();
        assert!(!cpu.name.is_empty());
        assert!(cpu.cores > 0 && cpu.logical >= cpu.cores && cpu.sockets >= 1);
        let mem = MemoryInfo::read();
        assert!(mem.installed > 0);
    }
}
