# The new apps of 0.5.0: what they must be

They replace a Windows tool for good, so they must beat it. Read this, then `plans/replace-windows.md`.

## Look and feel

- `glaze-app` (crates/app) hosts every app; views are stillkit elements (`glaze_ui::el`, in
  `D:\Coding\projects\desktop\stillkit`). Task Manager (`crates/tasks`) and Photos are the models to
  follow: 48 px title band that is also the toolbar, quiet sidebar, flat content, the person's own theme.
- Calm, like macOS: flat tints, no gradients, gloss, outlines or decoration. One accent, used for what is
  chosen. Text at least 4.5:1. Every size from the smallest window up works; nothing is cut off or overlaps.
- Words are plain and short, for a person who is no developer. Say what happened and what to do. No jargon,
  no exclamation marks, no "please". Sentence case.
- Whole keyboard use: Tab order, arrows in lists, Enter, Escape, F5, and Windows' own shortcuts for the tool
  it replaces. Every control has a role and a label (screen readers).
- Empty, loading, denied and failed states are designed, not an afterthought.

## Engineering

- Small: no new crates unless there is no other way; the app adds under 0.7 MB to `glaze_apps.dll`, starts
  in under 0.35 s, and idles at 0 % CPU. Nothing runs when its window is closed.
- Anything that can take more than a few milliseconds runs on `Handle::spawn` and comes back as a message.
- No `unwrap` on what Windows returns; no blocking dialogs from workers; `unsafe` has a SAFETY line.
- Comments are few and say why. Tests are few and about behaviour that can break, not about constants.
- An action that changes the PC says what it will do first when it can't be undone, and nothing runs as
  administrator until the person asks for something that needs it: then only that one action, through UAC,
  as `crates/tasks/src/services.rs` does.
- Each app answers agents too (`glaze_agent::serve`, see `crates/tasks/src/agent.rs` and
  `crates/agent/src/tools.rs`): reading freely, changing only what the person would be asked about.

## Working in this checkout

- Several agents share this checkout and branch. Change only the files you own (your brief lists them).
  Never `git stash`, `checkout`, `reset` or reformat others' files. Commit only your own paths:
  `git -c gc.auto=0 commit -m "…" -- <your paths>` (no attribution lines). Never push.
- One cargo at a time on this PC, always through these (they wait for the lock; 2 jobs, RAM is shared):
  `bash D:/glaze-targets/round9/t.sh <log> -p glaze-<app>` tests, and
  `bash D:/glaze-targets/round9/b.sh <log> build --profile live -p glaze-apps` builds the programs into
  `C:\glaze-targets\main\live`. If another app's crate fails to compile there, wait two minutes and retry.
  Don't use `cargo check`, `clippy`, `fmt`, another target directory, or new `windows` features (each costs a
  rebuild of 7 GB of RAM); the features you need are already in your `Cargo.toml`. If one is truly missing, say so.
- See your work without a window: `glaze-<app>.exe --snap out.png --size 1100x720 --dark|--light [--scale 1.5]
  [--script steps.json]` from that folder. Look at every state you build, dark and light, small and large, and fix
  what you wouldn't ship. PNGs go to `D:\glaze-targets\round9\<app>\`, not the repo.
- This is someone's own PC, in use. Never send keys or mouse, never take the foreground, never open a window
  without `--inactive`, never change real settings, devices, disks, registry values or files to test: use
  fixtures, a scratch folder, or `HKCU\Software\Glaze\Test`. Don't start or stop Glaze.
- Code may be taken from WinRust (github.com/HuhDept/WinRust, Apache-2.0) where it helps; list each file you
  took from at the end of your report, for the notices.
