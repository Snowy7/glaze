# Glaze 0.5.1

Download **GlazeSetup-0.5.1-x64.exe** for Windows x64 and run it over your existing installation, or choose **Check for updates** in the tray menu. Your settings, pins and paired machines stay in place.

## Fixed

- **Outlines on the dock, the top bar and widgets while you weren't editing.** Trying a theme or a preset in Studio could leave the desktop in editing mode: everything under the pointer got an outline, and a click selected it. Only the desktop editor does that now, and only while it is open.
- **Windows of Glaze's apps that couldn't be moved.** Every app is dragged by its whole title bar, except the buttons and tabs on it. That includes Notes with many tabs, and a video or a picture under the bar.
- **Scripts asked for a program.** With Notes turned on under **In place of Windows**, opening a `.bat`, `.cmd` or `.reg` file asked you to pick an app instead of running it. Installing this version puts that right.
- In Arabic and other right-to-left notes, signs such as `**` and `!` stand on the right side of the word they belong to.

## Glaze's apps open by themselves

- **A new installation starts with Glaze's apps in place of Windows' own.** The first run shows the switch, and turning it off gives everything back. An installation you already have keeps what you chose.
- **What you open from Glaze opens in Glaze's apps.** With Notes, Photos or Media turned on, Files, the launcher and the dock open their files there without asking you to pick a default first.
- **Types another program already opens stay with it.** Glaze offers itself only for files that nothing you installed opens.
- Other programs, such as a browser, still ask Windows. Windows lets only you change a default it already has: **Use Notes from other programs too** opens the page for it.

Windows may show an unknown publisher warning. Glaze's updater verifies a separate installer signature. **Ctrl+Alt+Shift+Backspace** stops Glaze and restores the desktop. See the [installation guide](https://github.com/Snowy7/glaze/blob/v0.5.1/docs/release.md) and [recovery instructions](https://github.com/Snowy7/glaze/blob/v0.5.1/docs/restore.md).
