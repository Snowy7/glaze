# Assistant

Optional help inside Glaze's apps. To let your own Claude Code, Codex or another agent use Glaze
instead, see [agent-control.md](agent-control.md). The assistant is off until you choose who answers in
**Settings → AI & agents**, and while it is off nothing is asked, sent or shown.

| Who answers | What it needs | Where questions go |
|---|---|---|
| Claude | Your own Claude API key, from [Claude's developer site](https://platform.claude.com/settings/keys) | To Anthropic, billed to your account |
| A model on this PC | [Ollama](https://ollama.com/download) with a model, for example `ollama pull gemma3` | Nowhere: only `127.0.0.1:11434` |

Claude Opus 5.6 is the default model and needs an account that keeps API data for 30 days.
Settings also offers Sonnet 5.6 and Haiku 5.5, which cost less.

## Rules every app follows

- **Only a click or Enter asks.** Nothing runs in the background, on a timer or while you type.
- **Answers are suggestions.** File names and moves open as a preview. A wallpaper, a look or a
  change to settings lands as one step that Undo takes back. No answer can delete a file or end a process.
- **Answers are checked.** Moves stay inside the open folder, numbers stay in range, and a
  shader has to compile before it is used. A request can only pick from the settings and values
  Studio shows, and never touches privacy, the assistant itself or experimental restyling.

## What each app sends

| Action | Sent |
|---|---|
| Launcher: a question that ends in **?** | The question and today's date |
| Studio: say what to change, in the search box | Your words; the settings Studio has with their values; your wallpapers' names. Not the screenshot folder |
| Studio: describe a wallpaper | Your words |
| Studio: describe a change to a wallpaper | Your words; the wallpaper's name, colors, layers, their settings and its shader code. No pictures and no file names |
| Studio: describe a look | Your words and the style, material, appearance, accent, text and shape settings |
| Files: describe the names you want | Your words and the names of the selected files |
| Files: ask in the command palette | Your words, the folder's name, and the names and dates of up to 200 items in it |
| Files: What is this? (Storage) | The folder's path with your account name removed, and up to 32 names in it with file sizes |
| Photos and Capture: describe, or suggest a name | The picture, scaled to at most 1400 pixels, after you confirm |
| Media: a mix for a mood | Your words and the title, artist, album, year and genre of songs in your library |
| Media: translate subtitles | The subtitle lines and the language |
| Task Manager: ask about a process | The program's name, publisher and folder, with your account name removed |

## How it works

Apps ask through `crates/assist`, a small library without an HTTP stack or a key. Each question
starts `glaze-assistant.exe` (`crates/assistant`), which reads the question from standard input,
asks, prints the answer and exits. It is the only program that reads the key. Nothing stays
running between questions, and nothing is logged.

The key is kept in Windows Credential Manager as `glaze/assistant/claude`, not in Glaze's
settings. **Remove** in Settings deletes it. `config.json` holds only the choice:

```json
{ "assistant": { "provider": "claude", "model": "claude-sonnet-5-6" } }
```

`provider` is `off`, `claude` or `local`. Without a `model`, Claude uses the default above and
Ollama the newest model installed.

`crates/assistant` is a workspace of its own, so its HTTP and JSON libraries never reach the apps:

```powershell
powershell -NoProfile -File scripts/cargo1.ps1 build --release --manifest-path crates/assistant/Cargo.toml
```
