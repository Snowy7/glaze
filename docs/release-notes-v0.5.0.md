# Glaze 0.5.0

Download **GlazeSetup-0.5.0-x64.exe** for Windows x64 and run it over your existing installation. Setup offers to close open Glaze apps, and your settings, pins and paired machines stay in place.

## What's new

- **Glaze can take the place of Windows' own tools.** One switch under **Settings → Apps → In place of Windows** makes folders, Win+E, Win+I, Ctrl+Shift+Esc, Win+S, Win+R, Win+V, Print Screen, the calculator key and clock links open Glaze. Or turn on only the ones you want. Turning it off, or removing Glaze, gives everything back to Windows.
- **Settings**, a new app: sixteen pages for display, sound, network, Bluetooth, power, storage, apps, startup, time, mouse, keyboard, updates, privacy and more. A display change you don't confirm goes back by itself.
- **Files opens and saves for every app.** Turn on **Open and save windows** and the file window of your browser, editor or mail app becomes a Glaze Files window, with your tabs, places, search and previews. If Files can't do what an app asks for, you get Windows' own window.
- **Notes**, for whatever is written down. Your own notes are plain Markdown files that take shape as you type, with links between notes, tags, search and spelling. It also reads PDFs (search and copy work on scans too), Word, PowerPoint, OpenDocument, e-books, Excel and CSV, and edits text and code. Arabic and other right-to-left pages read from the right, lists and tables too. Print anything, or save it as a PDF.
- **Clock**: alarms that can wake the PC, named timers, focus rounds, a stopwatch with laps, and clocks around the world.
- **Calculator**, with exact decimals, a sheet that calculates line by line, graphs, programmer keys, units, money and dates.
- **System Tools**: the registry, event logs, devices, disks, variables, hosts, scheduled tasks, connections, start-up times and fonts in one window. It shows what a change will do before it is written.
- **Capture** scrolls a long page into one picture, and reads QR codes on your PC.
- **Lighter apps.** Opened the same way on the same PC, Files uses 23 MB of memory instead of 33, Studio 16 instead of 29, Photos 29 instead of 60, Media 8 instead of 19 and Tasks 41 instead of 54. The bars and widgets stay at about 29 MB; in 0.4.0 they grew to around 80 MB over a day.
- **Try it first.** On a PC without Glaze, Setup can run it for 15 minutes without installing it, and then puts the desktop back as it was.
- **A much smaller download.** Setup is 18 MB instead of 126 MB. It holds a picture of every wallpaper, and Glaze gets the film or photo the first time you use one. Updates keep the ones you have. All programs together take 58 MB instead of 96 MB.

## Fixed

- **Windows that stopped responding.** Files, Studio, the bars, menus and the other apps no longer wait for a slow drive, another program or Explorer: that work now happens beside the window. Previewing a Word document, for one, could freeze Files until Word had started.
- **The dock and the top bar freezing under the pointer.** Showing the name of an app could wait for the wallpaper, and both bars stood still for as long as it was busy.
- A wallpaper that takes long to load no longer holds up the desktop.
- What other programs add to the desktop's right-click menu (cloud drives, graphics drivers, Git) now runs in a process of its own. If it hangs or crashes, the bars keep going.
- The wallpaper shows about two seconds sooner after you sign in or switch it on. It no longer waits for its glass.
- If you turned on the file index: it reads only what changed. It used to read a whole project again whenever one project file was written, and rewrite its index each time. After a restart it now asks Windows what changed instead of walking through every drive.
- Setup closes open Glaze apps itself, and says what is wrong in plain words.
- If you share error reports, they now include freezes and crashes of every Glaze program. They still contain no file names, titles or names of other programs. [What they contain](https://github.com/Snowy7/glaze/blob/v0.5.0/docs/privacy.md).

Windows may show an unknown publisher warning. Glaze's updater verifies a separate installer signature. **Ctrl+Alt+Shift+Backspace** stops Glaze and restores the desktop. See the [installation guide](https://github.com/Snowy7/glaze/blob/v0.5.0/docs/release.md) and [recovery instructions](https://github.com/Snowy7/glaze/blob/v0.5.0/docs/restore.md).
