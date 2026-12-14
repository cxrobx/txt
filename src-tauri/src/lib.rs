mod appearance;
mod library;
mod commands;
mod search;
mod preferences;
mod closed;
pub mod embed;
pub mod mcp;
pub mod notes;
mod titles;
mod update;

use embed::{Hit, Index, Status};
use notes::{KeywordHit, NoteDoc, NoteMeta, Store};
use std::sync::atomic::Ordering;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, RunEvent, TitleBarStyle, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_plugin_deep_link::DeepLinkExt;

/// Something was handed to txt at launch, so the blank fallback window stays shut.
static OPENING_FILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The window menu commands go to. Tracked from focus events, because a window
/// that was just opened doesn't report `is_focused` yet.
static LAST_FOCUSED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

#[derive(Clone, serde::Serialize)]
struct Changed {
    id: String,
    by: String,
    trashed_revision: Option<String>,
}

fn changed(app: &AppHandle, id: &str, by: &str) {
    let _ = app.emit("notes-changed", Changed { id: id.into(), by: by.into(), trashed_revision: None });
}

/// Poll metadata only. A title change for a plain note touches index.json
/// alone. Diff by id and revision so a rename never looks like a deletion.
fn watch(app: AppHandle) {
    let store = app.state::<Store>();
    let mut seen = store.stamps().unwrap_or_default();
    let mut sidecar = store.index_stamp();
    let mut previous = store.observe(&Default::default()).unwrap_or_default();
    let mut failed = false;
    let mut retry = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let Ok(now) = store.stamps() else { continue };
        let index = store.index_stamp();
        let unavailable = store.history_unavailable();
        if failed != unavailable {
            failed = unavailable;
            let _ = app.emit("history-unavailable", failed);
        }
        if seen == now && sidecar == index && !(failed && retry.elapsed().as_secs() >= 30) {
            continue;
        }
        retry = std::time::Instant::now();
        let Ok(fresh) = store.observe(&previous) else { continue };
        for id in fresh.keys().chain(previous.keys().filter(|id| !fresh.contains_key(*id))) {
            if previous.get(id) != fresh.get(id) {
                app.state::<Index>().touch(id);
                changed(&app, id, "disk");
            }
        }
        seen = now;
        sidecar = index;
        previous = fresh;
    }
}

// File commands are async so Tauri runs them off the main thread: a slow disk
// or a macOS privacy prompt for ~/Documents must not freeze every window.
#[tauri::command]
async fn list_notes(store: tauri::State<'_, Store>) -> Result<Vec<NoteMeta>, String> {
    store.list()
}

#[tauri::command]
async fn read_note(store: tauri::State<'_, Store>, id: String) -> Result<NoteDoc, String> {
    store.read(&id)
}

#[tauri::command]
async fn create_note(app: AppHandle, window: WebviewWindow, store: tauri::State<'_, Store>, index: tauri::State<'_, Index>, name: Option<String>, body: String, kind: String) -> Result<NoteDoc, String> {
    let doc = store.create(name, &body, &kind)?;
    index.touch(&doc.meta.id);
    changed(&app, &doc.meta.id, window.label());
    Ok(doc)
}

#[tauri::command]
async fn save_note(
    app: AppHandle,
    window: WebviewWindow,
    store: tauri::State<'_, Store>,
    id: String,
    body: String,
    title: Option<String>,
    expected_revision: String,
) -> Result<NoteMeta, String> {
    let meta = store.save(&id, &body, title, &expected_revision)?;
    app.state::<Index>().touch(&id);
    changed(&app, &id, window.label());
    Ok(meta)
}

#[tauri::command]
async fn trash_note(app: AppHandle, window: WebviewWindow, store: tauri::State<'_, Store>, id: String, expected_revision: String) -> Result<Option<String>, String> {
    if store.library.pending_elsewhere(&id, window.label()) {
        return Err("Save or resolve edits in the other window before moving this note to Trash.".into());
    }
    let receipt = store.trash(&id, &expected_revision)?;
    // The file has moved. A sidecar error must not turn that into a failed move.
    if app.state::<closed::ClosedList>().forget(&id) {
        let _ = app.emit("closed-changed", ());
    }
    let _ = app.emit("pins-changed", ());
    let _ = app.emit("notes-changed", Changed {
        id, by: window.label().into(), trashed_revision: Some(expected_revision),
    });
    Ok(receipt)
}

#[tauri::command]
fn closed_notes(closed: tauri::State<'_, closed::ClosedList>) -> Vec<closed::Closed> {
    closed.list()
}

#[tauri::command]
fn record_closed(app: AppHandle, closed: tauri::State<'_, closed::ClosedList>, ids: Vec<String>) {
    if ids.is_empty() {
        return;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    closed.record(&ids, now);
    let _ = app.emit("closed-changed", ());
}

#[tauri::command]
fn forget_closed(app: AppHandle, closed: tauri::State<'_, closed::ClosedList>, id: String) {
    if closed.forget(&id) {
        let _ = app.emit("closed-changed", ());
    }
}

/// The bar's sun/moon button: Light or Dark, as if picked from View → Appearance.
#[tauri::command]
fn set_appearance(app: AppHandle, choice: String) {
    appearance::set(&app, &choice);
}

#[tauri::command]
async fn search_keyword(store: tauri::State<'_, Store>, query: String, allowed: Option<std::collections::HashSet<String>>) -> Result<Vec<KeywordHit>, String> {
    let Some(ids) = allowed else { return store.keyword_search(&query, 60); };
    // Apply the collection before truncating to the visible result limit.
    Ok(store.keyword_search(&query, usize::MAX)?.into_iter()
        .filter(|hit| ids.contains(&hit.note.id)).take(60).collect())
}

/// Can take a few seconds when the model has to load; the switcher shows
/// keyword results meanwhile.
#[tauri::command]
async fn search_semantic(app: AppHandle, query: String) -> Result<Vec<Hit>, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Index>().search(&query, 8)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
fn embed_status(index: tauri::State<'_, Index>) -> Status {
    index.status()
}

/// A closing window's edits are done; embed them without waiting out the idle time.
#[tauri::command]
fn flush_embeddings(index: tauri::State<'_, Index>) {
    index.flush_soon();
}

#[tauri::command]
async fn open_window(app: AppHandle, note: Option<String>) -> Result<(), String> {
    new_window(&app, note.as_deref(), None).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    use std::io::Write;
    let mut child = std::process::Command::new("/usr/bin/pbcopy").stdin(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    child.stdin.take().unwrap().write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    child.wait().map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command]
async fn reveal(store: tauri::State<'_, Store>, id: String) -> Result<(), String> {
    let path = store.read(&id)?.meta.path;
    std::process::Command::new("/usr/bin/open").args(["-R", &path]).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Opens links the editor doesn't handle itself. Documents go to Onyx when it
/// is installed, as they do from Margin; everything else to the app that owns
/// the scheme.
#[tauri::command]
fn open_external(target: String) -> Result<(), String> {
    let home = dirs::home_dir().unwrap_or_default();
    let path = if let Some(rest) = target.strip_prefix("file://") {
        Some(url::Url::parse(&format!("file://{rest}")).ok().and_then(|u| u.to_file_path().ok()).ok_or("Invalid file link.")?)
    } else if let Some(rest) = target.strip_prefix("~/") {
        Some(home.join(rest))
    } else if target.starts_with('/') {
        Some(std::path::PathBuf::from(&target))
    } else {
        None
    };
    let mut cmd = std::process::Command::new("/usr/bin/open");
    if let Some(path) = path {
        if !path.is_file() {
            return Err("This document has moved or is no longer available.".into());
        }
        let onyx = std::path::Path::new("/Applications/Onyx.app");
        if onyx.exists() {
            cmd.arg("-a").arg(onyx);
        }
        cmd.arg(path);
    } else {
        let allowed = ["http://", "https://", "mailto:", "obsidian://", "cxtasks://", "cxboards://", "margin://"];
        if !allowed.iter().any(|p| target.starts_with(p)) {
            return Err("This link type is not supported.".into());
        }
        cmd.arg(&target);
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// `note`: open that note. `name`: a new note that will be created with that
/// name on the first keystroke. Neither: a new untitled note, also created
/// lazily, so a window opened and closed leaves no empty file behind.
fn new_window(app: &AppHandle, note: Option<&str>, name: Option<&str>) -> tauri::Result<WebviewWindow> {
    note_window(app, note, name, None)
}

fn settings_window(app: &AppHandle) -> tauri::Result<()> {
    if let Some(w) = app.get_webview_window("w-settings") {
        w.unminimize()?;
        return w.set_focus();
    }
    WebviewWindowBuilder::new(app, "w-settings", WebviewUrl::App("index.html?settings=1".into()))
        .title("txt Settings").theme(appearance::theme()).inner_size(495.0, 600.0)
        .min_inner_size(390.0, 350.0).center().build()?.set_focus()
}

#[cfg(target_os = "macos")]
mod capture_focus {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication, NSWorkspace};
    use std::sync::atomic::{AtomicI32, Ordering};

    static PREVIOUS: AtomicI32 = AtomicI32::new(0);

    pub fn remember() {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        set_previous(front.map(|app| app.processIdentifier()).unwrap_or(0));
    }

    pub fn set_previous(pid: i32) {
        let external = pid > 0 && pid != std::process::id() as i32;
        PREVIOUS.store(if external { pid } else { 0 }, Ordering::Relaxed);
    }

    #[test]
    fn returning_to_txt_cancels_the_external_target() {
        set_previous(2_000_000);
        assert_eq!(PREVIOUS.load(Ordering::Relaxed), 2_000_000);
        set_previous(std::process::id() as i32);
        assert_eq!(PREVIOUS.load(Ordering::Relaxed), 0);
        set_previous(2_000_000);
        set_previous(0);
        assert_eq!(PREVIOUS.load(Ordering::Relaxed), 0);
    }

    pub fn restore() {
        let pid = PREVIOUS.swap(0, Ordering::Relaxed);
        // Don't steal focus if the user left TXT while saving.
        if pid > 0 && NSRunningApplication::currentApplication().isActive() {
            if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
                // Ventura requires the flag. Newer macOS releases ignore it.
                #[allow(deprecated)]
                app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
            }
        }
    }
}

fn capture(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    capture_focus::remember();
    if let Some(w) = app.get_webview_window("w-capture") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    } else {
        let _ = note_window(app, None, None, Some("w-capture"));
    }
}

fn note_window(app: &AppHandle, note: Option<&str>, name: Option<&str>, existing: Option<&str>) -> tauri::Result<WebviewWindow> {
    let label = existing.map(String::from).unwrap_or_else(|| format!("w-{}",uuid::Uuid::new_v4()));
    let quick = label == "w-capture";
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    match (note, name) {
        (Some(id), _) => query.append_pair("note", id),
        (None, Some(name)) => query.append_pair("name", name),
        _ => query.append_pair("new", "1"),
    };
    if quick { query.append_pair("capture", "1"); }
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(format!("index.html?{}", query.finish()).into()))
        .title("txt")
        .inner_size(620.0, 680.0)
        .min_inner_size(360.0, 260.0)
        .title_bar_style(TitleBarStyle::Overlay)
        .theme(appearance::theme())
        .hidden_title(true)
        .traffic_light_position(tauri::LogicalPosition::new(14.0, 20.0))
        .disable_drag_drop_handler();
    // Cascade from the window you're in, like TextEdit.
    if quick {
        builder = builder.inner_size(510.0, 280.0).always_on_top(true).visible_on_all_workspaces(true).center();
    } else if let Some(prev) = focused(app) {
        if let (Ok(pos), Ok(scale)) = (prev.outer_position(), prev.scale_factor()) {
            let p = pos.to_logical::<f64>(scale);
            builder = builder.position(p.x + 26.0, p.y + 26.0);
        }
    } else {
        builder = builder.center();
    }
    let window = builder.build()?;
    *LAST_FOCUSED.lock().unwrap() = window.label().to_string();
    let _ = window.set_focus();
    Ok(window)
}

fn focused(app: &AppHandle) -> Option<WebviewWindow> {
    let label = LAST_FOCUSED.lock().unwrap().clone();
    app.get_webview_window(&label)
        .or_else(|| app.webview_windows().into_values().find(|w| w.is_focused().unwrap_or(false)))
}

/// Link callbacks run inside Tauri's event dispatch, which holds the listener
/// lock that building a window needs, so a window opened there deadlocks the
/// app (seen on a cold launch from `txt://new`). Queue the work instead.
/// The last URL handled and when. macOS reports a file handed to the app
/// twice (as a URL and as a file), so a repeat within a second is dropped.
static LAST_URL: std::sync::Mutex<Option<(String, std::time::Instant)>> = std::sync::Mutex::new(None);

fn handle_urls_later(app: &AppHandle, urls: Vec<String>) {
    let urls: Vec<String> = urls
        .into_iter()
        .filter(|u| {
            let mut last = LAST_URL.lock().unwrap();
            let repeat = matches!(&*last, Some((prev, at)) if prev == u && at.elapsed() < std::time::Duration::from_secs(1));
            *last = Some((u.clone(), std::time::Instant::now()));
            !repeat
        })
        .collect();
    let app = app.clone();
    std::thread::spawn(move || {
        // A file handed to txt (Finder's Open With, `open -b com.cx.txt <file>`,
        // a search launcher) opens as its note, if it's one of txt's notes.
        // Resolved here, off the main thread, because it reads the folder.
        let urls: Vec<String> = urls.into_iter().filter_map(|u| if u.starts_with("file:") { note_link_for_file(&app, &u) } else { Some(u) }).collect();
        let h = app.clone();
        let _ = app.run_on_main_thread(move || {
            for url in urls {
                handle_url(&h, &url);
            }
        });
    });
}

fn note_link_for_file(app: &AppHandle, raw: &str) -> Option<String> {
    let path = url::Url::parse(raw).ok()?.to_file_path().ok()?.canonicalize().ok()?;
    let note = app.state::<Store>().list().ok()?.into_iter().find(|n| std::path::Path::new(&n.path).canonicalize().ok().as_deref() == Some(path.as_path()))?;
    Some(format!("txt://note/{}", note.id))
}

/// `txt://new`, `txt://new?name=plan`, `txt://note/<id>`.
fn handle_url(app: &AppHandle, raw: &str) {
    let Ok(url) = url::Url::parse(raw) else { return };
    if url.scheme() != "txt" {
        return;
    }
    let name = url.query_pairs().find(|(k, _)| k == "name").map(|(_, v)| v.into_owned()).filter(|v| !v.trim().is_empty());
    match url.host_str() {
        Some("note") => {
            let id = url.path().trim_matches('/').to_string();
            if !id.is_empty() {
                let _ = new_window(app, Some(&id), None);
            }
        }
        _ => {
            let _ = new_window(app, None, name.as_deref());
        }
    }
}

fn menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, label: &str, accel: &str| MenuItem::with_id(app, id, label, true, Some(accel));
    let app_menu = Submenu::with_items(
        app,
        "txt",
        true,
        &[
            &PredefinedMenuItem::about(app, Some("About txt"), None)?,
            &item("settings", "Settings…", "CmdOrCtrl+Comma")?,
            &MenuItem::with_id(app, "check-updates", "Check for Updates…", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &item("quit", "Quit txt", "CmdOrCtrl+Q")?,
        ],
    )?;
    let file = Submenu::with_items(
        app,
        "File",
        true,
        &[
            &item("new-window", "New Note", "CmdOrCtrl+N")?,
            &MenuItem::with_id(app, "capture", "Quick Capture", true, None::<&str>)?,
            &item("new-tab", "New Tab", "CmdOrCtrl+T")?,
            &item("save", "Save", "CmdOrCtrl+S")?,
            &item("switch", "Open Note…", "CmdOrCtrl+P")?,
            &item("reopen-closed", "Reopen Closed Note", "CmdOrCtrl+Shift+T")?,
            &PredefinedMenuItem::separator(app)?,
            &item("close-tab", "Close Tab", "CmdOrCtrl+W")?,
            &item("close-window", "Close Window", "CmdOrCtrl+Shift+W")?,
            &PredefinedMenuItem::separator(app)?,
            &item("pin", "Toggle Pin", "CmdOrCtrl+Shift+P")?,
            &item("history", "Version History…", "CmdOrCtrl+Shift+H")?,
            &item("backlinks", "Backlinks…", "CmdOrCtrl+Shift+B")?,
            &item("copy-link", "Copy Link to Note", "CmdOrCtrl+Shift+C")?,
            &item("reveal", "Show in Finder", "CmdOrCtrl+Shift+R")?,
            &item("rename", "Rename Note…", "CmdOrCtrl+R")?,
            &item("duplicate", "Duplicate Note", "CmdOrCtrl+D")?,
            &item("trash", "Move to Trash", "CmdOrCtrl+Backspace")?,
        ],
    )?;
    let edit = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &item("find", "Find…", "CmdOrCtrl+F")?,
            &item("replace", "Find and Replace…", "CmdOrCtrl+Alt+F")?,
            &item("find-next", "Find Next", "CmdOrCtrl+G")?,
            &item("find-prev", "Find Previous", "CmdOrCtrl+Shift+G")?,
        ],
    )?;
    let mut checks = Vec::new();
    for (id, label) in appearance::CHOICES {
        checks.push((id, CheckMenuItem::with_id(app, format!("appearance-{id}"), label, true, appearance::current() == id, None::<&str>)?));
    }
    let appearance_menu = Submenu::with_items(app, "Appearance", true, &checks.iter().map(|(_, c)| c as &dyn tauri::menu::IsMenuItem<tauri::Wry>).collect::<Vec<_>>())?;
    app.manage(appearance::Items(checks));
    let view = Submenu::with_items(app, "View", true, &[&appearance_menu])?;
    let window = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &item("next-tab", "Show Next Tab", "Ctrl+Tab")?,
            &item("prev-tab", "Show Previous Tab", "Ctrl+Shift+Tab")?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
        ],
    )?;
    Menu::with_items(app, &[&app_menu, &file, &edit, &view, &window])
}

/// The notes folder and the support folder (index, embeddings, config), shared
/// by the app and `txt-mcp`.
pub fn dirs() -> (std::path::PathBuf, std::path::PathBuf) {
    let home = dirs::home_dir().expect("home folder");
    let notes_dir = std::env::var("TXT_NOTES_DIR").map(Into::into).unwrap_or_else(|_| home.join("Documents/scratchpad"));
    let support = std::env::var("TXT_SUPPORT_DIR").map(Into::into).unwrap_or_else(|_| home.join("Library/Application Support/com.cx.txt"));
    (notes_dir, support)
}

pub fn run() {
    let (notes_dir, support) = dirs();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _| {
            handle_urls_later(app, argv.into_iter().filter(|a| a.starts_with("txt://")).collect());
        }))
        .plugin(tauri_plugin_global_shortcut::Builder::new().with_handler(|app, _, event| {
            if event.state == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                let h = app.clone();
                std::thread::spawn(move || { let _ = h.run_on_main_thread({ let app = h.clone(); move || capture(&app) }); });
            }
        }).build())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .manage(Store::new(notes_dir, support.clone()))
        .manage(Index::open(&support, embed::Config::load(&support)))
        .manage(closed::ClosedList::open(&support))
        .menu(menu)
        .on_window_event(|window, event| {
            #[cfg(target_os = "macos")]
            if matches!(event, tauri::WindowEvent::Destroyed) && window.label() == "w-capture" {
                capture_focus::restore();
            }
            if let tauri::WindowEvent::Focused(true) = event {
                #[cfg(target_os = "macos")]
                if window.label() != "w-capture" { capture_focus::set_previous(0); }
                *LAST_FOCUSED.lock().unwrap() = window.label().to_string();
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "new-window" => {
                let _ = new_window(app, None, None);
            }
            id if id.starts_with("appearance-") => appearance::set(app, &id["appearance-".len()..]),
            "settings" => { let _ = settings_window(app); }
            "capture" => capture(app),
            "close-tab" | "close-window" if focused(app).is_some_and(|w| w.label() == "w-settings") => {
                if let Some(w) = app.get_webview_window("w-settings") { let _ = w.close(); }
            }
            "quit" => update::close_then_exit(app.clone(), false),
            "check-updates" => {
                tauri::async_runtime::spawn(update::check(app.clone(), true));
            }
            "close-window" => {
                if let Some(w) = focused(app) {
                    let _ = app.emit_to(w.label(), "menu", "close-window");
                }
            }
            id => {
                // `emit` would reach every window; menu commands go to one.
                if let Some(w) = focused(app) {
                    let _ = app.emit_to(w.label(), "menu", id);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::undo_trash, commands::duplicate_note, commands::rename_note, commands::export_notes, commands::history_unavailable, commands::versions, commands::snapshot, commands::restore_version, commands::pins, commands::set_pin,
            commands::backlinks, commands::recovery, commands::checkpoint, commands::show_settings, commands::quick_capture,
            preferences::preferences, preferences::save_preferences, list_notes, read_note, create_note, save_note, trash_note, open_window, open_external, copy_text, reveal, search_keyword, search_semantic, embed_status, flush_embeddings, closed_notes, record_closed, forget_closed, set_appearance])
        .setup(|app| {
            preferences::init(app.handle());
            let sessions = app.state::<Store>().library.windows().unwrap_or_default();
            for label in sessions {
                if label == "w-capture" || label.strip_prefix("w-").is_some_and(|s| uuid::Uuid::parse_str(s).is_ok()) {
                    let _ = note_window(app.handle(), None, None, Some(&label));
                }
            }
            let worker = app.handle().clone();
            std::thread::spawn(move || embed::run(worker));
            let watcher = app.handle().clone();
            std::thread::spawn(move || watch(watcher));
            update::start(app.handle().clone());
            let handle = app.handle().clone();
            app.deep_link().on_open_url(move |event| {
                handle_urls_later(&handle, event.urls().iter().map(|u| u.to_string()).collect());
            });
            // What launched the app (a file or link) when it wasn't running.
            if let Ok(Some(urls)) = app.deep_link().get_current() {
                OPENING_FILE.store(true, Ordering::SeqCst);
                handle_urls_later(app.handle(), urls.iter().map(|u| u.to_string()).collect());
            }
            // A cold launch from `txt://…` delivers the URL just after setup.
            // Open a blank note only if nothing else opened a window by then.
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let h = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    if h.webview_windows().is_empty() && !OPENING_FILE.load(Ordering::SeqCst) {
                        let _ = new_window(&h, None, None);
                    }
                });
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building txt");

    app.run(|app, event| match event {
        // Stay running with no windows open, so the next `txt` is instant.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        RunEvent::Reopen { has_visible_windows: false, .. } => {
            let _ = new_window(app, None, None);
        }
        _ => {}
    });
}
