//! Only the backend knows Trash paths. The webview gets an opaque, one-use token.
use super::*;
use std::time::{Duration, Instant};

pub(super) struct Receipt {
    note: NoteMeta,
    trashed: PathBuf,
    pinned: bool,
    expires: Instant,
    inode: u64,
}

#[cfg(target_os = "macos")]
fn recycle(path: &Path) -> Result<Option<PathBuf>, String> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let url = NSURL::fileURLWithPath(&NSString::from_str(
        path.to_str().ok_or("Invalid filename")?,
    ));
    let mut result = None;
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, Some(&mut result))
        .map_err(|e| e.localizedDescription().to_string())?;
    Ok(result
        .and_then(|url| url.path())
        .map(|s| PathBuf::from(s.to_string())))
}

#[cfg(not(target_os = "macos"))]
fn recycle(_: &Path) -> Result<Option<PathBuf>, String> {
    Err("Moving notes to Trash requires macOS.".into())
}

impl Store {
    pub fn duplicate(&self, id: &str, expected: &str) -> Result<NoteDoc, String> {
        let mut locked = self.index()?;
        let doc = self.find(&mut locked.index, id)?;
        if doc.meta.revision != expected {
            return Err("conflict: note changed before duplication".into());
        }
        let meta = doc.meta;
        // Preserve custom Markdown fields without carrying over the old ID.
        let mut other = vec![];
        if meta.kind == "md" {
            let path = Path::new(&meta.path);
            let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
            let current = Self::parse(
                path,
                &mut locked.index,
                &mut false,
                &meta.file,
                &meta.kind,
                &raw,
                meta.modified,
            )
            .0;
            if current.revision != expected || current.id != id {
                return Err("conflict: note changed during duplication".into());
            }
            if let Some(fm) = split_front_matter(&raw).0 {
                other = fm.other;
            }
        }
        drop(locked);
        self.create_with_fields(
            Some(format!("{} copy", meta.title)),
            &doc.body,
            &meta.kind,
            other,
        )
    }

    pub fn rename_note(&self, id: &str, title: String, expected: &str) -> Result<NoteMeta, String> {
        if title.trim().is_empty() || title.contains(['\n', '\r']) {
            return Err("Enter a single-line title.".into());
        }
        self.write(id, None, Some(title), expected, false)
    }

    pub fn trash(&self, id: &str, expected: &str) -> Result<Option<String>, String> {
        self.move_to_trash(id, expected, recycle)
    }

    fn move_to_trash(
        &self,
        id: &str,
        expected: &str,
        mover: impl FnOnce(&Path) -> Result<Option<PathBuf>, String>,
    ) -> Result<Option<String>, String> {
        let mut locked = self.index()?;
        let doc = self.find(&mut locked.index, id)?;
        if doc.meta.revision != expected {
            return Err("conflict: the file changed before it could be moved to Trash".into());
        }
        let path = Path::new(&doc.meta.path);
        let pinned = self
            .library
            .pins()
            .unwrap_or_default()
            .iter()
            .any(|p| p == id);
        self.before_change(&doc.meta, &doc.body);
        let before = stamp(path).ok_or("The note is no longer available.")?;
        let current = self
            .meta_for(path, &mut locked.index, &mut false)
            .ok_or("Cannot read note")?
            .0;
        if current.id != id || current.revision != expected || stamp(path) != Some(before) {
            return Err("conflict: the file changed during deletion".into());
        }
        let destination = mover(path)?;
        let _ = self.library.pin(id, false);
        let Some(trashed) = destination else {
            return Ok(None);
        };
        let token = uuid::Uuid::new_v4().to_string();
        let mut receipts = self.undo.lock().unwrap();
        let now = Instant::now();
        receipts.retain(|_, r| r.expires > now);
        receipts.insert(
            token.clone(),
            Receipt {
                note: doc.meta,
                trashed,
                pinned,
                inode: before.0,
                expires: now + Duration::from_secs(300),
            },
        );
        Ok(Some(token))
    }

    pub fn undo_trash(&self, token: &str) -> Result<(String, bool), String> {
        let mut locked = self.index()?;
        let mut receipts = self.undo.lock().unwrap();
        let r = receipts
            .get(token)
            .filter(|r| r.expires > Instant::now())
            .ok_or("Undo expired. Check Trash in Finder.")?;
        let id = &r.note.id;
        let dest = self.dir.join(&r.note.file);
        if dest.symlink_metadata().is_ok()
            || self.catalog(&mut locked.index)?.iter().any(|n| &n.id == id)
        {
            return Err("A note already uses this name or ID. Nothing was overwritten.".into());
        }
        if stamp(&r.trashed).map(|s| s.0) != Some(r.inode) {
            return Err("The original file is unavailable. Check Trash in Finder.".into());
        }
        let raw = fs::read_to_string(&r.trashed).map_err(|e| e.to_string())?;
        let meta = Self::parse(
            &dest,
            &mut locked.index,
            &mut false,
            &r.note.file,
            &r.note.kind,
            &raw,
            r.note.modified,
        )
        .0;
        if meta.id != *id || meta.revision != r.note.revision {
            return Err("The trashed file changed. Check Trash in Finder.".into());
        }
        // The native move refuses a destination created even after the checks above.
        #[cfg(target_os = "macos")]
        {
            use objc2_foundation::{NSFileManager, NSString, NSURL};
            let url = |p: &Path| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
            NSFileManager::defaultManager()
                .moveItemAtURL_toURL_error(&url(&r.trashed), &url(&dest))
                .map_err(|e| e.localizedDescription().to_string())?;
        }
        #[cfg(not(target_os = "macos"))]
        {
            fs::hard_link(&r.trashed, &dest).map_err(|e| e.to_string())?;
            fs::remove_file(&r.trashed).map_err(|e| e.to_string())?;
        }
        let pinned = !r.pinned || self.library.pin(id, true).is_ok();
        let id = id.clone();
        receipts.remove(token);
        Ok((id, pinned))
    }

    pub fn export(&self, ids: &[String], folder: &Path) -> Result<usize, String> {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut locked = self.index()?;
        let mut selected = ids.iter().collect::<HashSet<_>>();
        let files = self.catalog(&mut locked.index)?;
        let out = tempfile::Builder::new()
            .prefix("TXT Notes ")
            .tempdir_in(folder)
            .map_err(|e| e.to_string())?;
        for meta in files.iter().filter(|m| ids.contains(&m.id)) {
            if !selected.remove(&meta.id) {
                return Err("Duplicate note ID. Resolve it before exporting.".into());
            }
            let path = Path::new(&meta.path);
            if stamp(path).is_none() {
                return Err("A note moved before export.".into());
            }
            let mut file =
                fs::File::create_new(out.path().join(&meta.file)).map_err(|e| e.to_string())?;
            std::io::copy(
                &mut fs::File::open(path).map_err(|e| e.to_string())?,
                &mut file,
            )
            .map_err(|e| e.to_string())?;
            file.sync_all().map_err(|e| e.to_string())?;
        }
        if !selected.is_empty() {
            return Err("A selected note is unavailable.".into());
        }
        let _ = out.keep();
        Ok(ids.len())
    }

    #[cfg(test)]
    pub(super) fn trash_into(
        &self,
        id: &str,
        expected: &str,
        trash: &Path,
    ) -> Result<String, String> {
        self.move_to_trash(id, expected, |path| {
            let name = path.file_name().unwrap().to_string_lossy();
            let mut target = trash.join(name.as_ref());
            for i in 2.. {
                if !target.exists() {
                    break;
                }
                target = trash.join(format!("{i} {name}"));
            }
            fs::rename(path, &target).map_err(|e| e.to_string())?;
            Ok(Some(target))
        })?
        .ok_or("No receipt".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_has_a_fresh_id_and_keeps_custom_fields_and_plain_bytes() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::new(root.path().join("notes"), root.path().join("support"));
        fs::write(
            s.dir.join("m.md"),
            "---\nid: original\ntitle: Test\ntags: [personal]\n---\n\nBody",
        )
        .unwrap();
        let meta = s.read("original").unwrap().meta;
        assert!(s.duplicate("original", "stale").is_err());
        let copy = s.duplicate("original", &meta.revision).unwrap();
        assert_ne!(copy.meta.id, meta.id);
        assert_eq!(copy.meta.title, "Test copy");
        assert!(fs::read_to_string(copy.meta.path)
            .unwrap()
            .contains("tags: [personal]"));
        let doc = s.create(None, "**plain**\r\n", "txt").unwrap();
        let plain = s.duplicate(&doc.meta.id, &doc.meta.revision).unwrap();
        assert_eq!(plain.meta.kind, "txt");
        assert_eq!(fs::read_to_string(plain.meta.path).unwrap(), doc.body);
    }

    #[test]
    fn undo_preserves_identity_contents_pins_history_and_collisions() {
        for kind in ["txt", "md"] {
            let root = tempfile::tempdir().unwrap();
            let trash = root.path().join("trash");
            fs::create_dir(&trash).unwrap();
            let s = Store::new(root.path().join("notes"), root.path().join("support"));
            let first = s
                .create(Some("Sample".into()), "hello\r\n**literal**", kind)
                .unwrap();
            let id = &first.meta.id;
            let meta = s
                .rename_note(id, "Renamed".into(), &first.meta.revision)
                .unwrap();
            assert_eq!(first.meta.created, meta.created);
            assert!(s
                .rename_note(id, "stale".into(), &first.meta.revision)
                .is_err());
            let bytes = fs::read(&meta.path).unwrap();
            s.library.pin(id, true).unwrap();
            let token = s.trash_into(id, &meta.revision, &trash).unwrap();
            assert!(s.library.pins().unwrap().is_empty());
            assert!(s.read(id).is_err());
            fs::write(&meta.path, "someone else's note").unwrap();
            assert!(s.undo_trash(&token).is_err());
            assert_eq!(
                fs::read_to_string(&meta.path).unwrap(),
                "someone else's note"
            );
            fs::remove_file(&meta.path).unwrap();
            if kind == "md" {
                let duplicate = s.dir.join("renamed.md");
                fs::write(&duplicate, &bytes).unwrap();
                assert!(s.undo_trash(&token).is_err());
                fs::remove_file(duplicate).unwrap();
            }
            assert_eq!(s.undo_trash(&token).unwrap(), (id.clone(), true));
            assert!(s.undo_trash(&token).is_err());
            assert_eq!(fs::read(&meta.path).unwrap(), bytes);
            assert_eq!(&s.library.pins().unwrap()[0], id);
            assert_eq!(s.read(id).unwrap().meta.title, "Renamed");
            assert_eq!(s.library.versions(id).unwrap()[0].revision, meta.revision);
        }
    }

    #[test]
    fn export_uses_fresh_folders_and_never_publishes_partial_sets() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let s = Store::new(dir.join("notes"), dir.join("support"));
        let export = dir.join("export");
        fs::create_dir(&export).unwrap();
        let a = s.create(None, "raw\r\n", "txt").unwrap().meta;
        let b = s.create(None, "**hello**", "md").unwrap().meta;
        assert!(s
            .export(&[a.id.clone(), "missing".into()], &export)
            .is_err());
        assert_eq!(fs::read_dir(&export).unwrap().count(), 0);
        for _ in 0..2 {
            assert_eq!(s.export(&[a.id.clone(), b.id.clone()], &export).unwrap(), 2);
        }
        assert_eq!(fs::read_dir(&export).unwrap().count(), 2);
        for folder in fs::read_dir(&export).unwrap() {
            let path = folder.unwrap().path();
            for n in [&a, &b] {
                assert_eq!(
                    fs::read(path.join(&n.file)).unwrap(),
                    fs::read(&n.path).unwrap()
                );
            }
        }
    }

    #[test]
    fn upgrade_preserves_legacy_index_and_window_state() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let s = Store::new(dir.join("notes"), dir.join("support"));
        fs::write(s.dir.join("Old.txt"), "original").unwrap();
        fs::write(
            &s.index_path,
            r#"{"files":{"Old.txt":{"id":"old","title":"Old title"}}}"#,
        )
        .unwrap();
        let old = s.read("old").unwrap();
        s.library.pin("old", true).unwrap();
        let session = r#"{"active":0,"tabs":[{"id":"old","status":"dirty","body":"pending"}]}"#;
        s.library
            .checkpoint("w-other", Some(session.into()), None)
            .unwrap();
        s.save("old", "new", None, &old.meta.revision).unwrap();
        drop(s);
        let s = Store::new(dir.join("notes"), dir.join("support"));
        let doc = s.read("old").unwrap();
        assert_eq!(doc.meta.title, "Old title");
        assert_eq!(doc.meta.created, old.meta.created);
        assert_eq!(s.library.pins().unwrap(), ["old"]);
        assert_eq!(s.library.versions("old").unwrap()[0].preview, "original");
        assert!(s.library.pending_elsewhere("old", "w-here"));
        assert!(!s.library.pending_elsewhere("old", "w-other"));
        assert_eq!(
            s.library.session("w-other").unwrap().as_deref(),
            Some(session)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "moves a unique temporary fixture through the actual macOS Trash"]
    fn native_round_trip() {
        let root = tempfile::tempdir().unwrap();
        let s = Store::new(root.path().join("notes"), root.path().join("support"));
        let doc = s.create(None, "TXT round trip fixture", "md").unwrap();
        let id = &doc.meta.id;
        let token = s.trash(id, &doc.meta.revision).unwrap().unwrap();
        assert!(!Path::new(&doc.meta.path).exists());
        s.undo_trash(&token).unwrap();
        assert_eq!(s.read(id).unwrap().body, doc.body);
    }
}
