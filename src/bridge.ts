import { Channel, invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import type {
  EditorCommand,
  EditorFrame,
  Exported,
  ExportFormat,
  FoundCopy,
  ImportProgress,
  InstrumentFamily,
  MixerStaff,
  PageSetup,
  PaperSize,
  Part,
  PlaybackStart,
  PrintJob,
  PrintOptions,
  SaveOutcome,
  ScoreSetup,
  Settings,
} from "./types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** Opens a web page in the browser. The address must be allowed in capabilities/default.json. */
export async function openLink(url: string): Promise<void> {
  if (isTauriRuntime()) await openUrl(url);
  else window.open(url, "_blank", "noopener");
}

export async function getFrame(): Promise<EditorFrame> {
  if (!isTauriRuntime()) {
    return fallbackNoticeFrame();
  }
  return invoke<EditorFrame>("get_frame");
}

/**
 * Lays the score out for a window with this much room, on one line or, with `pages`, on pages,
 * where `arranging` asks for what can be moved by hand.
 */
export async function setView(width: number, pages: PageSetup | null, arranging: boolean): Promise<EditorFrame> {
  if (!isTauriRuntime()) {
    return fallbackNoticeFrame();
  }
  return invoke<EditorFrame>("set_view", { width, pages, arranging });
}

export async function applyCommand(cmd: EditorCommand): Promise<EditorFrame> {
  if (!isTauriRuntime()) {
    return fallbackNoticeFrame();
  }
  return invoke<EditorFrame>("apply_command", { cmd });
}

export async function saveScore(path: string, allowLoss: boolean): Promise<SaveOutcome> {
  return invoke<SaveOutcome>("save_score", { path, allowLoss });
}

export async function openScore(path: string): Promise<EditorFrame> {
  return invoke<EditorFrame>("open_score", { path });
}

/** Reads sheet music from a PDF file. Returns null if `cancelImport` stopped it. */
export async function importPdf(
  path: string,
  onProgress: (progress: ImportProgress) => void,
): Promise<EditorFrame | null> {
  return invoke<EditorFrame | null>("import_pdf", { path, onProgress: new Channel(onProgress) });
}

export async function cancelImport(): Promise<void> {
  return invoke("cancel_import");
}

/** Unsaved work that an earlier run of the app left behind, the newest first. */
export async function findUnsavedWork(): Promise<FoundCopy | null> {
  return invoke<FoundCopy | null>("find_unsaved_work");
}

export async function recoverWork(id: string): Promise<EditorFrame> {
  return invoke<EditorFrame>("recover_work", { id });
}

export async function discardWork(id: string): Promise<void> {
  await invoke("discard_work", { id });
}

/** To call before closing the window, once the score is saved or given up. */
export async function finishSession(): Promise<void> {
  await invoke("finish_session");
}

export async function getSettings(): Promise<Settings | null> {
  return isTauriRuntime() ? invoke<Settings>("get_settings") : null;
}

/** Applies and saves the settings. */
export async function changeSettings(settings: Settings): Promise<void> {
  if (isTauriRuntime()) await invoke("change_settings", { settings });
}

/** Lets the user hear a volume before it is saved. */
export async function tryVolume(percent: number): Promise<void> {
  if (isTauriRuntime()) await invoke("try_volume", { percent });
}

export async function printLayout(options: PrintOptions): Promise<PrintJob> {
  return invoke<PrintJob>("print_layout", { options });
}

/** The parts that can be shown or printed on their own. */
export async function getParts(): Promise<Part[]> {
  return isTauriRuntime() ? invoke<Part[]>("get_parts") : [];
}

/** Saves the prepared print view as a PDF. Returns the path written. */
export async function exportPdf(path: string, paper: PaperSize): Promise<string> {
  return invoke<string>("export_pdf", { path, paper });
}

/** Writes a copy of the score for another program. */
export async function exportScore(path: string, format: ExportFormat): Promise<Exported> {
  return invoke<Exported>("export_score", { path, format });
}

export async function play(fromCursor: boolean): Promise<PlaybackStart> {
  if (!isTauriRuntime()) {
    throw new Error("Playback requires the Tauri desktop shell (npm run tauri dev).");
  }
  return invoke<PlaybackStart>("play", { fromCursor });
}

export async function stopPlayback(): Promise<void> {
  if (!isTauriRuntime()) return;
  await invoke("stop_playback");
}

/** Sets how fast the score is played, as a part of its written tempo. Returns the speed set. */
export async function setPlaybackSpeed(speed: number): Promise<number> {
  return isTauriRuntime() ? invoke<number>("set_playback_speed", { speed }) : speed;
}

/** Seconds from the start of the score at its written tempo, or `null` when nothing is playing. */
export async function playbackPosition(): Promise<number | null> {
  return invoke<number | null>("playback_position");
}

export async function getInstruments(): Promise<InstrumentFamily[]> {
  return isTauriRuntime() ? invoke<InstrumentFamily[]>("get_instruments") : [];
}

export async function getScoreSetup(): Promise<ScoreSetup> {
  if (!isTauriRuntime()) return { title: "", composer: "", lyricist: "", comments: "", staves: [], current: 0 };
  return invoke<ScoreSetup>("get_score_setup");
}

/** Mutes or unmutes a staff, or the one with the cursor when `staffIndex` is left out. */
export async function toggleMute(staffIndex?: number): Promise<MixerStaff[]> {
  return isTauriRuntime() ? invoke<MixerStaff[]>("toggle_mute", { staffIndex }) : [];
}

/** Solos or unsolos a staff, or the one with the cursor when `staffIndex` is left out. */
export async function toggleSolo(staffIndex?: number): Promise<MixerStaff[]> {
  return isTauriRuntime() ? invoke<MixerStaff[]>("toggle_solo", { staffIndex }) : [];
}

function fallbackNoticeFrame(): EditorFrame {
  return {
    scene: {
      width: 900,
      height: 300,
      scale: 1,
      pages: [],
      staff_space: 12,
      bar_warnings: [],
      lyric_field: null,
      cursor: { x: 0, y: 0, height: 0 },
      caret: null,
      names: [],
      text_at_cursor: [],
      rehearsal_at_cursor: null,
      movables: [],
      primitives: [
        {
          type: "Text",
          x: 48,
          y: 80,
          text: "Keystroke Composer",
          size: 26,
          color: "ink",
          font: "title",
          align: "left",
        },
        {
          type: "Text",
          x: 48,
          y: 122,
          text: "Browser preview mode — run `npm run tauri dev` to connect the Rust score & layout engine.",
          size: 13.5,
          color: "muted",
          font: "ui",
          align: "left",
        },
      ],
    },
    status: {
      staff_index: 0,
      staff_name: "Preview",
      voice: "Top",
      voices: ["Top"],
      clef: "Treble",
      bar_number: 1,
      item_index: 0,
      item_count: 0,
      pos: 0,
      pitch_label: "-",
      duration_base: "Quarter",
      duration_label: "Quarter",
      dots: 0,
      tuplet: null,
      grace: false,
      accidental: null,
      accidental_label: "",
      tie: false,
      slur: false,
      staccato: false,
      accent: false,
      tenuto: false,
      beam_mode: null,
      can_beam: false,
      beamed: false,
      key_fifths: 0,
      time_numerator: 4,
      time_denominator: 4,
      tempo_bpm: 120,
      tempo_words: "",
      playback_speed: 1,
      ending: null,
      next_ending: 1,
      flow_marks: [],
      next_rehearsal: "A",
      notice: null,
      has_selection: false,
      context: "Entry",
      arranged: false,
      parts: 1,
      parts_shown: 1,
      dirty: false,
      can_undo: false,
      can_redo: false,
    },
    file_path: null,
    unsupported: [],
    playhead: null,
  };
}
