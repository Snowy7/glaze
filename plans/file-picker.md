# Files as the file picker, everywhere

The request, 23 December 2026: "When I'm selecting a file in the browser or something and the file select thing
shows up, is it possible that maybe our file system also does that". Yes. This is how.

## What the person gets

An app asks for a file, a folder or a place to save. Instead of Windows' window, a Glaze Files window opens in
its place: the app's own title and button ("Open", "Save", "Select Folder"), the person's theme, places,
breadcrumbs, search over every drive as they type, previews, and what they most likely want first.

**Recent first.** The first place in the sidebar, and where the picker starts when the app names no folder worth
keeping: the newest downloads, captures and changed files that fit what the app accepts, and, when a picture is
on the clipboard and the app takes pictures, **Copied picture** as the first tile (saved as a PNG in Glaze's
temporary folder only when chosen). This is the part Windows doesn't have. It must feel instant.

## Rules

- Nothing is loaded into other programs, no COM class is replaced, no registry value is written. The picker works
  from outside with window messages, as accessibility tools do.
- Windows' own window is always one step away: **Use the Windows window** in the picker's menu, and by itself
  whenever anything is unusual or fails. A person must never be left with an app that waits for a window
  nobody can see.
- Never for programs that run as administrator (Windows refuses the messages), or while a full-screen game is up.
- Nothing about other programs is written to a log, a report or a file: no names, titles or paths.
- On by one switch in **In place of Windows** ("Open and save windows"), off by default like the others, part of
  "one switch does all of it". No process stays: only a hook in the shell, which already listens for windows.

## What was measured (23 December, `D:\glaze-targets\round9\dlg\spike.cs`)

A test program opened the real dialogs and a second process took them over. All of these returned the right
result to the app: open one file, open several from *different* folders, save, choose a folder, cancel.

- The dialog is a visible `#32770` with a `DUIViewWndClassName` child. `EVENT_OBJECT_SHOW` arrives with it. It
  takes 280–430 ms from creation to being shown; `EVENT_OBJECT_CREATE` for the dialog comes that much earlier, so
  the picker can be started before Windows' window would even have appeared.
- Name field: `Edit` with control id 1148 (open), 1001 (save), 1152 (folder). Filters: `ComboBox` id 1136 when
  opening; when saving, the second `ComboBox` with id 0. Their text includes the patterns: `Text files (*.txt;*.md)`.
  Button: `Button` id 1, its text is what the app wants it to say. Current place: `ToolbarWindow32` id 1001, text
  `Address: D:\folder` (the word is translated; known folders show their name only).
- Hiding: `WS_EX_LAYERED` and alpha 0 worked from outside, about 30 ms after the event.
- Answer: `WM_SETTEXT` into the name field, then `BM_CLICK` posted to button 1. Several files: `"path" "path"`.
  Cancel: `WM_COMMAND` with id 2.
- Saving over a file: Windows then asks its own question in another `#32770` owned by the hidden dialog.

## Design

1. **Watcher** (`crates/desktop/src/file_dialogs.rs`, run by the shell). Knows a file dialog, hides it, marks it
   with a window property (`SetPropW`, "glaze.picker"), starts `glaze-files --pick <hwnd>`, and waits for that
   process without a thread of its own (`RegisterWaitForSingleObject`). If the picker ends and the dialog is
   still there, it shows the dialog again. On shell start it shows any marked dialog whose picker is gone. When
   Windows brings the hidden dialog to the front (the person clicked the app), the picker comes forward.
   Dialogs with controls it doesn't know (an app's own additions, such as an encoding list) stay Windows'.
2. **Picker mode** in Files (`crates/files`): reads the dialog (title, name, filters, button, place, several or
   one), opens at its place on the same monitor, and hands back the answer. All messages to the dialog have a
   timeout and run off the window thread. Not in the dock, taskbar or Alt+Tab. One instance per dialog. It closes
   when the dialog goes away.
3. **Saving**: name field with the stem selected, type list that changes the ending and the dialog's own filter
   (`CB_SETCURSEL` + `CBN_SELCHANGE`), **Replace** asked in our window; the question of Windows that follows is
   then answered, and only that one. New folder works.
4. **Choosing**: double-click or Enter on a file answers; on a folder opens it; Ctrl/Shift select several only when
   the app takes several (UI Automation `SelectionPattern.CanSelectMultiple` on the dialog's list, read after the
   first frame; until known, one). Files that don't fit the filter are hidden, with the filter one click away.
   Typing searches. Pasting a path or dropping a file on the window goes there. Esc cancels.

## Checks

- First frame no later than Windows' own window would have come (measure both), no flash of Windows' window.
- Fixtures for every state (`crates/files` golden tests), dark and light, 640×420 to large.
- End to end on a hidden desktop, never on the person's: `D:\glaze-targets\round9\dlg\ondesk.exe <log> <seconds>
  <program> <args>` runs a program on its own desktop, so nothing takes the focus.
- Kill the picker, kill the shell, close the app while the picker is open: the app is never stuck.
- The hook costs no measurable CPU while windows come and go.
