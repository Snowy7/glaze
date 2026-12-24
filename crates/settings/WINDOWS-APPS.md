# Windows’ own apps

Settings → Windows’ own apps, or `glaze-settings.exe windows-apps`. The second tab also opens with
`--replaced`. F5 refreshes the snapshot. Nothing samples in the background.

## What was running

One read-only sample on Windows 11 build 26300.10251, 24 December 2026.
The comparison is the project's fresh Windows 11 build 26300 VM, 4 GB, Explorer alone, 100 seconds
after sign-in ([experiment](../../docs/no-explorer.md)). Both columns use private committed MiB and cumulative
kernel plus user CPU seconds of living processes. The long-running desktop and fresh boot have
different uptimes and workloads. A dash means the VM log did not list a process. It only kept
the largest groups. Zero on this PC means no matching process was visible in this session.

| Group | This PC, MiB | CPU s | Fresh Windows, MiB | CPU s |
|---|---:|---:|---:|---:|
| Phone Link | 155.1 | 783.3 | — | — |
| Phone Link proxy | 114.3 | 74.9 | — | — |
| CrossDeviceResume | 52.4 | 6.1 | 8.7 | 0.3 |
| Widgets | 0 | 0 | 2.6 | 0.0 |
| Copilot | 0 | 0 | — | — |
| Edge, all seven processes | 292.9 | 86.1 | 207.1 | 2.8 |
| Snipping Tool | 168.6 | 70.7 | — | — |
| Game Bar | 0 | 0 | — | — |
| Start menu | 682.1 | 541.4 | 57.7 | 1.5 |
| Search | 97.4 | 100.6 | 41.2 | 1.5 |
| OneDrive | 0 | 0 | 24.7 | 0.4 |

The table groups the current session's `Get-Process` entries by executable, using
`PrivateMemorySize64` and `CPU`. Settings also matches package families, folding the proxy into
Phone Link. See [PrivateUsage](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex)
and [GetProcessTimes](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getprocesstimes).
The historical sample excluded WebView2 and shared Windows hosts. The current Search row
also counts WebView2 descendants when every parent in the same session is still present and
older than its child. Shared Windows hosts remain excluded. Foreground work counts.
Search features, tips, background permissions and Edge modes have no independent counters.
Some apps appear in more than one list. These are costs observed once. Savings need a separate
controlled measurement after sign-in. No setting was changed to obtain these numbers.

### App files and running costs

The Settings inventory read at 13:24 on the same PC found 11 of the 13 listed apps. Quick Assist
did not pass the Store signature check. The VM log has no file sizes or separate process counts
for these apps. Snipping Tool appears in both samples. Do not add them together.

| App | Files, MiB | Private MiB | CPU s |
|---|---:|---:|---:|
| Calculator | 18.4 | 0 | 0 |
| Notepad | 17.7 | 3.1 | 1.6 |
| Photos | 527.0 | 0 | 0 |
| Media Player | 36.4 | 0 | 0 |
| Clock | 24.5 | 0 | 0 |
| Snipping Tool | 584.6 | 168.6 | 70.9 |
| Clipchamp | Absent | 0 | 0 |
| News | Absent | 0 | 0 |
| Weather | 29.4 | 0 | 0 |
| Solitaire | 75.8 | 0 | 0 |
| Feedback Hub | 80.9 | 31.2 | 20.7 |
| Get Help | 272.2 | 0 | 0 |
| Quick Assist | 4.1 | 0 | 0 |

## What the switches control

All direct settings use HKCU DWORDs. On permits the existing Windows or app preference. Off stops
the named action. Turning it back on replays the original, including absence. An existing Edge
policy, a task controlled by policy or an already-disabled item stays alone.

| Control | Location under HKCU | Evidence and scope |
|---|---|---|
| Phone Link at sign-in | `Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\Microsoft.YourPhone_8wekyb3d8bbwe\YourPhone.Start\State` | Registered [startup task](https://support.microsoft.com/en-us/windows/experience/startup-boot/configure-startup-applications-in-windows). Only [Enabled (2) to DisabledByUser (1)](https://learn.microsoft.com/en-us/uwp/api/windows.applicationmodel.startuptaskstate). |
| Mobile devices at sign-in | Same root, `MicrosoftWindows.CrossDevice_cw5n1h2txyewy\CrossDevice.Start\State` | Same state transition. Affects the cross-device startup task only. |
| Edge startup boost | `Software\Policies\Microsoft\Edge\StartupBoostEnabled` = 0 | [Startup boost](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-policies/startupboostenabled) controls preloading. |
| Edge background mode | `Software\Policies\Microsoft\Edge\BackgroundModeEnabled` = 0 | [Background mode](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-policies/backgroundmodeenabled) controls running after closing Edge and at sign-in. Both use [user policy](https://learn.microsoft.com/en-us/deployedge/configure-microsoft-edge). |
| Edge new tab preload | `Software\Policies\Microsoft\Edge\NewTabPagePrerenderEnabled` = 0 | [New tab preload](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-policies/newtabpageprerenderenabled). Stops preparing the page before a tab opens. |
| Edge page prediction | `Software\Policies\Microsoft\Edge\NetworkPredictionOptions` = 2 | [Network prediction](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-policies/networkpredictionoptions). Stops speculative connections and page loading. |
| Start suggestions | `Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced\Start_IrisRecommendations` = 0 | [Start recommendations](https://learn.microsoft.com/en-us/windows/apps/develop/settings/settings-windows-11#personalization---start---recommendations). Stops suggested apps and tips. |
| Game Bar controller button | `Software\Microsoft\GameBar\UseNexusForGameBarEnabled` = 0 | [Controller activation](https://learn.microsoft.com/en-us/windows/apps/develop/settings/settings-windows-11#gaming-game-bar-game-mode-gaming-shortcuts). Win+G still works. |

Both new Edge policies are optional and can slow browsing. Microsoft excludes profiles signed
in with a personal Microsoft account. The switch shows Glaze’s policy, not whether an Edge
profile honors it. Neither policy is a measured memory saving.

The startup task names and package families above were read from both installed Appx manifests.
Both declare enabled startup tasks. Both persisted user choices in SystemAppData read State 1 and
had LastDisabledTime. This registry backing is observed on this build, not a public API. No task is
created when the value is missing. Both apps had processes despite disabled startup tasks.
Windows and other apps can start them for additional reasons.

**Use the safe choices** previews only Edge startup boost and Start recommendations, skipping
unavailable choices. It never removes packages, changes the shell or stops processes.

Windows owns [per-app background permissions](https://support.microsoft.com/en-us/windows/experience/performance-optimization/manage-background-activity-for-apps-in-windows).
The page opens [the specific app's advanced options](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-settings)
with `appsfeatures-app?<family>`. Windows decides whether to offer Never. The [deny list](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-privacy#letappsruninbackground_forcedenytheseapps)
and [Search policies](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-search)
are device-wide. [Search highlights](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-search#allowsearchhighlights)
and [web results](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-search#donotusewebresults)
stay in Windows. The Search link opens the user controls Windows offers on this device.
[DisableSearchBoxSuggestions](https://learn.microsoft.com/en-us/windows/client-management/mdm/policy-csp-admx-windowsexplorer#disablesearchboxsuggestions)
documents File Explorer history only. Hiding the [Widgets button](https://learn.microsoft.com/en-us/windows/apps/develop/settings/settings-windows-11#personalization---taskbar---widgets-button)
does not promise to stop the board. Local Search.admx and NewsAndInterests.admx also put web results, highlights
and the Widgets board under Machine. No verified per-user write was identified for those, the
current [Copilot app](https://learn.microsoft.com/en-us/windows/client-management/manage-windows-copilot),
Snipping Tool preloading, Game Bar as a whole, general tip notifications or OneDrive's signed-out
state. The page links to the relevant Windows or Studio controls where available.
Windows Settings destinations are `mobile-devices`, `startupapps`, `search-permissions`,
`gaming-gamedvr`, `notifications` and `defaultapps`. Choices made in Windows itself are outside
Glaze's journal. Start and Search use the existing explicit [sign-in option](../../docs/no-explorer.md)
in Studio. No service, process or policy for the whole PC is changed.

## Removal and recovery

Only exact package families in [packages.rs](src/pages/windows_apps/packages.rs) qualify. Check
the Store signature, main package type, full name and current running state again before calling
[RemovePackageAsync](https://learn.microsoft.com/en-us/uwp/api/windows.management.deployment.packagemanager.removepackageasync).
Windows handles the dependencies. A running app must be closed by its owner. Notepad also needs a
different existing executable for .txt via [AssocQueryStringW](https://learn.microsoft.com/en-us/windows/win32/api/shlwapi/nf-shlwapi-assocquerystringw).
Offer Glaze Notes in Studio and choose it in Default apps. Glaze never writes UserChoice.

App sizes sum installed files under the main package, excluding junctions, resources in other
packages and user data. File sharing and compression affect the actual space recovered.
Removing an app can erase its private data. [PreserveApplicationData](https://learn.microsoft.com/en-us/uwp/api/windows.management.deployment.removaloptions)
only works for development deployments. Get it back attempts [registration by family](https://learn.microsoft.com/en-us/uwp/api/windows.management.deployment.packagemanager)
when Glaze removed the app. If Windows discarded the payload, use the [Store product page by family](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-store-app).
No silent download or account-wide provisioning.

Each independent journal lives under `%LOCALAPPDATA%\glaze\windows-apps`. An exclusive file
serializes writes. Packages use a virtual Store with the old full name and a removed sentinel.
On restore a later reinstall wins. A missing payload keeps its journal and reports failure until
the person reinstalls the app. Run `glaze_tweaks::windows_apps::restore` before removing file
associations or the Settings binary. It uses headless `glaze-settings --restore-windows-apps`
only for pending packages. Do not replay on ordinary quit or startup. If Windows cannot register a removed app again,
the uninstaller logs a warning and continues. Reinstall the app from the Store.

## Comparison and tools

Compared the local WinRust README row and Settings picture. No source or wording was reused.
Glaze already supports screen layout, night light, volume mixing, output selection, power,
storage, Wi-Fi, proxy, Bluetooth, installed apps and updates. This pass adds install dates,
[adapter byte counts](https://learn.microsoft.com/en-us/windows/win32/api/netioapi/ns-netioapi-mib_if_row2),
[Bluetooth file transfer](https://learn.microsoft.com/en-us/windows-hardware/drivers/bluetooth/bluetooth-user-interface)
and [hotspot credentials and cleanup review](https://learn.microsoft.com/en-us/windows/apps/develop/launch/launch-settings).
Glaze hands enterprise Wi-Fi setup and cleanup to Windows. Wallpaper, themes and shortcuts
belong to Studio.

### Network, sound and security

Network lists [Windows VPN profiles](https://learn.microsoft.com/en-us/windows/win32/api/ras/nf-ras-rasenumentriesw)
and matches [active connections](https://learn.microsoft.com/en-us/windows/win32/api/ras/nf-ras-rasenumconnectionsw)
by entry GUID. [Windows dials](https://learn.microsoft.com/en-us/windows/win32/api/rasdlg/nf-rasdlg-rasdialdlgw)
and handles sign-in. Glaze never asks for a VPN password. Windows also owns adding and editing
profiles. Disconnect uses [RasHangUp](https://learn.microsoft.com/en-us/windows/win32/api/ras/nf-ras-rashangupw).

Sound lists per-app output and microphone preferences for running audio sessions. Default
clears the preference. An app can choose a device itself. This uses the undocumented Windows
11 audio policy interface identified by [EarTrumpet](https://github.com/File-New-Project/EarTrumpet/tree/0e647c0fd44654bbff47973d7a4c51f9a1b53bac).
On unrecognized builds or where the interface cannot be read, the controls stay hidden.

Security is read-only. [Security Center](https://learn.microsoft.com/en-us/windows/win32/api/wscapi/nf-wscapi-wscgetsecurityproviderhealth)
reports antivirus, firewall and automatic update settings. This does not scan for missing updates.
[BitLocker protection](https://learn.microsoft.com/en-us/windows/win32/secprov/win32-encryptablevolume)
is for the Windows drive. Off can include suspended protection. The
[Secure Boot state](https://learn.microsoft.com/en-us/windows-hardware/test/hlk/testref/b0ea1e01-f036-4a87-9b8d-bae338e56086)
is read without changing firmware. Missing or inaccessible data appears as Unknown.

Use `windows_settings` with an explicit `query` of `security`, `vpn` or `audio routes`.
With the returned id, `windows_setting_change` takes a boolean for VPN (always asks before
changing connectivity), or a device id or `Default` for sound.

Settings answers `windows_apps` and `windows_network_usage` without arguments.
`windows_app_change` accepts action `safe`, `stop` or `undo` with a choice id for the latter two,
or `remove` or `get_back` with an exact family as id. Removal always asks the person, including
trusted callers. No agent-supplied executable, package path or registry name is accepted.
