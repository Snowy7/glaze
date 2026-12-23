# Notes: Notepad grown up

The request, 23 December 2026: "make the notes app way, way, way better … Markdown, docs even … PDFs and all of that".
The app people see is called **Notes** (crate and program keep the name `glaze-notepad`).

## One window for whatever is written down

| Opens | Shows |
| --- | --- |
| Markdown | A page: headings, tables, checkboxes that work, pictures, code in colour, links between notes. Written in place: marks fade where they aren't being edited |
| Text and code | What Notepad did, with code in colour |
| PDF | Pages, drawn by Windows. Zoom, search and copy text, scans included |
| Word (`.docx`), e-books (`.epub`), saved pages (`.html`) | The same page as Markdown. **Save as Markdown** turns one into a note |
| Rich text (`.rtf`) | Read and write, as WordPad did before Windows dropped it |
| Tables (`.csv`, `.tsv`, `.xlsx`) | A table to sort, filter and copy from |

**Notes library**: a folder of plain `.md` files (Documents\Notes), so nothing is locked in. A sidebar with search
as you type, pinned and recent notes, tags. A note is named by its first line and saves itself. `[[Another note]]`
links, and a note shows which others link to it. **Today** opens the day's note. A picture pasted or dropped into a
note is kept beside it.

## Engineering

- One model for everything that reads as a page: `block.rs` (blocks and styled text). Readers turn a file into
  blocks off the window's thread; `page.rs` draws only what is in sight.
- Own small reader for XML and HTML (one tokenizer); `zip` and `pulldown-cmark` are the only libraries, both already
  in the tree.
- Writing is Windows' own RichEdit (undo, input methods, right to left, screen readers), styled as you type
  (`style.rs`); the text itself never changes, so what is saved is exactly what was written.
- PDF is `Windows.Data.Pdf`, text in it is Windows' own text recognition, a page at a time, only when asked.
- Files are data: size and depth limits on archives and markup, nothing fetched from the internet, no scripts.
- Agents get `notes_list`, `notes_read`, `notes_write`, `notes_search`, `notes_open`.
