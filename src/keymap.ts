import type { SignatureKind } from "./signatures";
import type { EditorCommand } from "./types";

export type KeyAction =
  | { kind: "editor"; cmd: EditorCommand }
  | { kind: "new" }
  | { kind: "save"; as: boolean }
  | { kind: "open" }
  | { kind: "print" }
  | { kind: "exportPdf" }
  | { kind: "settings" }
  | { kind: "mixer" }
  | { kind: "mute" }
  | { kind: "solo" }
  | { kind: "signature"; which: SignatureKind }
  | { kind: "ending" }
  | { kind: "play"; fromCursor: boolean }
  | { kind: "stop" };

/**
 * NoteWorthy-style single-keystroke bindings.
 * Note: `6` again after a 32nd selects a 64th; `3` selects Quarter duration; `t` toggles Triplet and `Shift+T` sets the tempo.
 */
export function mapKeyEvent(e: KeyboardEvent): KeyAction | null {
  const ctrl = e.ctrlKey || e.metaKey;

  if (ctrl) {
    switch (e.key.toLowerCase()) {
      case "z":
        return { kind: "editor", cmd: { action: e.shiftKey ? "Redo" : "Undo" } };
      case "y":
        return { kind: "editor", cmd: { action: "Redo" } };
      case "s":
        return { kind: "save", as: e.shiftKey };
      case "o":
        return { kind: "open" };
      case "p":
        return { kind: e.shiftKey ? "exportPdf" : "print" };
      case ",":
        return { kind: "settings" };
      case "m":
        return { kind: "mixer" };
      case "n":
        return { kind: "new" };
      case "arrowleft":
        return { kind: "editor", cmd: { action: "JumpMeasureLeft" } };
      case "arrowright":
        return { kind: "editor", cmd: { action: "JumpMeasureRight" } };
      case "enter":
        return { kind: "editor", cmd: { action: "AddChordNote" } };
      case ".":
        return { kind: "editor", cmd: { action: "ToggleDoubleDot" } };
      default:
        return null;
    }
  }

  switch (e.key) {
    case "F5":
      return { kind: "play", fromCursor: e.shiftKey };
    case "F6":
      return { kind: e.shiftKey ? "solo" : "mute" };
    case "Escape":
      return { kind: "stop" };
    case "ArrowUp":
      return { kind: "editor", cmd: { action: "MoveUp" } };
    case "ArrowDown":
      return { kind: "editor", cmd: { action: "MoveDown" } };
    case "ArrowLeft":
      return { kind: "editor", cmd: { action: "MoveLeft" } };
    case "ArrowRight":
      return { kind: "editor", cmd: { action: "MoveRight" } };
    case "PageUp":
      return { kind: "editor", cmd: { action: "StaffUp" } };
    case "PageDown":
      return { kind: "editor", cmd: { action: "StaffDown" } };
    case "Enter":
      return { kind: "editor", cmd: { action: "InsertNote" } };
    case " ":
      return { kind: "editor", cmd: { action: "InsertRest" } };
    case "Tab":
      return { kind: "editor", cmd: { action: e.shiftKey ? "CycleBarline" : "InsertBarline" } };
    case "Backspace":
      return { kind: "editor", cmd: { action: "DeleteBefore" } };
    case "Delete":
      return { kind: "editor", cmd: { action: "DeleteAt" } };
    case "1":
      return { kind: "editor", cmd: { action: "SetDurationBase", base: "Whole" } };
    case "2":
      return { kind: "editor", cmd: { action: "SetDurationBase", base: "Half" } };
    case "3":
      return { kind: "editor", cmd: { action: "SetDurationBase", base: "Quarter" } };
    case "4":
      return { kind: "editor", cmd: { action: "SetDurationBase", base: "Eighth" } };
    case "5":
      return { kind: "editor", cmd: { action: "SetDurationBase", base: "Sixteenth" } };
    case "6":
      return { kind: "editor", cmd: { action: "ToggleShortest" } };
    case ".":
      return { kind: "editor", cmd: { action: "ToggleDot" } };
    case "t":
    case "T":
      // Shift is checked on its own, so Caps Lock doesn't turn T into Shift+T.
      if (e.shiftKey) return { kind: "signature", which: "tempo" };
      return { kind: "editor", cmd: { action: "ToggleTriplet" } };
    case "g":
    case "G":
      return { kind: "editor", cmd: { action: "ToggleGrace" } };
    case "l":
    case "L":
      return { kind: "editor", cmd: { action: "StartLyrics" } };
    case "h":
    case "H": {
      const kind = e.shiftKey ? "Diminuendo" : "Crescendo";
      return { kind: "editor", cmd: { action: "ToggleHairpin", kind } };
    }
    case "e":
    case "E":
      return { kind: "ending" };
    case "c":
    case "C":
      return { kind: "signature", which: "clef" };
    case "k":
    case "K":
      return { kind: "signature", which: "key" };
    case "m":
    case "M":
      return { kind: "signature", which: "time" };
    case "b":
    case "B":
      return { kind: "editor", cmd: { action: "CycleBeamMode" } };
    case "7":
      return { kind: "editor", cmd: { action: "ToggleAccidental", accidental: "Sharp" } };
    case "8":
      return { kind: "editor", cmd: { action: "ToggleAccidental", accidental: "Flat" } };
    case "9":
      return { kind: "editor", cmd: { action: "ToggleAccidental", accidental: "Natural" } };
    case "0":
      return { kind: "editor", cmd: { action: "CycleDoubleAccidental" } };
    case ";":
      return { kind: "editor", cmd: { action: "ToggleTie" } };
    case "/":
      return { kind: "editor", cmd: { action: "ToggleSlur" } };
    case "'":
      return { kind: "editor", cmd: { action: "ToggleStaccato" } };
    case ">":
      return { kind: "editor", cmd: { action: "ToggleAccent" } };
    case "_":
      return { kind: "editor", cmd: { action: "ToggleTenuto" } };
    default:
      return null;
  }
}
