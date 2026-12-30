import { applyCommand } from "./bridge";
import type { ClefType, EditorFrame, SignatureChange } from "./types";

/** Toolbar buttons and drop-down panels that set the clef, key, time signature and tempo. */

export type SignatureKind = "clef" | "key" | "time" | "tempo";

const KINDS: SignatureKind[] = ["clef", "key", "time", "tempo"];
const CLEFS: ClefType[] = ["Treble", "Bass", "Alto", "Tenor", "Percussion"];
/** Major and relative minor names, from 7 flats to 7 sharps. */
const KEYS: [major: string, minor: string][] = [
  ["C♭", "A♭m"],
  ["G♭", "E♭m"],
  ["D♭", "B♭m"],
  ["A♭", "Fm"],
  ["E♭", "Cm"],
  ["B♭", "Gm"],
  ["F", "Dm"],
  ["C", "Am"],
  ["G", "Em"],
  ["D", "Bm"],
  ["A", "F♯m"],
  ["E", "C♯m"],
  ["B", "G♯m"],
  ["F♯", "D♯m"],
  ["C♯", "A♯m"],
];
const TIMES = ["2/4", "3/4", "4/4", "5/4", "2/2", "3/8", "6/8", "9/8", "12/8"];
/** Common descriptions with their usual range and a tempo to suggest, in quarter notes per minute. */
const TEMPOS: [words: string, from: number, to: number, usual: number][] = [
  ["Largo", 40, 60, 50],
  ["Adagio", 60, 76, 70],
  ["Andante", 76, 108, 88],
  ["Moderato", 108, 120, 112],
  ["Allegretto", 112, 124, 116],
  ["Allegro", 120, 168, 132],
  ["Vivace", 140, 176, 160],
  ["Presto", 168, 200, 184],
];
const NOTE_VALUES = [1, 2, 4, 8, 16, 32];
const MAX_BEATS = 32;
const MIN_BPM = 10;
const MAX_BPM = 400;

interface SignatureHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface SignaturePanels {
  toggle(kind: SignatureKind): void;
  /** Whether a key pressed on `target` belongs to an open panel. */
  owns(target: EventTarget | null): boolean;
  show(frame: EditorFrame): void;
}

export function keySignLabel(fifths: number): string {
  if (fifths === 0) return "–";
  return `${Math.abs(fifths)}${fifths > 0 ? "♯" : "♭"}`;
}

/** Reads "3/4" (or "3 4"). Returns `null` when it isn't a time signature the score can hold. */
export function parseTime(text: string): [beats: number, value: number] | null {
  const match = /^\s*(\d{1,2})\s*[/ ]\s*(\d{1,2})\s*$/.exec(text);
  if (!match) return null;
  const beats = Number(match[1]);
  const value = Number(match[2]);
  if (beats < 1 || beats > MAX_BEATS || !NOTE_VALUES.includes(value)) return null;
  return [beats, value];
}

export function createSignaturePanels(host: SignatureHost): SignaturePanels {
  const byId = (id: string) => document.getElementById(id)!;
  const panels = new Map(KINDS.map((kind) => [kind, byId(`panel-${kind}`)]));
  const buttons = new Map(KINDS.map((kind) => [kind, byId(`btn-${kind}`)]));
  const timeInput = byId("time-input") as HTMLInputElement;
  const tempoInput = byId("tempo-input") as HTMLInputElement;
  const wordsInput = byId("tempo-words") as HTMLInputElement;
  let frame: EditorFrame | null = null;

  const isAtStart = (panel: HTMLElement) =>
    panel.querySelector('[data-place="start"]')!.getAttribute("aria-pressed") === "true";

  function setPlace(panel: HTMLElement, place: string): void {
    for (const btn of panel.querySelectorAll<HTMLElement>("[data-place]")) {
      btn.setAttribute("aria-pressed", String(btn.dataset.place === place));
    }
  }

  async function apply(kind: SignatureKind, change: SignatureChange): Promise<void> {
    const panel = panels.get(kind)!;
    const allStaves = panel.querySelector<HTMLInputElement>("[data-all-staves]");
    const cmd = {
      action: "SetSignature" as const,
      change,
      at_start: isAtStart(panel),
      all_staves: allStaves?.checked ?? false,
    };
    panel.hidePopover();
    try {
      host.update(await applyCommand(cmd));
    } catch (err) {
      host.toast(String(err));
    }
  }

  /** A button in a row of choices, which the arrow keys move through. */
  function addChoice(row: HTMLElement, lines: string[], label: string, pick: () => void): void {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "kc-choice";
    btn.title = label;
    btn.setAttribute("aria-label", label);
    btn.append(
      ...lines.map((line) => {
        const span = document.createElement("span");
        span.textContent = line;
        return span;
      }),
    );
    btn.addEventListener("click", pick);
    row.append(btn);
  }

  const choices = (kind: SignatureKind) =>
    Array.from(panels.get(kind)!.querySelectorAll<HTMLButtonElement>(".kc-choice"));

  function markChoice(kind: SignatureKind, current: number): void {
    choices(kind).forEach((btn, i) => {
      btn.setAttribute("aria-pressed", String(i === current));
      btn.tabIndex = i === Math.max(current, 0) ? 0 : -1;
    });
  }

  for (const clef of CLEFS) {
    addChoice(byId("clef-choices"), [clef], `${clef} clef`, () => {
      void apply("clef", { kind: "Clef", value: clef });
    });
  }
  KEYS.forEach(([major, minor], i) => {
    const fifths = i - 7;
    const label = `${major} major / ${minor.slice(0, -1)} minor`;
    addChoice(byId("key-choices"), [major, minor, keySignLabel(fifths)], label, () => {
      void apply("key", { kind: "Key", value: fifths });
    });
  });

  function applyTime(text: string): void {
    const time = parseTime(text);
    byId("time-error").classList.toggle("hidden", time !== null);
    if (!time) {
      timeInput.select();
      return;
    }
    const [numerator, denominator] = time;
    void apply("time", { kind: "Time", value: { numerator, denominator } });
  }
  for (const time of TIMES) {
    addChoice(byId("time-choices"), [time], time, () => applyTime(time));
  }
  byId("time-form").addEventListener("submit", (e) => {
    e.preventDefault();
    applyTime(timeInput.value);
  });

  const markWords = () => {
    const words = wordsInput.value.trim().toLowerCase();
    markChoice("tempo", TEMPOS.findIndex(([name]) => name.toLowerCase() === words));
  };
  for (const [words, from, to, usual] of TEMPOS) {
    // Fills in the fields, so that the number can still be changed. Picking it again clears it.
    addChoice(byId("tempo-choices"), [words, `${from}–${to}`], `${words}, ${from} to ${to}`, () => {
      const clear = wordsInput.value.trim().toLowerCase() === words.toLowerCase();
      wordsInput.value = clear ? "" : words;
      const bpm = Number(tempoInput.value);
      if (!clear && !(bpm >= from && bpm <= to)) tempoInput.value = String(usual);
      markWords();
      tempoInput.select();
    });
  }
  wordsInput.addEventListener("input", markWords);
  byId("tempo-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const bpm = Number(tempoInput.value);
    const valid = Number.isInteger(bpm) && bpm >= MIN_BPM && bpm <= MAX_BPM;
    byId("tempo-error").classList.toggle("hidden", valid);
    if (valid) void apply("tempo", { kind: "Tempo", value: { bpm, words: wordsInput.value } });
    else tempoInput.select();
  });

  /** Brings a panel in line with the score as it opens. */
  function prepare(kind: SignatureKind): void {
    const panel = panels.get(kind)!;
    const anchor = buttons.get(kind)!.getBoundingClientRect();
    panel.style.left = `${anchor.left}px`;
    panel.style.top = `${anchor.bottom + 8}px`;
    setPlace(panel, "cursor");
    if (!frame) return;
    const s = frame.status;
    const wholeBar = kind === "key" || kind === "time";
    // In the first bar both places are the same.
    panel.querySelector(".kc-place")!.classList.toggle("hidden", wholeBar && s.bar_number === 1);
    if (wholeBar) {
      panel.querySelector('[data-place="cursor"]')!.textContent = `From bar ${s.bar_number}`;
    }
    const time = `${s.time_numerator}/${s.time_denominator}`;
    if (kind === "clef") markChoice("clef", CLEFS.indexOf(s.clef));
    if (kind === "key") markChoice("key", s.key_fifths + 7);
    if (kind === "time") {
      markChoice("time", TIMES.indexOf(time));
      timeInput.value = time;
      byId("time-error").classList.add("hidden");
    }
    if (kind === "tempo") {
      tempoInput.value = String(s.tempo_bpm);
      wordsInput.value = s.tempo_words;
      markWords();
      byId("tempo-error").classList.add("hidden");
    }
  }

  function focusFirst(kind: SignatureKind): void {
    if (kind === "time") timeInput.select();
    else if (kind === "tempo") tempoInput.select();
    else choices(kind).find((btn) => btn.tabIndex === 0)?.focus();
  }

  for (const kind of KINDS) {
    const panel = panels.get(kind)!;
    panel.addEventListener("beforetoggle", (e) => {
      if ((e as ToggleEvent).newState === "open") prepare(kind);
    });
    panel.addEventListener("toggle", (e) => {
      if ((e as ToggleEvent).newState === "open") {
        const room = window.innerWidth - panel.offsetWidth - 8;
        panel.style.left = `${Math.max(8, Math.min(panel.offsetLeft, room))}px`;
        focusFirst(kind);
      } else if (!document.querySelector(":popover-open")) host.focusScore();
    });
    panel.addEventListener("keydown", (e) => {
      if (e.key === "F5") e.preventDefault(); // would reload the page
      const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
      const row = choices(kind);
      const at = row.indexOf(e.target as HTMLButtonElement);
      if (step === 0 || at < 0) return;
      e.preventDefault();
      const next = Math.min(Math.max(at + step, 0), row.length - 1);
      row.forEach((btn, i) => (btn.tabIndex = i === next ? 0 : -1));
      row[next].focus();
    });
    for (const btn of panel.querySelectorAll<HTMLElement>("[data-place]")) {
      btn.addEventListener("click", () => {
        setPlace(panel, btn.dataset.place!);
        focusFirst(kind);
      });
    }
  }

  return {
    toggle: (kind) => {
      panels.get(kind)!.togglePopover();
    },
    owns: (target) =>
      target instanceof Node && [...panels.values()].some((panel) => panel.contains(target)),
    show: (next) => {
      frame = next;
      const s = next.status;
      const [major, minor] = KEYS[s.key_fifths + 7];
      byId("status-key").textContent = major;
      buttons.get("key")!.title =
        `Key: ${major} major / ${minor.slice(0, -1)} minor (K to change)`;
      byId("status-time").textContent = `${s.time_numerator}/${s.time_denominator}`;
      byId("status-tempo").textContent = String(s.tempo_bpm);
    },
  };
}
