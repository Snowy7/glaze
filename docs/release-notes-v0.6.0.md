# Glaze 0.6.0

Download **GlazeSetup-0.6.0-x64.exe** for Windows x64 and run it over your existing installation, or choose **Check for updates** in the tray menu. Your settings, pins and paired machines stay in place.

## Fixed

- **A black screen at the first start.** The first run could stay behind its own black cover, so there was nothing to see or click. It always comes to the front now.
- **The first widgets stay.** Going through the first run without picking a look could remove the clock and the weather from the desktop, and Studio's last step showed Start with Windows as off when it was on.
- **Outlines on the dock, the top bar and widgets while you weren't editing.** Trying a theme or a preset in Studio could leave the desktop in editing mode: everything under the pointer got an outline, and a click selected it. Only the desktop editor does that now, and only while it is open.
- **Windows of Glaze's apps that couldn't be moved.** Every app is dragged by its whole title bar, except the buttons and tabs on it. That includes Notes with many tabs, and a video or a picture under the bar.
- **Scripts asked for a program.** With Notes turned on under **In place of Windows**, opening a `.bat`, `.cmd` or `.reg` file asked you to pick an app instead of running it. Installing this version puts that right.
- **Icons of Store apps are back.** In 0.5.0 the dock and the launcher could show a letter instead of the icon of Paint, Terminal, Calculator and other apps from the Store.
- **Widgets stay behind your windows.** When the lowest window belonged to a program running as administrator, widgets could stand in front of other windows after Glaze started.
- **Programs start in your own folder.** What you opened from the dock, the launcher or Files started in Glaze's installation folder. A file now starts in its own folder, everything else in yours.
- **"Glaze is busy with another desktop operation".** An update or an uninstall that was cut off no longer blocks the next one, and the uninstaller asks its question before it changes anything.
- In Arabic and other right-to-left notes, signs such as `**` and `!` stand on the right side of the word they belong to.

## Glaze's apps open by themselves

- **A new installation starts with Glaze's apps in place of Windows' own.** The first run shows the switch, and turning it off gives everything back. An installation you already have keeps what you chose.
- **What you open from Glaze opens in Glaze's apps.** With Notes, Photos or Media turned on, Files, the launcher and the dock open their files there without asking you to pick a default first.
- **Types another program already opens stay with it.** Glaze offers itself only for files that nothing you installed opens.
- Other programs, such as a browser, still ask Windows. Windows lets only you change a default it already has: **Use Notes from other programs too** opens the page for it.

## More of Windows' own tools

- **Window switcher.** Alt+Tab with a live picture of every window. Pick with the keys or the pointer, and close windows from it.
- **Volume keys** show a small panel over the dock instead of Windows' own.
- **Win and a number** opens or switches to the app at that place in the dock.

A new installation has them on. If you already have Glaze, turn on **Studio → Settings → In place of Windows → Use Glaze for everything** once more, or only the ones you want.

## Experimental: sign in without Explorer

**Studio → Settings → In place of Windows → Sign in without Explorer** makes Glaze the desktop Windows starts. The desktop, icons, tray, notifications, snapping, virtual desktops and Store apps work; Explorer's taskbar, Start and Search never start. In our test with Windows 11 that took about 300 MB less memory than Windows alone.

It is off unless you turn it on, and needs no administrator. Hold **Shift** while signing in to get Explorer for that time, press **Ctrl+Alt+Shift+Backspace** to get it back at once, or turn the switch off. If the desktop fails twice, Explorer returns by itself. Notification buttons, the widgets board and the layout picker of Win+Z don't work there yet. [What works and what doesn't](https://github.com/Snowy7/glaze/blob/v0.6.0/docs/no-explorer.md).

Windows may show an unknown publisher warning. Glaze's updater verifies a separate installer signature. **Ctrl+Alt+Shift+Backspace** stops Glaze and restores the desktop. See the [installation guide](https://github.com/Snowy7/glaze/blob/v0.6.0/docs/release.md) and [recovery instructions](https://github.com/Snowy7/glaze/blob/v0.6.0/docs/restore.md).
