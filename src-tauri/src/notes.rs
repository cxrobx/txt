//! Notes are plain files in one folder. A `.md` note carries its id and title in
//! a small front-matter block; a `.txt` note is never rewritten into Markdown, so
//! its id and title live in the app's index file instead. Ids are stable across
//! title changes, which is what `txt://note/<id>` links rely on.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use tempfile::NamedTempFile;

#[derive(Default, Serialize, Deserialize)]
struct Index {
    /// Keyed by file name. Only notes that cannot hold their own id are here.
    #[serde(default)]
    files: HashMap<String, Entry>,
}

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
struct Entry {
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title_source: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct NoteMeta {
    pub id: String,
    pub file: String,
    pub path: String,
    pub kind: String,
    pub title: String,
    /// "manual" (typed or named by you), "auto" (written by the model), or
    /// "derived" (the first line, until something better exists).
    pub title_source: String,
    pub modified: u64,
    /// Content and title, independent of the display timestamp's resolution.
    pub revision: String,
    pub preview: String,
}

#[derive(Serialize)]
pub struct NoteDoc {
    #[serde(flatten)]
    pub meta: NoteMeta,
    pub body: String,
}

#[derive(Serialize)]
pub struct KeywordHit {
    #[serde(flatten)]
    pub note: NoteMeta,
    /// The text around the first match, so you can see why it matched.
    pub snippet: String,
}

pub struct Store {
    pub dir: PathBuf,
    index_path: PathBuf,
    pub library: crate::library::Library,
    history_failed: AtomicBool,
    cache: Mutex<HashMap<String, Cached>>,
}

struct Cached {
    stamp: Stamp,
    entry: Option<Entry>,
    meta: NoteMeta,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Stamp(u64, u64, i64, i64, i64, i64);

fn stamp(path: &Path) -> Option<Stamp> {
    let m = path.symlink_metadata().ok()?;
    m.is_file().then(|| Stamp(m.ino(), m.len(), m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()))
}

// Keep the *same* lock file across atomic replacements of index.json. Each
// operation takes it once, including the read/check/write of a note. A separate
// open file description per operation also serializes threads in one process.
struct LockedIndex {
    _lock: fs::File,
    index: Index,
}

struct FrontMatter {
    id: Option<String>,
    title: Option<String>,
    auto_title: bool,
    /// Keys this app doesn't own, kept verbatim so a save never drops them.
    other: Vec<String>,
}

const KINDS: [&str; 2] = ["md", "txt"];

impl Store {
    pub fn new(dir: PathBuf, support: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::create_dir_all(&support);
        let index_path = support.join("index.json");
        Store { dir, index_path, history_failed: AtomicBool::new(false), library: crate::library::Library::new(&support), cache: Mutex::default() }
    }

    fn index(&self) -> Result<LockedIndex, String> {
        let lock = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .open(self.index_path.with_extension("lock")).map_err(|e| format!("Cannot open note lock: {e}"))?;
        lock.lock().map_err(|e| format!("Cannot lock notes: {e}"))?;
        let index = match fs::read(&self.index_path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("Cannot parse index.json: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Index::default(),
            Err(e) => return Err(format!("Cannot read index.json: {e}")),
        };
        Ok(LockedIndex { _lock: lock, index })
    }

    fn save_index(&self, index: &Index) -> Result<(), String> {
        let json = serde_json::to_string_pretty(index).map_err(|e| e.to_string())?;
        write_atomic(&self.index_path, &json).map_err(|e| format!("Cannot save index.json: {e}"))
    }

    pub fn list(&self) -> Result<Vec<NoteMeta>, String> {
        self.catalog(&mut self.index()?.index)
    }

    // A list or save should not read and hash the entire scratchpad. Keep
    // metadata only, keyed by the file identity and its sidecar entry. Reads
    // and writes always reopen the actual target and check its contents.
    fn catalog(&self, index: &mut Index) -> Result<Vec<NoteMeta>, String> {
        let stamps = self.stamps().map_err(|e| format!("Cannot read notes folder: {e}"))?;
        let mut cache = self.cache.lock().unwrap();
        cache.retain(|file, _| stamps.contains_key(file));
        let mut dirty = false;
        let mut out = Vec::with_capacity(stamps.len());
        for (file, stamp) in stamps {
            if let Some(c) = cache.get(&file) {
                if c.stamp == stamp && c.entry.as_ref() == index.files.get(&file) {
                    out.push(c.meta.clone());
                    continue;
                }
            }
            if let Some((meta, _)) = self.meta_for(&self.dir.join(&file), index, &mut dirty) {
                let entry = index.files.get(&file).cloned();
                cache.insert(file, Cached { stamp, entry, meta: meta.clone() });
                out.push(meta);
            }
        }
        if dirty {
            self.save_index(index)?;
        }
        out.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.file.cmp(&b.file)));
        Ok(out)
    }

    /// Reads one file and works out its id and title. Returns the body with any
    /// front matter removed.
    fn meta_for(&self, path: &Path, index: &mut Index, dirty: &mut bool) -> Option<(NoteMeta, String)> {
        let file = path.file_name()?.to_str()?.to_string();
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if file.starts_with('.') || !KINDS.contains(&ext.as_str()) || !path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let raw = fs::read_to_string(path).ok()?;
        let modified = mtime(path);
        Some(Self::parse(path, index, dirty, &file, &ext, &raw, modified))
    }

    fn parse(path: &Path, index: &mut Index, dirty: &mut bool, file: &str, ext: &str, raw: &str, modified: u64) -> (NoteMeta, String) {
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        let (fm, body) = if ext == "md" { split_front_matter(raw) } else { (None, raw) };
        let entry = index.files.get(file).cloned();

        let id = fm
            .as_ref()
            .and_then(|f| f.id.clone())
            .or_else(|| untitled_uuid(&stem))
            .or_else(|| entry.as_ref().map(|e| e.id.clone()))
            .unwrap_or_else(|| {
                let id = uuid::Uuid::new_v4().to_string();
                index.files.insert(file.into(), Entry { id: id.clone(), ..Default::default() });
                *dirty = true;
                id
            });

        let (title, title_source) = if let Some(t) = fm.as_ref().and_then(|f| f.title.clone()).filter(|t| !t.is_empty()) {
            let auto = fm.as_ref().map(|f| f.auto_title).unwrap_or(false);
            (t, if auto { "auto" } else { "manual" }.to_string())
        } else if let Some(t) = entry.as_ref().and_then(|e| e.title.clone()).filter(|t| !t.is_empty()) {
            (t, entry.as_ref().and_then(|e| e.title_source.clone()).unwrap_or_else(|| "manual".into()))
        } else if untitled_uuid(&stem).is_none() && !stem.starts_with("Untitled") {
            // `txt my plan` named the file; that name is the title.
            (stem.clone(), "manual".to_string())
        } else {
            (first_line_title(body), "derived".to_string())
        };

        let preview = preview(body, title_source == "derived");
        let meta = NoteMeta {
            id,
            file: file.into(),
            path: path.to_string_lossy().into_owned(),
            kind: ext.into(),
            revision: format!("{:x}", Sha256::new().chain_update(raw).chain_update([0]).chain_update(&title_source).chain_update([0]).chain_update(&title).finalize()),
            title,
            title_source,
            modified,
            // A derived title is the first line; don't repeat it underneath.
            preview,
        };
        (meta, body.to_string())
    }

    pub fn index_stamp(&self) -> Option<Stamp> {
        stamp(&self.index_path)
    }

    /// File identities and timestamps without reading the note contents.
    pub fn stamps(&self) -> std::io::Result<HashMap<String, Stamp>> {
        Ok(fs::read_dir(&self.dir)?
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                let file = path.file_name()?.to_str()?.to_string();
                let ext = path.extension()?.to_str()?.to_ascii_lowercase();
                if file.starts_with('.') || !KINDS.contains(&ext.as_str()) { return None; }
                Some((file, stamp(&path)?))
            })
            .collect())
    }

    /// Every note with its body (front matter removed).
    pub fn all(&self) -> Result<Vec<(NoteMeta, String)>, String> {
        let mut locked = self.index()?;
        let index = &mut locked.index;
        let mut dirty = false;
        let entries = fs::read_dir(&self.dir).map_err(|e| format!("Cannot read notes folder: {e}"))?;
        let mut out: Vec<_> = entries.flatten().filter_map(|e| self.meta_for(&e.path(), index, &mut dirty)).collect();
        if dirty {
            self.save_index(index)?;
        }
        out.sort_by(|a, b| b.0.modified.cmp(&a.0.modified));
        Ok(out)
    }

    pub fn keyword_search(&self, query: &str, limit: usize) -> Result<Vec<KeywordHit>, String> {
        crate::search::Query::parse(query)?.search(self, limit)
    }

    pub fn history_unavailable(&self) -> bool {
        self.history_failed.load(Ordering::Relaxed)
    }

    fn history_error(&self, error: String) {
        if !self.history_failed.swap(true, Ordering::Relaxed) {
            eprintln!("txt: version history unavailable: {error}");
        }
    }

    // Sidecar failures must not prevent edits to plain files or hide changes
    // from the watcher. Keep the revision checks on file writes independent.
    fn before_change(&self, meta: &NoteMeta, body: &str) {
        if let Err(error) = self.library.remember(meta, body) {
            self.history_error(error);
        }
    }

    pub fn observe(&self, previous: &HashMap<String, String>) -> Result<HashMap<String, String>, String> {
        let notes = self.list()?;
        let mut fresh = HashMap::new();
        let mut duplicate = HashSet::new();
        for note in &notes {
            if fresh.insert(note.id.clone(), note.revision.clone()).is_some() {
                duplicate.insert(&note.id);
            }
        }
        for id in &duplicate { fresh.remove(*id); }
        // On launch or after a failure, compare against one query of the
        // stored revisions. Avoid re-reading unchanged bodies for history.
        let retry = self.history_failed.swap(false, Ordering::Relaxed);
        let latest;
        let known = if previous.is_empty() || retry {
            match self.library.latest() {
                Ok(map) => { latest = map; &latest }
                Err(e) => { self.history_error(e); return Ok(fresh); }
            }
        } else { previous };
        let changed: Vec<_> = notes.iter().filter(|n| !duplicate.contains(&n.id)
            && known.get(&n.id) != Some(&n.revision)).collect();
        // Bound lock hold time and WAL commits. Recheck each target under
        // the store lock so an intervening MCP save cannot reorder history.
        for batch in changed.chunks(32) {
            let mut locked = self.index()?;
            let docs: Vec<_> = batch.iter().filter_map(|note| {
                let mut dirty = false;
                let doc = self.meta_for(Path::new(&note.path), &mut locked.index, &mut dirty)?;
                (!dirty && doc.0.id == note.id && doc.0.revision == note.revision).then_some(doc)
            }).collect();
            if !docs.is_empty() {
                if let Err(error) = self.library.remember_batch(docs.iter().map(|(m,b)| (m,b.as_str()))) {
                    self.history_error(error);
                    break;
                }
            }
        }
        Ok(fresh)
    }

    pub fn restore(&self, id: &str, number: i64, expected: &str) -> Result<NoteDoc, String> {
        let old = self.library.snapshot(id, number)?;
        let title = if old.source == "derived" { String::new() } else { old.title };
        let meta = self.write(id, Some(&old.body), Some(title), expected, old.source == "auto")?;
        Ok(NoteDoc { meta, body: old.body })
    }

    fn find(&self, index: &mut Index, id: &str) -> Result<NoteDoc, String> {
        let mut matches = self.catalog(index)?.into_iter().filter(|m| m.id == id);
        let target = matches.next().ok_or_else(|| format!("No readable note with id {id}"))?;
        if matches.next().is_some() {
            return Err(format!("Multiple files have note id {id}. Resolve the duplicate before editing."));
        }
        let mut dirty = false;
        let (meta, body) = self.meta_for(Path::new(&target.path), index, &mut dirty).ok_or("Cannot read note")?;
        if meta.id != id || dirty {
            return Err("The file was replaced. Please reopen the note.".into());
        }
        Ok(NoteDoc { meta, body })
    }

    pub fn read(&self, id: &str) -> Result<NoteDoc, String> {
        self.find(&mut self.index()?.index, id)
    }

    /// None keeps the current title. An empty title clears it.
    pub fn save(&self, id: &str, body: &str, title: Option<String>, expected: &str) -> Result<NoteMeta, String> {
        self.write(id, Some(body), title, expected, false)
    }

    pub fn set_auto_title(&self, id: &str, title: &str, expected: &str) -> Result<NoteMeta, String> {
        self.write(id, None, Some(title.into()), expected, true)
    }

    fn write(&self, id: &str, body: Option<&str>, title: Option<String>, expected: &str, auto: bool) -> Result<NoteMeta, String> {
        let mut locked = self.index()?;
        let index = &mut locked.index;
        let doc = self.find(index, id)?;
        let meta = doc.meta;
        if meta.revision != expected {
            return Err("conflict: the note changed on disk since it was opened".into());
        }
        if body.is_none() && meta.title_source == "manual" {
            return Err("the note has a title of its own".into());
        }
        self.before_change(&meta, &doc.body);
        let path = Path::new(&meta.path);
        let body = body.unwrap_or(&doc.body);
        let title = title.map(|t| t.trim().to_string());
        let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let parse = |index: &mut Index, text: &str| Self::parse(path, index, &mut false, &meta.file, &meta.kind, text, mtime(path)).0;
        if parse(index, &raw).revision != expected {
            return Err("conflict: the file changed during save".into());
        }
        let mut title_changed = false;
        let contents = if meta.kind == "md" {
            let (fm, _) = split_front_matter(&raw);
            let mut fm = fm.unwrap_or(FrontMatter { id: None, title: None, auto_title: false, other: vec![] });
            fm.id = Some(id.to_string());
            if let Some(t) = title {
                fm.auto_title = auto && !t.is_empty();
                fm.title = (!t.is_empty()).then_some(t);
            }
            join_front_matter(&fm, body)
        } else {
            if let Some(t) = title {
                let entry = index.files.entry(meta.file.clone()).or_insert_with(|| Entry { id: id.to_string(), ..Default::default() });
                entry.title_source = (!t.is_empty()).then(|| if auto { "auto".into() } else { "manual".into() });
                entry.title = (!t.is_empty()).then_some(t);
                title_changed = true;
            }
            body.to_string()
        };
        let replacement = (contents != raw).then(|| staged(path, &contents)).transpose().map_err(|e| e.to_string())?;
        if title_changed {
            if fs::read(path).map_err(|e| e.to_string())? != raw.as_bytes() {
                return Err("conflict: the file changed during save".into());
            }
            self.save_index(index)?;
        }
        if let Some(tmp) = replacement {
            // Other editors do not participate in our lock.
            if fs::read(path).map_err(|e| e.to_string())? != raw.as_bytes() {
                return Err("conflict: the file changed during save".into());
            }
            tmp.persist(path).map_err(|e| e.to_string())?;
        }
        // Return the revision we actually wrote, even if another editor
        // immediately replaces this file.
        Ok(parse(index, &contents))
    }

    /// Publish the first body and title together. Recovery copies retain the
    /// original format, including plain text without front matter.
    pub fn create(&self, name: Option<String>, body: &str, kind: &str) -> Result<NoteDoc, String> {
        if !KINDS.contains(&kind) {
            return Err("Unsupported note type".into());
        }
        let mut locked = self.index()?;
        let id = uuid::Uuid::new_v4().to_string();
        let title = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let stem = title.as_deref().map(sanitize).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Untitled-{}", id.to_uppercase()));
        let fm = FrontMatter { id: Some(id.clone()), title, auto_title: false, other: vec![] };
        let contents = if kind == "md" { join_front_matter(&fm, body) } else { body.to_string() };
        for n in 1.. {
            let file = if n == 1 { format!("{stem}.{kind}") } else { format!("{stem} {n}.{kind}") };
            let path = self.dir.join(&file);
            if path.symlink_metadata().is_ok() || (kind == "txt" && locked.index.files.contains_key(&file)) {
                continue;
            }
            let tmp = staged(&path, &contents).map_err(|e| e.to_string())?;
            if kind == "txt" {
                locked.index.files.insert(file.clone(), Entry { id: id.clone(), title: fm.title.clone(), title_source: None });
                self.save_index(&locked.index)?;
            }
            match tmp.persist_noclobber(&path) {
                Ok(_) => {
                    let (meta, body) = Self::parse(&path, &mut locked.index, &mut false, &file, kind, &contents, mtime(&path));
                    return Ok(NoteDoc { meta, body });
                }
                Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        unreachable!()
    }

    /// Moves the file to the macOS Trash, where Finder can put it back.
    pub fn trash(&self, id: &str, expected: &str) -> Result<(), String> {
        let trash = dirs::home_dir().ok_or("No home folder")?.join(".Trash");
        self.trash_into(id, expected, &trash)
    }

    fn trash_into(&self, id: &str, expected: &str, trash: &Path) -> Result<(), String> {
        let mut locked = self.index()?;
        let doc = self.find(&mut locked.index, id)?;
        if doc.meta.revision != expected {
            return Err("conflict: the file changed before it could be moved to Trash".into());
        }
        self.before_change(&doc.meta, &doc.body);
        let path = PathBuf::from(doc.meta.path);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut dest = trash.join(&name);
        let mut n = 2;
        while dest.symlink_metadata().is_ok() {
            dest = trash.join(format!("{n} {name}"));
            n += 1;
        }
        fs::rename(path, &dest).map_err(|e| e.to_string())
    }
}

fn mtime(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn staged(path: &Path, contents: &str) -> std::io::Result<NamedTempFile> {
    let mut tmp = NamedTempFile::new_in(path.parent().unwrap())?;
    if let Ok(meta) = path.metadata() {
        tmp.as_file().set_permissions(meta.permissions())?;
    }
    tmp.write_all(contents.as_bytes())?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

pub(crate) fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    staged(path, contents)?.persist(path)?;
    Ok(())
}

/// The id inside TextEdit-era names like `Untitled-01C8BB7D-….txt`.
fn untitled_uuid(stem: &str) -> Option<String> {
    let rest = stem.strip_prefix("Untitled-")?;
    uuid::Uuid::parse_str(rest).ok().map(|u| u.to_string())
}

fn sanitize(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | ':' | '\\'))
        .collect::<String>()
        .trim()
        .trim_start_matches('.')
        .chars()
        .take(120)
        .scan(0, |bytes, c| {
            *bytes += c.len_utf8();
            (*bytes <= 225).then_some(c)
        })
        .collect()
}

fn clean_line(line: &str) -> String {
    let mut s = line.trim();
    for prefix in ["#", "-", "*", "+", ">", "[ ]", "[x]", "[X]"] {
        while let Some(rest) = s.strip_prefix(prefix) {
            s = rest.trim_start();
        }
    }
    s.replace("**", "").replace("__", "").replace('`', "")
}

fn first_line_title(body: &str) -> String {
    let line = body.lines().map(clean_line).find(|l| !l.is_empty()).unwrap_or_default();
    if line.is_empty() {
        return "Untitled".into();
    }
    truncate(&line, 60)
}

fn preview(body: &str, skip_first: bool) -> String {
    let text = body.lines().map(clean_line).filter(|l| !l.is_empty()).skip(skip_first as usize).collect::<Vec<_>>().join(" · ");
    truncate(&text, 140)
}

/// ~140 characters of `body` around byte offset `at`, on one line. `at` comes
/// from the lowercased text, which can differ in length, so it is clamped.
pub(crate) fn around(body: &str, at: usize) -> String {
    let at = at.min(body.len());
    let start = body[..body.floor_char_boundary(at)].char_indices().rev().nth(50).map(|(i, _)| i).unwrap_or(0);
    let flat = body[start..].split_whitespace().collect::<Vec<_>>().join(" ");
    let text = truncate(&flat, 140);
    if start > 0 { format!("…{text}") } else { text }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max).collect::<String>().trim_end())
    }
}

fn split_front_matter(raw: &str) -> (Option<FrontMatter>, &str) {
    let Some(rest) = raw.strip_prefix("---\n").or_else(|| raw.strip_prefix("---\r\n")) else { return (None, raw) };
    let mut end = 0;
    let Some(delimiter) = rest.split_inclusive('\n').find(|line| {
        if line.trim_end() == "---" { return true; }
        end += line.len();
        false
    }) else { return (None, raw) };
    let block = &rest[..end];
    let after = &rest[end + delimiter.len()..];
    let body = after.strip_prefix('\n').or_else(|| after.strip_prefix("\r\n")).unwrap_or(after);
    let mut fm = FrontMatter { id: None, title: None, auto_title: false, other: vec![] };
    for line in block.lines() {
        match line.split_once(':') {
            Some(("id", v)) => fm.id = Some(unquote(v)),
            Some(("title", v)) => fm.title = Some(unquote(v)),
            Some(("auto_title", v)) => fm.auto_title = v.trim() == "true",
            _ => fm.other.push(line.to_string()),
        }
    }
    (Some(fm), body)
}

fn join_front_matter(fm: &FrontMatter, body: &str) -> String {
    let mut out = String::from("---\n");
    if let Some(id) = &fm.id {
        out.push_str(&format!("id: {id}\n"));
    }
    if let Some(title) = &fm.title {
        out.push_str(&format!("title: {}\n", quote(title)));
        if fm.auto_title {
            out.push_str("auto_title: true\n");
        }
    }
    for line in &fm.other {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("---\n\n");
    out.push_str(body);
    out
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.starts_with('"') {
        serde_json::from_str(v).unwrap_or_else(|_| v.trim_matches('"').to_string())
    } else {
        v.trim_matches('\'').to_string()
    }
}

/// YAML reads a JSON string as a double-quoted scalar, so quote only when a
/// plain value would be misread.
fn quote(v: &str) -> String {
    let plain = !v.is_empty()
        && !v.contains(char::is_control)
        && !v.contains(": ")
        && !v.contains(" #")
        && !v.starts_with(|c: char| "!&*-?[]{}|>@`\"'%,#".contains(c) || c.is_whitespace())
        && !v.ends_with(':')
        && !["true", "false", "null", "yes", "no"].contains(&v.to_ascii_lowercase().as_str());
    if plain { v.to_string() } else { serde_json::to_string(v).unwrap() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (Store, PathBuf) {
        let root = std::env::temp_dir().join(format!("txt-test-{}", uuid::Uuid::new_v4()));
        let s = Store::new(root.join("notes"), root.join("support"));
        (s, root)
    }

    #[test]
    fn untitled_txt_keeps_its_uuid_and_bytes() {
        let (s, root) = store();
        let id = "01c8bb7d-6901-474b-9fc6-de05756b13ae";
        let path = s.dir.join("Untitled-01C8BB7D-6901-474B-9FC6-DE05756B13AE.txt");
        fs::write(&path, "call *mom* back\n# not a heading").unwrap();
        let note = s.read(id).unwrap();
        assert_eq!(note.meta.kind, "txt");
        assert_eq!(note.meta.title, "call *mom* back");
        s.save(id, "call *mom* back\n# not a heading\nmore", Some("Mom".into()), &note.meta.revision).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "call *mom* back\n# not a heading\nmore");
        assert_eq!(s.read(id).unwrap().meta.title, "Mom");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn named_txt_gets_a_stable_id_and_its_name_as_title() {
        let (s, root) = store();
        fs::write(s.dir.join("groceries.txt"), "eggs").unwrap();
        let first = s.list().unwrap();
        let again = s.list().unwrap();
        assert_eq!(first[0].id, again[0].id);
        assert_eq!(first[0].title, "groceries");
        assert_eq!(first[0].title_source, "manual");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn md_round_trips_front_matter_and_unknown_keys() {
        let (s, root) = store();
        let doc = s.create(Some("Plan: Q4".into()), "", "md").unwrap();
        assert_eq!(doc.meta.title, "Plan: Q4");
        assert_eq!(doc.body, "");
        let path = PathBuf::from(&doc.meta.path);
        let raw = fs::read_to_string(&path).unwrap().replace("---\n\n", "tags: [a]\n---\n\n");
        fs::write(&path, raw).unwrap();
        s.save(&doc.meta.id, "# Hello\n\nworld", None, &s.read(&doc.meta.id).unwrap().meta.revision).unwrap();
        let raw = fs::read_to_string(&path).unwrap();
        assert!(raw.contains("title: \"Plan: Q4\"") && raw.contains("tags: [a]"), "{raw}");
        let read = s.read(&doc.meta.id).unwrap();
        assert_eq!(read.body, "# Hello\n\nworld");
        s.save(&doc.meta.id, "# Hello", Some("New title".into()), &read.meta.revision).unwrap();
        let meta = s.read(&doc.meta.id).unwrap().meta;
        assert_eq!((meta.title.as_str(), meta.title_source.as_str()), ("New title", "manual"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn untitled_md_derives_title_from_first_line() {
        let (s, root) = store();
        let doc = s.create(None, "", "md").unwrap();
        assert_eq!(doc.meta.title, "Untitled");
        let meta = s.save(&doc.meta.id, "- [ ] **buy** milk\nand bread", None, &doc.meta.revision).unwrap();
        assert_eq!((meta.title.as_str(), meta.title_source.as_str()), ("buy milk", "derived"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keyword_search_reads_the_whole_body() {
        let (s, root) = store();
        fs::write(s.dir.join("a.txt"), format!("first line\n{}\nthe Zebra crossing", "filler ".repeat(100))).unwrap();
        fs::write(s.dir.join("zebra notes.txt"), "nothing").unwrap();
        let hits = s.keyword_search("zebra", 10).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(s.read(&hits[0].note.id).unwrap().meta.title, "zebra notes", "title hits rank first");
        assert!(hits[1].snippet.contains("Zebra crossing"), "{}", hits[1].snippet);
        assert!(s.keyword_search("zebra missing", 10).unwrap().is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn auto_title_never_rewrites_text_or_beats_a_manual_title() {
        let (s, root) = store();
        let path = s.dir.join("Untitled-01C8BB7D-6901-474B-9FC6-DE05756B13AE.txt");
        fs::write(&path, "  raw *text*\n").unwrap();
        let id = "01c8bb7d-6901-474b-9fc6-de05756b13ae";
        let before = s.read(id).unwrap().meta;
        let meta = s.set_auto_title(id, "Raw Text Note", &before.revision).unwrap();
        assert_eq!((meta.title.as_str(), meta.title_source.as_str()), ("Raw Text Note", "auto"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "  raw *text*\n");
        assert!(s.set_auto_title(id, "x", "stale").unwrap_err().starts_with("conflict"));

        let doc = s.create(Some("Mine".into()), "", "md").unwrap();
        assert!(s.set_auto_title(&doc.meta.id, "Theirs", &doc.meta.revision).is_err());
        let md = s.create(None, "", "md").unwrap();
        let saved = s.save(&md.meta.id, "# body\n\ntext", None, &md.meta.revision).unwrap();
        let meta = s.set_auto_title(&md.meta.id, "Body Text", &saved.revision).unwrap();
        assert_eq!(meta.title_source, "auto");
        assert_eq!(s.read(&md.meta.id).unwrap().body, "# body\n\ntext");
        // A title typed against the pre-title file conflicts; App.jsx sees the
        // text is unchanged and saves again, and the typed title wins.
        assert!(s.save(&md.meta.id, "# body\n\ntext", Some("Mine".into()), &saved.revision).is_err());
        let now = s.read(&md.meta.id).unwrap().meta.revision;
        let meta = s.save(&md.meta.id, "# body\n\ntext", Some("Mine".into()), &now).unwrap();
        assert_eq!((meta.title.as_str(), meta.title_source.as_str()), ("Mine", "manual"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn two_processes_never_drop_each_others_index_entries() {
        let (a, root) = store();
        let b = Store::new(a.dir.clone(), root.join("support"));
        fs::write(a.dir.join("one.txt"), "first").unwrap();
        let one = a.list().unwrap()[0].id.clone();
        fs::write(a.dir.join("two.txt"), "second").unwrap();
        let ids: Vec<String> = b.list().unwrap().into_iter().map(|n| n.id).collect();
        assert!(ids.contains(&one), "b re-read a's entry instead of minting a new id");
        let two = ids.into_iter().find(|i| *i != one).unwrap();
        b.save(&two, "second", Some("Two".into()), &b.read(&two).unwrap().meta.revision).unwrap();
        assert_eq!(a.read(&two).unwrap().meta.title, "Two");
        assert_eq!(a.read(&one).unwrap().meta.id, one);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stamps_see_note_files_only() {
        let (s, root) = store();
        fs::write(s.dir.join("a.txt"), "x").unwrap();
        fs::write(s.dir.join(".a.txt.tmp"), "x").unwrap();
        fs::write(s.dir.join("pic.png"), "x").unwrap();
        assert_eq!(s.stamps().unwrap().keys().collect::<Vec<_>>(), vec!["a.txt"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_save_is_refused() {
        let (s, root) = store();
        let doc = s.create(None, "", "md").unwrap();
        assert!(s.save(&doc.meta.id, "x", None, "stale").unwrap_err().starts_with("conflict"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn concurrent_writers_cannot_both_commit_the_same_revision() {
        use std::sync::{Arc, Barrier};
        let (s, root) = store();
        let note = s.create(None, "base", "md").unwrap();
        let barrier = Arc::new(Barrier::new(8));
        let writers: Vec<_> = (0..8).map(|i| {
            let store = Store::new(s.dir.clone(), root.join("support"));
            let before = note.meta.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                store.save(&before.id, &format!("writer {i}"), None, &before.revision)
            })
        }).collect();
        let results: Vec<_> = writers.into_iter().map(|w| w.join().unwrap()).collect();
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(results.iter().filter_map(|r| r.as_ref().err()).all(|e| e.starts_with("conflict")));
        let winner = results.into_iter().flatten().next().unwrap();
        assert_eq!(s.read(&note.meta.id).unwrap().meta.revision, winner.revision);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn simultaneous_creates_have_distinct_paths_and_persist_the_first_body() {
        let (s, root) = store();
        let writers: Vec<_> = (0..5).map(|i| {
            let store = Store::new(s.dir.clone(), root.join("support"));
            std::thread::spawn(move || store.create(Some("Meeting".into()), &format!("draft {i}"), "md").unwrap())
        }).collect();
        for w in writers {
            let doc = w.join().unwrap();
            assert_eq!(s.read(&doc.meta.id).unwrap().body, doc.body);
        }
        assert_eq!(s.list().unwrap().len(), 5);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn same_timestamp_and_size_do_not_bypass_conflicts() {
        let (s, root) = store();
        let doc = s.create(Some("Test".into()), "first", "txt").unwrap();
        let file = fs::File::options().write(true).open(&doc.meta.path).unwrap();
        let time = file.metadata().unwrap().modified().unwrap();
        fs::write(&doc.meta.path, "other").unwrap();
        file.set_modified(time).unwrap();
        assert_eq!(mtime(Path::new(&doc.meta.path)), doc.meta.modified);
        assert!(s.save(&doc.meta.id, "mine", None, &doc.meta.revision).unwrap_err().starts_with("conflict"));
        assert_eq!(fs::read_to_string(&doc.meta.path).unwrap(), "other");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unreadable_index_is_not_overwritten_or_reported_as_a_success() {
        let (s, root) = store();
        fs::write(s.dir.join("file.txt"), "unchanged").unwrap();
        fs::write(&s.index_path, "bad json").unwrap();
        assert!(s.list().unwrap_err().contains("index.json"));
        assert_eq!(fs::read_to_string(&s.index_path).unwrap(), "bad json");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn preserves_uppercase_markdown_and_crlf_metadata() {
        let (s, root) = store();
        let path = s.dir.join("note.MD");
        fs::write(&path, "---\r\nid: sample\r\ntags: [a]\r\n---\r\n\r\nSome text").unwrap();
        let doc = s.read("sample").unwrap();
        assert_eq!(doc.body, "Some text");
        s.save("sample", "new", Some("multi\nline".into()), &doc.meta.revision).unwrap();
        assert_eq!(s.read("sample").unwrap().body, "new");
        assert!(fs::read_to_string(&path).unwrap().contains("tags: [a]"));
        assert!(split_front_matter("---\ntext\n---more").0.is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn plain_copy_preserves_bytes_and_title_only_saves_leave_the_file_alone() {
        let (s, root) = store();
        let raw = "---\r\n*plain*\r\n";
        let doc = s.create(Some("💡".repeat(110)), raw, "txt").unwrap();
        let before = fs::metadata(&doc.meta.path).unwrap();
        let meta = s.save(&doc.meta.id, raw, Some("Name".into()), &doc.meta.revision).unwrap();
        assert_ne!(doc.meta.revision, meta.revision);
        assert_eq!(fs::metadata(&doc.meta.path).unwrap().ino(), before.ino());
        assert_eq!(fs::read_to_string(&doc.meta.path).unwrap(), raw);
        assert_eq!(s.read(&doc.meta.id).unwrap().meta.title, "Name");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exact_title_beats_prefix_and_duplicate_ids_cannot_redirect_a_save() {
        let (s, root) = store();
        let a = s.create(Some("Project".into()), "a", "md").unwrap();
        s.create(Some("Project notes".into()), "b", "md").unwrap();
        assert_eq!(s.keyword_search("project", 1).unwrap()[0].note.id, a.meta.id);
        fs::copy(&a.meta.path, s.dir.join("duplicate.md")).unwrap();
        assert!(s.save(&a.meta.id, "lost", None, &a.meta.revision).unwrap_err().contains("Multiple files"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn trash_checks_the_selected_revision_and_preserves_a_same_named_file() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::new(root.path().join("notes"), root.path().join("support"));
        let path = s.dir.join("Note.txt");
        fs::write(&path, "first").unwrap();
        let selected = s.keyword_search("first", 1).unwrap().remove(0).note;
        fs::write(&path, "newer").unwrap();
        let trash = root.path().join("trash");
        fs::create_dir(&trash).unwrap();
        fs::write(trash.join("Note.txt"), "earlier trash").unwrap();
        let id = &selected.id;
        assert!(s.trash_into(id, &selected.revision, &trash).unwrap_err().starts_with("conflict"));
        let current = s.read(id).unwrap();
        assert_eq!(current.body, "newer");
        s.trash_into(id, &current.meta.revision, &trash).unwrap();
        assert!(!path.exists());
        assert_eq!(fs::read_to_string(trash.join("Note.txt")).unwrap(), "earlier trash");
        assert_eq!(fs::read_to_string(trash.join("2 Note.txt")).unwrap(), "newer");
        assert_eq!(s.library.versions(id).unwrap()[0].preview, "newer");
    }

    #[test]
    fn history_failure_does_not_break_reload_save_or_trash() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let store = Store::new(dir.join("notes"), dir.join("support"));
        let db = dir.join("support/library.db");
        fs::create_dir(&db).unwrap();
        let doc = store.create(None, "original", "md").unwrap();
        let id = &doc.meta.id;
        let first = store.observe(&HashMap::new()).unwrap();
        assert!(store.history_unavailable());
        let saved = store.save(id, "edited", None, &doc.meta.revision).unwrap();
        assert!(store.save(id, "stale", None, &doc.meta.revision).is_err());
        assert_eq!(store.read(id).unwrap().body, "edited");
        let next = store.observe(&first).unwrap();
        assert_ne!(first[id], next[id]);
        assert_eq!(next[id], saved.revision);
        store.trash_into(id, &saved.revision, dir).unwrap();
        assert!(store.read(id).is_err());
        let new = store.create(None, "body", "txt").unwrap();
        let current = store.observe(&next).unwrap();
        fs::remove_dir(db).unwrap();
        store.observe(&current).unwrap();
        assert!(!store.history_unavailable());
        let changed = store.save(&new.meta.id, "last", None, &new.meta.revision).unwrap();
        store.trash_into(&new.meta.id, &changed.revision, dir).unwrap();
        assert_eq!(store.library.versions(&new.meta.id).unwrap()[0].preview,"last");
    }

    #[test]
    fn duplicate_ids_are_skipped_until_unambiguous() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::new(root.path().join("notes"), root.path().join("support"));
        let doc = s.create(None, "original", "md").unwrap();
        let second = s.dir.join("extra.md");
        fs::write(&second, format!("---\nid: {}\n---\n\nsecond",doc.meta.id)).unwrap();
        let previous = s.observe(&HashMap::new()).unwrap();
        assert!(!previous.contains_key(&doc.meta.id));
        assert!(s.library.versions(&doc.meta.id).unwrap().is_empty());
        fs::remove_file(second).unwrap();
        s.observe(&previous).unwrap();
        s.observe(&HashMap::new()).unwrap();
        assert_eq!(s.library.versions(&doc.meta.id).unwrap().len(), 1);
    }

}
