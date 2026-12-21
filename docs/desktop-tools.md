# Glaze desktop apps

Open an app from the Glaze folder in Windows Start, or type its name in the Glaze launcher. Each has its own process, window and icon, and closing one leaves the others open. Your default apps for pictures, music and folders stay as they are.

The apps are native and share one window, one set of controls and one theme with Files (`crates/app` over stillkit). Accent, light or dark appearance, wallpaper tint, font and corners apply to open windows when you change them in Studio. Studio wears the same theme; **Settings → General → Appearance** can keep it light or dark. Windows High Contrast takes precedence.

| Search for | What you can do |
| --- | --- |
| [Glaze Photos](#photos) | Browse folders of pictures, look at one, crop, adjust the light and draw on it. |
| [Glaze Capture](#capture) | Take an area, a window, a display or all displays. |
| [Glaze Media](#media) | Play music and video, with a queue, subtitles and a small always-on-top player. |
| [Glaze Task Manager](#task-manager) | Processes, graphs, startup apps, services and what Glaze itself uses. |
| Glaze Files | Tabs, search, previews and archives. See [Files](files.md). |
| Glaze Settings | Opens Studio at its settings. |
| [Glaze Desktop Preview](#desktop-preview) | Experimental: a second Windows desktop with only Glaze on it. |

## Photos

Opens on your Pictures library. `glaze-photos <file or folder>` opens one, and `--edit <file>` goes straight to the editor.

- **Looking**: arrows, Home and End move between pictures. The wheel or + and − zoom, **0** fits, **1** shows actual pixels, **F** or F11 fills the screen, **I** shows details, Delete moves the picture to the Recycle Bin.
- **Editing** (**E**): crop to a shape, turn and mirror, adjust the light, or draw with an arrow, box, pen, highlighter, text and blur. Ctrl+Z and Ctrl+Y undo and redo, Ctrl+C copies the result.
- **Ctrl+S saves a copy** beside the original. The file you opened is never written over.

It opens JPEG, PNG, WebP, GIF, HEIC, AVIF, BMP, TIFF, ICO, JPEG XL and camera raw files where Windows has the decoder.

## Capture

The screen freezes. Drag an area, or click a window. Enter takes the display, Ctrl+A takes every display, and Esc cancels. The bar at the top also has a 3, 5 or 10 second delay and whether the pointer is in the picture. A magnifier shows the exact pixel while you drag.

A card then offers to edit it in Photos, copy it, show it in its folder or delete it. In **Studio → Settings → Capture** you choose whether captures are copied, saved, and where: `Pictures\Screenshots` unless you pick another folder.

**Use Glaze for screenshots** gives it Print Screen and Win+Shift+S. It's off until you turn it on. Alt+Print Screen and Win+Print Screen stay with Windows.

`glaze-capture --display` takes the display the pointer is on at once, and `--delay <seconds>` waits first.

## Media

Drop files on the window, or press Ctrl+O. Opening one file brings the others in its folder into the queue, and videos over ten minutes resume where you stopped.

| Keys | |
| --- | --- |
| Space | Play or pause |
| Left, Right | 5 seconds, or 30 with Ctrl |
| 0 to 9 | Jump to a tenth of the length |
| Up, Down, M | Volume, mute |
| N, P, Q | Next, previous, queue |
| [ and ], \ | Slower and faster, normal speed |
| , and . | One frame back and on |
| C, V | Subtitles, audio track |
| F, I | Full screen, small player on top |

Subtitles are `.srt` files beside the video. Formats are the ones Windows can decode. When a decoder is missing, Media names it.

## Task Manager

**Processes** lists apps first, one row each, and opens to show the processes inside. **Details** adds the PID, status, user, command line, threads and handles. Type to search, or press Ctrl+F.

- **End task** asks the app to close, so it can save. If it stays open, **Force quit** ends it after a question. A process without a window goes straight to the question. Critical Windows processes, other accounts' processes and the parts that run the Glaze desktop can't be ended here.
- **Efficiency mode**, priority, file location, properties and a web search for the program's name are in the row's menu.
- **Performance** graphs the last minute of CPU (or each core), memory, disks, network and GPU. `glaze-tasks --performance` opens it directly.
- **Startup apps** can be switched on and off. **Services** can be started, stopped and restarted. Windows asks for permission where that's needed.
- **Users** adds up each account's processes.

Ctrl+1 to Ctrl+7 switch pages, Ctrl+P pauses, F5 refreshes, Ctrl+N runs a program, Ctrl+C copies a process's details and Delete ends it. It samples once a second, and only while its window is visible. A process's I/O includes files, pipes and network traffic, so it can differ from the disk graph.

### What Glaze uses

1. On the **Glaze** page, choose **Measure 10 s** with a steady workload. The measurement counts Task Manager itself. Resident memory includes shared pages, and private memory includes what's paged out. The service measurement counts each readable shared host once, and can't attribute cost to one service inside it.
2. Change one thing, then measure again to see the difference in private memory and CPU. Repeat before drawing conclusions.
3. **Review efficiency** proposes a 24 FPS cap, pauses on battery, during games and in full screen, and the efficient power mode. Undo it there, or through the [CLI history](agent-control.md), as long as the values still match.
4. **Reduce indexing** reviews one folder and up to 2,048 files directly in it, then sets the Windows [not-content-indexed attribute](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-setfileattributesw) on them. Their contents may disappear from Windows Search, so use it for generated files. Subfolders, existing exclusions, links and system files are skipped, and the service itself is left alone.
5. **Restore indexing** reads the journal in `%LOCALAPPDATA%\glaze\performance\indexing.json` and restores only files that are still the same ones in the same place. Restore before you move the folder or uninstall. After a failed write the journal stays for another try.

In Studio, **After 1 minute idle** adds a lower wallpaper frame rate while nobody is using the PC. The Glaze file index waits when Windows has less than 384 MiB of memory left to commit, and resumes above 640 MiB. Measurements under Glaze don't compare it to Windows without it.

## Your background

New installs leave your wallpaper as it is. **Glaze wallpaper** under **Wallpapers** or **Settings → General** in Studio switches the engine on and off, and applying a wallpaper switches it on. Off stops its process and keeps your choice, with bars and widgets still running. Widgets that use the wallpaper's glass draw their own surface meanwhile.

## Desktop Preview

**Start session** opens a second Windows desktop with Glaze's launcher and window switcher, and nothing of Explorer. Explorer keeps running on your normal desktop, and nothing about signing in changes. It is neither a security boundary nor a separate login.

- **Ctrl+Alt+End** or **Return to Windows** goes back. **Resume session** returns to your apps.
- **Ctrl+Alt+Home** brings Glaze forward. **Ctrl+K** goes to the search, arrows and Page Up and Page Down choose, Enter opens and F5 refreshes.
- To end it, close its apps, return, and choose **End session**. It refuses while windows are still open there.

The switch happens only after the other desktop has drawn, registered both shortcuts and answered a separate watchdog process. The watchdog returns you to Windows if the session stops answering, and the first window does if the session's process exits. A lock screen, both failing at once, or Windows refusing the switch can still prevent the return, so save your work first.

Some apps open their existing window on your normal desktop instead. There is no notification area, no virtual desktops and not every system shortcut.

## For developers

`crates/{photos,capture,media,tasks,session}` are the apps, and `crates/app` is their shared frame. Every app can draw itself without a window:

```powershell
glaze-tasks.exe --fixture --snap out.png --tree out.json --size 1120x740 --dark --scale 1.5
```

`--script <json>` adds clicks and typing. The fixtures use made-up data and never touch the system. The window flags are described at the top of `crates/app/src/lib.rs`, and each app's fixtures at the top of its `main.rs` or `app.rs`.

The launcher took its stable search surface from the [Tinycast demo](https://tinycast.dev/) ([dimensions](https://github.com/abue-ammar/tinycast/blob/378d70142bfd6e84c3dac3cef09c3e4d57ff5d1a/Tinycast/DesignSystem/Theme.swift#L71), [hover behaviour](https://github.com/abue-ammar/tinycast/blob/378d70142bfd6e84c3dac3cef09c3e4d57ff5d1a/Tinycast/Palette/HoverArming.swift#L3)) and its type labels from the [Raycast demos](https://www.raycast.com/windows).
