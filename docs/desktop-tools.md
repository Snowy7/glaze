# Glaze desktop apps

Open an app from the Glaze folder in Windows Start or type its name in the Glaze launcher. Each runs in its own process with its own window and icon. Closing one leaves the others open. The preview keeps your Windows shell and default file associations.

| Search for | What you can do |
| --- | --- |
| Glaze Desktop Preview | Search Start Menu shortcuts and switch to running applications. Use arrows and Enter, Page Up and Page Down, F5 to refresh, and F11 to toggle full screen. Esc leaves full screen. |
| Glaze Task Manager | Filter by name or PID, sort by working set, private commit or CPU, switch to a main window or request a normal close with confirmation. Some protected processes omit metrics. |
| Glaze Performance | Measure twice with the same foreground workload. Compare system and Glaze CPU over each ten-second interval and the final Glaze working set. Open Windows services to group running services by host process. |
| Glaze Settings | Review Windows power mode, Game Mode, file visibility and wallpaper playback. Each change uses the local configuration preview, apply and undo flow. Other pages link to Studio or Windows Settings. |
| Glaze Capture | Choose a monitor and either the full screen or an area. During area selection, press Esc to cancel. Review the selection in Capture and choose Copy, Save as or Open in Photos. The viewer receives the PNG through a pipe. |
| Glaze Photos | Open or drop an image, step through nearby images with arrow keys, fit, zoom with Ctrl and the wheel, rotate, copy or save a PNG. Ctrl+O opens an image, Ctrl+C copies it and Ctrl+S saves a copy. Close image discards the in-memory view. |
| Glaze Files | Right-click a tab to duplicate, detach, close or reopen. Ctrl+Shift+K duplicates and Ctrl+Shift+T reopens. Right-click supported images to open them in Glaze Photos. |

## Scope and limits

The desktop experiment runs as a regular window and can initialize on an isolated Windows desktop without an Explorer taskbar. It is not a sign-in shell. It finds ordinary Start Menu shortcuts and one main window per process. Windows still supplies system dialogs, application activation, file associations and shell extensions.

The performance readings include this tool while it is running. Working sets include shared pages. The service roster is a snapshot of Windows service names when you open that view. Resource totals update by host PID. Reopen the view to refresh the roster. Glaze does not stop or reconfigure services. The optional efficiency preset requests efficient power mode, sets the wallpaper frame limit to 24 and enables pauses on battery, fullscreen and games. It takes effect only after review. Use Undo last edit in the same window or the [CLI history](agent-control.md) to revert a change.

Screenshots are user-initiated and limited to one display at a time. Photos reads the first frame of PNG, JPEG, BMP, GIF and TIFF images up to 64 megapixels. Folder navigation scans up to 10,000 neighboring supported images. Files remembers up to twelve recently closed tabs in memory per window, including their search text, sort and navigation history. Reopening reads the folder again.

When Windows commit headroom falls below 384 MiB, the background index worker waits for 640 MiB of headroom before resuming. A temporary failure to map a snapshot leaves the saved index in place for a retry.

## Launcher design references

The [Tinycast demo](https://tinycast.dev/), [palette dimensions](https://github.com/abue-ammar/tinycast/blob/378d70142bfd6e84c3dac3cef09c3e4d57ff5d1a/Tinycast/DesignSystem/Theme.swift#L71) and [hover behavior](https://github.com/abue-ammar/tinycast/blob/378d70142bfd6e84c3dac3cef09c3e4d57ff5d1a/Tinycast/Palette/HoverArming.swift#L3) informed the stable search surface and deliberate pointer movement after keyboard input. The [Raycast Windows demos](https://www.raycast.com/windows) informed type labels and the contextual Enter action. Glaze uses its own native renderer and Windows shortcut artwork.

## Developer check

Release packaging compiles six independent apps using the Windows .NET Framework compiler. To verify them separately, run the following from a Glaze checkout with a built CLI. The test creates a temporary desktop without switching the input desktop, writes fixture renders to a new directory, checks independent window lifetimes, the Capture to Photos handoff and live process sampling and tests settings in a disposable profile. It uses a rendered fixture for image operations and leaves the clipboard alone.

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File windows/tools/test.ps1 -OutputDirectory C:\glaze-targets\tools -Control C:\glaze-targets\main\release\glaze-ctl.exe
```
