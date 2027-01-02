pub mod audio;
pub mod arrange;
mod bar_numbers;
mod bar_rests;
pub mod accidentals;
pub mod beaming;
pub mod document;
pub mod dynamics;
pub mod editor;
pub mod endings;
pub mod fermatas;
pub mod foreign;
pub mod caret;
mod chord_notes;
pub mod context;
pub mod gm;
pub mod hairpins;
pub mod jumps;
pub mod ksc;
pub mod layout;
pub mod line_breaks;
pub mod lyric_entry;
pub mod lyrics;
pub mod midi;
pub mod mixer;
pub mod model;
mod multi_rests;
pub mod musicxml;
pub mod nwc;
pub mod page_view;
pub mod pagination;
pub mod parts;
pub mod pdf;
pub mod pdf_import;
pub mod playback;
pub mod recovery;
pub mod rehearsal;
pub mod selected_notes;
pub mod score_setup;
pub mod shown_parts;
pub mod selected_beams;
pub mod selection;
pub mod settings;
pub mod signatures;
pub mod slurs;
pub mod soundfont;
pub mod spacing;
pub mod staff_groups;
pub mod texts;
pub mod tuplets;
pub mod voices;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::ipc::Channel;
use tauri::path::BaseDirectory;
use tauri::{AppHandle, Emitter, Manager, State};

use audio::AudioEngine;
use document::{ExportFormat, Exported, LoadedDocument};
use editor::{EditorCommand, EditorState, StatusSnapshot};
use gm::InstrumentFamily;
use mixer::{channel_setups, Mixer, MixerStaff};
use layout::{build_layout, LayoutScene, PlayheadTrack};
use page_view::PageSetup;
use pagination::{print_pages, printed_title, PaperSize, PrintLayout, PrintOptions};
use shown_parts::ShownPart;
use recovery::{FoundCopy, Recovery, UnsavedWork};
use score_setup::ScoreSetup;
use settings::Settings;

/// Lock `editor` before `mixer` when both are needed, and `recovery` before `editor`.
struct AppState {
    editor: Mutex<EditorState>,
    mixer: Mutex<Mixer>,
    audio: AudioEngine,
    settings: Mutex<Settings>,
    /// `None` when the system names no place for the app's files.
    settings_path: Option<PathBuf>,
    /// The reason when copies of unsaved work can't be kept.
    recovery: Mutex<Result<Recovery, String>>,
    /// The user no longer wants the PDF file that is being read.
    import_canceled: AtomicBool,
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
    /// New places for the playheads, when notes have moved on the page while playing.
    pub playhead: Option<Vec<PlayheadTrack>>,
}

impl AppState {
    /// Tells the audio engine about a newly opened score, with every staff audible.
    fn score_replaced(&self, editor: &EditorState) -> Result<(), String> {
        self.audio.stop();
        self.mixer.lock().map_err(|_| "Mixer state mutex poisoned")?.reset();
        self.audio.set_silent(Vec::new());
        self.audio.set_speed(editor.playback_speed);
        self.audio.prepare(channel_setups(&editor.score));
        Ok(())
    }

    fn settings(&self) -> Result<Settings, String> {
        Ok(self.settings.lock().map_err(|_| "Settings mutex poisoned")?.clone())
    }

    /// The work the recovery copy was for has been saved or replaced. Call without holding `editor`.
    fn work_settled(&self) {
        if let Ok(Ok(recovery)) = self.recovery.lock().as_deref_mut() {
            // A copy that can't be removed is no reason to report that saving failed.
            let _ = recovery.clear();
        }
    }

    /// Copies unsaved work, unless the copy already has it.
    fn autosave(&self) -> Result<(), String> {
        let mut recovery = self.recovery.lock().map_err(|_| "Recovery mutex poisoned")?;
        let recovery = recovery.as_mut().map_err(|e| e.clone())?;
        let work = {
            let editor = self.editor.lock().map_err(|_| "Editor state mutex poisoned")?;
            if !editor.dirty || !recovery.is_behind(&editor.score) {
                return Ok(());
            }
            UnsavedWork {
                score: editor.score.clone(),
                file_path: editor.file_path.clone(),
                unsupported: editor.unsupported.clone(),
            }
        };
        recovery.write(work)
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
        playhead: None,
    }
}

#[tauri::command]
fn get_frame(state: State<'_, AppState>) -> Result<EditorFrame, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    Ok(moved_frame(&state, &editor))
}

/// A frame for when notes may have moved on the page while playing.
fn moved_frame(state: &AppState, editor: &EditorState) -> EditorFrame {
    let playhead = state.audio.position().map(|_| editor.playhead());
    EditorFrame { playhead, ..frame_from(editor) }
}

/// Lays the score out for a window with this much room, on one line or on pages, where
/// `arranging` tells what can be moved by hand.
#[tauri::command]
fn set_view(state: State<'_, AppState>, width: f32, pages: Option<PageSetup>, arranging: bool) -> Result<EditorFrame, String> {
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    editor.view_width = width;
    editor.page_view = pages;
    editor.arranging = arranging;
    Ok(moved_frame(&state, &editor))
}

#[tauri::command]
fn apply_command(state: State<'_, AppState>, cmd: EditorCommand) -> Result<EditorFrame, String> {
    let entry_sounds = state.settings()?.entry_sounds;
    let replaces_score = matches!(cmd, EditorCommand::NewScore);
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    let beams = matches!(cmd, EditorCommand::SetBeamMode { .. } | EditorCommand::CycleBeamMode);
    if cmd.edits_music() || editor.changes_selected_notes(&cmd) && !beams {
        // What is playing no longer matches the page.
        state.audio.stop();
    }
    let staves = editor.staff_ids().to_vec();
    let open_rests = editor.open_rests.clone();
    let hidden = editor.hidden_staves.clone();
    // On pages, anything that changes can move the lines.
    let playing = state.audio.position().is_some();
    let before = (playing && editor.page_view.is_some()).then(|| editor.score.clone());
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
        .map(|item| (editor.cursor.staff_index, item))
        .or_else(|| editor.repitched_item(&cmd))
        .filter(|_| entry_sounds)
        .and_then(|(staff, item)| playback::audition(&editor.score, staff, item))
    {
        state.audio.audition(notes);
    }
    let moved = open_rests != editor.open_rests || hidden != editor.hidden_staves || before.is_some_and(|score| score != editor.score);
    let frame = if moved { moved_frame(&state, &editor) } else { frame_from(&editor) };
    drop(editor);
    if replaces_score {
        state.work_settled();
    }
    Ok(frame)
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
    let frame = frame_from(&editor);
    drop(editor);
    if !needs_confirmation {
        state.work_settled();
    }
    Ok(SaveOutcome {
        needs_confirmation,
        frame,
    })
}

#[tauri::command]
fn open_score(state: State<'_, AppState>, path: String) -> Result<EditorFrame, String> {
    show_document(&state, document::load_document(&path)?)
}

fn show_document(state: &AppState, loaded: LoadedDocument) -> Result<EditorFrame, String> {
    let mut editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    editor.load_document(loaded);
    state.score_replaced(&editor)?;
    let frame = frame_from(&editor);
    drop(editor);
    state.work_settled();
    Ok(frame)
}

/// How far reading a PDF file is.
#[derive(Debug, Clone, Serialize)]
pub struct ImportProgress {
    /// Counted from 1.
    pub page: usize,
    pub pages: usize,
    /// Of the whole file, from 0 to 1.
    pub done: f32,
}

/// Reads sheet music from a PDF file, which can take a minute or more. Returns nothing if it was
/// canceled.
#[tauri::command]
async fn import_pdf(
    app: AppHandle,
    path: String,
    on_progress: Channel<ImportProgress>,
) -> Result<Option<EditorFrame>, String> {
    let models = (app.path())
        .resolve("models", BaseDirectory::Resource)
        .map_err(|e| format!("The music recognition is missing: {e}"))?;
    app.state::<AppState>().import_canceled.store(false, Ordering::Relaxed);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        let loaded = pdf_import::load_pdf(Path::new(&path), &models, |progress| {
            let _ = on_progress.send(ImportProgress {
                page: progress.page,
                pages: progress.pages,
                done: progress.done,
            });
            !state.import_canceled.load(Ordering::Relaxed)
        })?;
        loaded.map(|loaded| show_document(&state, loaded)).transpose()
    })
    .await
    .map_err(|e| format!("Reading the PDF file failed: {e}"))?
}

#[tauri::command]
fn cancel_import(state: State<'_, AppState>) {
    state.import_canceled.store(true, Ordering::Relaxed);
}

/// Unsaved work that an earlier run of the app left behind, the newest first.
#[tauri::command]
fn find_unsaved_work(state: State<'_, AppState>) -> Result<Option<FoundCopy>, String> {
    let recovery = state.recovery.lock().map_err(|_| "Recovery mutex poisoned")?;
    Ok(recovery.as_ref().ok().and_then(Recovery::found))
}

#[tauri::command]
fn recover_work(state: State<'_, AppState>, id: String) -> Result<EditorFrame, String> {
    let mut recovery = state.recovery.lock().map_err(|_| "Recovery mutex poisoned")?;
    let work = recovery.as_mut().map_err(|e| e.clone())?.recover(&id);
    let mut editor = state.editor.lock().map_err(|_| "Editor state mutex poisoned")?;
    editor.load_unsaved(work.ok_or("The recovery copy is gone")?);
    state.score_replaced(&editor)?;
    Ok(frame_from(&editor))
}

#[tauri::command]
fn discard_work(state: State<'_, AppState>, id: String) -> Result<(), String> {
    let mut recovery = state.recovery.lock().map_err(|_| "Recovery mutex poisoned")?;
    recovery.as_mut().map_err(|e| e.clone())?.discard(&id)
}

/// The user has saved or given up the score and closes the window. Without this call, as when the
/// system shuts down, the copy of unsaved work stays.
#[tauri::command]
fn finish_session(state: State<'_, AppState>) -> Result<(), String> {
    match &mut *state.recovery.lock().map_err(|_| "Recovery mutex poisoned")? {
        Ok(recovery) => recovery.close(),
        Err(_) => Ok(()),
    }
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> Result<Settings, String> {
    state.settings()
}

/// Applies and saves the settings. Returns them with every value inside its limits.
#[tauri::command]
fn change_settings(state: State<'_, AppState>, settings: Settings) -> Result<Settings, String> {
    let settings = settings.checked();
    state.audio.set_volume(settings.volume);
    {
        let mut editor = state.editor.lock().map_err(|_| "Editor state mutex poisoned")?;
        editor.new_score.clone_from(&settings.new_score);
        editor.bar_number_interval = settings.bar_number_interval;
    }
    let mut current = state.settings.lock().map_err(|_| "Settings mutex poisoned")?;
    current.clone_from(&settings);
    let path = state.settings_path.as_ref().ok_or("There is no place to save the settings")?;
    settings.save(path)?;
    Ok(settings)
}

/// Lets the user hear a volume before it is saved.
#[tauri::command]
fn try_volume(state: State<'_, AppState>, percent: u8) {
    state.audio.set_volume(percent);
}

/// Copies unsaved work every so often. The first failure in a row is told to the user.
fn autosave_loop(app: AppHandle) {
    let state = app.state::<AppState>();
    let mut last = Instant::now();
    let mut failing = false;
    loop {
        thread::sleep(Duration::from_secs(1));
        let every = state.settings().map_or(0, |s| s.autosave_seconds);
        if every == 0 || last.elapsed() < Duration::from_secs(every.into()) {
            continue;
        }
        let result = state.autosave();
        if let (Err(message), false) = (&result, failing) {
            let _ = app.emit("autosave-failed", message);
        }
        failing = result.is_err();
        last = Instant::now();
    }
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
        let tracks = editor.playhead();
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

/// Title, composer and staves, for the score setup window.
#[tauri::command]
fn get_score_setup(state: State<'_, AppState>) -> Result<ScoreSetup, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    let mixer = state.mixer.lock().map_err(|_| "Mixer state mutex poisoned")?;
    Ok(ScoreSetup::of(&editor.score, &editor.cursor, editor.staff_ids(), &mixer))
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

/// Sets how fast the score is played, as a part of its written tempo, also while it plays. The
/// score doesn't change. Returns the speed set.
#[tauri::command]
fn set_playback_speed(state: State<'_, AppState>, speed: f64) -> Result<f64, String> {
    let mut editor = state.editor.lock().map_err(|_| "Editor state mutex poisoned")?;
    editor.playback_speed = playback::playable_speed(speed);
    state.audio.set_speed(editor.playback_speed);
    Ok(editor.playback_speed)
}

/// Seconds from the start of the score at its written tempo, or `null` when nothing is playing.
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
    let (score, title, interval) = {
        let editor = state
            .editor
            .lock()
            .map_err(|_| "Editor state mutex poisoned".to_string())?;
        let title = printed_title(&editor.score, editor.file_path.as_deref());
        (editor.score.clone(), title, editor.bar_number_interval)
    };
    let options = PrintOptions { bar_number_interval: interval, ..options };
    let (layout, part) = print_pages(&score, &title, &options)?;
    Ok(PrintJob { title, part, layout })
}

/// The parts that can be shown or printed on their own, and which are on the page.
#[tauri::command]
fn get_parts(state: State<'_, AppState>) -> Result<Vec<ShownPart>, String> {
    let editor = state
        .editor
        .lock()
        .map_err(|_| "Editor state mutex poisoned".to_string())?;
    Ok(editor.shown_parts())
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
            let data = app.path().app_data_dir().ok();
            let custom_font = data.as_ref().map(|d| d.join("soundfont.sf2"));
            let settings_path = data.as_ref().map(|d| d.join("settings.json"));
            let settings = settings_path.as_deref().map(Settings::load).unwrap_or_default();
            let recovery = data
                .ok_or_else(|| "There is no place to keep a recovery copy".to_string())
                .and_then(|d| Recovery::start(d.join("recovery")));
            let mut editor = EditorState::new();
            editor.new_score.clone_from(&settings.new_score);
            editor.bar_number_interval = settings.bar_number_interval;
            editor.apply(EditorCommand::NewScore);
            app.manage(AppState {
                editor: Mutex::new(editor),
                mixer: Mutex::default(),
                audio: AudioEngine::start(custom_font, settings.volume),
                settings: Mutex::new(settings),
                settings_path,
                recovery: Mutex::new(recovery),
                import_canceled: AtomicBool::new(false),
            });
            let handle = app.handle().clone();
            thread::spawn(move || autosave_loop(handle));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_frame,
            set_view,
            apply_command,
            save_score,
            open_score,
            import_pdf,
            cancel_import,
            find_unsaved_work,
            recover_work,
            discard_work,
            finish_session,
            get_settings,
            change_settings,
            try_volume,
            print_layout,
            get_parts,
            export_pdf,
            export_score,
            play,
            stop_playback,
            set_playback_speed,
            playback_position,
            get_instruments,
            get_score_setup,
            toggle_mute,
            toggle_solo
        ])
        .run(tauri::generate_context!())
        .expect("error while running Keystroke Composer");
}
