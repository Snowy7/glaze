# Glaze 0.6.15

Download **GlazeSetup-0.6.15-x64.exe** for Windows x64 and run it over your existing installation, or choose **Check for updates** in the tray menu. Your settings, pins and paired machines stay in place.

## The dock and the top bar

- **The dock comes back smoothly.** It slides in step with your screen, and other programs make room for it only once it stands still. Before, every window laid itself out again in the middle of the movement.
- **It stays away while a window fills the screen**, also with a smaller window in front of that one, and each screen decides for itself. Nothing changes while you drag a window from one screen to the other.
- **Choose what the top bar does over a window that fills the screen:** hide, stay as it is, turn solid, turn to glass, turn clear, or **blend**, which takes the color of the window below it. The first run asks, and **Studio → Bars** has the same choice.
- **Everything Studio lists for the dock shows up in it.** A floating dock didn't draw the modules you added. They have a place at either end of it now.
- **Show Desktop and the Recycle Bin** are two switches. Right-click the dock to turn either on or off.
- **Edges, outlines and colors are picked, not typed.**
- **Ready-made desktops keep your icons.** Choosing one used to replace the apps you had pinned.
- **Small floating bars of other programs move beside the dock** while it shows, instead of disappearing behind it, and go back afterwards.

## Wallpapers

- **Discover** in Studio finds pictures on the internet: featured photographs from Wikimedia Commons, and Wallhaven. Each keeps its author, source and licence. Glaze sends only what you type into its search field.
- **Wallpaper Engine:** Discover opens the Workshop's most popular wallpapers in Steam. What you subscribe to there appears in Glaze.
- **Five new live wallpapers with settings:** Mesh Gradient, Mesh Gradient Beach, God Rays, Warp and Neuro Noise, by [Paper](https://github.com/paper-design/shaders). Change their colors, speed and shape in Studio.

## Windows' own apps and background work

**Settings → Windows' own apps** shows what came with your PC, how much of the disk and memory each one takes, and which of them start by themselves. Turn off starting in the background, or remove an app. Everything can be put back from the same page, and parts that Windows needs aren't offered.

The dock's menu has check marks now, so you can see what is on.

## Tasks

- **A new layout.** Processes, performance and startup programs sit in a rail that folds away, with denser rows and larger graphs.
- **The graphs begin when you sign in**, not when you open Tasks. Glaze keeps the last hour and, by the minute, the last day in memory. Choose **All** to see it. It's only numbers, never written to disk.
- **Performance** shows the processor, memory, disks, network and graphics cards with what is inside them: speeds, slots, temperatures where the PC tells them.
- **What's slowing this PC down** names what is in the way right now, and why.
- **Programs go by their own names**, such as Microsoft Edge WebView2 instead of msedgewebview2.exe, and are sorted and found by them.
- **Every app of Glaze's can be ended** like any other. Notes, Clock, Calculator, Settings and System Tools were protected as if they were the desktop.

## Notes

- **You can always see what you write.** The cursor, the selection and the text keep enough contrast on glass, over light and dark wallpapers.
- **A plain text workspace** for opening and editing files, beside your notes.
- It fits small windows, and keeps your place and your selection when you switch.

## Widgets

- **Notes on the desktop are written where they are read.** The text keeps its size and marks, the cursor stands where you clicked, lists go on by themselves, and a click ticks a box. Before, the note turned into a grey box without a cursor. Arabic and Hebrew notes read in the right order now.
- **A cursor in every widget's text field**, and Cut, Copy and Paste in the right-click menu.
- **To do** edits a task right where it stands, over several lines if it is long. It keeps what you typed when you click elsewhere and clears the completed ones from its menu.
- **Calendar:** type a day as "fri" or "25/12" and a time as "5pm", or step through them. An event you are writing stays until you save or cancel it, and one that exists has a delete button. Click a day to see its events, also in a small calendar.
- **Timer:** click the time and type a new one, such as 25, 1:30 or 90s.
- **Quick toggles really switch now:** Wi-Fi, Bluetooth, do not disturb, airplane mode, night light and sound turn on and off with a click and show their real state. Before, they only opened Settings. What your PC doesn't have, such as a battery, has no button.
- **Activity** says what you finished on the day under the pointer.
- **Now playing** shows the cover of songs from more players, Glaze's Media among them, also when it comes late, and the pill keeps room for the title.
- **The list for adding widgets no longer opens behind them**, which happened with some console programs open, and a widget you drag stays clear above the place it will land.
- **What you do in a widget goes on when the dock comes or goes.** It used to end a drag and close the field you were typing in.
- The launcher starts with Glaze's own apps, prices in Markets are no longer cut off, the pill over your windows goes away while nothing plays, and "More settings…" opens the settings of that widget.
- The "Hello" example plugin no longer comes with Glaze, so its entry is gone from the desktop menu.

## Files, search and the launcher

- **You can see that Glaze is still reading your drives.** The launcher and Files say so, with how far they are, and show what they have found so far instead of nothing.
- **Names are found while the index is still loading** after a restart.
- **The index catches up faster after a restart**: the first search answered after 0.4 seconds instead of 1.4 in our test, with 6.3 million files.
- **Photos stacks only real bursts**: pictures taken within a second whose names differ by a number. Pictures copied together stay apart.
- **More archives open like folders:** 7z, RAR and tar next to ZIP. Copies between SSDs run side by side.
- **Search inside documents** with `text:` and a word, in Word, Excel, PowerPoint and OpenDocument files too.
- **Cloud folders and Linux (WSL)** are in the sidebar. **F11** fills the screen, and Ctrl+Y deletes again what you brought back with Ctrl+Z.

## Settings

- **VPN:** connect and disconnect the ones Windows knows.
- **Sound for each app:** choose where an app plays and which microphone it uses.
- **Security** shows at a glance whether antivirus, firewall, drive encryption and Secure Boot are on.
- **Microsoft Edge** can stop loading itself when you sign in.

## Lighter

- **Less memory than Windows alone.** On a fresh Windows 11 we measured 1,917 MB in use after signing in instead of 2,574 MB, with Glaze's wallpaper, bars and widgets included. That is signed in without Explorer and with the safe choices in **Settings → Windows' own apps**. Without those choices it is 2,242 MB, and beside Explorer Glaze adds 170 MB. [How we measured](https://github.com/Snowy7/glaze/blob/v0.6.15/docs/performance.md).
- **Glaze's nine apps use 150 MB together, Windows' own 492 MB**, each opened by itself with the same folder, text or picture.
- **On a PC without a graphics card** (a virtual machine, or a missing driver) moving wallpapers hold still. They used to take the whole processor. Videos work there too now, as a still picture, and light themes are light: windows, dock and top bar were grey.
- **When a wallpaper can't be opened**, for example because its video was deleted, you see another one and Studio says why. Before, the desktop turned dark red.
- **The dock's old glass no longer stays behind it** when you change the theme while the PC is busy.
- **Settings always arrive.** On a PC that was busy while signing in, Glaze could miss every later change to the wallpaper, rotation and search until it was restarted.
- **A mistake in the bars' settings file** no longer keeps the desktop from starting. The bars come up as new, and your file stays as it is.
- **A minimized app of Glaze's could keep a processor core busy** until you opened it again. In our test Clock used 69 % of one core while minimized. It uses 0.3 % now.
- **Starting programs leaves nothing behind.** Each one started from the dock or the launcher kept a little memory and some registry keys in Glaze's shell until you signed out.
- **Everything is more compact:** rows, title bars and sidebars in every app, with the same size of text. Buttons share a row with what they belong to instead of taking one of their own, and what is folded away opens again with a click.

## Also new

- **Agents** can read performance since sign-in, find what slows the PC down, search online wallpapers, open archives, set the sound for an app and switch Glaze's window for opening and saving files.
- **Page Down, End and clicking beside the scroll bar** scroll every page of Studio.
- **What's new** shows the changes with pictures after an update, and lets you choose the new bar options right there. **Enter** goes to the next page, there and in the first run.
- **Every program of Glaze's says what it is** in Task Manager and in Windows' own lists, such as Glaze Wallpaper or Glaze Search Index, instead of a file name.
- **The question about error reports** comes first in the first run.
- **Studio no longer covers the bars** on small screens.
- **Removing Glaze gives back** the Windows apps and background work you turned off in it. If you let it delete your settings, the search index and other caches go as well.

Windows may show an unknown publisher warning. Glaze's updater verifies a separate installer signature. **Ctrl+Alt+Shift+Backspace** stops Glaze and restores the desktop. See the [installation guide](https://github.com/Snowy7/glaze/blob/v0.6.15/docs/release.md) and [recovery instructions](https://github.com/Snowy7/glaze/blob/v0.6.15/docs/restore.md).
