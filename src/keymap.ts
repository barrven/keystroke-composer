import type { SignatureKind } from "./signatures";
import type { ThemeChoice } from "./themes";
import type { EditorCommand, Extent, Interval, MusicFontId } from "./types";
import type { ZoomChange } from "./zoom";

export type MenuName = "file" | "edit" | "view" | "insert" | "help";

export type KeyAction =
  | { kind: "editor"; cmd: EditorCommand }
  | { kind: "menu"; which: MenuName }
  | { kind: "new" }
  | { kind: "save"; as: boolean }
  | { kind: "open" }
  | { kind: "print" }
  | { kind: "exportPdf" }
  | { kind: "exit" }
  | { kind: "export" }
  | { kind: "settings" }
  | { kind: "theme"; to: ThemeChoice }
  /** One long line or pages; the other one when left out. */
  | { kind: "view"; pages?: boolean }
  /** Starts or ends adjusting the layout of the pages. */
  | { kind: "arrange" }
  /** Opens the panel that chooses which parts show. */
  | { kind: "parts" }
  | { kind: "barWarnings" }
  | { kind: "barNumbers"; interval: number }
  | { kind: "zoom"; to: ZoomChange }
  | { kind: "font"; font: MusicFontId }
  | { kind: "shortcuts" }
  | { kind: "feedback" }
  | { kind: "about" }
  | { kind: "github" }
  | { kind: "setup"; at: "title" | "sound" }
  | { kind: "mute" }
  | { kind: "solo" }
  | { kind: "signature"; which: SignatureKind }
  | { kind: "text"; below: boolean }
  | { kind: "rehearsal" }
  | { kind: "ending" }
  | { kind: "barRests" }
  | { kind: "jumps" }
  | { kind: "transpose" }
  | { kind: "play"; fromCursor: boolean }
  | { kind: "playbackTempo" }
  | { kind: "stop" };

const MENU_KEYS: Record<string, MenuName> = { f: "file", e: "edit", v: "view", i: "insert", h: "help" };

/** With Shift, the keys that move the cursor select what it passes. */
function move(e: KeyboardEvent, plain: EditorCommand, to: Extent): KeyAction {
  return { kind: "editor", cmd: e.shiftKey ? { action: "Extend", to } : plain };
}

function transpose(by: Interval): KeyAction {
  return { kind: "editor", cmd: { action: "Transpose", by } };
}

export function tuplet(notes: number): KeyAction {
  return { kind: "editor", cmd: { action: "ToggleTuplet", notes } };
}

/**
 * NoteWorthy-style single-keystroke bindings.
 * Note: `6` again after a 32nd selects a 64th; `3` selects Quarter duration; `t` toggles Triplet and `Shift+T` sets the tempo.
 * With Ctrl, 1 to 3 are the voices and 4 to 9 tuplets of that many notes.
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
      case "e":
        return { kind: "export" };
      case ",":
        return { kind: "settings" };
      case "i":
        return { kind: "setup", at: "title" };
      case "m":
        return { kind: "setup", at: "sound" };
      case "n":
        return { kind: "new" };
      case "arrowleft":
        return move(e, { action: "JumpMeasureLeft" }, "BarLeft");
      case "arrowright":
        return move(e, { action: "JumpMeasureRight" }, "BarRight");
      case "arrowup":
        return transpose({ Steps: e.shiftKey ? 7 : 1 });
      case "arrowdown":
        return transpose({ Steps: e.shiftKey ? -7 : -1 });
      case "1":
        return { kind: "editor", cmd: { action: "SelectVoice", voice: "Top" } };
      case "2":
        return { kind: "editor", cmd: { action: "SelectVoice", voice: "Middle" } };
      case "3":
        return { kind: "editor", cmd: { action: "SelectVoice", voice: "Bottom" } };
      case "4":
      case "5":
      case "6":
      case "7":
      case "8":
      case "9":
        return tuplet(Number(e.key));
      case "=":
      case "+":
        return { kind: "zoom", to: "in" };
      case "-":
      case "_":
        return { kind: "zoom", to: "out" };
      case "0":
        return { kind: "zoom", to: "reset" };
      case "t":
        return { kind: e.shiftKey ? "playbackTempo" : "transpose" };
      case "g":
        return { kind: "editor", cmd: { action: "ToggleCue" } };
      case "a":
        return { kind: "editor", cmd: { action: "SelectAll" } };
      case "c":
        return { kind: "editor", cmd: { action: "Copy" } };
      case "x":
        return { kind: "editor", cmd: { action: "Cut" } };
      case "v":
        return { kind: "editor", cmd: { action: "Paste" } };
      case "enter":
        return { kind: "editor", cmd: { action: "AddChordNote" } };
      case "backspace":
      case "delete":
        return { kind: "editor", cmd: { action: "DeleteChordNote" } };
      case ".":
        return { kind: "editor", cmd: { action: "ToggleDoubleDot" } };
      default:
        return null;
    }
  }

  const menu = e.altKey && MENU_KEYS[e.key.toLowerCase()];
  if (menu) return { kind: "menu", which: menu };
  if (e.altKey && e.key === "ArrowUp") return transpose({ Semitones: 1 });
  if (e.altKey && e.key === "ArrowDown") return transpose({ Semitones: -1 });

  switch (e.key) {
    case "F1":
      return { kind: "shortcuts" };
    case "F5":
      return { kind: "play", fromCursor: !e.shiftKey };
    case "F6":
      return { kind: e.shiftKey ? "solo" : "mute" };
    case "Escape":
      return { kind: "stop" };
    case "ArrowUp":
      return move(e, { action: "MoveUp" }, "StaffUp");
    case "ArrowDown":
      return move(e, { action: "MoveDown" }, "StaffDown");
    case "ArrowLeft":
      return move(e, { action: "MoveLeft" }, "Left");
    case "ArrowRight":
      return move(e, { action: "MoveRight" }, "Right");
    case "Home":
      return move(e, { action: "JumpStaffStart" }, "StaffStart");
    case "End":
      return move(e, { action: "JumpStaffEnd" }, "StaffEnd");
    case "PageUp":
      return move(e, { action: "StaffUp" }, "StaffUp");
    case "PageDown":
      return move(e, { action: "StaffDown" }, "StaffDown");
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
      return tuplet(3);
    case "g":
    case "G":
      return { kind: "editor", cmd: { action: "ToggleGrace" } };
    case "l":
    case "L":
      return { kind: "editor", cmd: { action: "StartLyrics" } };
    case "x":
    case "X":
      return { kind: "text", below: e.shiftKey };
    case "h":
    case "H": {
      const kind = e.shiftKey ? "Diminuendo" : "Crescendo";
      return { kind: "editor", cmd: { action: "ToggleHairpin", kind } };
    }
    case "p":
    case "P": {
      const key = e.shiftKey ? "MezzoPiano" : "Piano";
      return { kind: "editor", cmd: { action: "PressDynamic", key } };
    }
    case "f":
    case "F": {
      const key = e.shiftKey ? "MezzoForte" : "Forte";
      return { kind: "editor", cmd: { action: "PressDynamic", key } };
    }
    case "a":
    case "A":
      if (e.shiftKey) return { kind: "rehearsal" };
      return { kind: "editor", cmd: { action: "ToggleRehearsalMark" } };
    case "r":
    case "R":
      return { kind: "barRests" };
    case "e":
    case "E":
      return { kind: "ending" };
    case "d":
    case "D":
      return { kind: "jumps" };
    case "u":
    case "U":
      return { kind: "editor", cmd: { action: "ToggleFermata" } };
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
    case "s":
    case "S":
      return { kind: "editor", cmd: { action: "ToggleStem" } };
    case "n":
    case "N":
      return { kind: "editor", cmd: { action: "ToggleLineBreak" } };
    case "v":
    case "V":
      return { kind: e.shiftKey ? "arrange" : "view" };
    case "i":
    case "I":
      return { kind: "parts" };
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
