# Clock, and Capture a step further

The request, 23 December 2026: "expand on the tools … go wild … a wow type of thing so that it actually saves up
compared to Windows … a better overall experience". Read `plans/apps-0.5.0.md` first: its look, engineering
and working rules all hold. The newest models to follow are `crates/notes` and `crates/calculator`.

## Clock (`crates/clock`, `glaze-clock.exe`)

Replaces Windows' Clock. Four pages: **Alarms, Timers, Stopwatch, World clock**.

- Alarms: time, days, name, sound, snooze length, a switch each. "In 7 hours 20 minutes" when one is set.
- Timers: several at once, each a ring that empties; one press for the usual lengths; type `10m`, `1:30:00`,
  `tea 4 min`. Focus rounds (work, short break, long break) as one timer that goes on by itself.
- Stopwatch: laps with the fastest and slowest marked, copy as text. Keeps going while the window is closed
  (it is a start time in a file, not a program).
- World clock: cities with the time there, the difference, day or night; a slider that moves every clock at
  once to find an hour that suits all. Cities and zones come from Windows' own time zones (no big table).
- **Nothing runs while the window is closed.** What must ring later is a task in Windows' Task Scheduler for
  this person only (`\Glaze\Clock\…`, no administrator, may wake the PC, removed when it has rung or is
  switched off). It starts `glaze-clock --ring <id>`: a calm card on top of everything that never takes the
  keyboard, with Stop and Snooze, playing one of Windows' own alarm sounds until stopped (a minute at most
  when nobody answers). A missed one says so the next time.
- A small window that stays on top for a running timer or the stopwatch (as Calculator's pin does).
- The launcher takes `timer 10 min`, `alarm 7:30` and `stopwatch`. Agent tools: `clock_read`, `clock_set`.
- Removing Glaze removes its tasks (`scripts/release/setup/Installer.cs`).

## Capture (`crates/capture`)

- **Scrolling capture**: choose a window or an area and get all of the page in one picture. Glaze scrolls
  the window by posted wheel messages and joins what it sees; when a window does not move by itself, the bar says
  "Scroll down yourself" and joins while the person scrolls. Bars that stay in place (headers, footers,
  scroll bars) appear once. It stops at the end, at Stop, or at a sensible height, and shows how far it is.
  The joining is pure code with tests over made-up pages: repeated rows, still headers, blank stretches,
  smooth scrolling, a page that moves by itself (a film in it).
- **Codes**: QR codes in a capture are read on the PC. The card offers **Open link**, **Join Wi-Fi** only as a
  copy of its name and password, or **Copy**. The address is shown in full before it is opened. Nothing opens by itself.
- An agent tool that reads the text and codes of a picture file, if there is none yet.

Docs for both in `docs/desktop-tools.md`.
