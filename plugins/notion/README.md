# Notion tasks

One `tasks` face (`notion--tasks`): the unfinished tasks of one Notion list, earliest due date
first. The check button marks a task done in Notion and offers Undo for a few seconds; the field
adds a task; a click on a task opens its page. Place the widget again for another list.

## Setup

1. Create an internal connection at <https://www.notion.so/profile/integrations> that can read,
   update and insert content, and give it access to only the lists you want on the desktop.
2. Paste its token in the widget. The secrets broker keeps it in Windows Credential Manager, and
   the manifest lets the plugin reach `https://api.notion.com` only.
3. Paste the list's link in the widget's settings. The list needs a status or a checkbox column.

The settings also choose the due date column, a type column to show under the title, a type to hide,
and the hours from UTC that decide which day is today (plugins get a UTC clock only).

## Behavior

The list is read on opening, every minute while the plugin is loaded, and after each change; at most
50 tasks are shown. A ticked task stays until a list read after the save, so an older answer can't
bring it back. A change Notion refuses is taken back with the reason in the footer.

Written in TypeScript with the experimental SDK. `pnpm build` passes `--wasi`, because the widget
needs the time; `pnpm test` runs the logic in `src/core.ts` against a fake host.
