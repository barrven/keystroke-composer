use serde::{Deserialize, Serialize};

use crate::arrange::{self, ElementMove, Followed};
use crate::bar_numbers;
use crate::beaming::{self, item_ticks};
use crate::caret;
use crate::context::InputContext;
use crate::document::LoadedDocument;
use crate::dynamics::{self, DynamicKey};
use crate::endings::{self, BarlinePlace, EndingPasses};
use crate::fermatas;
use crate::hairpins::{self, HairpinKind};
use crate::jumps::{self, FlowMark};
use crate::line_breaks;
use crate::lyric_entry::{self, LyricMove};
use crate::mixer;
use crate::model::{
    active_clef_at, pitch_name, Accidental, Articulations, BarlineType, BeamMode, ClefType,
    Duration, DurationBase, DynamicMarking, NoteEvent, Score, StaffItem, Voice,
};
use crate::page_view::{PageCache, PageSetup};
use crate::recovery::UnsavedWork;
use crate::rehearsal;
use crate::selected_notes::Interval;
use crate::score_setup::{self, SetupChange};
use crate::selection::{music_start, opening_end, Clip, Extent, Selection};
use crate::settings::NewScore;
use crate::signatures::{self, SignatureChange};
use crate::texts;
use crate::tuplets::Tuplet;
use crate::voices;

const MAX_UNDO_DEPTH: usize = 200;
pub(crate) const MIN_CURSOR_POS: i32 = -12;
pub(crate) const MAX_CURSOR_POS: i32 = 12;

/// Persistent editor cursor anchored to a staff, item insertion index, and diatonic pitch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub staff_index: usize,
    pub item_index: usize,
    pub pos: i32,
}

/// Active note-entry modifiers controlled by single keystrokes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EntryState {
    pub duration: Duration,
    /// Notes go in as grace notes, with a duration of their own. See `ToggleGrace`.
    pub grace: bool,
    pub accidental: Option<Accidental>,
    pub tie: bool,
    pub slur: bool,
    pub articulations: Articulations,
}

/// Compact UI status snapshot returned to the frontend toolbar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusSnapshot {
    pub staff_index: usize,
    pub staff_name: String,
    /// Voice with the cursor, and all voices on its staff.
    pub voice: Voice,
    pub voices: Vec<Voice>,
    pub clef: ClefType,
    pub bar_number: usize,
    pub item_index: usize,
    pub item_count: usize,
    pub pos: i32,
    pub pitch_label: String,
    pub duration_base: DurationBase,
    pub duration_label: String,
    pub dots: u8,
    /// Number of parts of the tuplet that the next notes belong to.
    pub tuplet: Option<u8>,
    pub grace: bool,
    pub accidental: Option<Accidental>,
    pub accidental_label: String,
    pub tie: bool,
    pub slur: bool,
    pub staccato: bool,
    pub accent: bool,
    pub tenuto: bool,
    /// Beaming of the note before the cursor or of all selected notes; `None` when there is no
    /// beamable note there, or they differ.
    pub beam_mode: Option<BeamMode>,
    /// Whether there is a beamable note there, or in the selection, and whether any has a beam.
    pub can_beam: bool,
    pub beamed: bool,
    pub key_fifths: i8,
    pub time_numerator: u8,
    pub time_denominator: u8,
    pub tempo_bpm: u16,
    /// Words of the tempo mark at the cursor, if one is there.
    pub tempo_words: String,
    /// See `EditorState::playback_speed`.
    pub playback_speed: f64,
    /// Numbers of the ending that starts in this bar, as `1, 2`.
    pub ending: Option<String>,
    /// The number a new ending here would most likely have.
    pub next_ending: u8,
    /// Segno, D.C. and the like that the bar has.
    pub flow_marks: Vec<FlowMark>,
    /// The label that a new rehearsal mark here would most likely have.
    pub next_rehearsal: String,
    /// Something the user should know about the last command.
    pub notice: Option<String>,
    pub has_selection: bool,
    /// What the keys act on.
    pub context: InputContext,
    /// Whether anything on the page was moved by hand.
    pub arranged: bool,
    /// How many parts the score has, and how many of them are on the page.
    pub parts: usize,
    pub parts_shown: usize,
    pub dirty: bool,
    pub can_undo: bool,
    pub can_redo: bool,
}

/// All keyboard-driven editor actions dispatched from the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action")]
pub enum EditorCommand {
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
    JumpMeasureLeft,
    JumpMeasureRight,
    JumpStaffStart,
    JumpStaffEnd,
    StaffUp,
    StaffDown,
    /// Goes to a voice of the staff with the cursor, adding it when it isn't there.
    SelectVoice { voice: Voice },
    /// Moves the cursor like the plain movements do, and selects what it passes.
    Extend { to: Extent },
    SelectAll,
    ClearSelection,
    /// A click on the page, in scene coordinates.
    PointAt { x: i32, y: i32, extend: bool },
    /// A right click: selects the note or rest there, unless it is selected already.
    HighlightAt { x: i32, y: i32 },
    /// A drag over the page from the first point to the second.
    SelectArea { x1: i32, y1: i32, x2: i32, y2: i32 },
    Copy,
    Cut,
    /// Inserts what was copied at the cursor, or in place of the selection.
    Paste,
    /// Moves the selected notes. Several commands below change them too; see `selected_notes.rs`.
    Transpose { by: Interval },
    InsertNote,
    AddChordNote,
    InsertRest,
    /// Enters this many bars of rest. See `multi_rests.rs` for how they are drawn.
    InsertBarRests { bars: u16 },
    InsertBarline,
    DeleteBefore,
    DeleteAt,
    /// Deletes only the picked note of a chord. See `chord_notes.rs`.
    DeleteChordNote,
    SetDurationBase { base: DurationBase },
    /// A 32nd, or a 64th when it already is a 32nd.
    ToggleShortest,
    /// Switches between normal and grace notes, each keeping its own duration.
    ToggleGrace,
    ToggleDot,
    ToggleDoubleDot,
    /// Tuplets of 2 to 9 parts, usually as many as the notes: 3 is a triplet.
    ToggleTuplet { notes: u8 },
    ToggleAccidental { accidental: Accidental },
    CycleDoubleAccidental,
    ToggleTie,
    ToggleSlur,
    ToggleStaccato,
    ToggleAccent,
    ToggleTenuto,
    /// Starts typing words under the notes. Ends with any command that isn't about lyrics.
    StartLyrics,
    /// Starts on the syllable, or the empty place for one, at a point on the page. With
    /// `or_note`, a point elsewhere means the note there.
    EditLyricAt { x: i32, y: i32, or_note: bool },
    /// Text as typed or pasted; see `lyric_entry.rs`.
    TypeLyrics { text: String },
    /// Keeps `text` on the current note, unless it wasn't changed, and moves on.
    LeaveLyric { text: Option<String>, to: LyricMove },
    /// Changes the barline at the cursor to a repeat sign, double or final barline.
    CycleBarline,
    /// Makes the barline at the cursor one of `kind`, or enters one.
    SetBarline { kind: BarlineType },
    /// 1st, 2nd, ... ending from the cursor's bar on; no numbers removes it.
    SetEnding { numbers: Vec<u8> },
    /// Starts a crescendo or diminuendo wedge at the cursor, or ends the one there.
    ToggleHairpin { kind: HairpinKind },
    /// Writes `ppp` to `fff` at the cursor, or changes or removes the one there.
    PressDynamic { key: DynamicKey },
    /// Writes this dynamic at the cursor, in place of the one there.
    SetDynamic { marking: DynamicMarking },
    /// Changes the text at `index` of a staff, or removes it when `text` is empty. Where there is
    /// none, adds it to the note or rest there; see `LayoutScene::text_at_cursor`.
    SetText { staff: usize, index: usize, text: String, below: bool },
    /// Puts a fermata on the note or rest at the cursor, or takes it away.
    ToggleFermata,
    /// Starts the bar at the cursor on a new line in print, or no longer does.
    ToggleLineBreak,
    /// Puts the next rehearsal letter or number at the start of the cursor's bar, or takes it away.
    ToggleRehearsalMark,
    /// Writes this rehearsal mark at the start of a bar, counted from 0, or removes it when `text`
    /// is empty.
    SetRehearsalMark { bar: usize, text: String },
    /// Turns the stems of the selected notes, or of the one before the cursor, around, or lets them follow the pitch again.
    ToggleStem,
    /// Makes the selected notes, or the one before the cursor, cue notes, or normal ones again.
    ToggleCue,
    /// Puts a segno, D.C. or the like in the cursor's bar, or takes it away.
    ToggleFlowMark { mark: FlowMark },
    SetBeamMode { mode: BeamMode },
    /// Next mode for the note before the cursor. Takes the beams of selected notes away, or beams
    /// them when none has one; see `selected_beams.rs`.
    CycleBeamMode,
    /// Chooses what a staff plays with. The program is ignored for drums.
    SetInstrument { staff_index: usize, program: u8, drums: bool },
    SetSignature {
        change: SignatureChange,
        /// Change the start of the score instead of the cursor position.
        at_start: bool,
        /// Key and time signatures only: change every staff at the same bar.
        all_staves: bool,
    },
    /// Moves things on the page, as part of the undo step before with `goes_on`. See `arrange.rs`.
    Arrange { moves: Vec<ElementMove>, goes_on: bool },
    /// Puts everything that was moved back where it goes by itself.
    ResetArrangement,
    /// Shows the parts with these staves on the page and hides the others; see `shown_parts.rs`.
    ShowParts { staves: Vec<usize> },
    /// Title, composer, and which staves there are.
    EditSetup { change: SetupChange },
    Undo,
    Redo,
    NewScore,
}

impl EditorCommand {
    /// Whether the command can change what the score sounds like or where its notes sit.
    /// Beaming does neither, and a new instrument is taken up while playing.
    pub fn edits_music(&self) -> bool {
        matches!(
            self,
            EditorCommand::InsertNote
                | EditorCommand::SelectVoice { .. }
                | EditorCommand::AddChordNote
                | EditorCommand::InsertRest
                | EditorCommand::InsertBarRests { .. }
                | EditorCommand::InsertBarline
                | EditorCommand::DeleteBefore
                | EditorCommand::DeleteAt
                | EditorCommand::DeleteChordNote
                | EditorCommand::Cut
                | EditorCommand::Paste
                | EditorCommand::SetSignature { .. }
                | EditorCommand::TypeLyrics { .. }
                | EditorCommand::LeaveLyric { .. }
                | EditorCommand::CycleBarline
                | EditorCommand::SetBarline { .. }
                | EditorCommand::SetEnding { .. }
                | EditorCommand::ToggleHairpin { .. }
                | EditorCommand::PressDynamic { .. }
                | EditorCommand::SetDynamic { .. }
                | EditorCommand::SetText { .. }
                | EditorCommand::ToggleFermata
                | EditorCommand::ToggleCue
                | EditorCommand::ToggleFlowMark { .. }
                | EditorCommand::Undo
                | EditorCommand::Redo
                | EditorCommand::NewScore
        ) || matches!(self, EditorCommand::EditSetup { change } if change.changes_sound())
    }
}

#[derive(Debug, Clone)]
struct UndoSnapshot {
    score: Score,
    cursor: Cursor,
    on_sign: bool,
    staff_ids: Vec<u32>,
}

pub struct EditorState {
    pub score: Score,
    /// What a new score starts with.
    pub new_score: NewScore,
    pub cursor: Cursor,
    pub entry: EntryState,
    pub selection: Option<Selection>,
    /// Kept when another score is opened.
    pub(crate) clipboard: Option<Clip>,
    /// Room for the page in the window. Kept when another score is opened.
    pub view_width: f32,
    /// Shows the score on pages as it is printed, instead of on one line.
    pub page_view: Option<PageSetup>,
    pub(crate) page_cache: PageCache,
    /// The page is arranged by hand, so the scene says what can be moved.
    pub arranging: bool,
    /// As in the settings.
    pub bar_number_interval: u16,
    /// How fast the score is played, as a part of its written tempo. Not saved, and back to 1 when
    /// another score is opened.
    pub playback_speed: f64,
    /// Verse whose words are being typed under the note at the cursor.
    pub lyric_verse: Option<u8>,
    /// The cursor is on its item, a barline, clef or the like, and not before it. See `caret.rs`.
    pub(crate) on_sign: bool,
    /// Rests for several bars whose bars show because the cursor went into them, by the tick they
    /// start at. See `multi_rests.rs`.
    pub(crate) open_rests: Vec<u32>,
    /// Ids of the staves that aren't on the page. See `shown_parts.rs`.
    pub(crate) hidden_staves: Vec<u32>,
    /// The duration to go back to when grace notes are switched on or off.
    other_duration: Duration,
    pub dirty: bool,
    pub file_path: Option<String>,
    /// What the file at `file_path` has that the score could not keep.
    pub unsupported: Vec<String>,
    pub(crate) notice: Option<String>,
    /// Tells the staves apart when they are rearranged, for what isn't part of the score.
    staff_ids: Vec<u32>,
    pub(crate) next_staff_id: u32,
    undo_stack: Vec<UndoSnapshot>,
    redo_stack: Vec<UndoSnapshot>,
}

impl Default for EditorState {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorState {
    pub fn new() -> Self {
        let score = Score::new_starter();
        let staff_count = score.staves.len() as u32;
        let initial_index = score.staves.first().map(|s| s.items.len()).unwrap_or(0);
        Self {
            score,
            new_score: NewScore::default(),
            cursor: Cursor {
                staff_index: 0,
                item_index: initial_index,
                pos: 0,
            },
            entry: EntryState::default(),
            selection: None,
            clipboard: None,
            view_width: 960.0,
            page_view: None,
            page_cache: PageCache::default(),
            arranging: false,
            bar_number_interval: 0,
            playback_speed: 1.0,
            lyric_verse: None,
            on_sign: false,
            open_rests: Vec::new(),
            hidden_staves: Vec::new(),
            other_duration: Duration { base: DurationBase::Eighth, ..Duration::default() },
            dirty: false,
            file_path: None,
            unsupported: Vec::new(),
            notice: None,
            staff_ids: (0..staff_count).collect(),
            next_staff_id: staff_count,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn load_score(&mut self, score: Score, file_path: Option<String>) {
        self.score = score;
        let first_id = self.next_staff_id;
        self.next_staff_id += self.score.staves.len() as u32;
        self.staff_ids = (first_id..self.next_staff_id).collect();
        let item_index = self.score.staves.first().map_or(0, |s| music_start(&s.items));
        self.cursor = Cursor {
            staff_index: 0,
            item_index,
            pos: 0,
        };
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selection = None;
        self.lyric_verse = None;
        self.on_sign = false;
        self.open_rests.clear();
        self.hidden_staves.clear();
        self.leave_signs();
        self.dirty = false;
        self.file_path = file_path;
        self.unsupported.clear();
        self.notice = None;
        self.playback_speed = 1.0;
    }

    /// This editor with a score drawn differently. Has no undo steps. Names every field, so that
    /// new ones that matter for drawing aren't forgotten.
    pub(crate) fn with_score(&self, score: Score, cursor: Cursor, selection: Option<Selection>) -> Self {
        Self {
            score,
            cursor,
            selection,
            entry: self.entry,
            view_width: self.view_width,
            page_view: self.page_view,
            page_cache: self.page_cache.clone(),
            arranging: self.arranging,
            lyric_verse: self.lyric_verse,
            on_sign: self.on_sign,
            open_rests: self.open_rests.clone(),
            hidden_staves: Vec::new(),
            staff_ids: self.staff_ids.clone(),
            next_staff_id: self.next_staff_id,
            bar_number_interval: self.bar_number_interval,
            playback_speed: self.playback_speed,
            other_duration: self.other_duration,
            new_score: NewScore::default(),
            clipboard: None,
            dirty: false,
            file_path: self.file_path.clone(),
            unsupported: Vec::new(),
            notice: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    /// Takes over where a command moved the cursor in a copy from `with_score`.
    pub(crate) fn adopt_place(&mut self, copy: Self, cursor: Cursor, selection: Option<Selection>) {
        self.cursor = cursor;
        self.selection = selection;
        self.on_sign = copy.on_sign;
        self.lyric_verse = copy.lyric_verse;
        self.notice = copy.notice;
    }

    pub fn load_document(&mut self, document: LoadedDocument) {
        // A score converted from a read-only format exists nowhere on disk yet.
        let dirty = document.save_path.is_none();
        self.load_score(document.score, document.save_path);
        self.unsupported = document.unsupported;
        self.dirty = dirty;
    }

    /// Goes on with work that was never saved.
    pub fn load_unsaved(&mut self, work: UnsavedWork) {
        self.load_score(work.score, work.file_path);
        self.unsupported = work.unsupported;
        self.dirty = true;
    }

    /// Whether saving to `path` would replace the opened file with one that has less in it.
    pub fn saving_loses_content(&self, path: &str) -> bool {
        !self.unsupported.is_empty() && self.file_path.as_deref() == Some(path)
    }

    pub fn mark_saved(&mut self, path: String) {
        self.file_path = Some(path);
        self.unsupported.clear();
        self.dirty = false;
    }

    /// One id per staff, which stays with it when staves are added, removed or moved.
    pub fn staff_ids(&self) -> &[u32] {
        &self.staff_ids
    }

    pub(crate) fn set_staff_ids(&mut self, ids: Vec<u32>) {
        self.next_staff_id = ids.iter().map(|id| id + 1).fold(self.next_staff_id, u32::max);
        self.staff_ids = ids;
    }

    pub fn status(&self) -> StatusSnapshot {
        let staff = &self.score.staves[self.cursor.staff_index];
        let clef = active_clef_at(staff, self.cursor.item_index);
        let end = self.cursor.item_index.min(staff.items.len());
        let bar_number = bar_numbers::number_at(&staff.items, end);
        let in_effect = signatures::in_effect(&self.score, &self.cursor);
        let pitch_label = pitch_name(clef, self.cursor.pos, self.entry.accidental);
        let accidental_label = match self.entry.accidental {
            Some(a) => a.symbol().to_string(),
            None => String::new(),
        };
        let voice_at = |i| match voices::shares_staff(&self.score.staves, i) {
            true => self.score.staves[i].voice,
            false => Voice::Top,
        };
        let beams = self.beam_status();
        let parts = self.shown_parts();
        StatusSnapshot {
            staff_index: self.cursor.staff_index,
            staff_name: staff.name.clone(),
            voice: voice_at(self.cursor.staff_index),
            voices: voices::group(&self.score.staves, self.cursor.staff_index).map(voice_at).collect(),
            clef,
            bar_number,
            item_index: self.cursor.item_index,
            item_count: staff.items.len(),
            pos: self.cursor.pos,
            pitch_label,
            duration_base: self.entry.duration.base,
            duration_label: self.entry.duration.base.label().to_string(),
            dots: self.entry.duration.dots,
            tuplet: self.entry.duration.tuplet.map(|t| t.actual),
            grace: self.entry.grace,
            accidental: self.entry.accidental,
            accidental_label,
            tie: self.entry.tie,
            slur: self.entry.slur,
            staccato: self.entry.articulations.staccato,
            accent: self.entry.articulations.accent,
            tenuto: self.entry.articulations.tenuto,
            beam_mode: beams.mode,
            can_beam: beams.can_beam,
            beamed: beams.beamed,
            key_fifths: in_effect.key,
            time_numerator: in_effect.time.0,
            time_denominator: in_effect.time.1,
            tempo_bpm: in_effect.bpm,
            tempo_words: signatures::tempo_words_at(&self.score, &self.first_selected_or_cursor()),
            playback_speed: self.playback_speed,
            ending: endings::ending_at(&self.score, &self.cursor).map(|e| e.list()),
            next_ending: endings::next_ending(&self.score, &self.cursor),
            flow_marks: jumps::marks_at(&self.score, &self.cursor),
            next_rehearsal: rehearsal::suggestion(&rehearsal::of(&self.score), self.rehearsal_bar()),
            notice: self.notice.clone(),
            has_selection: self.selection.as_ref().is_some_and(|s| !s.is_empty()),
            context: self.input_context(),
            arranged: arrange::is_arranged(&self.score),
            parts: parts.len(),
            parts_shown: parts.iter().filter(|p| p.shown).count(),
            dirty: self.dirty,
            can_undo: !self.undo_stack.is_empty(),
            can_redo: !self.redo_stack.is_empty(),
        }
    }

    pub fn apply(&mut self, cmd: EditorCommand) {
        // Other commands leave a sign when they move the cursor or take the sign away.
        let sets_on_sign = matches!(
            cmd,
            EditorCommand::MoveLeft
                | EditorCommand::MoveRight
                | EditorCommand::PointAt { .. }
                | EditorCommand::Undo
                | EditorCommand::Redo
        );
        let moves = matches!(
            cmd,
            EditorCommand::JumpMeasureLeft
                | EditorCommand::JumpMeasureRight
                | EditorCommand::JumpStaffStart
                | EditorCommand::JumpStaffEnd
                | EditorCommand::StaffUp
                | EditorCommand::StaffDown
                | EditorCommand::SelectVoice { .. }
                | EditorCommand::Extend { .. }
                | EditorCommand::SelectAll
                | EditorCommand::SelectArea { .. }
                | EditorCommand::DeleteBefore
                | EditorCommand::DeleteAt
                | EditorCommand::Cut
                | EditorCommand::Paste
                | EditorCommand::EditSetup { .. }
        );
        let place = (self.cursor.staff_index, self.cursor.item_index);
        let followed = Followed::before(self, &cmd);
        self.run(cmd.clone());
        let moved = place != (self.cursor.staff_index, self.cursor.item_index);
        if !sets_on_sign && (moves || moved) || self.lyric_verse.is_some() {
            self.on_sign = false;
        }
        rehearsal::settle(&mut self.score, &mut self.cursor);
        voices::sync(&mut self.score, &mut self.cursor);
        if let Some(followed) = followed {
            followed.follow(self);
        }
        self.settle_on_shown(&cmd);
        // A selection can end between two signs.
        if self.selection.is_none() {
            self.leave_signs();
        }
        self.update_open_rests(&cmd);
    }

    pub(crate) fn run(&mut self, cmd: EditorCommand) {
        if self.run_in_shown(&cmd) || self.run_in_view(&cmd) {
            return;
        }
        self.notice = None;
        let about_lyrics = matches!(
            cmd,
            EditorCommand::TypeLyrics { .. }
                | EditorCommand::LeaveLyric { .. }
                | EditorCommand::Undo
                | EditorCommand::Redo
        );
        let lyric_verse = self.lyric_verse.filter(|_| about_lyrics);
        self.lyric_verse = lyric_verse;
        let selected = self.last_selected();
        let first_selected = self.first_selected_note();
        if self.apply_to_selection(&cmd) {
            return;
        }
        match cmd {
            EditorCommand::MoveUp => {
                self.cursor.pos = (self.cursor.pos + 1).clamp(MIN_CURSOR_POS, MAX_CURSOR_POS);
            }
            EditorCommand::MoveDown => {
                self.cursor.pos = (self.cursor.pos - 1).clamp(MIN_CURSOR_POS, MAX_CURSOR_POS);
            }
            EditorCommand::MoveLeft => {
                let items = &self.score.staves[self.cursor.staff_index].items;
                (self.cursor.item_index, self.on_sign) =
                    caret::step_left(items, self.cursor.item_index, self.on_sign);
            }
            EditorCommand::MoveRight => {
                let items = &self.score.staves[self.cursor.staff_index].items;
                (self.cursor.item_index, self.on_sign) =
                    caret::step_right(items, self.cursor.item_index, self.on_sign);
            }
            EditorCommand::JumpMeasureLeft => {
                let items = &self.score.staves[self.cursor.staff_index].items;
                let at = self.cursor.item_index;
                // To the start of this bar, or of the one before from there
                let starts = (0..at).filter(|&i| i == 0 || matches!(items[i - 1], StaffItem::Barline(_)));
                let starts = starts.map(|i| caret::past_signs(items, hairpins::skip_marks(items, i)));
                let before = starts.filter(|&i| i < at).last();
                self.cursor.item_index = before.unwrap_or_else(|| music_start(items));
            }
            EditorCommand::JumpMeasureRight => {
                let items = &self.score.staves[self.cursor.staff_index].items;
                let mut i = self.cursor.item_index;
                while i < items.len() {
                    if matches!(items[i], StaffItem::Barline(_)) {
                        self.cursor.item_index = hairpins::skip_marks(items, i + 1);
                        return;
                    }
                    i += 1;
                }
                self.cursor.item_index = items.len();
            }
            EditorCommand::JumpStaffStart => {
                let items = &self.score.staves[self.cursor.staff_index].items;
                self.cursor.item_index = music_start(items);
            }
            EditorCommand::JumpStaffEnd => {
                self.cursor.item_index = self.score.staves[self.cursor.staff_index].items.len();
            }
            EditorCommand::StaffUp => {
                if let Some(staff) = self.staff_beside(true) {
                    self.cursor.staff_index = staff;
                    self.clamp_item_index();
                }
            }
            EditorCommand::StaffDown => {
                if let Some(staff) = self.staff_beside(false) {
                    self.cursor.staff_index = staff;
                    self.clamp_item_index();
                }
            }
            EditorCommand::SelectVoice { voice } => self.select_voice(voice),
            EditorCommand::InsertNote => {
                if self.takes_no_entry(selected) {
                    return;
                }
                self.push_undo();
                let note = self.build_note_event();
                self.enter(StaffItem::Note(note), selected);
                self.clear_one_shot_modifiers();
                self.dirty = true;
            }
            EditorCommand::AddChordNote => {
                let new_note = self.build_note_event();
                let target_idx = self.note_at_cursor();
                if target_idx.is_none() && self.takes_no_entry(selected) {
                    return;
                }
                self.push_undo();
                if let Some(idx) = target_idx {
                    self.stack_note(idx, None);
                    return;
                }
                self.enter(StaffItem::Note(new_note), selected);
                self.clear_one_shot_modifiers();
                self.dirty = true;
            }
            EditorCommand::InsertRest => {
                if self.takes_no_entry(selected) {
                    return;
                }
                self.push_undo();
                if self.entry.grace {
                    self.toggle_grace(); // a rest can't be a grace note
                }
                self.enter(StaffItem::Rest(self.entry.duration), selected);
                self.dirty = true;
            }
            EditorCommand::InsertBarRests { bars } => {
                if self.takes_no_entry(selected) {
                    return;
                }
                self.insert_bar_rests(self.entry_index(selected), bars);
            }
            EditorCommand::InsertBarline => {
                let at = Cursor { item_index: self.entry_index(selected), ..self.cursor };
                if let Some(next) = voices::shared_barline(&self.score, &at) {
                    self.cursor.item_index = next + 1;
                    self.on_sign = false;
                    return;
                }
                self.push_undo();
                let kind = endings::new_barline(&self.score, &at);
                let staff = &mut self.score.staves[self.cursor.staff_index];
                staff.items.insert(at.item_index, StaffItem::Barline(kind));
                self.cursor.item_index = at.item_index + 1;
                self.on_sign = false;
                self.dirty = true;
            }
            EditorCommand::DeleteBefore => {
                if let Some(bars) = self.rest_beside_cursor(false) {
                    self.delete_items(bars);
                    return;
                }
                let items = &self.score.staves[self.cursor.staff_index].items;
                let mut before = self.current_item();
                while let Some(sign) = before.filter(|&i| self.is_first_voices(i)) {
                    before = hairpins::item_before(items, sign);
                }
                // The first clef, key and time signature only go when they are highlighted.
                let Some(idx) = before.filter(|&i| self.on_sign || i >= opening_end(items)) else {
                    return;
                };
                self.push_undo();
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                let idx = dynamics::remove_marks_of(items, idx);
                self.cursor.item_index = idx;
                fermatas::remove_with_fermata(items, idx);
                hairpins::remove_empty(items, &mut self.cursor.item_index);
                self.dirty = true;
            }
            EditorCommand::DeleteAt => {
                if let Some(bars) = self.rest_beside_cursor(true) {
                    self.delete_items(bars);
                    return;
                }
                let items = &self.score.staves[self.cursor.staff_index].items;
                let mut idx = hairpins::skip_marks(items, self.cursor.item_index);
                while self.is_first_voices(idx) {
                    idx = hairpins::skip_marks(items, idx + 1);
                }
                if idx >= items.len() {
                    return;
                }
                self.push_undo();
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                let idx = dynamics::remove_marks_of(items, idx);
                self.cursor.item_index = idx;
                fermatas::remove_with_fermata(items, idx);
                hairpins::remove_empty(items, &mut self.cursor.item_index);
                self.clamp_item_index();
                self.dirty = true;
            }
            EditorCommand::SetDurationBase { base } => {
                self.entry.duration.base = base;
            }
            EditorCommand::ToggleShortest => {
                self.entry.duration.base = match self.entry.duration.base {
                    DurationBase::ThirtySecond => DurationBase::SixtyFourth,
                    _ => DurationBase::ThirtySecond,
                };
            }
            EditorCommand::ToggleGrace => self.toggle_grace(),
            EditorCommand::ToggleDot => {
                self.entry.duration.dots = if self.entry.duration.dots == 1 { 0 } else { 1 };
            }
            EditorCommand::ToggleDoubleDot => {
                self.entry.duration.dots = if self.entry.duration.dots == 2 { 0 } else { 2 };
            }
            EditorCommand::ToggleTuplet { notes } => {
                let tuplet = &mut self.entry.duration.tuplet;
                let on = tuplet.map(|t| t.actual) != Some(notes);
                let time = signatures::in_effect(&self.score, &self.cursor).time;
                *tuplet = Tuplet::usual(notes, time).filter(|_| on);
            }
            EditorCommand::ToggleAccidental { accidental } => {
                self.entry.accidental = if self.entry.accidental == Some(accidental) {
                    None
                } else {
                    Some(accidental)
                };
            }
            EditorCommand::CycleDoubleAccidental => {
                self.entry.accidental = match self.entry.accidental {
                    Some(Accidental::DoubleSharp) => Some(Accidental::DoubleFlat),
                    Some(Accidental::DoubleFlat) => None,
                    _ => Some(Accidental::DoubleSharp),
                };
            }
            EditorCommand::ToggleTie => {
                self.entry.tie = !self.entry.tie;
            }
            EditorCommand::ToggleSlur => {
                self.entry.slur = !self.entry.slur;
            }
            EditorCommand::ToggleStaccato => {
                self.entry.articulations.staccato = !self.entry.articulations.staccato;
            }
            EditorCommand::ToggleAccent => {
                self.entry.articulations.accent = !self.entry.articulations.accent;
            }
            EditorCommand::ToggleTenuto => {
                self.entry.articulations.tenuto = !self.entry.articulations.tenuto;
            }
            EditorCommand::StartLyrics => self.start_lyrics(),
            EditorCommand::EditLyricAt { x, y, or_note } => {
                let (x, y) = (x as f32, y as f32);
                if let Some((staff_index, item_index, verse)) = lyric_entry::at_point(&self.score, &self.page_map(), x, y) {
                    self.cursor = Cursor { staff_index, item_index, pos: self.cursor.pos };
                    self.lyric_verse = Some(verse);
                } else if or_note {
                    self.point_at_item(x, y);
                    self.start_lyrics();
                }
            }
            EditorCommand::TypeLyrics { text } => {
                let Some(verse) = lyric_verse else { return };
                let (score, cursor) = (self.score.clone(), self.cursor);
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                let (at, left_over) =
                    lyric_entry::type_text(items, self.cursor.item_index, verse, &text);
                self.cursor.item_index = at;
                if left_over > 0 {
                    let count = if left_over == 1 { "1 syllable".into() } else { format!("{left_over} syllables") };
                    self.notice = Some(format!("No more notes for the last {count}"));
                }
                self.edited_from(score, cursor);
            }
            EditorCommand::LeaveLyric { text, to } => {
                let Some(verse) = lyric_verse else { return };
                let (score, cursor) = (self.score.clone(), self.cursor);
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                let (at, verse) =
                    lyric_entry::leave(items, self.cursor.item_index, verse, text.as_deref(), to);
                self.cursor.item_index = at;
                self.lyric_verse = (to != LyricMove::Done).then_some(verse);
                self.edited_from(score, cursor);
            }
            EditorCommand::CycleBarline => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                if !endings::cycle_barline(&mut self.score, &self.cursor) {
                    self.notice = Some("Put the cursor on a barline, or right after one".into());
                }
                self.edited_from(score, cursor);
            }
            EditorCommand::SetBarline { kind } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                self.set_barline(kind, selected, first_selected);
                self.edited_from(score, cursor);
            }
            EditorCommand::SetEnding { numbers } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let passes = EndingPasses::from_numbers(numbers);
                endings::set_ending(&mut self.score, &mut self.cursor, passes);
                self.edited_from(score, cursor);
            }
            EditorCommand::ToggleHairpin { kind } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                self.notice = hairpins::toggle(items, &mut self.cursor.item_index, kind);
                self.edited_from(score, cursor);
            }
            EditorCommand::PressDynamic { key } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                if let Some(first) = first_selected {
                    self.cursor.item_index = first;
                }
                self.notice = dynamics::press(items, &mut self.cursor.item_index, key);
                self.edited_from(score, cursor);
            }
            EditorCommand::SetDynamic { marking } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                if let Some(first) = first_selected {
                    self.cursor.item_index = first;
                }
                dynamics::set(items, &mut self.cursor.item_index, marking);
                self.edited_from(score, cursor);
            }
            EditorCommand::SetText { staff, index, text, below } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let Some(on) = self.score.staves.get_mut(staff) else { return };
                let mut elsewhere = 0;
                let at_cursor = staff == cursor.staff_index;
                let at = if at_cursor { &mut self.cursor.item_index } else { &mut elsewhere };
                self.notice = texts::set(&mut on.items, at, index, &text, below);
                self.edited_from(score, cursor);
            }
            EditorCommand::ToggleFermata => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let items = &mut self.score.staves[self.cursor.staff_index].items;
                self.notice = fermatas::toggle(items, &mut self.cursor.item_index);
                self.edited_from(score, cursor);
            }
            EditorCommand::ToggleLineBreak => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                self.notice = line_breaks::toggle(&mut self.score, &mut self.cursor);
                self.edited_from(score, cursor);
            }
            EditorCommand::ToggleRehearsalMark => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let first = Cursor { item_index: first_selected.unwrap_or(cursor.item_index), ..cursor };
                let bar = rehearsal::cursor_bar(&self.score, &first, self.on_sign);
                self.notice = rehearsal::toggle(&mut self.score, &mut self.cursor, bar);
                self.edited_from(score, cursor);
            }
            EditorCommand::SetRehearsalMark { bar, text } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                self.notice = rehearsal::put(&mut self.score, &mut self.cursor, bar, &text);
                self.edited_from(score, cursor);
            }
            EditorCommand::ToggleStem => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let targets = self.chosen_items();
                self.notice = beaming::toggle_stems(&mut self.score, &targets);
                self.edited_from(score, cursor);
            }
            EditorCommand::ToggleCue => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                let mut targets = self.chosen_items();
                targets.retain(|&(staff, i)| !self.score.staves[staff].items[i].notes().is_empty());
                let to_cue = targets.iter().any(|&(staff, i)| !self.score.staves[staff].items[i].is_cue());
                for &(staff, i) in &targets {
                    self.score.staves[staff].items[i].set_cue(to_cue);
                }
                if targets.is_empty() {
                    self.notice = Some("Only notes can be cue notes".into());
                }
                self.edited_from(score, cursor);
            }
            EditorCommand::ToggleFlowMark { mark } => {
                let (score, cursor) = (self.score.clone(), self.cursor);
                jumps::toggle(&mut self.score, &mut self.cursor, mark);
                self.edited_from(score, cursor);
            }
            EditorCommand::SetBeamMode { mode } => self.set_beam_mode(mode),
            EditorCommand::CycleBeamMode => {
                if let Some(current) = self.status().beam_mode {
                    self.set_beam_mode(current.next());
                }
            }
            EditorCommand::SetInstrument {
                staff_index,
                program,
                drums,
            } => {
                let Some(staff) = self.score.staves.get(staff_index) else {
                    return;
                };
                let patch = mixer::with_instrument(&staff.instrument, staff_index, program, drums);
                if patch != staff.instrument {
                    self.push_undo();
                    self.score.staves[staff_index].instrument = patch;
                    self.dirty = true;
                }
            }
            EditorCommand::SetSignature {
                change,
                at_start,
                all_staves,
            } => {
                let selected = first_selected.filter(|_| matches!(change, SignatureChange::Tempo(_)));
                if let Some(first) = selected {
                    self.cursor.item_index = first;
                }
                self.set_signature(change, signatures::Target { at_start, all_staves });
            }
            EditorCommand::EditSetup { change } => self.edit_setup(change),
            EditorCommand::Undo => {
                if let Some(prev) = self.undo_stack.pop() {
                    let current = self.snapshot();
                    self.redo_stack.push(current);
                    self.restore(prev);
                    self.dirty = true;
                }
            }
            EditorCommand::Redo => {
                if let Some(next) = self.redo_stack.pop() {
                    let current = self.snapshot();
                    self.undo_stack.push(current);
                    self.restore(next);
                    self.dirty = true;
                }
            }
            EditorCommand::Arrange { moves, goes_on } => self.arrange(&moves, goes_on),
            EditorCommand::ResetArrangement => self.reset_arrangement(),
            EditorCommand::ShowParts { staves } => self.show_parts(&staves),
            EditorCommand::NewScore => {
                self.load_score(self.new_score.score(), None);
            }
            EditorCommand::Extend { .. }
            | EditorCommand::SelectAll
            | EditorCommand::ClearSelection
            | EditorCommand::DeleteChordNote
            | EditorCommand::PointAt { .. }
            | EditorCommand::HighlightAt { .. }
            | EditorCommand::SelectArea { .. }
            | EditorCommand::Copy
            | EditorCommand::Cut
            | EditorCommand::Paste
            | EditorCommand::Transpose { .. } => unreachable!("handled in selection.rs"),
        }
    }

    fn start_lyrics(&mut self) {
        let items = &self.score.staves[self.cursor.staff_index].items;
        match lyric_entry::start(items, self.cursor.item_index) {
            Some(at) => {
                self.cursor.item_index = at;
                self.lyric_verse = Some(0);
            }
            None => self.notice = Some("Enter some notes first, then type their words".into()),
        }
    }

    /// Item index of the note or chord that `cmd`, just applied, wrote to.
    /// `None` when `cmd` does not enter a pitch.
    pub fn entered_item(&self, cmd: &EditorCommand) -> Option<usize> {
        match cmd {
            EditorCommand::InsertNote => self.current_item(),
            EditorCommand::AddChordNote => {
                self.selected_note().map(|(_, item)| item).or_else(|| self.current_item())
            }
            _ => None,
        }
    }

    /// Index of the sign under the cursor, or else of the item before it.
    fn current_item(&self) -> Option<usize> {
        let items = &self.score.staves[self.cursor.staff_index].items;
        match self.on_sign {
            true => Some(self.cursor.item_index),
            false => hairpins::item_before(items, self.cursor.item_index),
        }
    }

    /// The note or chord right after the cursor.
    pub(crate) fn next_note(&self) -> Option<usize> {
        let items = &self.score.staves[self.cursor.staff_index].items;
        let at = hairpins::skip_marks(items, self.cursor.item_index);
        items.get(at).is_some_and(|i| !i.notes().is_empty()).then_some(at)
    }

    /// The last selected item on the staff with the cursor.
    fn last_selected(&self) -> Option<usize> {
        let selection = self.selection.as_ref().filter(|s| !s.is_empty())?;
        let end = selection.on_staff(self.cursor.staff_index)?.end;
        hairpins::item_before(&self.score.staves[self.cursor.staff_index].items, end)
    }

    /// The first selected note or rest on the staff with the cursor.
    fn first_selected_note(&self) -> Option<usize> {
        let range = self.selection.as_ref()?.on_staff(self.cursor.staff_index)?;
        let items = &self.score.staves[self.cursor.staff_index].items;
        range.into_iter().find(|&i| hairpins::is_played(&items[i]))
    }

    /// The note or rest that a new text stands at: the first selected one, or the next one.
    pub(crate) fn text_owner(&self) -> usize {
        let items = &self.score.staves[self.cursor.staff_index].items;
        self.first_selected_note().unwrap_or_else(|| texts::owner_at(items, self.cursor.item_index))
    }

    /// The bar that a new rehearsal mark goes to.
    pub(crate) fn rehearsal_bar(&self) -> usize {
        rehearsal::cursor_bar(&self.score, &self.first_selected_or_cursor(), self.on_sign)
    }

    fn first_selected_or_cursor(&self) -> Cursor {
        let item_index = self.first_selected_note().unwrap_or(self.cursor.item_index);
        Cursor { item_index, ..self.cursor }
    }

    /// Where the next item goes: after the last selected one, or else at the cursor. After a sign
    /// when that is highlighted.
    fn entry_index(&self, selected: Option<usize>) -> usize {
        let items = &self.score.staves[self.cursor.staff_index].items;
        let at = self.cursor.item_index.min(items.len());
        let place = match selected.or(self.on_sign.then_some(at)) {
            Some(on) => fermatas::marks_end(items, on),
            None => dynamics::before_marks(items, at),
        };
        place.max(opening_end(items))
    }

    /// Whether the cursor is on a barline, clef, signature or the like, where notes and rests
    /// can't be entered. They can after a selection, whatever it ends with.
    fn takes_no_entry(&self, selected: Option<usize>) -> bool {
        selected.is_none() && self.on_sign
    }

    /// Moves a cursor that isn't on a sign to where notes can be entered.
    fn leave_signs(&mut self) {
        let items = &self.score.staves[self.cursor.staff_index].items;
        self.on_sign &= items.get(self.cursor.item_index).is_some_and(caret::is_sign);
        if !self.on_sign {
            self.cursor.item_index = caret::past_signs(items, self.cursor.item_index);
        }
    }

    /// Adds a note or rest where `entry_index` says, behind the signatures at the start of a bar,
    /// and puts the cursor after it.
    fn enter(&mut self, item: StaffItem, selected: Option<usize>) {
        let mut at = self.entry_index(selected);
        let items = &self.score.staves[self.cursor.staff_index].items;
        if selected.is_some_and(|i| caret::is_sign(&items[i])) {
            at = dynamics::before_marks(items, signatures::markings_end(items, at));
        }
        self.cursor.item_index = at;
        self.make_room();
        let at = self.cursor.item_index;
        self.score.staves[self.cursor.staff_index].items.insert(at, item);
        self.cursor.item_index = at + 1;
    }

    /// A repeat starts before the note at the cursor. Other barlines go where the next item would.
    fn set_barline(&mut self, kind: BarlineType, selected: Option<usize>, first_selected: Option<usize>) {
        let staff_index = self.cursor.staff_index;
        let items = &self.score.staves[staff_index].items;
        let starts = kind == BarlineType::RepeatStart;
        let on = first_selected.unwrap_or(self.cursor.item_index);
        let place = if starts { dynamics::before_marks(items, on) } else { self.entry_index(selected) };
        let index = match endings::barline_place(items, self.cursor.item_index, place, kind) {
            BarlinePlace::Opening => {
                self.notice = Some("The music repeats from the beginning without a sign".into());
                return;
            }
            BarlinePlace::Change(index) => index,
            BarlinePlace::Insert(at) => {
                let to = Cursor { item_index: at, ..self.cursor };
                match voices::shared_barline(&self.score, &to) {
                    Some(_) if starts => {
                        self.notice = Some("Put the cursor on the first note of a bar".into());
                        return;
                    }
                    Some(shared) => shared,
                    None => {
                        let ends_staff = !items[at..].iter().any(|i| matches!(i, StaffItem::Barline(_)));
                        let before_cursor = at <= self.cursor.item_index && at < items.len();
                        self.score.staves[staff_index].items.insert(at, StaffItem::Barline(kind));
                        if before_cursor {
                            self.cursor.item_index += 1;
                        } else {
                            self.cursor.item_index = at + 1;
                        }
                        if !ends_staff {
                            return; // the other staves have this barline somewhere else
                        }
                        at
                    }
                }
            }
        };
        let bar = endings::barline_number(&self.score.staves[staff_index].items, index);
        endings::set_barlines(&mut self.score, bar, kind);
    }

    /// Adds the next note to the note or chord at `index`. Grace notes keep their own length.
    pub(crate) fn stack_note(&mut self, index: usize, duration: Option<Duration>) {
        let mut note = self.build_note_event();
        let item = &mut self.score.staves[self.cursor.staff_index].items[index];
        let mut notes = item.notes().to_vec();
        note.beam = notes[0].beam;
        note.grace = notes[0].grace;
        note.cue = notes[0].cue;
        if note.grace != self.entry.grace {
            note.duration = notes[0].duration;
        }
        note.duration = duration.unwrap_or(note.duration);
        if notes.iter().all(|n| n.pos != note.pos) {
            notes.push(note);
            notes.sort_by_key(|n| n.pos);
            *item = StaffItem::Chord(notes);
        }
        self.clear_one_shot_modifiers();
        self.dirty = true;
    }

    fn build_note_event(&self) -> NoteEvent {
        NoteEvent {
            pos: self.cursor.pos,
            duration: self.entry.duration,
            accidental: self.entry.accidental,
            tie: self.entry.tie,
            slur: self.entry.slur,
            articulations: self.entry.articulations,
            grace: self.entry.grace,
            ..NoteEvent::default()
        }
    }

    /// The note or chord right before the cursor, such as the one just entered. Ctrl+Enter stacks
    /// onto it, and beams and stems change it.
    fn note_at_cursor(&self) -> Option<usize> {
        let items = &self.score.staves[self.cursor.staff_index].items;
        self.current_item()
            .filter(|&i| matches!(items[i], StaffItem::Note(_) | StaffItem::Chord(_)))
    }

    /// Staff and item of everything selected, or else of the note at the cursor.
    pub(crate) fn chosen_items(&self) -> Vec<(usize, usize)> {
        match self.selection.as_ref().filter(|s| !s.is_empty()) {
            Some(selection) => (0..self.score.staves.len())
                .flat_map(|s| selection.on_staff(s).into_iter().flatten().map(move |i| (s, i)))
                .collect(),
            None => self.note_at_cursor().map(|i| (self.cursor.staff_index, i)).into_iter().collect(),
        }
    }

    fn beam_target(&self) -> Option<usize> {
        let items = &self.score.staves[self.cursor.staff_index].items;
        self.note_at_cursor().filter(|&i| items[i].is_beamable())
    }

    fn set_beam_mode(&mut self, mode: BeamMode) {
        let Some(idx) = self.beam_target() else {
            return;
        };
        let staff_index = self.cursor.staff_index;
        if self.score.staves[staff_index].items[idx].beam_mode() == mode {
            return;
        }
        self.push_undo();
        self.score.staves[staff_index].items[idx].set_beam_mode(mode);
        self.dirty = true;
    }

    fn set_signature(&mut self, change: SignatureChange, target: signatures::Target) {
        let mut score = self.score.clone();
        let mut cursor = self.cursor;
        let written_on_first = !matches!(change, SignatureChange::Tempo(_))
            && voices::shares_staff(&score.staves, cursor.staff_index);
        if written_on_first {
            let Some(first) = voices::on_first(&score.staves, cursor, target.at_start) else {
                self.notice = Some("Not changed: the top voice doesn't reach this bar yet".into());
                return;
            };
            cursor = first;
        }
        let skipped = signatures::apply(&mut score, &mut cursor, change, target);
        if written_on_first {
            cursor = self.cursor;
        }
        if !skipped.is_empty() {
            self.notice = Some(format!(
                "Not changed on {}, which doesn't reach this bar yet",
                skipped.join(", ")
            ));
        }
        if score == self.score {
            return;
        }
        self.push_undo();
        self.score = score;
        self.cursor = cursor;
        self.dirty = true;
    }

    fn select_voice(&mut self, voice: Voice) {
        let mut next = self.snapshot();
        voices::select(
            &mut next.score,
            &mut next.cursor,
            &mut next.staff_ids,
            self.next_staff_id,
            voice,
        );
        if next.score == self.score {
            self.cursor = next.cursor;
            return;
        }
        voices::sync(&mut next.score, &mut next.cursor);
        // Leaving a voice nothing was entered in takes back the step that added it.
        if self.undo_stack.last().is_some_and(|last| last.score == next.score) {
            self.undo_stack.pop();
        } else {
            self.push_undo();
        }
        self.restore(next);
        self.next_staff_id += 1;
        self.dirty = true;
    }

    /// In a voice below the first one, lets what is about to be entered replace rests.
    fn make_room(&mut self) {
        voices::close_full_bar(&mut self.score, &mut self.cursor);
        let Cursor { staff_index, item_index, .. } = self.cursor;
        if !self.entry.grace && voices::shares_staff(&self.score.staves, staff_index) {
            let ticks = item_ticks(&StaffItem::Rest(self.entry.duration));
            voices::make_room(&mut self.score.staves[staff_index].items, item_index, ticks);
        }
    }

    /// Whether the item at `index` belongs to the first voice of the staff, and can only be
    /// changed there.
    fn is_first_voices(&self, index: usize) -> bool {
        let staff = self.cursor.staff_index;
        let item = self.score.staves[staff].items.get(index);
        voices::shares_staff(&self.score.staves, staff) && item.is_some_and(voices::is_shared_sign)
    }

    fn toggle_grace(&mut self) {
        self.entry.grace = !self.entry.grace;
        std::mem::swap(&mut self.entry.duration, &mut self.other_duration);
    }

    /// Clear per-note accidental/tie flags after insertion while preserving duration and dots.
    fn clear_one_shot_modifiers(&mut self) {
        self.entry.accidental = None;
        self.entry.tie = false;
        self.entry.slur = false;
    }

    fn snapshot(&self) -> UndoSnapshot {
        UndoSnapshot {
            score: self.score.clone(),
            cursor: self.cursor,
            on_sign: self.on_sign,
            staff_ids: self.staff_ids.clone(),
        }
    }

    fn restore(&mut self, snapshot: UndoSnapshot) {
        self.score = snapshot.score;
        self.cursor = snapshot.cursor;
        self.on_sign = snapshot.on_sign;
        self.staff_ids = snapshot.staff_ids;
    }

    fn edit_setup(&mut self, change: SetupChange) {
        let mut next = self.snapshot();
        self.notice = score_setup::apply(
            &mut next.score,
            &mut next.cursor,
            &mut next.staff_ids,
            self.next_staff_id,
            change,
        );
        if next.score != self.score || next.staff_ids != self.staff_ids {
            self.push_undo();
            self.restore(next);
            self.clamp_item_index();
            self.next_staff_id += score_setup::MAX_NEW_STAVES;
            self.dirty = true;
        }
    }

    fn clamp_item_index(&mut self) {
        let items = &self.score.staves[self.cursor.staff_index].items;
        self.cursor.item_index = hairpins::skip_marks(items, self.cursor.item_index);
    }

    pub(crate) fn push_undo(&mut self) {
        self.push_undo_from(self.score.clone(), self.cursor);
    }

    /// Records an edit already made to a score that was `score`, if it changed anything.
    fn edited_from(&mut self, score: Score, cursor: Cursor) {
        if score != self.score {
            self.push_undo_from(score, cursor);
            self.dirty = true;
        }
    }

    fn push_undo_from(&mut self, score: Score, cursor: Cursor) {
        if self.undo_stack.len() >= MAX_UNDO_DEPTH {
            self.undo_stack.remove(0);
        }
        let staff_ids = self.staff_ids.clone();
        self.undo_stack.push(UndoSnapshot { score, cursor, on_sign: self.on_sign, staff_ids });
        self.redo_stack.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_playback_speed_is_not_part_of_the_score() {
        let mut ed = EditorState::new();
        ed.playback_speed = 0.5;
        assert_eq!(ed.status().tempo_bpm, 120);
        assert_eq!(ed.score, Score::new_starter());
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.status().playback_speed, 0.5);
        ed.apply(EditorCommand::NewScore);
        assert_eq!(ed.status().playback_speed, 1.0);
    }

    #[test]
    fn insert_note_chord_rest_barline_and_undo_redo() {
        let mut ed = EditorState::new();
        let initial_len = ed.score.staves[0].items.len();

        ed.apply(EditorCommand::MoveUp); // pos = 1 (C5 in Treble)
        ed.apply(EditorCommand::ToggleAccidental {
            accidental: Accidental::Sharp,
        });
        ed.apply(EditorCommand::InsertNote);

        assert_eq!(ed.score.staves[0].items.len(), initial_len + 1);
        assert!(ed.entry.accidental.is_none()); // cleared after insert
        assert!(ed.dirty);

        // Add another notehead to form a chord
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::MoveUp); // pos = 3
        ed.apply(EditorCommand::AddChordNote);
        match &ed.score.staves[0].items[initial_len] {
            StaffItem::Chord(notes) => {
                assert_eq!(notes.len(), 2);
                assert_eq!(notes[0].pos, 1);
                assert_eq!(notes[1].pos, 3);
            }
            other => panic!("expected Chord, got {other:?}"),
        }

        // Rest + Barline
        ed.apply(EditorCommand::InsertRest);
        assert_eq!(ed.status().bar_number, 1);
        ed.apply(EditorCommand::InsertBarline);
        assert_eq!(ed.score.staves[0].items.len(), initial_len + 3);
        assert_eq!(ed.status().bar_number, 2);

        // Jump left across barline
        ed.apply(EditorCommand::JumpMeasureLeft);
        assert_eq!(ed.cursor.item_index, initial_len);
        assert_eq!(ed.status().bar_number, 1);

        // Undo removes barline, redo restores it
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.score.staves[0].items.len(), initial_len + 2);
        ed.apply(EditorCommand::Redo);
        assert_eq!(ed.score.staves[0].items.len(), initial_len + 3);
    }

    #[test]
    fn ctrl_enter_adds_to_the_note_before_the_cursor() {
        let mut ed = EditorState::new();
        let start = ed.score.staves[0].items.len();

        // Enter two separate notes at pos 0 and pos 2
        ed.apply(EditorCommand::InsertNote); // index = start
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::InsertNote); // index = start + 1

        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::MoveLeft); // between the second and the third
        assert_eq!(ed.cursor.item_index, start + 2);

        // Move up and press Ctrl+Enter — must attach to note at start + 1, NOT start!
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::MoveUp); // pos = 4
        ed.apply(EditorCommand::AddChordNote);

        assert!(matches!(
            &ed.score.staves[0].items[start],
            StaffItem::Note(n) if n.pos == 0
        ));
        match &ed.score.staves[0].items[start + 1] {
            StaffItem::Chord(notes) => {
                assert_eq!(notes.len(), 2);
                assert_eq!(notes[0].pos, 2);
                assert_eq!(notes[1].pos, 4);
            }
            other => panic!("expected Chord at current cursor index, got {other:?}"),
        }
    }

    #[test]
    fn entered_item_points_at_the_note_just_written() {
        let mut ed = EditorState::new();
        let start = ed.score.staves[0].items.len();
        let enter = |ed: &mut EditorState, cmd: EditorCommand| {
            ed.apply(cmd.clone());
            ed.entered_item(&cmd)
        };
        assert_eq!(enter(&mut ed, EditorCommand::InsertNote), Some(start));
        // Stacked from the trailing slot onto the note just entered.
        ed.apply(EditorCommand::MoveUp);
        assert_eq!(enter(&mut ed, EditorCommand::AddChordNote), Some(start));
        // Inserted between two notes.
        ed.apply(EditorCommand::InsertNote);
        ed.cursor.item_index = start + 1;
        assert_eq!(enter(&mut ed, EditorCommand::InsertNote), Some(start + 1));
        // Stacked onto the note before the cursor.
        assert_eq!(enter(&mut ed, EditorCommand::AddChordNote), Some(start + 1));
        assert_eq!(enter(&mut ed, EditorCommand::InsertRest), None);
    }

    #[test]
    fn beam_mode_applies_to_note_at_cursor_and_undoes() {
        let mut ed = EditorState::new();
        let start = ed.score.staves[0].items.len();
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(ed.status().beam_mode, None); // Quarter notes have no beam

        ed.apply(EditorCommand::SetDurationBase {
            base: DurationBase::Eighth,
        });
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(ed.status().beam_mode, Some(BeamMode::Auto));

        // On the trailing slot this edits the note just entered.
        ed.apply(EditorCommand::CycleBeamMode);
        assert_eq!(ed.status().beam_mode, Some(BeamMode::Join));

        // Noteheads added to a chord take on its beaming, even below the existing note.
        ed.apply(EditorCommand::MoveDown);
        ed.apply(EditorCommand::AddChordNote);
        let chord = &ed.score.staves[0].items[start + 1];
        assert!(chord.notes().iter().all(|n| n.beam == BeamMode::Join));

        ed.apply(EditorCommand::SetBeamMode {
            mode: BeamMode::Flag,
        });
        assert_eq!(ed.status().beam_mode, Some(BeamMode::Flag));
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.status().beam_mode, Some(BeamMode::Join));
    }

    #[test]
    fn switching_staves_clamps_cursor() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::StaffDown);
        assert_eq!(ed.cursor.staff_index, 1);
        assert_eq!(ed.cursor.item_index, ed.score.staves[1].items.len());
    }

    #[test]
    fn warns_once_before_replacing_a_file_it_could_not_fully_read() {
        let mut ed = EditorState::new();
        ed.load_document(LoadedDocument {
            score: Score::new_starter(),
            save_path: Some("theirs.musicxml".to_string()),
            unsupported: vec!["lyrics".to_string()],
        });
        assert!(!ed.dirty);
        assert!(ed.saving_loses_content("theirs.musicxml"));
        assert!(!ed.saving_loses_content("copy.musicxml"));
        ed.mark_saved("theirs.musicxml".to_string());
        assert!(!ed.saving_loses_content("theirs.musicxml"));
    }

    #[test]
    fn converted_scores_start_unsaved_and_without_a_path() {
        let mut ed = EditorState::new();
        ed.load_document(LoadedDocument {
            score: Score::new_starter(),
            save_path: None,
            unsupported: Vec::new(),
        });
        assert!(ed.dirty);
        assert_eq!(ed.file_path, None);
    }

    #[test]
    fn cue_notes_go_on_and_off() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::ToggleCue);
        assert!(ed.status().notice.is_some());
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::ToggleCue);
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::AddChordNote);
        ed.apply(EditorCommand::InsertNote);
        let cues = |ed: &EditorState| -> Vec<bool> {
            let items = ed.score.staves[0].items.iter().filter(|i| !i.notes().is_empty());
            items.map(|i| i.notes().iter().all(|n| n.cue)).collect()
        };
        assert_eq!(cues(&ed), [true, false], "the next note is a normal one");
        ed.apply(EditorCommand::SelectAll);
        ed.apply(EditorCommand::ToggleCue);
        assert_eq!(cues(&ed), [true, true]);
        ed.apply(EditorCommand::ToggleCue);
        assert_eq!(cues(&ed), [false, false]);
        ed.apply(EditorCommand::Undo);
        assert_eq!(cues(&ed), [true, true]);
    }

    #[test]
    fn grace_notes_have_their_own_duration() {
        let mut ed = EditorState::new();
        let start = ed.score.staves[0].items.len();
        ed.apply(EditorCommand::SetDurationBase { base: DurationBase::Half });
        ed.apply(EditorCommand::ToggleGrace);
        ed.apply(EditorCommand::SetDurationBase { base: DurationBase::Sixteenth });
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::ToggleGrace);
        ed.apply(EditorCommand::InsertNote);
        // Stacking onto a grace note follows it, whatever is set for the next note.
        ed.apply(EditorCommand::MoveUp);
        ed.cursor.item_index = start + 1;
        ed.apply(EditorCommand::AddChordNote);
        let items = &ed.score.staves[0].items;
        assert!(items[start].notes().len() == 2 && items[start].is_grace());
        for note in items[start].notes() {
            assert_eq!(note.duration.base, DurationBase::Sixteenth);
            assert!(note.grace);
        }
        assert!(!items[start + 1].is_grace());
        assert_eq!(items[start + 1].notes()[0].duration.base, DurationBase::Half);

        ed.apply(EditorCommand::ToggleGrace);
        ed.cursor.item_index = start + 2;
        ed.apply(EditorCommand::InsertRest);
        assert!(!ed.entry.grace);
        assert!(matches!(ed.score.staves[0].items[start + 2], StaffItem::Rest(d) if d.base == DurationBase::Half));
    }

    #[test]
    fn pressing_the_shortest_duration_again_gives_64ths() {
        let mut ed = EditorState::new();
        for base in [DurationBase::ThirtySecond, DurationBase::SixtyFourth, DurationBase::ThirtySecond] {
            ed.apply(EditorCommand::ToggleShortest);
            assert_eq!(ed.entry.duration.base, base);
        }
    }

    #[test]
    fn typing_lyrics_can_be_undone_in_place() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::StartLyrics);
        assert!(ed.lyric_verse.is_none() && ed.status().notice.is_some());
        let start = ed.cursor.item_index;
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::InsertNote);
        ed.dirty = false;

        ed.apply(EditorCommand::StartLyrics);
        assert_eq!((ed.lyric_verse, ed.cursor.item_index), (Some(0), start));
        assert!(!ed.dirty);
        ed.apply(EditorCommand::TypeLyrics { text: "A-".into() });
        assert_eq!(ed.cursor.item_index, start + 1);
        assert!(ed.dirty);
        ed.apply(EditorCommand::Undo);
        assert_eq!((ed.lyric_verse, ed.cursor.item_index), (Some(0), start));
        assert!(ed.score.staves[0].items[start].lyrics().is_empty());

        ed.apply(EditorCommand::LeaveLyric { text: Some("la".into()), to: LyricMove::Done });
        assert_eq!(ed.lyric_verse, None);
        assert_eq!(ed.score.staves[0].items[start].lyrics()[0].text, "la");
        // Any other command ends typing too.
        ed.apply(EditorCommand::StartLyrics);
        ed.apply(EditorCommand::MoveRight);
        assert_eq!(ed.lyric_verse, None);
    }

    #[test]
    fn wedge_marks_are_passed_over_when_moving_and_deleting() {
        let crescendo = EditorCommand::ToggleHairpin { kind: HairpinKind::Crescendo };
        let mut ed = EditorState::new();
        let start = ed.score.staves[0].items.len();
        ed.apply(crescendo.clone());
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::InsertNote);
        ed.apply(crescendo);
        assert_eq!(ed.score.staves[0].items.len(), start + 4);
        assert_eq!(ed.cursor.item_index, start + 4);

        // One step per note, there and back
        ed.apply(EditorCommand::MoveLeft);
        assert_eq!(ed.cursor.item_index, start + 2);
        ed.apply(EditorCommand::MoveRight);
        assert_eq!(ed.cursor.item_index, start + 4);

        // The note just entered can still get a chord note, and is heard.
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::AddChordNote);
        assert!(matches!(ed.score.staves[0].items[start + 2], StaffItem::Chord(_)));
        assert_eq!(ed.entered_item(&EditorCommand::AddChordNote), Some(start + 2));

        // A replaced last note stays under the wedge, which goes away with its last note.
        ed.apply(EditorCommand::DeleteBefore);
        ed.apply(EditorCommand::InsertNote);
        assert!(matches!(ed.score.staves[0].items[start + 2], StaffItem::Note(_)));
        ed.apply(EditorCommand::DeleteBefore);
        ed.apply(EditorCommand::DeleteBefore);
        assert_eq!(ed.score.staves[0].items.len(), start);
        assert_eq!(ed.cursor.item_index, start);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.score.staves[0].items.len(), start + 3);
    }

    /// `EditorState` with these pitches as quarter notes on the first staff; `None` is a barline.
    fn with_music(sketch: &[Option<i32>]) -> EditorState {
        let mut ed = EditorState::new();
        ed.score.staves[0].items.extend(sketch.iter().map(|pos| match pos {
            Some(pos) => StaffItem::Note(NoteEvent { pos: *pos, ..NoteEvent::default() }),
            None => StaffItem::Barline(crate::model::BarlineType::Single),
        }));
        ed
    }

    fn sketch(ed: &EditorState) -> Vec<Option<i32>> {
        let items = ed.score.staves[0].items[3..].iter();
        items.map(|i| i.notes().first().map(|n| n.pos)).collect()
    }

    fn enter_at(ed: &mut EditorState, pos: i32) {
        ed.cursor.pos = pos;
        ed.apply(EditorCommand::InsertNote);
    }

    #[test]
    fn enter_adds_a_note_at_the_cursor() {
        let mut ed = with_music(&[Some(1), Some(2)]);
        ed.cursor.item_index = 4;
        // Going on from there keeps the order in which the notes were entered.
        enter_at(&mut ed, 5);
        enter_at(&mut ed, 6);
        assert_eq!(sketch(&ed), [Some(1), Some(5), Some(6), Some(2)]);
        assert_eq!(ed.cursor.item_index, 6);
        ed.apply(EditorCommand::InsertBarline);
        enter_at(&mut ed, 7);
        assert_eq!(sketch(&ed), [Some(1), Some(5), Some(6), None, Some(7), Some(2)]);
        // Backspace takes them back one by one.
        (0..3).for_each(|_| ed.apply(EditorCommand::DeleteBefore));
        assert_eq!(sketch(&ed), [Some(1), Some(5), Some(2)]);
        enter_at(&mut ed, 8);
        assert_eq!(sketch(&ed), [Some(1), Some(5), Some(8), Some(2)]);

        // After the last note, and before the first one
        ed.cursor.item_index = 7;
        enter_at(&mut ed, 3);
        assert_eq!((sketch(&ed)[4], ed.cursor.item_index), (Some(3), 8));
        ed.apply(EditorCommand::JumpStaffStart);
        enter_at(&mut ed, 9);
        assert_eq!(sketch(&ed)[..2], [Some(9), Some(1)]);
    }

    #[test]
    fn nothing_is_entered_on_barlines_and_signatures() {
        let mut ed = with_music(&[Some(1), None, Some(2), None]);
        let score = ed.score.clone();
        for sign in [0, 1, 2, 4, 6] {
            (ed.cursor.item_index, ed.on_sign) = (sign, true);
            for cmd in [EditorCommand::InsertNote, EditorCommand::AddChordNote, EditorCommand::InsertRest] {
                ed.apply(cmd);
                assert_eq!((&ed.score, ed.cursor.item_index, ed.on_sign), (&score, sign, true));
            }
        }
        assert!(!ed.dirty && !ed.status().can_undo);
        // The place after a barline is one step on.
        ed.cursor.item_index = 4;
        ed.apply(EditorCommand::MoveRight);
        enter_at(&mut ed, 5);
        enter_at(&mut ed, 6);
        assert_eq!(sketch(&ed), [Some(1), None, Some(5), Some(6), Some(2), None]);

        // Behind the barline's fermata and the signatures of the bar
        let mut ed = with_music(&[Some(1), None, Some(2)]);
        let signs = [StaffItem::Fermata, StaffItem::KeySignature(2)];
        ed.score.staves[0].items.splice(5..5, signs.clone());
        (ed.cursor.item_index, ed.on_sign) = (6, true);
        ed.apply(EditorCommand::MoveRight);
        enter_at(&mut ed, 5);
        assert_eq!(ed.score.staves[0].items[5..7], signs);
        assert_eq!(sketch(&ed)[4..], [Some(5), Some(2)]);
    }

    #[test]
    fn deleting_leaves_a_place_to_enter() {
        // The only note of a bar, the first one, and one after a new clef in the middle
        for (key, after) in [(EditorCommand::DeleteBefore, 1), (EditorCommand::DeleteAt, 0)] {
            let mut ed = with_music(&[Some(1), None, Some(2), None]);
            for (at, expected) in [(5, [Some(1), None, Some(7), None]), (3, [Some(7), None, Some(7), None])] {
                ed.cursor.item_index = at + after;
                ed.apply(key.clone());
                enter_at(&mut ed, 7);
                assert_eq!(sketch(&ed), expected);
            }
            let mut ed = with_music(&[Some(1), Some(2), None]);
            ed.score.staves[0].items.insert(4, StaffItem::Clef(ClefType::Bass));
            ed.cursor.item_index = 5 + after;
            ed.apply(key);
            enter_at(&mut ed, 7);
            assert_eq!(sketch(&ed), [Some(1), None, Some(7), None]);
        }
    }

    #[test]
    fn enter_goes_on_after_a_selection() {
        use crate::selection::Extent;
        let mut ed = with_music(&[Some(1), Some(2), Some(3)]);
        let select_two = |ed: &mut EditorState| {
            ed.cursor.item_index = 3;
            (0..2).for_each(|_| ed.apply(EditorCommand::Extend { to: Extent::Right }));
        };
        select_two(&mut ed);
        enter_at(&mut ed, 5);
        assert_eq!(sketch(&ed), [Some(1), Some(2), Some(5), Some(3)]);
        select_two(&mut ed);
        ed.apply(EditorCommand::DeleteBefore);
        enter_at(&mut ed, 6);
        assert_eq!(sketch(&ed), [Some(6), Some(5), Some(3)]);
    }

    #[test]
    fn the_cursor_goes_between_the_notes_and_onto_the_signs() {
        let mut ed = with_music(&[Some(1), Some(2), None, Some(3), None, None]);
        (ed.cursor.item_index, ed.on_sign) = (1, true); // key signature
        let mut stops = Vec::new();
        while ed.cursor.item_index < ed.score.staves[0].items.len() {
            ed.apply(EditorCommand::MoveRight);
            stops.push((ed.cursor.item_index, ed.on_sign));
        }
        let expected = [
            (2, true), (3, false), (4, false), (5, false), (5, true),
            (6, false), (7, false), (7, true),
            (8, false), (8, true), (9, false), // an empty bar has one place
        ];
        assert_eq!(stops, expected);
        for stop in expected.iter().rev().skip(1) {
            ed.apply(EditorCommand::MoveLeft);
            assert_eq!((ed.cursor.item_index, ed.on_sign), *stop);
        }
        // By bars, to the start of this one first
        ed.cursor.item_index = 7;
        for expected in [6, 3, 3] {
            ed.apply(EditorCommand::JumpMeasureLeft);
            assert_eq!(ed.cursor.item_index, expected);
        }
        ed.apply(EditorCommand::JumpMeasureRight);
        assert_eq!((ed.cursor.item_index, ed.on_sign), (6, false));
    }

    #[test]
    fn enter_and_backspace_work_as_in_a_text() {
        let mut ed = with_music(&[Some(1), None, Some(2)]);
        ed.cursor.item_index = 4; // at the end of the bar
        enter_at(&mut ed, 5);
        enter_at(&mut ed, 6);
        assert_eq!(sketch(&ed), [Some(1), Some(5), Some(6), None, Some(2)]);
        assert_eq!(ed.cursor.item_index, 6);
        assert_eq!(ed.entered_item(&EditorCommand::InsertNote), Some(5));
        ed.apply(EditorCommand::DeleteBefore);
        assert_eq!((sketch(&ed)[2], ed.cursor.item_index), (None, 5));
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.cursor.item_index, 6);

        // Before the first note, the signatures stay unless one is highlighted.
        let mut opening = with_music(&[Some(1)]);
        opening.cursor.item_index = 3;
        opening.apply(EditorCommand::DeleteBefore);
        assert_eq!((opening.score.staves[0].items.len(), opening.dirty), (4, false));
        opening.apply(EditorCommand::MoveLeft);
        opening.apply(EditorCommand::DeleteBefore);
        assert_eq!(opening.score.staves[0].items.len(), 3);

        // Dots are for the next note. The first note of the bar keeps its dynamic.
        ed.score.staves[0].items.insert(7, StaffItem::Dynamic(crate::model::DynamicMarking::F));
        ed.cursor.item_index = 8;
        ed.apply(EditorCommand::ToggleDot);
        assert_eq!(ed.entry.duration.dots, 1);
        enter_at(&mut ed, 7);
        enter_at(&mut ed, 8);
        assert_eq!(sketch(&ed)[4..], [Some(7), Some(8), None, Some(2)]);

        ed.apply(EditorCommand::InsertBarline);
        assert_eq!(sketch(&ed)[4..], [Some(7), Some(8), None, None, Some(2)]);
        ed.apply(EditorCommand::DeleteBefore);
        assert_eq!(sketch(&ed)[4..], [Some(7), Some(8), None, Some(2)]);
    }

    #[test]
    fn a_chosen_barline_ends_the_bar_or_changes_the_one_there() {
        let mut ed = with_music(&[Some(1)]);
        ed.score.staves[1].items = ed.score.staves[0].items.clone();
        ed.cursor.item_index = 3;
        let set = |ed: &mut EditorState, kind| ed.apply(EditorCommand::SetBarline { kind });
        let bars = |ed: &EditorState, staff: usize| -> Vec<BarlineType> {
            let items = ed.score.staves[staff].items.iter();
            items.filter_map(|i| if let StaffItem::Barline(kind) = i { Some(*kind) } else { None }).collect()
        };
        set(&mut ed, BarlineType::RepeatStart);
        assert!(ed.notice.is_some());
        assert!(!ed.dirty);

        ed.cursor.item_index = 4;
        set(&mut ed, BarlineType::RepeatEnd);
        assert_eq!(bars(&ed, 0), [BarlineType::RepeatEnd]);
        set(&mut ed, BarlineType::Double); // right after it, so that one
        assert_eq!(bars(&ed, 0), [BarlineType::Double]);
        enter_at(&mut ed, 5);
        ed.cursor.item_index = 5;
        set(&mut ed, BarlineType::RepeatStart); // before that note
        assert_eq!(bars(&ed, 0), [BarlineType::RepeatStart]);
        ed.apply(EditorCommand::MoveRight);
        set(&mut ed, BarlineType::Final); // after it
        assert_eq!(bars(&ed, 0), [BarlineType::RepeatStart, BarlineType::Final]);
        ed.apply(EditorCommand::Undo);
        assert_eq!(bars(&ed, 0), [BarlineType::RepeatStart]);

        // Another staff has the same bar, so its barline follows.
        ed.score.staves[1].items.push(StaffItem::Barline(BarlineType::Single));
        ed.cursor.item_index = 5;
        set(&mut ed, BarlineType::RepeatStart);
        ed.apply(EditorCommand::MoveRight);
        set(&mut ed, BarlineType::Double);
        assert_eq!(bars(&ed, 1), [BarlineType::RepeatStart]);
    }

    #[test]
    fn lyrics_start_where_the_mouse_points() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::InsertNote);
        let first = ed.score.staves[0].items.len() - 2;
        ed.apply(EditorCommand::EditLyricAt { x: 0, y: 0, or_note: false });
        assert_eq!(ed.lyric_verse, None);
        // On the first note, not in a line of lyrics
        let xs = crate::selection::item_xs(&ed.score);
        let x = xs[0][first] as i32 + 16;
        let y = crate::layout::first_staff_top(&ed.score) as i32 + 24;
        ed.apply(EditorCommand::EditLyricAt { x, y, or_note: false });
        assert_eq!(ed.lyric_verse, None);
        ed.apply(EditorCommand::EditLyricAt { x, y, or_note: true });
        assert_eq!((ed.lyric_verse, ed.cursor.item_index), (Some(0), first));
    }
}
