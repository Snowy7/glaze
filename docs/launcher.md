# The launcher

The Windows key (or the `start` module) opens one search field over everything on the PC. Nothing
typed leaves the PC, except to a site or assistant you pick from the results.

## Finding things

Results come from apps, open windows, Windows' and Glaze's settings, commands, themes, your links
and snippets, and files. A name matches whole, by its beginning, by a word's beginning, by initials
(`vsc`), by the beginnings of several words (`vi co`), inside, by a search word, and with typos.
Accents and capitals never matter, and text typed on the wrong keyboard layout (Arabic for Latin)
is understood.

- **It learns.** What you choose for `ma` comes first for `m` and `ma` from then on. A name typed in
  full still wins. *Reset its ranking* forgets one result, *Forget what the launcher learned* all.
- **Short names.** *Give it a short name* makes `ps` mean exactly that result.
- **Hidden results** stay away until *Bring back hidden results*.

The tabs under the field narrow the search to one kind: Ctrl+1 to 9, or Ctrl+Tab. `:` at the start
looks for emoji, `>` runs the rest in the terminal, and a typed path (`%appdata%`, `~\Downloads`)
opens it.

## Keys

| Key | Does |
|---|---|
| Enter | What the footer's right end says: open, switch, paste, copy, run |
| Ctrl+K, Ctrl+Enter, right click | Everything else that can be done with the result; type to narrow it |
| Ctrl+Shift+C | Copies its path, address or text |
| Ctrl+Tab, Ctrl+1 to 9 | Another tab |
| Escape, Backspace in the empty field | One step back, then closes |

## Answers

Worked out while typing; Enter copies the number.

| Typed | Answer |
|---|---|
| `12% of 80`, `(3 + 4)^2`, `0xff in binary` | Sums, percentages and number bases |
| `5 ft 10 in to cm`, `100 km/h to mph`, `70 f` | Units |
| `100 usd to eur`, `$20` | Money, at rates fetched from the [Exchange Rate API](https://www.exchangerate-api.com) at most twice a day (`launcher.currency`) |
| `#7aa2f7`, `rgb(122, 162, 247)` | A color and its other notations |
| `time in tokyo`, `3pm london to cairo`, `days until march 1` | Times and dates |

With an [assistant](assistant.md) on, a question that ends in **?** offers to ask it.

## Lists of its own

- **Clipboard** is Windows' own history (Win+V), with the whole text or picture beside it. Enter
  pastes into the window you came from (`launcher.paste`; off, it only copies).
- **Files** searches Glaze's index, with a preview, size and dates beside the list.
- **Windows** switches to an open window; its actions close, minimize or end it.
- **Emoji** has Unicode's whole set, by name and search word.
- **Themes** shows Studio's ready-made themes in their colors; Enter puts one on the whole PC.
- **Commands** runs power, sound, screenshot, recording, Recycle Bin and window commands: halves,
  thirds, quarters, maximize, center and the next display, for the window you came from. `volume 40`
  and `brightness 60` take a number.

## Links and snippets

A link with `{}` in its address is a search: `yt cats` searches YouTube. *New quick link* and *New
snippet from the clipboard* add your own; their actions delete them. In a snippet `{date}`, `{time}`
and `{clipboard}` are filled in when it is pasted.

## `bars.json`

```json
"launcher": {
  "winKey": true,
  "layout": "win11",
  "size": "regular",
  "files": true,
  "web": "duckduckgo",
  "paste": true,
  "currency": true,
  "links": [{ "keyword": "yt", "name": "YouTube", "address": "https://www.youtube.com/results?search_query={}" }],
  "snippets": [{ "name": "Sign-off", "text": "Best regards, sent {date}" }]
}
```

`layout` is `win11` (pinned apps first) or `compact`; `size` is `regular`, `large` or `larger`.
Without `links`, YouTube, GitHub, Wikipedia, Google Maps, Google Translate, Reddit and Stack
Overflow are there.
