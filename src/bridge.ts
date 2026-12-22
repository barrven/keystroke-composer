import { invoke } from "@tauri-apps/api/core";
import type { EditorCommand, EditorFrame } from "./types";

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function getFrame(): Promise<EditorFrame> {
  if (!isTauriRuntime()) {
    return fallbackNoticeFrame();
  }
  return invoke<EditorFrame>("get_frame");
}

export async function applyCommand(cmd: EditorCommand): Promise<EditorFrame> {
  if (!isTauriRuntime()) {
    return fallbackNoticeFrame();
  }
  return invoke<EditorFrame>("apply_command", { cmd });
}

export async function saveKsc(path: string): Promise<EditorFrame> {
  if (!isTauriRuntime()) {
    throw new Error("Saving .ksc files requires the Tauri desktop shell (npm run tauri dev).");
  }
  return invoke<EditorFrame>("save_ksc", { path });
}

export async function loadKsc(path: string): Promise<EditorFrame> {
  if (!isTauriRuntime()) {
    throw new Error("Opening .ksc files requires the Tauri desktop shell (npm run tauri dev).");
  }
  return invoke<EditorFrame>("load_ksc", { path });
}

function fallbackNoticeFrame(): EditorFrame {
  return {
    scene: {
      width: 900,
      height: 300,
      staff_space: 12,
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
      clef: "Treble",
      bar_number: 1,
      item_index: 0,
      item_count: 0,
      pos: 0,
      pitch_label: "-",
      duration_base: "Quarter",
      duration_label: "Quarter",
      dots: 0,
      triplet: false,
      accidental: null,
      accidental_label: "",
      tie: false,
      slur: false,
      staccato: false,
      accent: false,
      tenuto: false,
      beam_mode: null,
      dirty: false,
      can_undo: false,
      can_redo: false,
    },
    file_path: null,
  };
}
