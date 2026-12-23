# 0.5.0: replace Windows' own tools

The request, 22 December 2026: "we need to completely replace things", keep ours very small, look better
than [WinRust](https://github.com/HuhDept/WinRust) and exceed it, cleanly.

## Rules

- One of everything. A button in Glaze never opens a Windows tool that Glaze has itself.
- Replacing is one switch per tool, and one for all. Every change goes through the undo journal and
  comes back on switch-off, quit, crash, panic key and uninstall.
- No admin rights unless a person turns on something that needs them, and the page says why.
- Nothing here loads into other programs, touches games, or turns off Windows' security.
- An app is its state and its view on `glaze-app`. It runs only while open, and closes completely.
- An app is done when it beats the Windows tool it replaces at the everyday jobs, works by keyboard,
  wears the theme, and has its agent tools.

## Budgets

| | 0.4.0 | 0.5.0 | Reached |
|---|---:|---:|---:|
| Download | 126 MB | 40 MB or less | 18 MB |
| Programs, unpacked | 96 MB | 55 MB or less, with the new apps | 57 MB |
| One more app | 4–5 MB | under 0.7 MB | 0.7 MB (Clock) |
| App window, private memory | 25–40 MB | no worse | 9–39 MB at rest |
| App window, first frame | 0.25–0.35 s | no worse | the same |

What made it small: one library for all apps and the shell, the layout engine compiled once
instead of for every window type, building for size what isn't hot, and LZMS in Setup.

## Order

1. **One library** (`crates/apps`): all apps in `glaze_apps.dll`, one small program for each.
2. **Ours first**: one table from Windows' tools to ours, used by the bars, menus, launcher and Studio.
   Shortcuts: Ctrl+Shift+Esc, Win+E, Win+I, Print Screen, Win+Shift+S.
3. **Settings**: display, sound, network, Bluetooth, power, storage, apps, startup, time and language,
   mouse and keyboard, updates, privacy, about. Links to the Windows page only where Windows allows
   no other way, and says so.
4. **Text editor** and **Calculator**.
5. **Small download**: a few wallpapers in the box, the rest fetched when picked, each checked by hash.
6. **System tools**: registry, events, devices, disks (services and startup are in Task Manager).
7. **Try without installing**: the desktop for 15 minutes from a temporary folder, then as it was.
8. **No Explorer**: Glaze as the shell. First a measured spike (what stops working without it: Store
   apps, notifications, keyboard input panels), then opt-in with an automatic way back. Built 2026-12-23:
   about 300 MB less than Windows alone, everyday use works. What doesn't: `docs/no-explorer.md`.
9. **Languages**, Arabic first, right to left.

## Reused work

Code taken from WinRust (Apache-2.0) is credited in `THIRD-PARTY-NOTICES.md` with its licence.
