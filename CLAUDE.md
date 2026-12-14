# txt

Quick notes, one keystroke away. Alfred `txt` opens a new note window; `txt <name>` opens one with that title. Each window has tabs and a ⌘P switcher. Notes are plain files in `~/Documents/scratchpad`.

Tauri 2 (Rust) + React + Tiptap. The editor is lifted from [Margin Notes](https://github.com/cxrobx/Margin) (`renderer/RichText.jsx` and friends). Keep the two looking like one family.

## Layout

| Path | What |
|---|---|
| `src-tauri/src/notes/management.rs` | Revision-checked rename and duplicate, native Trash and token-based undo, and export. The opt-in native round trip uses only a fresh fixture. |
| `src/NoteActions.jsx` + `src/collections.mjs` | Shared native context menus, rename, stats, calendar filters and multi-selection |
| `src-tauri/src/notes.rs` | The file store: ids, titles, front matter, atomic writes, conflict check. Has the tests. |
| `src-tauri/src/lib.rs` | Commands, windows, menu, `txt://` links, app lifecycle |
| `src/App.jsx` | One window: tabs, close guards, menu commands |
| `src/saving.mjs` | Per-tab save queue, conflict resolution and recovery copies. Covered by `tests/saving.test.mjs` |
| `src-tauri/src/embed.rs` | Meaning search: the batch worker, `index.db`, per-model prefixes, the score cut-off |
| `src-tauri/src/titles.rs` | Auto titles: when a note gets one, the prompt, cleaning the model's answer |
| `src-tauri/src/mcp.rs` | The MCP tools; `src/bin/txt-mcp.rs` is its entry point (stdio, or `--http PORT` for one shared process), bundled as `Contents/MacOS/txt-mcp` |
| `src/TabBar.jsx` | Onyx's tab bar (`ask-widget/src/onyx/tabs_ui.py`), minus auto-hide and split view: 180→88 px pills, overflow into the ⌄ list, hover-widen with scrolling titles, drag to reorder. Widths and `hidden` are set on the DOM, never through React props |
| `src-tauri/src/closed.rs` + `src/recents.mjs` | Recently closed notes: one app-wide `closed.json` (newest 20); the empty ⌘P lists them, ⌘⇧T reopens the newest |
| `src-tauri/src/appearance.rs` | View → Appearance (System / Light / Dark), saved as `appearance` in the support folder. It sets each window's own theme; the page follows through `prefers-color-scheme` (`main.jsx`), so the web side has no setting |
| `src-tauri/src/library.rs` + `src/recovery.mjs` | Durable support/library.db holds version snapshots, pins and crash sessions. Clean tabs store IDs. Unsaved work requires review on restart. |
| `src-tauri/src/search.rs` | Shared query parser for ⌘P and MCP, plus backlinks from saved bodies |
| `src-tauri/src/preferences.rs` + `src/Settings.jsx` | Merge settings into config.json, register Quick Capture, emit live changes to open windows |
| `src/FindBar.jsx` + `src/find.mjs` | Literal search and replace in plain text and rich text blocks |
| `src/Switcher.jsx` | ⌘P: keyword hits at once, "Related" (meaning) hits after a 400 ms pause |
| `src/editor/` | Margin's editor, minus attachments, plus `txt://` links and ⌘-click |
| `integrations/alfred/` | The Alfred workflow: `txt-open.sh` (the script) and `build.py` (writes `dist/txt.alfredworkflow`) |

## Local state

- Keep the library separate from the rebuildable embedding cache. Capture a snapshot before overwriting a note, while holding the store lock. Never acquire the store lock while holding the SQLite connection. History includes up to 50 distinct consecutive revisions per ID and survives Trash. The watcher compares latest revisions outside the store lock and rechecks changed files in batches of 32. Report history failures without blocking file saves or live reload.
- Window labels identify checkpoints. Restore only UUID note windows or the single `w-capture` window. Keep the original base revision and title across unresolved recovery conflicts. On a failed session read, the first checkpoint preserves the unread row for another launch. Damaged rows stay under a non-window label for repair. Settings uses `w-settings` and has no note session. The global shortcut dispatches outside the plugin callback before creating a window.
- For isolated tests set both `TXT_NOTES_DIR` and `TXT_SUPPORT_DIR` to scratch folders and `TXT_NO_UPDATE=1`. Disable model features in the scratch config for offline tests.

- The optional editor.reopen setting sends a separate resume snapshot on close. Only a real quit or updater restart accepts it. A regular close clears the checkpoint and Quick Capture never opts in. Keep dirty recovery independent of this setting.
- The store records original file birth times in index.json before atomic replacement. Undo uses short-lived opaque tokens and validates the file in Trash before restoring. It must never replace a different note or create a duplicate ID.

## Notes on disk

- `.md` notes start with front matter: `id`, then `title` and `auto_title: true` when they exist. Other keys are kept as they are.
- **`.txt` notes are never parsed as Markdown.** They open in a plain textarea, so a save writes back only the characters you typed. Their titles live in `~/Library/Application Support/com.cx.txt/index.json`. The test `untitled_txt_keeps_its_uuid_and_bytes` guards this.
- Ids: the front-matter `id`, else the UUID in a TextEdit-era `Untitled-<UUID>.txt` name, else an index entry. Links are `txt://note/<id>`, so renaming a file or changing its title never breaks them.
- A new window creates its file on the first keystroke, so a window opened and closed leaves nothing behind.
- `TXT_NOTES_DIR=<dir>` points a run at another folder, and `TXT_SUPPORT_DIR=<dir>` at another index and config. Test against copies, never the real scratchpad or index.

## Meaning search

- The model is an outside service with Ollama's `/api/embed` API, set in `config.json` in the support folder (default: Ollama, `embeddinggemma`). Nothing about a particular machine belongs in the code.
- **Batched on purpose.** A save calls `Index::touch`; the worker embeds a note only after `idle_secs` (default 180) without edits, on window close (`flush_embeddings`), or in the 5-minute rescan that catches edits made outside txt. Never embed per keystroke or per save: an idle-unloading model would stay awake all day.
- A model that can't be reached leaves notes unmarked, so they retry next batch. Search then shows keyword hits only, and the switcher footer says so.
- Empty notes are recorded with no chunks. Their vector is just the title, which scored 0.63–0.68 against every query and crowded out real matches.
- **Auto titles run in the same batch, before embedding**, because the title is part of what's embedded. Only `derived` notes with ≥40 characters get one; an `auto` title is redone only once the note doubles (`titles` table keeps the length it was titled at). `manual` is never touched, and `Store::set_auto_title` refuses if the file changed since it was read.
- **Title model memory:** `num_ctx: 4096` is load-bearing. Ollama's default context put llama3.2 at 10 GB; at 4k the default `qwen3.5:4b` is 4.1 GB (llama3.2 2.6 GB). The batch ends with a `keep_alive: 0` unload.
- **`think: false` is load-bearing too.** With thinking on, qwen3.5 spends the 24-token budget reasoning and the title comes back empty. A model without thinking accepts the field.
- An auto title rewrites only the front matter. Open windows then update the tab's title without remounting the editor, so the caret and undo history survive (`notes-changed` handler in `App.jsx`).
- The cut-off (`SPREAD` 0.12 below the best match, `FLOOR` 0.60) was calibrated on EmbeddingGemma 2. Another model may need it re-measured.

## Build, test, install

```sh
export PATH=$HOME/.cargo/bin:$PATH
(cd src-tauri && cargo test)
cargo tauri build --bundles app
rm -rf /Applications/txt.app && cp -R src-tauri/target/release/bundle/macos/txt.app /Applications/
LSR=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
$LSR -u src-tauri/target/release/bundle/macos/txt.app; $LSR -f /Applications/txt.app
```

**On the Mac mini, restart the shared MCP server after every install** (local build or release DMG), so it runs the new `txt-mcp`. The LaunchAgent `com.cx.mcp.txt` serves `--http 18703` to every Claude session there and keeps the old binary until restarted:

```sh
launchctl print gui/$(id -u)/com.cx.mcp.txt >/dev/null 2>&1 && launchctl kickstart -k gui/$(id -u)/com.cx.mcp.txt
```

## Releasing

`scripts/release.sh X.Y.Z` builds, signs (Developer ID), notarizes (keychain profile `DiskSight`) and staples into `release/X.Y.Z/`; add `--publish` to tag, upload to GitHub Releases and run `scripts/verify-update-feed.sh`. Bump `package.json`, `package-lock.json`, `tauri.conf.json` and `Cargo.toml` (and `Cargo.lock`) first; it refuses a dirty tree or a used tag. It does not install: mount `release/X.Y.Z/txt-X.Y.Z.dmg`, then `rm -rf /Applications/txt.app && ditto <volume>/txt.app /Applications/txt.app`, the `lsregister -f` line and, on the mini, the kickstart above. The mini has no `~/.tauri/txt.key`, so run it as `secret run -k TAURI_SIGNING_PRIVATE_KEY_TXT -- bash -c 'TAURI_SIGNING_PRIVATE_KEY="$TAURI_SIGNING_PRIVATE_KEY_TXT" scripts/release.sh X.Y.Z --publish'` (the pubkey check is then done only by `verify-updater-signature.mjs`).

- **Updates:** `tauri-plugin-updater` reads `releases/latest/download/latest.json` a minute after launch, then daily, and from txt → Check for Updates… (`src/update.rs`). It installs in place and asks before restarting; the restart closes each window first so it saves. Apple Silicon only.
- **The updater key is `~/.tauri/txt.key`** (no password), backed up as secret `TAURI_SIGNING_PRIVATE_KEY_TXT`. Losing it strands every installed copy. `release.sh` refuses to build if `plugins.updater.pubkey` differs from `txt.key.pub`: a wrong pubkey still builds and publishes, and every install silently rejects every update.
- The update tarball is made **after** stapling, by the script, not by Tauri's `createUpdaterArtifacts` (which would pack the unstapled app, and makes every local build demand the key).

## Landmines

- **Never build a window inside a link callback.** `on_open_url` and the single-instance callback run inside Tauri's event dispatch, which holds the lock that `WebviewWindowBuilder::build` needs. On a cold launch from `txt://new`, the app hung with no window. Go through `handle_urls_later`.
- **Files handed to txt arrive through the deep-link plugin, not `RunEvent::Opened`.** The plugin takes over macOS's open callbacks, so `Opened` never fires; it also reports each file twice, hence the 1 s repeat filter in `handle_urls_later`. On a cold launch the URL is only in `deep_link().get_current()`. txt is registered for .txt/.md as **Alternate** (`fileAssociations` rank), so it never becomes the default app.
- **"No window" after a reinstall is usually the Documents prompt.** Every thread that reads the notes folder blocks in `opendir` until it's answered; `sample <pid>` shows it. Don't debug the code until that's ruled out.
- **⌘\ is the editor's "clear formatting"** (as in Margin). Don't bind a menu command to it; the editor wins.
- **Menu commands use `emit_to(label)`, never `emit`.** `emit` reaches every window, so ⌘W closed a tab in every window.
- **File commands are `async`.** Tauri runs plain commands on the main thread, and the first read of `~/Documents` waits for the macOS privacy prompt, which froze every window until it was answered.
- **Two bundles registered for `txt://`.** LaunchServices learns about the build folder's `txt.app` too, and can route links there. Unregister it after every build (the `-u` line above).
- **Live reload** polls file identity, timestamps and index.json once per second. The watcher compares revisions by note id. Only clean tabs reload. Recheck the revision and pending work after every async read.
- **The app and txt-mcp share index.lock.** Store::index() holds the lock across lookup, revision check and atomic replacement. Use the locked helpers inside a transaction. Re-entering a public Store method can deadlock. The metadata cache only speeds up lookup. Always verify the target file and use its revision for writes.
- **Tab close, replacement, Trash, Quit and updater restarts** must preserve unsaved work. A resolved flush can still have pending edits. Check hasEdits before removing any tab, including after asynchronous operations.
- **`txt-mcp --http PORT` is one process for every session** (streamable HTTP at `127.0.0.1:PORT/mcp`, loopback only; rmcp answers a non-loopback `Host` with 403). Sessions share one `Store` and one `Index` through `TxtMcp::shared`, so a handler must never hold anything about its client. `search_notes` runs in `spawn_blocking` because its embedding call can wait 30 s. No orphan watchdog in either mode: under launchd the parent pid is 1.
- `txt-mcp resolve <id>` prints `{id,title,path}` or exits 2; Margin's link chips call it. Keep its output stable.
- **`txt-mcp` has no delete or replace tool, on purpose.** `append_note` saves with the `revision` it read, so a simultaneous edit in txt is refused rather than overwritten.
- **`scripts/build-mcp.sh` stages a placeholder first.** `txt-mcp` is in the app's own crate, and tauri-build won't compile that crate until `binaries/txt-mcp-<triple>` exists.
- The installed `/Applications/txt.app/Contents/MacOS/txt-mcp` is a live MCP registration: reinstalling the app replaces it, and deleting the app breaks it.
- Each rebuild is ad-hoc signed with a new signature, so macOS may ask about Documents again after a reinstall.
