import { applyCommand } from "./bridge";
import { resolveFont } from "./canvas";
import type { DrawPrimitive, EditorCommand, EditorFrame, LyricMove } from "./types";

/** The text field on the score for typing words under the notes. Rust decides where it goes. */

interface LyricsHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface LyricsField {
  /** Whether words are being typed. */
  active(): boolean;
  /** Keeps the text and closes the field. */
  finish(): Promise<void>;
  show(frame: EditorFrame): void;
  /** Whether there is a word at this place on the page. */
  at(x: number, y: number): boolean;
}

/** Ctrl shortcuts that edit the text rather than the score. */
export const TEXT_SHORTCUTS = ["a", "c", "v", "x", "backspace", "delete", "arrowleft", "arrowright"];

export function createLyricsField(host: LyricsHost): LyricsField {
  const input = document.getElementById("lyric-input") as HTMLInputElement;
  const button = document.getElementById("btn-lyrics")!;
  const legend = document.getElementById("statusbar")!;
  const verse = document.getElementById("lyric-verse")!;
  const measure = document.createElement("canvas").getContext("2d")!;
  let words: Extract<DrawPrimitive, { type: "Text" }>[] = [];
  let active = false;
  /** Text of the syllable as the score has it. */
  let loaded = "";
  /** Commands on their way. The field is brought in line when the last one is back. */
  let waiting = 0;
  let queue: Promise<void> = Promise.resolve();

  /** Sends commands one after the other, so that fast typing keeps its order. */
  function send(cmd: EditorCommand): Promise<void> {
    // Whatever is typed from here on is for the next note.
    input.value = "";
    loaded = "";
    waiting += 1;
    queue = queue.then(async () => {
      try {
        const frame = await applyCommand(cmd);
        waiting -= 1;
        host.update(frame);
      } catch (err) {
        waiting -= 1;
        host.toast(String(err));
      }
    });
    return queue;
  }

  /** Leaves the text alone unless it was edited, also when it isn't known yet. */
  const leave = (to: LyricMove) =>
    send({ action: "LeaveLyric", text: input.value === loaded ? null : input.value, to });

  function finish(): Promise<void> {
    if (!active) return queue;
    active = false;
    return leave("Done");
  }

  function takeTyped(): void {
    if (/[\s-]/.test(input.value)) void send({ action: "TypeLyrics", text: input.value });
  }

  input.addEventListener("input", (e) => {
    if (!(e as InputEvent).isComposing) takeTyped();
  });
  input.addEventListener("compositionend", takeTyped);

  input.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    const own = (action?: () => void) => {
      e.stopPropagation();
      if (action) {
        e.preventDefault();
        action();
      }
    };
    const { selectionStart: from, selectionEnd: to, value } = input;
    const untouched = value === loaded && from === 0 && to === value.length;

    // AltGr also reports Ctrl, and types a character.
    if ((e.ctrlKey || e.metaKey) && !e.altKey) {
      const key = e.key.toLowerCase();
      if (key === "z" || key === "y") {
        // Undo typing first, then what is in the score.
        if (value !== loaded) return own();
        const redo = key === "y" || e.shiftKey;
        return own(() => void send({ action: redo ? "Redo" : "Undo" }));
      }
      if (TEXT_SHORTCUTS.includes(key) || key === "control" || key === "meta") return own();
      return; // a shortcut of the app, which ends typing
    }

    switch (e.key) {
      case "Escape":
      case "Enter":
        return own(() => void finish());
      case "ArrowUp":
        return own(() => void leave("VerseUp"));
      case "ArrowDown":
        return own(() => void leave("VerseDown"));
      case "Tab":
        return own(() => void leave(e.shiftKey ? "Previous" : "Next"));
      case "ArrowLeft":
        return to === 0 || untouched ? own(() => void leave("Previous")) : own();
      case "ArrowRight":
        return from === value.length || untouched ? own(() => void leave("Next")) : own();
      case "Backspace":
        return value === "" ? own(() => void leave("Back")) : own();
      case " ":
        // Stepping over a syllable that is already there leaves its hyphen alone.
        if (untouched) return own(() => void leave("Forward"));
        break;
      case "-":
        if (untouched) input.setSelectionRange(value.length, value.length);
        break;
      case "Alt":
        return own(() => {}); // would open the window menu
      case "PageUp":
      case "PageDown":
        return;
    }
    if (!/^F\d/.test(e.key)) own();
  });

  input.addEventListener("blur", () => {
    // Not when the whole window loses the keyboard
    if (document.hasFocus()) void finish();
  });

  return {
    active: () => active,
    finish,
    at: (x, y) =>
      words.some((word) => {
        if (y < word.y - word.size || y > word.y + word.size * 0.3) return false;
        measure.font = resolveFont(word.font, word.size, "Leland");
        return Math.abs(x - word.x) <= measure.measureText(word.text).width / 2 + 3;
      }),
    show: (frame) => {
      words = frame.scene.primitives.filter(
        (p) => p.type === "Text" && p.font === "lyric" && p.text !== "-",
      ) as typeof words;
      if (waiting > 0) return;
      const field = frame.scene.lyric_field;
      const hadFocus = document.activeElement === input;
      active = field !== null;
      input.classList.toggle("hidden", field === null);
      button.setAttribute("aria-pressed", String(active));
      legend.classList.toggle("typing-lyrics", active);
      if (!field) {
        if (hadFocus) host.focusScore();
        return;
      }
      input.style.left = `${field.x}px`;
      input.style.top = `${field.y}px`;
      verse.textContent = `Verse ${field.verse + 1}`;
      input.setAttribute("aria-label", `Lyrics, verse ${field.verse + 1}`);
      const typed = input.value;
      loaded = field.text;
      if (!typed) input.value = field.text;
      if (!hadFocus) input.focus({ preventScroll: true });
      if (!typed) input.select();
      input.scrollIntoView({ block: "nearest", inline: "nearest" });
    },
  };
}
