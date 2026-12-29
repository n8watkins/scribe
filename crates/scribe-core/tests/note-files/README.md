# Example note files

These files say what Scribe writes and reads in `notes/<device>/` of the notes repository.
[`docs/NOTE-SYNC.md`](../../../../docs/NOTE-SYNC.md), section 2, describes the format.
The PC's code is `src/note_file.rs`, and `tests/note_file.rs` runs it over every file here.
Another app, such as the one for Android, copies this folder unchanged and passes it with a test of its own.
All words in it are invented.

## What to test

A file whose name starts with `device-` is a device's `README.md`; the others are days.
Each Markdown file has a JSON file of the same name.

| Folder | Test |
| --- | --- |
| `write-and-read` | Writing the JSON gives exactly the bytes of the Markdown file, and reading that gives the JSON |
| `read-only` | Reading the Markdown file gives the JSON. Scribe would not write such a file |
| `write-only` | Writing the JSON gives exactly the Markdown file. Reading that gives less than the JSON, because the writer tidies |
| `words.json` | `in` is a text as it was spoken or typed, `out` the same as a file holds it |
| `paths.json` | `of_a_note` is the file a note belongs in. `good` paths are read as the folder and day beside them, and `bad` ones are not looked at |

Read the files as bytes: some hold Windows line ends or characters that an editor would change.

## The JSON

- A day has `notes` and `removed` in the file's order, and `unread`, the number of notes and lines that could not be read. `day` is there when the file is also written.
- A note always has every key, `null` when it is missing.
- Compare `made`, `started` and `stopped` as moments, not as text.
- A device has its `name`.
- `{"error": "newer"}` is a file from a newer Scribe, `{"error": "broken"}` one that can't be read at all.

## Rules the design leaves open

- **Words:** first `\r\n`, `\r`, vertical tab, form feed and next line (U+0085) become `\n`.
  Then the other control characters go, but not the tab.
  Then blank space at both ends goes, by Unicode's `White_Space`.
  U+2028 and U+2029 stay inside a text and end no line, so don't use a regular expression's `^` for lines.
- **The backslash** goes before `<!--` in a summary's lines too, after the `> `.
  An empty line of a summary is `>`.
- **The comments' JSON** has its keys in the order of the examples and no spaces.
  Besides `<` and `>`, control characters are written as `\u` and four small hexadecimal digits, except those with a short form such as `\n`.
  Times have 0, 3, 6 or 9 decimals, as few as are exact.
- **Reading** starts by tidying the line ends and control characters of the whole file.
  The line right after a note's own is the visible time if it starts with `**` and a digit.
- **A text or summary at the end of the file needs a blank line after it.**
  Without one it was cut off, and the note counts as unread.
- **What can't be right:** an `offset` over 14 hours, a `saved_by` over 256 bytes, an unknown `from` or a wrong time in `started` or `stopped` is read as missing.
  Without a right `id`, `made` and `rev` the note counts as unread.
- **The same id twice:** a `removed` line wins, then the highest `rev`, then the first one.
- **Writing** sorts notes by `made`, then by `id`, and `removed` by `id`.
- **A device's folder** is read with any 8 small letters and digits after the hyphen.
  A new one gets `a-z` and `2-7`.
- **Sizes:** 10 MB for a file, 5 MB each for a text and a summary, 128 bytes for an id, 40 code points for a name.
