pub mod beaming;
pub mod editor;
pub mod ksc;
pub mod layout;
pub mod model;

use std::sync::Mutex;

use serde::Serialize;
use tauri::State;

use editor::{EditorCommand, EditorState, StatusSnapshot};
use layout::{build_layout, LayoutScene};

struct AppState {
    editor: Mutex<EditorState>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EditorFrame {
    pub scene: LayoutScene,
    pub status: StatusSnapshot,
    pub file_path: Option<String>,
}

fn frame_from(editor: &EditorState) -> EditorFrame {
    EditorFrame {
        scene: build_layout(editor),
        status: editor.status(),
        file_path: editor.file_path.clone(),
    }
}

#[tauri::command]
fn get_frame(state: State<'_, AppState>) -> Result<EditorFrame, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    Ok(frame_from(&editor))
}

#[tauri::command]
fn apply_command(state: State<'_, AppState>, cmd: EditorCommand) -> Result<EditorFrame, String> {
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    editor.apply(cmd);
    Ok(frame_from(&editor))
}

#[tauri::command]
fn save_ksc(state: State<'_, AppState>, path: String) -> Result<EditorFrame, String> {
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    ksc::save_ksc_file(&path, &editor.score)?;
    editor.file_path = Some(path);
    editor.dirty = false;
    Ok(frame_from(&editor))
}

#[tauri::command]
fn load_ksc(state: State<'_, AppState>, path: String) -> Result<EditorFrame, String> {
    let score = ksc::load_ksc_file(&path)?;
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    editor.load_score(score, Some(path));
    Ok(frame_from(&editor))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState {
            editor: Mutex::new(EditorState::new()),
        })
        .invoke_handler(tauri::generate_handler![
            get_frame,
            apply_command,
            save_ksc,
            load_ksc
        ])
        .run(tauri::generate_context!())
        .expect("error while running Keystroke Composer");
}
