use crate::{
    embed::Index,
    library::{Snapshot, Version},
    notes::{KeywordHit, NoteDoc, Store},
    search,
};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};

#[tauri::command]
pub fn history_unavailable(store: State<'_, Store>) -> bool {
    store.history_unavailable()
}

#[tauri::command]
pub async fn versions(store: State<'_, Store>, id: String) -> Result<Vec<Version>, String> {
    store.library.versions(&id)
}
#[tauri::command]
pub async fn snapshot(
    store: State<'_, Store>,
    id: String,
    number: i64,
) -> Result<Snapshot, String> {
    store.library.snapshot(&id, number)
}
#[tauri::command]
pub async fn restore_version(
    app: AppHandle,
    window: WebviewWindow,
    store: State<'_, Store>,
    id: String,
    number: i64,
    expected_revision: String,
) -> Result<NoteDoc, String> {
    let doc = store.restore(&id, number, &expected_revision)?;
    app.state::<Index>().touch(&id);
    crate::changed(&app, &id, window.label());
    Ok(doc)
}
#[tauri::command]
pub async fn pins(store: State<'_, Store>) -> Result<Vec<String>, String> {
    store.library.pins()
}
#[tauri::command]
pub async fn set_pin(
    app: AppHandle,
    store: State<'_, Store>,
    id: String,
    pinned: bool,
) -> Result<(), String> {
    store.library.pin(&id, pinned)?;
    app.emit("pins-changed", ()).map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn backlinks(store: State<'_, Store>, id: String) -> Result<Vec<KeywordHit>, String> {
    search::backlinks(&store, &id)
}
#[tauri::command]
pub async fn recovery(
    store: State<'_, Store>,
    window: WebviewWindow,
) -> Result<Option<String>, String> {
    store.library.session(window.label())
}
#[tauri::command]
pub async fn checkpoint(
    store: State<'_, Store>,
    window: WebviewWindow,
    payload: Option<String>,
    preserve: Option<String>,
) -> Result<(), String> {
    store
        .library
        .checkpoint(window.label(), payload, preserve.as_deref())
}
#[tauri::command]
pub async fn show_settings(app: AppHandle) -> Result<(), String> {
    crate::settings_window(&app).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn quick_capture(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    app.run_on_main_thread(move || crate::capture(&handle))
        .map_err(|e| e.to_string())
}
