# txt

Quick notes, one keystroke away. Type `txt` in Alfred and a small note window opens, ready to type. Each window has tabs, and ⌘P switches any tab to any note. Notes are plain files in a folder, so any other app can read them.

Source available under the [Business Source License 1.1](LICENSE): free for personal use and inside your own organisation. It converts to Apache 2.0 on 2030-10-21.

## What it does

- **New window, instantly.** `txt` opens a new note; `txt groceries` opens one titled "groceries". The app stays running with no windows open, so the next one appears at once. A window you close without typing leaves no file behind.
- **Tabs and a switcher.** ⌘T opens a new tab, ⌘P finds a note by title or text. Right-click a note in the switcher and choose **Move to Trash** to delete it without opening it. In the switcher, ↩ opens a note in this tab, ⌘↩ in a new tab, ⌥↩ in a new window. ⌘1–9 jump between tabs, and ⌘W closes one. Tabs shrink to fit; hovering a cut-off title widens it, drag a tab to reorder, and the ⌄ button lists them all.
- **Safer saves.** ⌘S saves immediately. If a write fails, the tab stays open so you can retry or save a copy. When another editor changes the note, choose **Save a copy** to keep both versions, **Keep mine** to overwrite that revision, or **Load theirs** to discard your local edits. A copy keeps the original file type.
- **Faster lookup.** ⌘P ranks exact titles first, highlights matching words and waits for the current keyword search when you hit Return quickly. The footer shows a word count for the active note.
- **Light or dark.** View → Appearance: follow macOS (the default), or always Light or always Dark.
- **Recently closed.** With nothing typed, ⌘P lists pins first, then recently closed notes and the rest by last edit. ⌘⇧T reopens the last one closed, even after a restart.
- **Markdown that renders as you type.** Headings, lists, checklists, quotes, code, tables and links. Select text for a formatting toolbar; ⌘K adds a link, and ⌘-click follows one. The editor comes from [Margin Notes](https://github.com/cxrobx/Margin).
- **Plain files.** Notes live in `~/Documents/scratchpad` as `.md` files with a small front-matter block (`id`, `title`). Older `.txt` files open as plain text and are saved back exactly as typed, never converted to Markdown.
- **Search by meaning (optional).** With a local embedding model running, ⌘P also lists notes *related* to what you typed, not just ones containing the words. See [Meaning search](#meaning-search).
- **Titles that write themselves (optional).** A note you haven't titled gets a short title from a small local model, written once the note has some text and refreshed only if it roughly doubles. Your own titles are never replaced, and the default model runs locally.
- **Live reload.** An edit made outside txt (an agent through the MCP, another editor, a sync) shows up in open tabs within a second. A tab you're typing in keeps your text and asks before loading theirs.
- **Open With.** Finder's Open With, or any app that hands txt a file in the notes folder, opens it as that note. txt never makes itself the default app for .txt or .md.
- **Links that don't break.** `txt://note/<id>` opens a note (File → Copy Link to Note, ⇧⌘C). Changing the title keeps the link. Markdown files with an embedded id also keep their link after a file rename. `txt://new?name=…` opens a new named note.

## Note tools

Right-click a saved note in ⌘P or on its tab to rename or duplicate it, change its pin, copy its link, show it in Finder, export it or move it to Trash. Renaming changes the displayed title and keeps the filename and link. Duplicating creates a separate file and link. The tab menu also lets you move a note into a new window, close other tabs or close everything to its right.

In ⌘P, the **All** menu filters notes by Pinned, Today, Yesterday, This Week or Untitled. Date collections use the last modification time in your local calendar. The filters also apply to searches.

- **Preview** a saved note with Space while browsing. After typing a query, use the arrow keys then Space, or press ⌥Space directly. Use ↑ and ↓ to preview nearby results. Escape dismisses the preview.
- **Select several notes** with ⌘-click. Use ⇧-click or ⇧↑ and ⇧↓ to select a range. The selection bar offers pin, unpin, export and Trash. Multiple deletions require confirmation.
- **Export** writes the original Markdown or plain-text files into a new folder inside the folder you choose. Pins, history and plain-text display titles live separately in txt’s support folder.
- **Undo** is available for 12 seconds after moving notes to the macOS Trash. Consecutive moves during that interval are grouped. Undo restores the original file and pin, and refuses to overwrite an existing filename or note ID. After the notification disappears, you can still recover the files from Trash in Finder.
- **Note statistics** appear when you click the word count. Reading time uses 200 words per minute. The creation date starts with the file’s available creation timestamp and is preserved across future saves in txt.

| Shortcut | Action |
| --- | --- |
| ⌃⌥⌘N | Quick Capture opens a floating note while txt is running. ⌘Return, Done or Escape saves and closes it. A blank capture leaves no file. |
| ⌘, | Settings changes the body font, text size, maximum width, autosave delay (150–5000 ms), models and Quick Capture shortcut. Pick N, J, Space or Off. |
| ⌘F or ⌥⌘F | Find or replace literal text in the active note. Use ⌘G and ⇧⌘G for next and previous. Match case is optional. In Markdown, find searches visible text within each paragraph, including text across inline formatting. |
| ⌘R | Rename the active note or the selected search result. |
| ⌘D | Duplicate the note in a new tab. |
| ⌘Delete | Move the active note or selected results to Trash. |
| ⇧⌘P | Pin or unpin the current note in ⌘P. |
| ⇧⌘B | Show other saved notes linking here. Use ⇧⌘C to copy a link. |
| ⇧⌘H | Preview older versions, open a separate copy or restore the original. Restoring also records the version you replace. |

In ⌘P or the MCP search tool, try `title:"project plan" type:md "next steps" after:2026-01-01 before:2026-02-01`. All conditions must match. Repeated date filters use the narrowest interval. Conflicting file types show an error. Dates use the file's local modification day and exclude the specified dates. Type accepts `txt` or `md`. A quoted phrase matches consecutive text, ignoring case. Filters and phrases skip related results.

### History and recovery

txt records the previous title and body before a save, including an auto title or an MCP edit. While running, it also watches the folder about once a second. Edits from other tools between scans can be missed. History starts when this version first sees a note. It keeps up to 50 snapshots per note including the latest observed version. If you see **History unavailable**, note files still save and reload. Some revisions may be missing. The app retries history automatically.

Turn on **Settings → Reopen tabs after quitting** to restore open windows, tabs, the active note, cursor and scroll positions after Quit or an update restart. The setting defaults to off. Closing a window individually still clears it. Quick Capture stays separate.

After an unexpected exit, txt reopens the tabs from its last completed checkpoint. Review recovered edits before saving. If the file also changed, you can save a copy or choose which version to keep. That choice stays open across restarts. For a recovered draft with no original file, choose **Discard draft…** and confirm to remove it without creating a note. The last keystrokes before a crash may be missing.

Pins, checkpoints and history live in `~/Library/Application Support/com.cx.txt/library.db`. This local SQLite file contains readable copies of note text, including history that can remain after you move a note to Trash. Include the support folder in backups if you want to keep this data.

## Install

Download `txt-<version>.dmg` from [Releases](https://github.com/cxrobx/txt/releases/latest) and drag txt to Applications (macOS 13+, Apple Silicon). It's signed and notarized, and updates itself: it checks daily, installs in the background and asks before restarting. **txt → Check for Updates…** checks now.

Or build from source (Rust, Node 20+):

```sh
npm install
npx tauri build --bundles app
cp -R src-tauri/target/release/bundle/macos/txt.app /Applications/
```

The first time txt opens, macOS asks whether it may use your Documents folder; that's where the notes are kept.

### Alfred

Each release carries `txt.alfredworkflow`; open it to install. Or build it:

```sh
python3 integrations/alfred/build.py   # writes dist/txt.alfredworkflow
open dist/txt.alfredworkflow
```

The workflow adds one keyword: `txt [name]`. If txt isn't installed, it creates a TextEdit file in the same folder instead.

## Meaning search

Keyword search always works. To also find notes by meaning, run a local embedding model behind Ollama's API:

```sh
ollama pull embeddinggemma
```

txt then embeds your notes in the background, in batches: a save only marks a note as changed, and the changes are embedded together once you've stopped typing for a few minutes, or when you close the window. Models served this way unload when idle, so the model is only in memory while a batch or a search runs. The index (a few MB) lives in `~/Library/Application Support/com.cx.txt/index.db`.

Choose the embedding model in Settings. For a custom server or idle time, edit `~/Library/Application Support/com.cx.txt/config.json`. Every key is optional.

```json
{ "enabled": true, "url": "http://127.0.0.1:11434", "model": "embeddinggemma", "idle_secs": 180 }
```

`model` can be any embedding model the server offers; EmbeddingGemma and `nomic-embed-text` get their recommended task prefixes. Changing it re-embeds every note.

## Auto titles

With Ollama running and `ollama pull qwen3.5:4b`, txt titles untitled notes in the same background batches as meaning search. The model is unloaded as soon as each batch finishes. A `.txt` note's title is stored in txt's index, so its file is never rewritten; a `.md` note's goes in its front matter as `title:` with `auto_title: true`. Type a title yourself to replace it for good.

Short on memory? `qwen3.5:4b` takes about 4 GB while a batch runs. `llama3.2:3b` takes about 2.6 GB and is faster, with slightly plainer titles; set it as `model` below.

Settings go under `titles` in the same `config.json`:

```json
{ "titles": { "enabled": true, "url": "http://127.0.0.1:11434", "model": "qwen3.5:4b" } }
```

## MCP

`txt.app` ships an MCP server, so an agent can find and add to your notes. It has six tools: `search_notes` (words, plus meaning when the embedding model runs), `list_notes`, `read_note`, `create_note`, `append_note` and `note_link`. Nothing it does deletes or replaces text. `txt-mcp resolve <id>` prints a note's title and path as JSON (exit 2 if there's no such note), for apps that show txt links. For Claude Code:

```sh
claude mcp add --scope user txt /Applications/txt.app/Contents/MacOS/txt-mcp
```

Or run one shared process (for example from a LaunchAgent) and point every session at it:

```sh
/Applications/txt.app/Contents/MacOS/txt-mcp --http 18703
claude mcp add --scope user --transport http txt http://127.0.0.1:18703/mcp
```

## Develop

```sh
npm test                                        # saving, recovery, find and recent notes
npx playwright install webkit                   # once, for the optional UI checks
npm run test:ui                                 # WebKit with in-memory Tauri fixtures
(cd src-tauri && cargo test --locked)           # native app, note store and MCP
TXT_NOTES_DIR=/tmp/txt-notes TXT_SUPPORT_DIR=/tmp/txt-support npx tauri dev   # a scratch folder and index
```
