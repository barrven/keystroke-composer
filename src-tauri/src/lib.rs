pub mod audio;
pub mod beaming;
pub mod document;
pub mod dynamics;
pub mod editor;
pub mod endings;
pub mod fermatas;
pub mod gaps;
pub mod gm;
pub mod hairpins;
pub mod jumps;
pub mod ksc;
pub mod layout;
pub mod lyric_entry;
pub mod lyrics;
pub mod midi;
pub mod mixer;
pub mod model;
pub mod musicxml;
pub mod nwc;
pub mod pagination;
pub mod parts;
pub mod pdf;
pub mod playback;
pub mod selected_notes;
pub mod score_setup;
pub mod selection;
pub mod signatures;
pub mod slurs;
pub mod soundfont;
pub mod spacing;
pub mod voices;

use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{Manager, State};

use audio::AudioEngine;
use document::{ExportFormat, Exported};
use editor::{EditorCommand, EditorState, StatusSnapshot};
use gm::InstrumentFamily;
use mixer::{channel_setups, Mixer, MixerStaff};
use layout::{build_layout, build_playhead, LayoutScene, PlayheadTrack};
use pagination::{print_pages, printed_title, PaperSize, PrintLayout, PrintOptions};
use parts::{list_parts, Part};
use score_setup::ScoreSetup;

/// Lock `editor` before `mixer` when both are needed.
struct AppState {
    editor: Mutex<EditorState>,
    mixer: Mutex<Mixer>,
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
    /// What the opened file has that the score could not keep.
    pub unsupported: Vec<String>,
}

impl AppState {
    /// Tells the audio engine about a newly opened score, with every staff audible.
    fn score_replaced(&self, editor: &EditorState) -> Result<(), String> {
        self.audio.stop();
        self.mixer.lock().map_err(|_| "Mixer state mutex poisoned")?.reset();
        self.audio.set_silent(Vec::new());
        self.audio.prepare(channel_setups(&editor.score));
        Ok(())
    }

    /// Keeps mute and solo with their staves. `before` holds the ids the staves had.
    fn staves_rearranged(&self, editor: &EditorState, before: &[u32]) -> Result<(), String> {
        let mut mixer = self.mixer.lock().map_err(|_| "Mixer state mutex poisoned")?;
        mixer.follow(before, editor.staff_ids());
        self.audio.set_silent(mixer.silent_staves(&editor.score.staves));
        self.audio.prepare(channel_setups(&editor.score));
        Ok(())
    }
}

fn frame_from(editor: &EditorState) -> EditorFrame {
    EditorFrame {
        scene: build_layout(editor),
        status: editor.status(),
        file_path: editor.file_path.clone(),
        unsupported: editor.unsupported.clone(),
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

/// Lays the score out for a window with this much room for the page.
#[tauri::command]
fn set_view_width(state: State<'_, AppState>, width: f32) -> Result<EditorFrame, String> {
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    editor.view_width = width;
    Ok(frame_from(&editor))
}

#[tauri::command]
fn apply_command(state: State<'_, AppState>, cmd: EditorCommand) -> Result<EditorFrame, String> {
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    if cmd.edits_music() || editor.changes_selected_notes(&cmd) {
        // What is playing no longer matches the page.
        state.audio.stop();
    }
    let staves = editor.staff_ids().to_vec();
    editor.apply(cmd.clone());
    if staves != editor.staff_ids() {
        state.staves_rearranged(&editor, &staves)?;
    }
    match cmd {
        EditorCommand::NewScore => state.score_replaced(&editor)?,
        EditorCommand::SetInstrument { staff_index, .. } => {
            let setups = channel_setups(&editor.score);
            if mixer::has_own_channels(&editor.score) {
                for setup in setups.iter().take(voices::group(&editor.score.staves, staff_index).end).skip(staff_index) {
                    state.audio.set_channel(*setup);
                }
            } else {
                // Staves sharing a channel may have been dealt out differently.
                state.audio.stop();
            }
            state.audio.prepare(setups);
            if state.audio.position().is_none() {
                if let Some(note) = playback::audition_instrument(&editor.score, staff_index) {
                    state.audio.audition(note);
                }
            }
        }
        _ => {}
    }
    if let Some(notes) = editor
        .entered_item(&cmd)
        .and_then(|item| playback::audition(&editor.score, editor.cursor.staff_index, item))
    {
        state.audio.audition(notes);
    }
    Ok(frame_from(&editor))
}

/// Result of a save request. Nothing is written when `needs_confirmation` is set.
#[derive(Debug, Clone, Serialize)]
pub struct SaveOutcome {
    pub needs_confirmation: bool,
    pub frame: EditorFrame,
}

/// Saves to `path`. Refuses to replace the opened file when the score could not keep everything
/// in it, until the user has agreed and the call is repeated with `allow_loss`.
#[tauri::command]
fn save_score(
    state: State<'_, AppState>,
    path: String,
    allow_loss: bool,
) -> Result<SaveOutcome, String> {
    let path = document::resolve_save_path(&path)?;
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    let needs_confirmation = !allow_loss && editor.saving_loses_content(&path);
    if !needs_confirmation {
        document::save_document(&path, &editor.score)?;
        editor.mark_saved(path);
    }
    Ok(SaveOutcome {
        needs_confirmation,
        frame: frame_from(&editor),
    })
}

#[tauri::command]
fn open_score(state: State<'_, AppState>, path: String) -> Result<EditorFrame, String> {
    let loaded = document::load_document(&path)?;
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    editor.load_document(loaded);
    state.score_replaced(&editor)?;
    Ok(frame_from(&editor))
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
                .ok_or("There is nothing to play after the cursor. Shift+F5 plays from the beginning.")?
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
fn get_instruments() -> Vec<InstrumentFamily> {
    gm::instrument_families()
}

/// Title, composer and staves, for the score setup panel.
#[tauri::command]
fn get_score_setup(state: State<'_, AppState>) -> Result<ScoreSetup, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    Ok(ScoreSetup::of(&editor.score, &editor.cursor))
}

/// Instrument, mute and solo of every staff.
#[tauri::command]
fn get_mixer(state: State<'_, AppState>) -> Result<Vec<MixerStaff>, String> {
    update_mixer(&state, |_| {})
}

/// `staff_index` counts from the top; the staff with the cursor when left out.
#[tauri::command]
fn toggle_mute(
    state: State<'_, AppState>,
    staff_index: Option<usize>,
) -> Result<Vec<MixerStaff>, String> {
    let staff = staff_or_current(&state, staff_index)?;
    update_mixer(&state, |mixer| mixer.toggle_mute(staff))
}

/// `staff_index` counts from the top; the staff with the cursor when left out.
#[tauri::command]
fn toggle_solo(
    state: State<'_, AppState>,
    staff_index: Option<usize>,
) -> Result<Vec<MixerStaff>, String> {
    let staff = staff_or_current(&state, staff_index)?;
    update_mixer(&state, |mixer| mixer.toggle_solo(staff))
}

fn staff_or_current(state: &AppState, staff_index: Option<usize>) -> Result<usize, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned")?;
    let staff = staff_index.unwrap_or(editor.cursor.staff_index);
    Ok(voices::group(&editor.score.staves, staff).start)
}

fn update_mixer(
    state: &AppState,
    change: impl FnOnce(&mut Mixer),
) -> Result<Vec<MixerStaff>, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned")?;
    let mut mixer = state.mixer.lock().map_err(|_| "Mixer state mutex poisoned")?;
    change(&mut mixer);
    let staves = &editor.score.staves;
    state.audio.set_silent(mixer.silent_staves(staves));
    Ok(mixer.staves(staves))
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

/// The score on pages, for printing and PDF export, and the title to use for them.
#[derive(Debug, Clone, Serialize)]
pub struct PrintJob {
    pub title: String,
    /// Name of the part, unless it is the whole score.
    pub part: Option<String>,
    pub layout: PrintLayout,
}

/// Runs off the main thread: a long score takes a moment.
#[tauri::command(async)]
fn print_layout(state: State<'_, AppState>, options: PrintOptions) -> Result<PrintJob, String> {
    let (score, title) = {
        let editor = state
            .editor
            .lock()
            .map_err(|_| "Editor state mutex poisoned".to_string())?;
        let title = printed_title(&editor.score, editor.file_path.as_deref());
        (editor.score.clone(), title)
    };
    let (layout, part) = print_pages(&score, &title, &options)?;
    Ok(PrintJob { title, part, layout })
}

/// The parts that can be printed on their own.
#[tauri::command]
fn get_parts(state: State<'_, AppState>) -> Result<Vec<Part>, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    Ok(list_parts(&editor.score))
}

/// Writes a copy of the score for another program.
#[tauri::command]
fn export_score(
    state: State<'_, AppState>,
    path: String,
    format: ExportFormat,
) -> Result<Exported, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    document::export_document(&path, &editor.score, format)
}

/// Saves the pages the frontend has prepared for printing. Returns the path written. Runs off the
/// main thread, which does the printing.
#[tauri::command(async)]
fn export_pdf(
    window: tauri::WebviewWindow,
    path: String,
    paper: PaperSize,
) -> Result<String, String> {
    let path = pdf::resolve_pdf_path(&path)?;
    pdf::write_pdf(&window, &path, paper.points())?;
    Ok(path)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            // A SoundFont placed here replaces the bundled instruments.
            let custom_font = app.path().app_data_dir().ok().map(|d| d.join("soundfont.sf2"));
            app.manage(AppState {
                editor: Mutex::new(EditorState::new()),
                mixer: Mutex::default(),
                audio: AudioEngine::start(custom_font),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_frame,
            set_view_width,
            apply_command,
            save_score,
            open_score,
            print_layout,
            get_parts,
            export_pdf,
            export_score,
            play,
            stop_playback,
            playback_position,
            get_instruments,
            get_mixer,
            get_score_setup,
            toggle_mute,
            toggle_solo
        ])
        .run(tauri::generate_context!())
        .expect("error while running Keystroke Composer");
}
