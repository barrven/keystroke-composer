pub mod audio;
pub mod beaming;
pub mod editor;
pub mod ksc;
pub mod layout;
pub mod model;
pub mod nwc;
pub mod playback;
pub mod soundfont;
pub mod spacing;

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Manager, State};

use audio::AudioEngine;
use editor::{EditorCommand, EditorState, StatusSnapshot};
use layout::{build_layout, build_playhead, LayoutScene, PlayheadTrack};

struct AppState {
    editor: Mutex<EditorState>,
    audio: AudioEngine,
}

/// Everything the canvas needs to follow a playback without further layout calls.
#[derive(Debug, Clone, Serialize)]
pub struct PlaybackStart {
    pub start_seconds: f64,
    pub tracks: Vec<PlayheadTrack>,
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
    if cmd.edits_music() {
        // What is playing no longer matches the page.
        state.audio.stop();
    }
    editor.apply(cmd.clone());
    if let Some(notes) = editor
        .entered_item(&cmd)
        .and_then(|item| playback::audition(&editor.score, editor.cursor.staff_index, item))
    {
        state.audio.audition(notes);
    }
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

/// An opened score, plus what the file held that the app can't represent.
#[derive(Debug, Clone, Serialize)]
pub struct OpenedScore {
    #[serde(flatten)]
    pub frame: EditorFrame,
    pub unsupported: Vec<String>,
}

/// Opens a `.ksc`, `.nwctxt` or `.nwc` file.
#[tauri::command]
fn load_ksc(state: State<'_, AppState>, path: String) -> Result<OpenedScore, String> {
    let extension = Path::new(&path).extension().and_then(|e| e.to_str());
    let is_nwc = extension
        .is_some_and(|e| e.eq_ignore_ascii_case("nwc") || e.eq_ignore_ascii_case("nwctxt"));
    let (score, unsupported) = if is_nwc {
        let bytes = std::fs::read(&path).map_err(|e| format!("Could not open {path}: {e}"))?;
        let import = nwc::import_nwc(&bytes)?;
        (import.score, import.unsupported)
    } else {
        (ksc::load_ksc_file(&path)?, Vec::new())
    };
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    state.audio.stop();
    if is_nwc {
        // No path, so that saving never writes over the NoteWorthy file.
        editor.load_score(score, None);
        editor.dirty = true;
    } else {
        editor.load_score(score, Some(path));
    }
    Ok(OpenedScore {
        frame: frame_from(&editor),
        unsupported,
    })
}

/// Plays the score from the beginning or from the cursor. Runs off the main thread because the
/// audio device may need to be opened first.
#[tauri::command(async)]
fn play(state: State<'_, AppState>, from_cursor: bool) -> Result<PlaybackStart, String> {
    let (timeline, tracks, start_seconds) = {
        let editor = state
            .editor
            .lock()
            .map_err(|_| "Editor state mutex poisoned".to_string())?;
        let timeline = playback::build_timeline(&editor.score);
        if timeline.duration == 0.0 {
            return Err("There are no notes to play yet".to_string());
        }
        let start = if from_cursor {
            timeline
                .seconds_at(editor.cursor.staff_index, editor.cursor.item_index)
                .ok_or("There is nothing to play after the cursor")?
        } else {
            0.0
        };
        let tracks = build_playhead(&editor.score, &timeline);
        (Arc::new(timeline), tracks, start)
    };
    state.audio.play(timeline, start_seconds)?;
    Ok(PlaybackStart {
        start_seconds,
        tracks,
    })
}

#[tauri::command]
fn stop_playback(state: State<'_, AppState>) {
    state.audio.stop();
}

/// Seconds from the start of the score, or `null` when nothing is playing.
#[tauri::command]
fn playback_position(state: State<'_, AppState>) -> Option<f64> {
    state.audio.position()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            // A SoundFont placed here replaces the built-in piano.
            let custom_font = app.path().app_data_dir().ok().map(|d| d.join("soundfont.sf2"));
            app.manage(AppState {
                editor: Mutex::new(EditorState::new()),
                audio: AudioEngine::start(custom_font),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_frame,
            apply_command,
            save_ksc,
            load_ksc,
            play,
            stop_playback,
            playback_position
        ])
        .run(tauri::generate_context!())
        .expect("error while running Keystroke Composer");
}
