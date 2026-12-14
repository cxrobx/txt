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
}
impl Default for Editor {
    fn default() -> Self {
        Self {
            font: "system".into(),
            size: 15,
            width: 720,
            delay: 600,
            shortcut: "N".into(),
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
        || [&prefs.model, &prefs.title_model]
            .iter()
            .any(|v| v.trim().is_empty() || v.len() > 200)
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

static SHORTCUT_ERROR: Mutex<Option<String>> = Mutex::new(None);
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
        *SHORTCUT_ERROR.lock().unwrap() = register(app, &prefs.editor.shortcut).err();
    }
}

#[tauri::command]
pub async fn preferences() -> Result<Preferences, String> {
    let mut prefs = read(&dirs().1)?;
    prefs.shortcut_error = SHORTCUT_ERROR.lock().unwrap().clone();
    Ok(prefs)
}

#[tauri::command]
pub async fn save_preferences(app: AppHandle, mut prefs: Preferences) -> Result<(), String> {
    let dir = dirs().1;
    let old = read(&dir)?;
    let old_key = &old.editor.shortcut;
    let key = &prefs.editor.shortcut;
    let changed = old_key != key || SHORTCUT_ERROR.lock().unwrap().is_some();
    if changed {
        register(&app, key)?;
    }
    if let Err(e) = write(&dir, &prefs) {
        if changed && key != "off" {
            let _ = app.global_shortcut().unregister(shortcut(key).as_str());
        }
        return Err(e);
    }
    if changed && old_key != key && old_key != "off" {
        let _ = app.global_shortcut().unregister(shortcut(old_key).as_str());
    }
    *SHORTCUT_ERROR.lock().unwrap() = None;
    prefs.shortcut_error = None;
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
        p.editor.size = 21;
        p.meaning = false;
        p.titles = false;
        write(dir, &p).unwrap();
        let cfg = Config::load(dir);
        assert_eq!(cfg.idle_secs, 17);
        assert!(!cfg.enabled && !cfg.titles.enabled);
        assert_eq!(cfg.titles.url, "http://localhost:9999");
        assert_eq!(read(dir).unwrap().editor.size, 21);
        assert_eq!(document(dir).unwrap()["editor"]["other"], 7);
        std::fs::write(&file, "{").unwrap();
        assert!(write(dir, &p).is_err());
        let cfg = Config::load(dir);
        assert!(!cfg.enabled && !cfg.titles.enabled);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{");
    }
}
