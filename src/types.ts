export type DurationBase =
  | "Whole"
  | "Half"
  | "Quarter"
  | "Eighth"
  | "Sixteenth"
  | "ThirtySecond"
  | "SixtyFourth";

export type Accidental =
  | "DoubleFlat"
  | "Flat"
  | "Natural"
  | "Sharp"
  | "DoubleSharp";

export type BeamMode = "Auto" | "Join" | "Break" | "Flag";

/** One of up to three voices on a staff; see `voices.rs`. */
export type Voice = "Top" | "Middle" | "Bottom";

export type ClefType = "Treble" | "Bass" | "Alto" | "Tenor" | "Percussion";

export type MusicFontId = "Leland" | "Bravura" | "Petaluma";

export type PaperSize = "Letter" | "A4";

export type SignatureChange =
  | { kind: "Clef"; value: ClefType }
  | { kind: "Key"; value: number }
  | { kind: "Time"; value: { numerator: number; denominator: number } }
  | { kind: "Tempo"; value: { bpm: number; words: string } };

/** Where to go from a syllable; see `lyric_entry.rs`. */
export type LyricMove =
  | "Next"
  | "Previous"
  | "Forward"
  | "Back"
  | "VerseUp"
  | "VerseDown"
  | "Done";

/** Where a selection grows or shrinks to. */
export type Extent =
  | "Left"
  | "Right"
  | "BarLeft"
  | "BarRight"
  | "StaffStart"
  | "StaffEnd"
  | "StaffUp"
  | "StaffDown";

/** How far to transpose; negative is down. Steps go along the notes of the key. */
export type Interval = { Semitones: number } | { Steps: number };

/** Staves are counted from the top, from 0; see `score_setup.rs`. */
export type SetupChange =
  | { kind: "Title"; value: string }
  | { kind: "Composer"; value: string }
  | { kind: "Lyricist"; value: string }
  | { kind: "Comments"; value: string }
  | { kind: "AddStaff"; value: ClefType }
  | { kind: "AddPiano" }
  | { kind: "RemoveStaff"; value: number }
  | { kind: "MoveStaff"; value: { staff: number; up: boolean } }
  | { kind: "RenameStaff"; value: { staff: number; name: string } }
  | { kind: "RenameGroup"; value: { staff: number; name: string } }
  | { kind: "JoinStaff"; value: { staff: number; joined: boolean } }
  | { kind: "SetGroupStyle"; value: { staff: number; style: StaffJoin } }
  | { kind: "SetTransposition"; value: { staff: number; semitones: number } };

/** How a staff is joined to the one above it. */
export type StaffJoin = "Apart" | "Brace" | "Bracket" | "Choir";

export type BarlineType = "Single" | "Double" | "RepeatStart" | "RepeatEnd" | "Final";

export type DynamicMarking = "Ppp" | "Pp" | "P" | "Mp" | "Mf" | "F" | "Ff" | "Fff";

export type FlowMark =
  | "Segno"
  | "Coda"
  | "Fine"
  | "ToCoda"
  | "DaCapo"
  | "DaCapoAlFine"
  | "DaCapoAlCoda"
  | "DalSegno"
  | "DalSegnoAlFine"
  | "DalSegnoAlCoda";

/** What the keys act on; see `context.rs`. */
export type InputContext =
  | "Entry"
  | "AfterNote"
  | "AfterBarline"
  | "Barline"
  | "Clef"
  | "Key"
  | "Time"
  | "Tempo"
  | "OtherSign"
  | "Note"
  | "Chord"
  | "Rest"
  | "PickedNote"
  | "GhostNote"
  | "Selection";

export type EditorCommand =
  | { action: "MoveUp" }
  | { action: "MoveDown" }
  | { action: "MoveLeft" }
  | { action: "MoveRight" }
  | { action: "JumpMeasureLeft" }
  | { action: "JumpMeasureRight" }
  | { action: "JumpStaffStart" }
  | { action: "JumpStaffEnd" }
  | { action: "StaffUp" }
  | { action: "StaffDown" }
  | { action: "SelectVoice"; voice: Voice }
  | { action: "Extend"; to: Extent }
  | { action: "SelectAll" }
  | { action: "ClearSelection" }
  | { action: "PointAt"; x: number; y: number; extend: boolean }
  | { action: "HighlightAt"; x: number; y: number }
  | { action: "SelectArea"; x1: number; y1: number; x2: number; y2: number }
  | { action: "Copy" }
  | { action: "Cut" }
  | { action: "Paste" }
  | { action: "Transpose"; by: Interval }
  | { action: "InsertNote" }
  | { action: "AddChordNote" }
  | { action: "InsertRest" }
  | { action: "InsertBarRests"; bars: number }
  | { action: "InsertBarline" }
  | { action: "DeleteBefore" }
  | { action: "DeleteAt" }
  | { action: "DeleteChordNote" }
  | { action: "SetDurationBase"; base: DurationBase }
  | { action: "ToggleShortest" }
  | { action: "ToggleGrace" }
  | { action: "ToggleDot" }
  | { action: "ToggleDoubleDot" }
  | { action: "ToggleTuplet"; notes: number }
  | { action: "ToggleAccidental"; accidental: Accidental }
  | { action: "CycleDoubleAccidental" }
  | { action: "ToggleTie" }
  | { action: "ToggleSlur" }
  | { action: "ToggleStaccato" }
  | { action: "ToggleAccent" }
  | { action: "ToggleTenuto" }
  | { action: "StartLyrics" }
  | { action: "EditLyricAt"; x: number; y: number; or_note: boolean }
  | { action: "TypeLyrics"; text: string }
  | { action: "LeaveLyric"; text: string | null; to: LyricMove }
  | { action: "CycleBarline" }
  | { action: "SetBarline"; kind: BarlineType }
  | { action: "SetEnding"; numbers: number[] }
  | { action: "ToggleHairpin"; kind: "Crescendo" | "Diminuendo" }
  | { action: "PressDynamic"; key: "Piano" | "Forte" | "MezzoPiano" | "MezzoForte" }
  | { action: "SetDynamic"; marking: DynamicMarking }
  | { action: "SetText"; staff: number; index: number; text: string; below: boolean }
  | { action: "ToggleFermata" }
  | { action: "ToggleLineBreak" }
  | { action: "ToggleRehearsalMark" }
  /** Bars are counted from 0. An empty text removes the mark. */
  | { action: "SetRehearsalMark"; bar: number; text: string }
  | { action: "ToggleStem" }
  | { action: "ToggleCue" }
  | { action: "ToggleFlowMark"; mark: FlowMark }
  | { action: "SetBeamMode"; mode: BeamMode }
  | { action: "CycleBeamMode" }
  | { action: "SetInstrument"; staff_index: number; program: number; drums: boolean }
  | { action: "SetSignature"; change: SignatureChange; at_start: boolean; all_staves: boolean }
  /** Distances from where things go by themselves, in tenths of a unit of the scene. */
  | { action: "Arrange"; moves: { element: LayoutElement; dx: number; dy: number }[]; goes_on: boolean }
  | { action: "ResetArrangement" }
  /** Shows the parts with these staves and hides the others. */
  | { action: "ShowParts"; staves: number[] }
  | { action: "EditSetup"; change: SetupChange }
  | { action: "Undo" }
  | { action: "Redo" }
  | { action: "NewScore" };

export type DrawPrimitive =
  | {
      type: "Brace";
      x: number;
      top: number;
      bottom: number;
      width: number;
      color: string;
    }
  | {
      type: "Line";
      x1: number;
      y1: number;
      x2: number;
      y2: number;
      color: string;
      width: number;
    }
  | {
      type: "Rect";
      x: number;
      y: number;
      w: number;
      h: number;
      radius: number;
      fill: string | null;
      stroke: string | null;
    }
  | {
      type: "Ellipse";
      cx: number;
      cy: number;
      rx: number;
      ry: number;
      rotation: number;
      fill: string | null;
      stroke: string | null;
      stroke_width: number;
    }
  | {
      type: "ArcCurve";
      x1: number;
      y1: number;
      cx: number;
      cy: number;
      x2: number;
      y2: number;
      color: string;
      width: number;
    }
  | {
      type: "Text";
      x: number;
      y: number;
      text: string;
      size: number;
      color: string;
      font: string;
      align: CanvasTextAlign;
    }
  | {
      type: "NoteStem";
      notehead_x: number;
      y_start: number;
      y_end: number;
      up: boolean;
      flag_count: number;
      color: string;
      scale: number;
    }
  | {
      type: "Beam";
      x1: number;
      y1: number;
      x2: number;
      y2: number;
      up: boolean;
      thickness: number;
      color: string;
      scale: number;
    };

/** Something on the page that can be moved by hand; see `arrange.rs`. */
export type LayoutElement =
  | { kind: "Heading"; heading: "Title" | "Composer" | "Lyricist" | "Copyright" }
  | {
      kind: "Item";
      staff: number;
      index: number;
      part: "Mark" | "Column" | "Slur" | "Wedge" | "Line" | { Syllable: number };
    }
  | { kind: "Gap"; staff: number };

/** Where an element is. Notes on one beat are one element in several places. */
export interface Movable {
  element: LayoutElement;
  axis: "Both" | "Sideways" | "Upright";
  name: string;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Units of the scene that it goes for each unit it is moved by. */
  scale: number;
  /** How far it was moved, in tenths of a unit. */
  dx: number;
  dy: number;
}

/** Paper and staff size of the page view; see `page_view.rs`. */
export interface PageSetup {
  paper: PaperSize;
  staff_mm: number;
}

export interface LayoutScene {
  width: number;
  height: number;
  /** How large the scene is shown when it isn't zoomed. */
  scale: number;
  /** The sheets of paper in page view. Without any, the scene is one sheet. */
  pages: { x: number; y: number; width: number; height: number }[];
  staff_space: number;
  primitives: DrawPrimitive[];
  /** Marks at the start of bars with the wrong number of beats. */
  bar_warnings: DrawPrimitive[];
  /** The syllable being typed: the center of its text and its baseline. */
  lyric_field: { verse: number; text: string; x: number; y: number } | null;
  /** The part of the page to keep in view: the center of the cursor, and its staff. */
  cursor: { x: number; y: number; height: number };
  /** The blinking line between two notes: its center and its top. */
  caret: { x: number; y: number; height: number } | null;
  /** The title, the staff names and the texts, which can be changed where they are. */
  names: NameLabel[];
  /** The text above and the one below the staff at the cursor, empty where there is none yet. */
  text_at_cursor: NameLabel[];
  /** The rehearsal mark of the cursor's bar, empty where there is none yet. */
  rehearsal_at_cursor: NameLabel | null;
  /** What can be moved, while the layout is adjusted. */
  movables: Movable[];
}

/** What a `NameLabel` names. Staves are counted from the top, from 0. */
export type Labeled =
  | { kind: "Title" }
  | { kind: "Staff"; staff: number }
  /** The one name for all staves of a group, in page view. */
  | { kind: "Group"; staff: number }
  /** With its baseline on either side of the staff. */
  | { kind: "Text"; staff: number; index: number; below: boolean; above_y: number; below_y: number }
  /** Bars are counted from 0. */
  | { kind: "Rehearsal"; bar: number };

/** The score's title, the name of a staff, a text on it or a rehearsal mark; see `layout.rs`. */
export interface NameLabel {
  what: Labeled;
  text: string;
  /** The text as it looks on the page. */
  drawn: string;
  x: number;
  /** Baseline of the text. */
  y: number;
  size: number;
  font: string;
  /** Which end of the text is at `x`. */
  align: "left" | "center" | "right";
}

/** Primitives with their own origin and scale: one system, or the text around the music. */
export interface PrintBlock {
  x: number;
  y: number;
  scale: number;
  primitives: DrawPrimitive[];
}

/** A score laid out on pages. All sizes are in points. */
export interface PrintLayout {
  width: number;
  height: number;
  /** Height of a staff in millimeters: less than asked for when a system would not fit. */
  staff_mm: number;
  staff_space: number;
  pages: { blocks: PrintBlock[] }[];
}

export interface PrintJob {
  title: string;
  /** Name of the part, unless it is the whole score. */
  part: string | null;
  layout: PrintLayout;
}

export interface PrintOptions {
  paper: PaperSize;
  staff_mm: number;
  /** Staves of the part to print; all of them when empty. */
  staves: number[];
}

/** The staves one player reads from. */
export interface Part {
  name: string;
  staves: number[];
  /** Whether it is on the page; see `shown_parts.rs`. */
  shown: boolean;
}

export interface StatusSnapshot {
  staff_index: number;
  staff_name: string;
  /** The voice with the cursor, and those the staff has. */
  voice: Voice;
  voices: Voice[];
  clef: ClefType;
  bar_number: number;
  item_index: number;
  item_count: number;
  pos: number;
  pitch_label: string;
  duration_base: DurationBase;
  duration_label: string;
  dots: number;
  /** Number of parts of the tuplet that the next notes belong to. */
  tuplet: number | null;
  grace: boolean;
  accidental: Accidental | null;
  accidental_label: string;
  tie: boolean;
  slur: boolean;
  staccato: boolean;
  accent: boolean;
  tenuto: boolean;
  /** Null without a beamable note at the cursor or in the selection, or when they differ. */
  beam_mode: BeamMode | null;
  can_beam: boolean;
  /** Whether any of those notes is under a beam. */
  beamed: boolean;
  /** Sharps (positive) or flats (negative) of the key at the cursor. */
  key_fifths: number;
  time_numerator: number;
  time_denominator: number;
  tempo_bpm: number;
  /** Words of the tempo mark at the cursor, if one is there. */
  tempo_words: string;
  /** How fast the score is played, as a part of its written tempo. */
  playback_speed: number;
  /** Numbers of the ending that starts in this bar, such as "1, 2". */
  ending: string | null;
  next_ending: number;
  /** Repeat directions of this bar, whichever staff they are on. */
  flow_marks: FlowMark[];
  /** The label that a new rehearsal mark here would most likely have. */
  next_rehearsal: string;
  /** Something the user should know about the last command. */
  notice: string | null;
  has_selection: boolean;
  context: InputContext;
  /** Whether anything on the page was moved by hand. */
  arranged: boolean;
  /** How many parts the score has, and how many of them are on the page. */
  parts: number;
  parts_shown: number;
  dirty: boolean;
  can_undo: boolean;
  can_redo: boolean;
}

/** Where and when to draw the playhead on one staff. */
export interface PlayheadTrack {
  height: number;
  steps: { seconds: number; x: number; y: number }[];
  end_seconds: number;
}

export interface PlaybackStart {
  start_seconds: number;
  tracks: PlayheadTrack[];
}

/** How far reading a PDF file is. */
export interface ImportProgress {
  /** Counted from 1. */
  page: number;
  pages: number;
  /** Of the whole file, from 0 to 1. */
  done: number;
}

export interface EditorFrame {
  scene: LayoutScene;
  status: StatusSnapshot;
  file_path: string | null;
  /** What the opened file has that the score could not keep, such as "lyrics (12)". */
  unsupported: string[];
  /** New places for the playheads, when notes have moved on the page while playing. */
  playhead: PlayheadTrack[] | null;
}

/** One staff with its sound. */
export interface MixerStaff {
  /** Index of its first voice in the score. */
  staff_index: number;
  name: string;
  program: number;
  drums: boolean;
  muted: boolean;
  solo: boolean;
}

export interface SetupStaff extends MixerStaff {
  id: number;
  clef: ClefType;
  /** Half steps from the written to the sounding note. */
  transposition: number;
  joined: StaffJoin;
}

/** What the score setup window shows. */
export interface ScoreSetup {
  title: string;
  composer: string;
  lyricist: string;
  /** Notes about the score, which are saved but not printed. */
  comments: string;
  staves: SetupStaff[];
  /** Index of the staff with the cursor. */
  current: number;
}

export interface InstrumentFamily {
  name: string;
  first_program: number;
  instruments: string[];
}

export interface SaveOutcome {
  /** Nothing was saved: replacing the opened file would drop `frame.unsupported`. */
  needs_confirmation: boolean;
  frame: EditorFrame;
}


/** Formats for other programs, besides PDF. */
export type ExportFormat = "NoteWorthy" | "Midi";

export interface Exported {
  path: string;
  /** What will be different in the other program. */
  differences: string[];
}

export type StartingStaves =
  | "TrebleAndBass"
  | "Treble"
  | "Bass"
  | "Piano"
  | "VoiceAndPiano"
  | "Choir"
  | "StringQuartet";

/** What holds for the whole app; see settings.rs. */
export interface Settings {
  entry_sounds: boolean;
  /** Percent. */
  volume: number;
  alt_enters_note: boolean;
  /** 0 for never. */
  autosave_seconds: number;
  /** Bars from one bar number to the next, or 0 for none. */
  bar_number_interval: number;
  new_score: { staves: StartingStaves; tempo: number; composer: string };
}

/** Unsaved work left behind by a crash. */
export interface FoundCopy {
  id: string;
  title: string;
  file_path: string | null;
  /** Seconds since 1970. */
  saved_at: number;
}
