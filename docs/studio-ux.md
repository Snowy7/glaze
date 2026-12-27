# Studio: the experience

How Glaze Studio is organized and why. Read this before adding a page or a setting. The rules at
the end ("Rules for new settings") are the short version. The design spec, with every feature's
place and the mockups, is [plans/native/studio-redesign.md](../plans/native/studio-redesign.md);
the screens below are the golden images in [media/studio](media/studio).

Studio is a native app (`crates/studio`, `glaze-studio.exe`) on `crates/ui`: one window,
software Direct2D, no WebView and no GPU device. It edits the same files the rest of Glaze
watches (`config.json`, `bars.json`, `widgets.json`, `integrations.json`, and your own wallpaper
folders), so every change shows on the desktop at once. Closing it ends the process: nothing of
Studio keeps running.

![Home, dark](media/studio/home-dark.png)

## 1. The places

| Place | Keys | Question | Contents |
|---|---|---|---|
| **Your desktop** | Ctrl 0 | "What's on my desktop, and is it OK?" | The live desktop (click anything to edit it), the wallpapers strip, status, quick switches, ready-made desktops |
| **Wallpapers** | Ctrl 1 | "What's behind everything?" | One grid with chips to narrow it. A click puts a wallpaper on the desktop; its menu or a right-click does the rest. **Show on** picks which display it goes to, **Rotate** changes it by itself. The one in use shows its details beside the grid |
| **Look** | Ctrl 2, Ctrl 6 | "How does it all look?" | **Desktop** tab: style, material, appearance, accent, text and icons, shape, different for bars, widgets or menus. **Windows** tab: presets, accent, apps, corners, material, pointer, edges, title bars |
| **Themes** | Ctrl 8 | "Change everything in one click." | Theme cards by dark, light or glass, with or without their wallpaper; complete setups |
| **Widgets** | Ctrl 4 | "What's on my desktop?" | The canvas, Add widget, a widget's options, size and own look, floating widgets |
| **Bars** | Ctrl 3 | "My top bar and dock." | The stage, presets, a bar, a module, panels, the Windows taskbar |
| **Connections** | Ctrl 7 | "What does it connect to?" | Connected, Built in, Available; the selected one's details |
| **Settings** | Ctrl , | "How does Glaze behave?" | General, Desktop, Apps, Performance, Assistant, Privacy & backup, Help |

The UI calls a wallpaper a **wallpaper** (D1), a folder that can also bring a look. A **theme** is a
ready-made look for the whole PC with a wallpaper to match (`panel/themes.rs`).

**First run.** On a fresh install (no settings files yet) Studio opens onboarding full screen in
its own One UI, dark: large rounded cards and pill buttons. Every display fades to black
(`onboarding.rs`: plain layered "curtain" windows) and the main one turns into a Glaze desktop
(`panel/welcome.rs`): the picture comes up, the bar, the dock and two widgets slide in, and the
greeting stands in the middle with Get started. The steps follow on the blurred wallpaper, words
on the left and choices on the right like Windows' own setup: **Your taskbar** (Glaze's bars,
keep Windows', or just the wallpaper, as pictures), then optional **Pick a look**, **Your top bar** and **Your
dock** (designs, or off), **Choose a wallpaper** and **Extras** (file index, Glaze Files, the
desktop menu, full Explorer menus, file extensions, hidden files, Game Mode), and **You're all
set**. Steps that don't apply to the taskbar choice are skipped. Only the taskbar applies on
Continue; nothing else changes unless picked, and starters never change the wallpaper. Picks apply
at once and undo; Back never edits; **Skip setup** and Esc keep what's set. At the end the main
display fades out, Studio becomes its normal window and the displays fade back in. Only the intro
animates, so onboarding costs nothing while you read. `glaze-studio --onboarding` shows it
again on a set-up PC, and **About → Setup** inside the window. The docked panel shows the same steps
with its own footer. Code: `panel/first_run.rs`, `onboarding.rs`.

**What's new.** After an update that brings something worth showing (`REVISION` in
`panel/whats_new.rs`), Studio opens the same screens with an opening and three steps: the apps, the
keys and windows, and what makes Glaze lighter. Each new thing has its switch beside it and nothing
changes until one is flipped. **About → What's new** shows it again.

## 2. Navigation

- **Sidebar:** the mark, a search field, the six places, then Settings, then the **status block**
  (what's playing, Pause). When Glaze is paused, off or a part has stopped it gets an outline and
  its button becomes the fix (Resume, Start Glaze, Restart). Narrow (Ctrl B, or a small window),
  it keeps every name under its icon.
- **Settings takes the sidebar over.** Its first row leads back to the place you came from, and so
  does Esc; under it are seven groups (`SETTINGS` in `view.rs`). A group with several pages shows
  them as tabs. So a setting is always one click in the sidebar and at most one tab away, and
  there is never a second list beside the first. All settings pages are one column of the same
  width in the middle of the window.
- **Nothing that needs attention hides.** Paused, off or a stopped part also shows as a white
  pill in the page bar on every page but Home ("Paused · Resume"), and as Home's status card.
  The docked panel has no page bar, so the same pill heads every page there instead
  (`panel::pages::attention`). One function, `panel::pages::health`, decides the state for all.
- **Page bar:** the title, one line of context, the save state, Undo and Redo, **Peek**, the
  page's main action, and the caption buttons. Studio draws its own title area; Windows' snap
  layouts work through `WM_NCHITTEST` (`crates/ui/src/app_window.rs`).
- **Inside a page: selection, not tabs.** The inspector shows what's selected, with a back link to
  its parent ("‹ Bars"). Esc goes up one level. Look's Desktop | Windows switch and the pages of a
  Settings group are the only second-level navigation (tabs under the page bar).
- **Nothing folds open inline.** A page's settings sit under headings on the page; there is no
  "More" disclosure that pushes content down. Choices of three or more are dropdowns, actions
  live in a "…" menu, resets are labelled pills ("Reset to wallpaper's look"). Picture choices
  (a widget's face or style) show the current one with **Change**, which opens an anchored
  popover over the page (`choosers::current`); a pick or Esc closes it.
- **Reset, one affordance everywhere.** A setting whose own value differs from its default shows
  ↺ right after its label (`controls::reset_mark`); it removes that value as one undo step, so
  the wider setting or the default applies again. Rows built from the settings index
  (`controls::setting`, the bars' `setting`) get it for free.
- **Palette (Ctrl K):** one field over every setting, action, wallpaper, widget, integration and
  place (`search.rs`). Enter goes there: the page opens, the owner is selected, and the row
  scrolls into view and flashes once. Space flips a switch right in
  the list. On the window's Search page a found setting is its own switch, choice or slider, so
  most changes need no navigation at all; the line under it says where it lives and goes there.
  Bars' settings only lead to their page, because they belong to the display picked there.

## 3. One page shape: stage + inspector

```
┌ page bar: title · context        saved ✓  ↶ ↷  Peek  action  – □ × ┐
├────────────────────────────────────────────┬─────────────────────────┤
│                                            │ Inspector               │
│   Stage: the real thing, live              │  header (‹ back, reset) │
│   (click to select, drag to move)          │  presets                │
│                                            │  the common few         │
│   display chips                            │  the rest, by heading   │
└────────────────────────────────────────────┴─────────────────────────┘
```

- **Stage.** Your wallpaper with the bars and widgets drawn by the shell's own code at their real
  geometry (section 5). Hover outlines what can be picked; click picks; a click on empty space
  goes back to the page's default selection. Widgets drag on the real grid and snap to cells; a
  drop that would overlap is refused. With several displays, chips under the stage switch them.
- **Inspector.** Header, then **presets** as visual tiles, then the **common few** settings, then
  the rest, grouped under headings. A setting that doesn't apply in the current mode is not
  drawn. A label, a control, at most one short line.
- **Layers, from the bottom:** the style, the wallpaper's look, your look, then a bar's or a
  widget's own. Your choice always wins. A value from below shows a quiet chip ("From Rain City",
  "Default"); touching it makes it yours, and ↺ on the row hands it back.
- **Click selects, Use applies** (D4): a wallpaper card only selects; the inspector's **Use**
  puts it on screen.

## 4. Saving, undo and outside edits

Every change is written as you make it, through one document store (`docs.rs`):

- Each file is re-read before a write and written atomically (temp file, then rename), so an edit
  made elsewhere a moment ago is kept. Studio watches the folder (`watch.rs`) and redraws when a
  file changes outside it.
- A file that can't be read is **never written**. Its pages show a banner with the reason and
  **Start over**, which keeps a backup first.
- A change is validated by the parser that owns the file (`glaze_config`, `glaze_bars`, the
  widget host's, the integrations') before it is written; an invalid one is refused, not saved.
- Undo and redo are app-wide steps. A slider drag or a widget move is one step however long it
  lasts. Applying a wallpaper toasts "Using Aurora · Undo".
- Edits inside your own wallpaper folders (fit, mouse, a program's arguments, a wallpaper's look)
  go straight to its `theme.json`, validated the same way. They are not undo steps. Built-in
  wallpapers are read-only: **Duplicate** makes an editable copy in place.
- Studio's own state (window placement, last page, recent wallpapers, first run, its light or
  dark) is `%APPDATA%\glaze\studio.json`, outside the undo history.
- **Your setup** (Settings › Privacy & backup › Backup, or "Export setup" / "Import setup" in the palette) writes
  `config.json`, `bars.json` and `widgets.json` into one file
  (`{"glaze_setup": 1, "config": …, "bars": …, "widgets": …}`). Import replaces those three
  documents in one undo step, each checked by its own parser first. Connections
  (`integrations.json`) stay out: they can hold tokens and belong to this PC's apps.
- **Themes** (`panel/themes.rs`) set colors, glass, corners, windows and apps in one undo step, with
  the wallpaper each was made for unless "Keep my wallpaper" is chosen. A theme only writes `look`
  and the wallpaper, so the bars and widgets, the font and the icons stay. Two more themes come out
  of the wallpaper on the desktop. Pointing at a card previews it on the real desktop; Look
  fine-tunes the result. Agents have the same list (`themes`, `theme_use`).
- **Presets** (Themes › Complete setups) are bundled setup files
  (`crates/studio/presets/*.json`, the same format plus `name` and `summary`). One choice sets
  wallpaper, look, bars and widgets. Selecting a row previews it on the real desktop without
  writing anything, and Esc or leaving the page ends the preview. **Use** applies it as one undo
  step. A preset keeps what belongs to this PC: pinned apps, the taskbar, the launcher, desktop
  icons, settings kept in bars.json, and the engine's own config. Its widgets go on the primary
  display.

## 5. Previews (D3)

- **Bars and widgets** are drawn by the shell's own views, linked as a library
  (`glaze_shell::preview`), from the files being edited. A preview can't drift from the desktop
  because it is the same code. The stage runs it at the monitor's real geometry; where bars would be
  too small to read, the Bars page draws a narrower screen at the real bar size instead.
- **Glass** is drawn by the running engine over the real wallpaper, through a small shared-memory
  protocol (`crates/wallpaper/src/preview.rs`; `glass.rs` on Studio's side). The engine serves it
  only while Studio is asking, so it costs nothing when Studio is closed. Without an engine that
  answers, previews draw a flat stand-in tint and say "Glass shows when Glaze is running".
- **Wallpapers** show their preview picture (video: the shell's thumbnail), decoded off the UI
  thread at display size. Only visible cards request pictures, and unused ones go back once
  Studio has been idle for a moment, never during a drag or a scroll (`images.rs`).
- **Peek (Ctrl D)** hides Studio until the next key or click, to check the real desktop.

### Creating wallpapers

Every wallpaper card has a right-click menu: Edit, Duplicate, Use, and Delete for your own
wallpapers. Delete uses the Recycle Bin and is disabled for the one in use. The menu key or
Shift+F10 opens the same menu from a focused card. A picture, video or folder dropped on the
window is added and used at once.

Create asks one thing first: what to start with. After that **the picture is the editor**. Layers
move, resize from their corners and snap to edges and the middle; a cropped photo pans under the
pointer; arrow keys nudge. The list beside it is the layers in order, dragged to reorder, with the
background last and the chosen one's settings under it. A whole move is one undo step, and Esc
cancels it.

The preview is a separate headless engine (`builder/preview.rs`) that writes finished frames into
shared memory at 30 a second (`glaze_glass_ipc::Frames`), so nothing is encoded or read from disk.
Moving or recoloring a layer updates the running engine in place, without reloading the photos,
videos or shaders under it. Hidden or minimized windows stop asking for frames. Work that isn't
saved is kept when you leave or quit, and offered again on Wallpapers.

## 6. Look, and Windows styling as part of it (D2)

Your look is `config.json` › `look` (`crates/config/src/look.rs`). The **Desktop** half (style,
material, appearance, accent, text, shape, and per-family overrides) is projected by Studio onto
the keys the bars and widgets read (`bars.json` › `look`/`appearance`, `widgets.json` ›
`appearance`), only for the paths you touched (`look.rs`). The **Windows** half,
`look.windows`, is the layer over the wallpaper's own `windows` section, which is now a suggestion:
each field is absent (follow the wallpaper), `null` ("As is": leave Windows' own setting), or a
value. Core applies the result (`crates/core/src/styling.rs`). Styling Windows no longer needs a
copy of a built-in wallpaper. When Studio starts and your look has no Windows layer yet, it moves
the `windows` section of your own active wallpaper into your look
(`glaze_theme::migrate_windows`), so nothing on screen changes.

### Bar background

Each bar's first group on the Bars page leads with **Background**: Transparent, Glass or Solid,
showing what the bar draws now. Until the bar has a choice of its own, a quiet line under it names
the setting that decides it, in the shell's order: your look's tint, your look's Solid or Mono
style, the shared appearance ("Set for both bars"), the wallpaper's look, then the design. A
choice is one undo step (Glass and Solid also pick a style that can draw them), and ↺ hands it
back. Code: `editors/bars.rs` (`body`, `body_ops`, `background`).

## 6a. Visual language

`panel/tokens.rs` holds Studio's palette and radii; `ui::builder` applies them to the kit.
Dark is a near-black window (`#000` sidebar, `#080808` page) with cards at `#171717`, controls
at `#2a2a2a` and hover, selection and lines on distinct grey steps; light keeps white cards on
`#e9e9e9`. Cards round at 24 DIP, rows are 52 DIP, and buttons, segments, fields and dropdowns
are pills (the kit's `radius.control` is unset). No accent hue in the chrome: what's active or
needs attention gets a white fill or outline. Wallpaper pictures keep their own colours.

## 7. Keyboard and accessibility

| Keys | Does |
|---|---|
| Ctrl K | Palette |
| Ctrl 0, Ctrl 1 – 7, Ctrl , | Your desktop; Wallpapers, Look, Bars, Widgets, Right-click menu, Windows, Connections; Settings |
| Ctrl B | Narrow or wide sidebar |
| Ctrl Z, Ctrl Shift Z / Ctrl Y | Undo, redo (outside text fields) |
| Ctrl D | Peek |
| Ctrl F | The page's search (Wallpapers, Integrations, Add widget) |
| F6 / Shift F6 | Next or previous region: sidebar, page bar, stage, inspector |
| Tab / Shift Tab | Next or previous control |
| Arrows | Inside groups: segmented controls, tiles, lists, the wallpaper grid, the sidebar; sliders step |
| Home / End | A slider's ends |
| Enter / Space | Activate; Space flips a switch |
| Esc | Leave a field, close an overlay, then go up one level |
| Alt ↑ / Alt ↓ | Move the focused row in a sortable list (modules, menu items) |
| Canvas: arrows / Shift arrows | Move the selected widget a cell / resize it |
| Delete | Remove the selected widget or module (undoable) |
| Ctrl Shift D | Duplicate the selected widget |

Focus reaches controls scrolled out of view (the inspector scrolls to them). Every stage action is
also in the inspector or a list, so nothing needs a pointer. AccessKit exposes every control from
its hit (role, label, state); the adapter loads on the first screen-reader request. Studio follows
the theme's light or dark (or Settings › General › Appearance), text size and contrast themes (tokens map to
system colors). Nothing animates, and state is never shown by color alone.

Troubleshoot's **Restore Windows desktop** runs the installed, executable-adjacent
`glaze-core.exe --restore` on a worker, including when core is stopped. It never synthesizes
keyboard input. The button is disabled while running; Recovery keeps the command's result,
including each failed step. A complete restore, partial restore and inability to stop Glaze
have distinct messages, following [the restore contract](restore.md).

## 8. Cost

Measured on the development laptop, release build, 2026-11-05:

| | |
|---|---|
| Open (window shown and drawn, from process creation: `READY component=studio open_ms`) | 238–320 ms over five runs, median 247 ms; about 70 ms of it is Windows creating the first window |
| Memory, each place opened with its pictures loaded | 13–25 MB private, 33–49 MB working set, peak 52.6 MB (Home) |
| CPU while open and idle | 0% (it sleeps on its message queue; a toast or a live status line is the only timer) |
| Closed | no process; the engine serves previews only while Studio asks |

UI Automation loads on the first screen-reader request, not before the first paint. Text layouts
are cached for the few hundred labels on screen (`Text::set_capacity`).

Preview check, 2026-11-09, release build at 1280 × 800: process CPU sampled over 21 seconds
per screen, expressed as a percentage of one core. The same moving wallpaper and preview
engine were used before and after; the small canvas now requests 640 × 360 at 5 fps.

| Moving preview | Before | After |
|---|---:|---:|
| Editor | 3.04% | 2.38% |
| Effects gallery | 7.73% | 3.05% |

The existing worker already decoded off the UI thread. Removing per-frame heap compaction,
requesting replacement decodes without an extra paint, and matching preview size/rate reduced
the remaining cost. These measurements cover the small canvas; larger canvases retain 10 fps.

## 9. Code map

| File | What |
|---|---|
| `lib.rs` | Single instance, the window, the message loop, placement |
| `app.rs` | State, events, keyboard, focus, text fields, applying edits |
| `actions.rs` | Every `Action` a control can run, and the ids of settings and fields |
| `view.rs`, `ui.rs` | The frame (sidebar, page bar, regions, toasts, sheets) and inspector building blocks |
| `panel/` | The pages, shared by the window and the docked panel: `pages.rs` (Home, Widgets, Bars, health), `editors/*.rs` (one per place), `controls.rs` (rows, groups, buttons, ↺), `choosers.rs` (picture choices and their popover), `presets.rs` (bundled presets, from `crates/studio/presets`), `history.rs` (whole-desktop snapshots, previews and thumbnails), `tokens.rs` (palette and radii), `first_run.rs` |
| `settings.rs` | The settings index: every setting, its control, its place, its search words |
| `search.rs` | The palette |
| `docs.rs`, `watch.rs` | The document store (section 4) and the folder watcher |
| `look.rs` | Projecting your look onto the bars' and widgets' files |
| `library.rs` | Wallpapers: scanning, credits, editing your own, Add wallpaper, duplicate, recycle |
| `stage.rs`, `glass.rs`, `images.rs` | Previews (section 5) |
| `system.rs` | The parts of Glaze: status, start/stop/restart, autostart, diagnostics |
| `theme.rs` | Studio's own palette and type, from Windows' settings |
| `peek.rs`, `menu.rs`, `dialogs.rs` | Peek, native popup menus, the file picker |
| `goldens.rs` | Golden images of every main screen, light and dark |

Golden images: `cargo test -p glaze-studio` compares every main screen with
`crates/studio/tests/golden`; `GLAZE_BLESS=1` writes them anew, and the copies in
`docs/media/studio`.

## Rules for new settings

1. Put it where the thing is on screen. If it changes something visible, the stage must show it.
2. Common few up front, the rest under a heading below them; never behind an inline disclosure.
   If it only applies in one mode, draw it only then.
3. One label, one control, at most one short line. No internals, no file names, no keyboard
   instructions; "As is" for leaving Windows' own setting alone.
4. Use the building blocks in `ui.rs` and `crates/ui/src/controls.rs`, never a one-off control.
5. Add it to `SETTINGS` in `settings.rs`, so search finds it (and shows its control) and deep
   links reach it. `glaze-studio --settings <page>` opens a settings page by name, and
   `glaze-studio --setting <id>` opens at one setting; `--widget <instance>` opens the settings of
   one widget on the desktop. The launcher lists them from
   `studio_settings.txt`, which the `the_launcher_knows_every_setting` test rewrites with `GLAZE_BLESS=1`.
6. In Settings, a thing to do is a row that says what it does with one button at its end
   (`controls::action_row`), never a full-width button.
7. Write through `App::set` / `App::apply` (the document store), so it is validated and undoable.
