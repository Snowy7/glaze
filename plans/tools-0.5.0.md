# The tools, a step further

The request, 23 December 2026: "expand on the tools … go wild … a wow type of thing … a better overall experience".
Read `plans/apps-0.5.0.md` first: its look, engineering and working rules all hold. Look at WinRust
(github.com/HuhDept/WinRust, Apache-2.0) for what its tools do, then go past it.

## Calculator (`crates/calculator`, `crates/calc`)

- **Sheet**: a page of plain lines, each with its answer at the right, as it is typed.
  `rent = 1200`, `rent * 12`, `20% off 80`, `15% of 240`, `5 ft 11 in in cm`, `3 h 20 min + 45 min`,
  `$40 in EUR`, `2 weeks from today`, `sum`, `average`, `above`, comments with `//` and headings with `#`.
  An unfinished line stays quiet instead of shouting an error. Click an answer to copy it. Sheets are kept (one
  JSON or text file each in Glaze's folder) and the last one opens again.
- **Graph**: `y = x^2 - 3`, several at once, drag to move, wheel to zoom, point at a line to read it, zeros,
  extremes and crossings marked and copyable. Sliders for letters that have no value (`a*sin(b*x)`).
- **Everyday**: history beside the keys when there is room, reusable by click; memory; the programmer page shows
  clickable bits and every base at once; a small window that stays on top.

## System Tools (`crates/tools`)

- **Variables**: the person's and the PC's environment variables. PATH as a list: reorder, folders that no
  longer exist or appear twice are marked, **Clean up** shows what it would remove. Told to running programs.
- **Hosts**: names and addresses with a switch for each, a check for mistakes, a copy kept before each change.
- **Scheduled tasks**: what runs, when, when it last ran and how it ended, in plain words; run, stop, turn off.
- **Connections**: which program talks to where and which one listens on a port, live, with name lookup on request
  only.
- **Start-up**: how long the last starts took and what slowed them (from Windows' own Diagnostics-Performance
  log), next to the switch that stops it.
- **Fonts**: every installed font in a sentence of the person's own; install by dropping a file; remove.

Each with fixtures, keyboard, agent tools (read freely; changes ask as the app does), and docs in
`docs/desktop-tools.md`.
