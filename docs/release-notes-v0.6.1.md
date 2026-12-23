# Glaze 0.6.1

Download **GlazeSetup-0.6.1-x64.exe** for Windows x64 and run it over your existing installation, or choose **Check for updates** in the tray menu. Your settings, pins and paired machines stay in place.

This version repairs the update itself and the welcome after it. Everything new in 0.6 is in the [notes of 0.6.0](https://github.com/Snowy7/glaze/releases/tag/v0.6.0): updates that close Glaze's apps by themselves, screen recordings with sound, a new welcome, and fixes for the dock and the whole PC stalling.

## Fixed

- **Setup could open behind other windows.** After the download, Setup's window came up behind a maximized window, so the update seemed to have stopped. It opens in front now, also when you update from an older version.
- **The welcome and What's new could stop at Glaze's icon.** Their words and buttons only came once you moved the mouse or clicked. They appear by themselves now, also on a busy PC.
- **"Help improve Glaze?" no longer lies over the welcome.** Setup asks the same question itself.
- **Glaze couldn't be uninstalled while you were signed in without Explorer.** It took its own sign-in program for another copy of Glaze. The next update would have stopped at the same place.

Windows may show an unknown publisher warning. Glaze's updater verifies a separate installer signature. **Ctrl+Alt+Shift+Backspace** stops Glaze and restores the desktop. See the [installation guide](https://github.com/Snowy7/glaze/blob/v0.6.1/docs/release.md) and [recovery instructions](https://github.com/Snowy7/glaze/blob/v0.6.1/docs/restore.md).
