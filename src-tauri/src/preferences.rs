//! Edit only the settings we own. Preserve custom endpoints and unknown keys.
use crate::{
    dirs,
    embed::{Config, Index},
    notes::write_atomic,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::Path, sync::Mutex};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_global_shortcut::GlobalShortcutExt;

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Editor {
    font: String,
    size: u8,
    width: u16,
    delay: u16,
    shortcut: String,
    reopen: bool,
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            font: "system".into(),
            size: 15,
            width: 720,
            delay: 600,
            shortcut: "N".into(),
            reopen: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Preferences {
    editor: Editor,
    meaning: bool,
    titles: bool,
    model: String,
    title_model: String,
    #[serde(default)]
    shortcut_error: Option<String>,
}

fn document(dir: &Path) -> Result<Value, String> {
    match std::fs::read(dir.join("config.json")) {
        Ok(bytes) => {
            serde_json::from_slice(&bytes).map_err(|e| format!("Cannot parse config.json: {e}"))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e.to_string()),
    }
}

fn read(dir: &Path) -> Result<Preferences, String> {
    let doc = document(dir)?;
    let cfg: Config = serde_json::from_value(doc.clone()).map_err(|e| e.to_string())?;
    let editor = serde_json::from_value(doc.get("editor").cloned().unwrap_or(json!({})))
        .map_err(|e| e.to_string())?;
    Ok(Preferences {
        editor,
        meaning: cfg.enabled,
        titles: cfg.titles.enabled,
        model: cfg.model,
        title_model: cfg.titles.model,
        shortcut_error: None,
    })
}

fn write(dir: &Path, prefs: &Preferences) -> Result<(), String> {
    let e = &prefs.editor;
    if !matches!(e.font.as_str(), "system" | "serif" | "mono")
        || !(12..=26).contains(&e.size)
        || !(480..=1200).contains(&e.width)
        || !(150..=5000).contains(&e.delay)
        || !matches!(e.shortcut.as_str(), "N" | "J" | "Space" | "off")
        || [
            (prefs.meaning, &prefs.model),
            (prefs.titles, &prefs.title_model),
        ]
        .iter()
        .any(|(enabled, v)| *enabled && (v.trim().is_empty() || v.len() > 200))
    {
        return Err("Check the editor settings and model names.".into());
    }
    let mut doc = document(dir)?;
    let _: Config = serde_json::from_value(doc.clone()).map_err(|e| e.to_string())?;
    doc["enabled"] = json!(prefs.meaning);
    doc["model"] = json!(prefs.model.trim());
    doc["titles"]["enabled"] = json!(prefs.titles);
    doc["titles"]["model"] = json!(prefs.title_model.trim());
    if doc["editor"].is_null() {
        doc["editor"] = json!({});
    }
    let fields = doc["editor"]
        .as_object_mut()
        .ok_or("Invalid editor settings")?;
    fields.extend(json!(e).as_object().unwrap().clone());
    write_atomic(&dir.join("config.json"), &doc.to_string()).map_err(|e| e.to_string())
}

// The configuration file may change independently of the OS registration.
#[derive(Default)]
struct ShortcutState {
    active: Option<String>,
    error: Option<String>,
}
static SHORTCUT: Mutex<ShortcutState> = Mutex::new(ShortcutState {
    active: None,
    error: None,
});
fn shortcut(key: &str) -> String {
    format!("Control+Option+Command+{key}")
}
fn register(app: &AppHandle, key: &str) -> Result<(), String> {
    if key != "off" {
        app.global_shortcut()
            .register(shortcut(key).as_str())
            .map_err(|_| format!("⌃⌥⌘{key} is unavailable. Choose another shortcut."))?;
    }
    Ok(())
}
pub fn init(app: &AppHandle) {
    if let Ok(prefs) = read(&dirs().1) {
        let key = prefs.editor.shortcut;
        if key != "off" {
            let mut state = SHORTCUT.lock().unwrap();
            match register(app, &key) {
                Ok(()) => state.active = Some(key),
                Err(e) => state.error = Some(e),
            }
        }
    }
}

#[tauri::command]
pub async fn preferences() -> Result<Preferences, String> {
    let mut prefs = read(&dirs().1)?;
    prefs.shortcut_error = SHORTCUT.lock().unwrap().error.clone();
    Ok(prefs)
}

fn apply_shortcut(
    state: &mut ShortcutState,
    key: &str,
    changed: bool,
    register: impl Fn(&str) -> Result<(), String>,
    unregister: impl Fn(&str),
    persist: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let desired = (key != "off").then_some(key);
    if desired == state.active.as_deref() {
        persist()?;
        state.error = None;
        return Ok(());
    }
    // Reserve a new key before dropping the working one. A collision at
    // startup must not prevent unrelated preferences from being saved.
    if let Some(key) = desired {
        if let Err(e) = register(key) {
            if changed {
                return Err(e);
            }
            persist()?;
            // An external config change can leave an unrelated old key
            // active even though the newly configured key is unavailable.
            if let Some(previous) = state.active.take() {
                unregister(&previous);
            }
            state.error = Some(e);
            return Ok(());
        }
    }
    if let Err(e) = persist() {
        if let Some(key) = desired {
            unregister(key);
        }
        return Err(e);
    }
    if let Some(previous) = state.active.take() {
        unregister(&previous);
    }
    state.active = desired.map(str::to_owned);
    state.error = None;
    Ok(())
}

#[tauri::command]
pub async fn save_preferences(app: AppHandle, mut prefs: Preferences) -> Result<(), String> {
    let dir = dirs().1;
    let mut state = SHORTCUT.lock().unwrap();
    let old = read(&dir)?;
    prefs.model = prefs.model.trim().to_owned();
    prefs.title_model = prefs.title_model.trim().to_owned();
    if !prefs.meaning && prefs.model.is_empty() {
        prefs.model = old.model.clone();
    }
    if !prefs.titles && prefs.title_model.is_empty() {
        prefs.title_model = old.title_model.clone();
    }
    let key = &prefs.editor.shortcut;
    apply_shortcut(
        &mut state,
        key,
        *key != old.editor.shortcut,
        |key| register(&app, key),
        |key| {
            let _ = app.global_shortcut().unregister(shortcut(key).as_str());
        },
        || write(&dir, &prefs),
    )?;
    prefs.shortcut_error = state.error.clone();
    drop(state);
    if (prefs.meaning && (!old.meaning || old.model != prefs.model))
        || (prefs.titles && (!old.titles || old.title_model != prefs.title_model))
    {
        app.state::<Index>().flush_soon();
    }
    app.emit("preferences-changed", prefs)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip_preserves_unknown_keys_and_rejects_damaged_config() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let file = dir.join("config.json");
        std::fs::write(
            &file,
            r#"{"idle_secs":17,"titles":{"url":"http://localhost:9999"},"editor":{"other":7}}"#,
        )
        .unwrap();
        let mut p = read(dir).unwrap();
        assert!(!p.editor.reopen);
        p.editor.reopen = true;
        p.editor.size = 21;
        p.meaning = false;
        p.titles = false;
        write(dir, &p).unwrap();
        let cfg = Config::load(dir);
        assert_eq!(cfg.idle_secs, 17);
        assert!(!cfg.enabled && !cfg.titles.enabled);
        assert_eq!(cfg.titles.url, "http://localhost:9999");
        assert!(read(dir).unwrap().editor.reopen);
        assert_eq!(read(dir).unwrap().editor.size, 21);
        assert_eq!(document(dir).unwrap()["editor"]["other"], 7);
        std::fs::write(&file, "{").unwrap();
        assert!(write(dir, &p).is_err());
        let cfg = Config::load(dir);
        assert!(!cfg.enabled && !cfg.titles.enabled);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{");
    }

    #[test]
    fn hidden_models_do_not_block_editor_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = read(dir.path()).unwrap();
        p.model.clear();
        p.title_model.clear();
        p.meaning = false;
        p.titles = false;
        write(dir.path(), &p).unwrap();
        p.meaning = true;
        assert!(write(dir.path(), &p).is_err());
        p.meaning = false;
        p.titles = true;
        assert!(write(dir.path(), &p).is_err());
        p.titles = false;
        p.editor.delay = 20;
        assert!(write(dir.path(), &p).is_err());
    }

    #[test]
    fn shortcut_conflicts_and_rollback_respect_actual_registration() {
        use std::cell::RefCell;
        let mut state = ShortcutState::default();
        let busy = |_: &str| Err("busy".to_owned());
        apply_shortcut(&mut state, "N", false, busy, |_| unreachable!(), || Ok(())).unwrap();
        assert_eq!(state.error.as_deref(), Some("busy"));
        assert!(
            apply_shortcut(&mut state, "J", true, busy, |_| unreachable!(), || panic!()).is_err()
        );
        state.active = Some("N".into());
        let removed = RefCell::new(Vec::new());
        let unregister = |key: &str| removed.borrow_mut().push(key.to_owned());
        assert!(apply_shortcut(
            &mut state,
            "J",
            true,
            |_| Ok(()),
            unregister,
            || Err("disk".into())
        )
        .is_err());
        assert_eq!(state.active.as_deref(), Some("N"));
        apply_shortcut(
            &mut state,
            "Space",
            false,
            |_| Ok(()),
            unregister,
            || Ok(()),
        )
        .unwrap();
        assert_eq!(state.active.as_deref(), Some("Space"));
        apply_shortcut(
            &mut state,
            "off",
            true,
            |_| unreachable!(),
            unregister,
            || Ok(()),
        )
        .unwrap();
        assert_eq!(*removed.borrow(), ["J", "N", "Space"]);
        assert!(state.active.is_none() && state.error.is_none());
        state.active = Some("N".into());
        apply_shortcut(&mut state, "J", false, busy, unregister, || Ok(())).unwrap();
        assert!(state.active.is_none());
        assert_eq!(state.error.as_deref(), Some("busy"));
        assert_eq!(removed.borrow().last().unwrap(), "N");
    }
}
