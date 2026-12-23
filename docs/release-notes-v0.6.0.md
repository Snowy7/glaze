# Glaze 0.6.0

Download **GlazeSetup-0.6.0-x64.exe** for Windows x64 and run it over your existing installation, or choose **Check for updates** in the tray menu. Your settings, pins and paired machines stay in place.

## A new welcome, and what's new

- **What's new.** After this update Studio shows what 0.5.0 and 0.6.0 brought, with a switch beside each thing. Nothing changes until you switch it on, and **Studio → Settings → About** shows it again.
- **A new first run.** Your screen turns into a Glaze desktop, with the greeting in the middle of it. The taskbar choice shows pictures instead of a list.

## Updates that work

- **One click.** **Update** downloads the new version, closes Glaze's apps, installs it and starts Glaze again. Setup used to stop and ask you to close the apps yourself, even one that had no window to close.
- **Unsaved work stays safe.** If an app has something to save, Setup shows it and goes on by itself once you have answered.
- **Programs you started from the dock no longer block an update.** They kept Glaze's folder in use, and Windows then refused to replace it.
- **New versions show up within the hour** instead of within 12 hours, in the corner of the screen and never over a game or a film. **Later** puts one off for a day.

Coming from 0.5.0 or older, the first notice can still take up to 12 hours. **Check for updates** in the tray menu finds this version at once.

## Recordings with sound

- **Screen recordings have sound.** They were silent unless you found two small icons. What the PC plays is recorded now, and so is the pointer. Your microphone stays off until you switch it on.
- **Labelled switches before you start:** PC sound, microphone, pointer and GIF. Glaze keeps your choice, and **Studio → Settings → Capture** has them too.
- **You can see that you are heard.** The stop control has a level meter for the PC and for the microphone, says when Windows has no microphone for it, and switches either on or off in the middle of a recording.
- **Sound stays in step with the picture**, also after a quiet part, and goes on when you plug in or change headphones.

## Fixed

- **The dock and the whole PC could stall around games and full-screen windows.** Glaze gave the tray icons back and took them again each time a full-screen window came or went, and every open program had to answer. It keeps them now.
- **Glaze could keep a processor core busy for no reason.** After Windows corrected its clock, a widget covered by a window made Glaze check the time over and over until you saw the widget again.
- **The window for opening and saving files came up behind the program that asked for it**, if you use Glaze's own. It belongs to that program now, stays in front of it and comes back with it. It also opens in Edge, where Windows' own window stayed because of one extra button.
- **Starting a program never holds up the dock.** Windows can check a file it hasn't seen before for up to ten seconds. After an update, Glaze's shortcuts and tray menu could wait along with it.
- **Clicking a program in the dock** brings its question to the front if it is waiting for an answer, instead of the blocked window behind it, and tries again if a minimized window doesn't come back. A click between two icons, or against the edge of the screen below one, now counts too. It used to do nothing, or land on the window behind the dock.
- **Start with Windows always looked off.** Studio never asked Windows, so its switch showed off although Glaze did start with you. It shows the real state now, and the startup lists in Tasks and Settings no longer leave Glaze out.
- **Switches in Studio looked off right after you turned them on**, for as long as the pointer stayed on them.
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

## Other programs on your desktop

Wallpaper Engine, Rainmeter, BeWidgets, Seelen UI and others draw a wallpaper, bars or widgets too. Two at once cost twice as much and can fight over what stands on top. **Studio → Your desktop** now names the ones that run and helps you keep one of the two. Glaze no longer keeps fighting for the place behind your windows either.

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
