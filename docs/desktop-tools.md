# Glaze desktop apps

Open an app from the Glaze folder in Windows Start or type its name in the Glaze launcher. Each runs in its own process with its own window and icon. Closing one leaves the others open. The preview keeps your Windows shell and default file associations.

The desktop apps follow the same Glaze theme as Files. Changes to the accent, light or dark appearance, wallpaper tint, font family and corners apply to open windows. Task Manager keeps its current page, sort order and selection when the theme changes. Windows High Contrast takes precedence.

The companion apps use `glaze-files.exe --print-theme` to resolve the theme at startup and after settings change. This command writes only display values to standard output and exits without opening a folder. Keep Files beside the tools when testing a build.

| Search for | What you can do |
| --- | --- |
| Glaze Desktop Preview | Choose **Start session** to enter a separate desktop. Search Start Menu shortcuts and running windows. Use arrows and Enter, Page Up and Page Down, or F5 to refresh. |
| Glaze Task Manager | Find apps by name, PID, user or window title. Sort processes, open file locations, switch windows or run a new task. Request close gives apps a chance to save. End task requires confirmation and is limited to eligible windowed apps. |
| Glaze Settings | Search for power, game, folder routing, filename indexing, file visibility and wallpaper preferences. Preview changes before applying them. |
| Glaze Capture | Pick a monitor, a delay of 0, 3, 5 or 10 seconds, then choose the entire display or a region. Esc cancels the countdown or selection. Copy, save or send the result to Photos through an in-memory pipe. |
| Glaze Photos | Drop an image, browse with arrows, zoom with Ctrl and the wheel, rotate or select a crop. Enter applies the crop. Reset returns to the original. Save as writes a PNG copy. |
| Glaze Media | Play local audio and video through installed Windows codecs. Drop files to queue them, double-click a queue entry, press Space to play or pause and use Left or Right to seek five seconds. |
| Glaze Files | Manage tabs, search the current folder with Ctrl+Shift+F, create or extract ZIP files and send supported files to Glaze Photos or Media. See [Files](files.md). |

## Phase 4 · Separate desktop

Starting a session creates a new Win32 desktop on the current window station. Only after the Glaze window has rendered and registered its return shortcut can the original window switch input. Windows Explorer remains running on the original desktop. There is no change to sign-in or shell registration. The new desktop has its own Glaze window switcher and launch surface, with return controls on secondary screens. This is an experiment in running without an Explorer shell on that desktop. It is neither a security boundary nor an independent Windows login.

- **Ctrl+Alt+Home** brings Glaze forward.
- **Ctrl+Alt+End** or **Return to Windows** switches back. Choose **Resume session** to return to your apps.
- Close your apps on the separate desktop, return to Windows, then close Desktop Preview to end it. The host refuses to end while ordinary application windows remain open.
- A watchdog requests a return if the session stops responding. The original host also requests a return if the shell exits. A lock screen, simultaneous failure or Windows denying a desktop switch can prevent recovery. Save work first.

Some apps redirect activation to an existing window on the original desktop. The session uses the Windows file dialogs, shell extensions and codecs. It does not reproduce Explorer's notification area, virtual desktops or all system shortcuts.

## Phase 5 · Native apps

These are per-user Windows apps. The installer creates a separate Start shortcut for each and leaves default media associations alone. Settings offers an explicit option to route folder launches to Files. System settings outside Glaze's supported controls remain in Windows Settings. Photos decodes the first frame of PNG, JPEG, BMP, GIF or TIFF images up to 64 megapixels. Media supports local WAV, MP3, M4A, MP4, M4V, AVI, MOV, WMA and WMV files when Windows can decode them. Neither app writes over the open file in normal use.

### Inside Task Manager

**Performance** graphs CPU, memory, physical disk and network activity. Open it directly with `glaze-tasks.exe --performance`. **Process** I/O includes pipes and network operations, so it can differ from the physical disk graph.

**Details** lists threads, handles and CPU time. **Users** groups processes by owner. **Services** links to host processes. **Startup apps** lists Run keys and Startup folders. Open Windows Startup settings to check enabled status or change what starts at sign-in.

### Keeping your background

New installs leave your current wallpaper in place. In Studio, switch **Glaze wallpaper** on or off under **Wallpapers** or **Settings → General**. Choosing a wallpaper to apply turns the engine on. Turning it off stops the wallpaper process, keeps the saved selection and leaves bars and widgets running. Widgets that normally use wallpaper glass draw a local surface while the engine is off. Upgrading preserves your existing choice.

## Phase 6 · Measured resource changes

1. In Task Manager → Glaze, choose **Measure 10 s** and note the foreground workload and visible screens. The tool counts its own process. Working sets include shared pages. Private commit includes paged-out memory. The service measurement counts each readable shared host once and reports the number sampled. It cannot attribute cost to one service inside a shared process.
2. Review one change and keep the workload steady. **Compare 10 s** shows the change in private memory and CPU percentage points. Repeat trials before drawing conclusions. The Services page refreshes its inventory every 10 seconds while active.
3. **Review efficiency mode** proposes a 24 FPS cap, battery, fullscreen and game pauses and efficient power mode. **Undo last edit** or [CLI history](agent-control.md) restores config values if they still match.
4. In Settings, **After 1 minute idle** adds an optional cap of 12, 24 or 30 FPS. It only lowers continuous wallpaper frame rates. It leaves static, timestamped and native sources alone. Normal rates resume on input. No extra limit is the default.
5. **Reduce indexing** reviews a local folder and up to 2,048 immediate files. After confirmation Glaze applies the Windows [not-content-indexed attribute](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-setfileattributesw) to eligible items. This can remove content matches. Use it for generated data. Subfolders, existing exclusions, links and system files are skipped. The actual benefit depends on Windows Search scope and activity. Glaze never stops the service or changes its startup settings.
6. **Restore content indexing** reads the single outstanding journal in `%LOCALAPPDATA%\glaze\performance\indexing.json`. It restores only matching file identities at their original locations. Moved, deleted or replaced files are skipped. Restore before moving a folder or uninstalling. A failed write attempts immediate rollback. An incomplete rollback leaves the journal for retry.

The Glaze index worker waits below 384 MiB of Windows commit headroom and resumes above 640 MiB. Performance samples under Glaze do not establish a comparison against stock Windows.

## Launcher design references

The [Tinycast demo](https://tinycast.dev/), [palette dimensions](https://github.com/abue-ammar/tinycast/blob/378d70142bfd6e84c3dac3cef09c3e4d57ff5d1a/Tinycast/DesignSystem/Theme.swift#L71) and [hover behavior](https://github.com/abue-ammar/tinycast/blob/378d70142bfd6e84c3dac3cef09c3e4d57ff5d1a/Tinycast/Palette/HoverArming.swift#L3) informed the stable search surface and deliberate pointer movement after keyboard input. The [Raycast Windows demos](https://www.raycast.com/windows) informed type labels and the contextual Enter action. Glaze uses its own native renderer and Windows shortcut artwork.

## Developer check

Release packaging compiles seven independent apps using the Windows .NET Framework compiler. To verify them separately, run the following from a Glaze checkout with a built CLI. The test creates a temporary desktop without switching the input desktop, writes fixture renders to a new directory, checks independent window lifetimes, the Capture to Photos handoff and live process sampling and tests settings in a disposable profile. It uses a rendered fixture for image operations and leaves the clipboard alone.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File windows/tools/test.ps1 -OutputDirectory C:\glaze-targets\tools -Control C:\glaze-targets\main\release\glaze-ctl.exe
```
