import type { Arranging } from "./arrange";
import type { EditorFrame, InputContext, Labeled, StatusSnapshot } from "./types";

/**
 * The shortcuts at the bottom of the window: on the left those for what the keys act on right now,
 * on the right a few that always work. Rust decides on the context (`context.rs`); this has the
 * keys for each. Keep in line with src/keymap.ts and src/help.ts.
 */

/** Keys that do the same, or belong together, are separated by spaces. */
type Hint = [keys: string, does: string];

interface Hints {
  title: string;
  hints: Hint[];
  /** For entering notes, the usual state, the bar is not colored. */
  usual?: boolean;
}

export interface HintState {
  frame: EditorFrame;
  /** What is being typed, if it is the title, a staff's name or a text. */
  naming: Labeled["kind"] | null;
  playing: boolean;
  /** What is selected while the layout is adjusted. */
  arranging: Arranging | null;
  /** Whether tapping Alt enters a note. */
  altEnters: boolean;
}

/** How long new keys stand out. As long as `kc-hint-new` in the style sheet. */
const NEW_MS = 1800;

const MOVE: Hint = ["← →", "Move on"];
const REMOVE: Hint = ["Del", "Delete"];
const COPY: Hint = ["Ctrl+X C V", "Cut, copy, paste"];
const STEP: Hint = ["Ctrl+↑ ↓", "Move by a step"];
const HALF_STEP: Hint = ["Alt+↑ ↓", "Half step"];
const DURATION: Hint = ["1 – 6", "Duration"];
const ARTICULATION: Hint = ["' > _", "Articulation"];
const ACCIDENTAL: Hint = ["7 – 0", "Accidental"];
const TUPLET: Hint = ["Ctrl+4 – 9", "Tuplet"];
const SLUR: Hint = ["/", "Slur"];
const STEM: Hint = ["S", "Stem"];
const DYNAMICS: Hint = ["P F", "Dynamics"];
const SIGNATURES: Hint = ["C K M", "Clef, key, time"];
const TEXT: Hint = ["X", "Text"];
const REHEARSAL: Hint = ["A", "Rehearsal mark"];
const JUMPS: Hint = ["D", "D.C., coda"];

/** For a highlighted sign that a key changes. */
const sign = (title: string, ...change: Hint[]): Hints => ({ title, hints: [...change, REMOVE, MOVE] });

function entering(status: StatusSnapshot, altEnters: boolean, more: Hint[]): Hints {
  const hints: Hint[] = [
    [altEnters ? "Enter Alt" : "Enter", status.grace ? "Grace note" : "Note"],
    ["Space", "Rest"],
    ["Tab", "Barline"],
    DURATION,
    ACCIDENTAL,
    ...(status.grace ? [["G", "Back to normal notes"] as Hint] : []),
    ...more,
    [".", "Dot"],
  ];
  return { title: status.grace ? "Grace notes" : "Entering notes", hints, usual: !status.grace };
}

function forContext(context: InputContext, status: StatusSnapshot, altEnters: boolean): Hints {
  const deselect: Hint = ["Esc", "Deselect"];
  const beam: Hint[] = status.can_beam ? [["B", status.beamed ? "Unbeam" : "Beam"]] : [];
  switch (context) {
    case "Entry":
      return entering(status, altEnters, [SIGNATURES, DYNAMICS, TEXT]);
    case "AfterNote":
      return entering(status, altEnters, [
        ["Ctrl+Enter", "Add to chord"],
        ...(status.can_beam ? [["B", "Beam"] as Hint] : []),
        STEM,
      ]);
    case "AfterBarline":
      return entering(status, altEnters, [["Shift+Tab", "Change barline"], ["R", "Bars of rest"], ["E", "Ending"], SIGNATURES, REHEARSAL, JUMPS]);
    case "Barline":
      return sign("Barline", ["Shift+Tab", "Change barline"], ["E", "Ending"], REHEARSAL, JUMPS, ["N", "New line in print"]);
    case "Clef":
      return sign("Clef", ["C", "Change clef"]);
    case "Key":
      return sign("Key signature", ["K", "Change key"]);
    case "Time":
      return sign("Time signature", ["M", "Change time"]);
    case "Tempo":
      return sign("Tempo", ["Shift+T", "Change tempo"]);
    case "OtherSign":
      return sign("Sign");
    case "Note":
    case "Chord":
      return {
        title: context,
        hints: [
          ["↑ ↓", context === "Chord" ? "Pick or add a note" : "Add a note to it"],
          STEP,
          REMOVE,
          deselect,
          DURATION,
          ACCIDENTAL,
          ...beam,
          HALF_STEP,
          ARTICULATION,
          STEM,
          SLUR,
          DYNAMICS,
          TEXT,
        ],
      };
    case "PickedNote":
      return {
        title: "Note of chord",
        hints: [
          ["↑ ↓", "Up or down in the chord"],
          ["Ctrl+↑ ↓", "Move this note"],
          ["Ctrl+Del", "Delete this note"],
          deselect,
          ACCIDENTAL,
          HALF_STEP,
          ["Del", "Delete whole chord"],
        ],
      };
    case "GhostNote":
      return {
        title: "New note in chord",
        hints: [
          ["Ctrl+Enter", "Add it to the chord"],
          ["↑ ↓", "Up or down in the chord"],
          deselect,
          ACCIDENTAL,
          ["Enter", "Separate note after"],
          ["Ctrl+↑ ↓", "Move whole chord"],
          ["Del", "Delete whole chord"],
        ],
      };
    case "Rest":
      return { title: "Rest", hints: [DURATION, [".", "Dot"], REMOVE, COPY, deselect] };
    case "Selection":
      return {
        title: "Selection",
        hints: [COPY, REMOVE, deselect, ...beam, STEP, DURATION, TUPLET, ACCIDENTAL, HALF_STEP, ["Ctrl+T", "Transpose"], SLUR, ARTICULATION],
      };
  }
}

function forLayout({ name, sideways, upright }: Arranging): Hints {
  if (!name) {
    return {
      title: "Adjusting layout",
      hints: [["Drag", "Move"], ["Shift+Click", "Select more"], ["Tab", "Next on the page"], ["Esc", "Done"]],
    };
  }
  const arrows = [sideways ? "← →" : "", upright ? "↑ ↓" : ""].filter(Boolean).join(" ");
  return {
    title: name,
    hints: [
      [arrows, "Move"],
      [`Shift+${arrows}`, "Move further"],
      ["Del", "Back to automatic"],
      ["Tab", "Next on the page"],
      ["Esc", "Deselect"],
    ],
  };
}

function choose({ frame, naming, altEnters, arranging }: HintState): Hints {
  if (arranging) return forLayout(arranging);
  const lyrics = frame.scene.lyric_field;
  if (naming === "Text") {
    return {
      title: "Text",
      hints: [["↑ ↓", "Above or below the staff"], ["Enter", "Keep"], ["Esc", "Leave as it was"]],
    };
  }
  if (naming === "Rehearsal") {
    return {
      title: "Rehearsal mark",
      hints: [["A 1 Solo", "Letter, number or name"], ["Enter", "Keep"], ["Esc", "Leave as it was"]],
    };
  }
  if (naming) return { title: "Renaming", hints: [["Enter", "Keep"], ["Esc", "Leave as it was"]] };
  if (lyrics) {
    return {
      title: `Lyrics, verse ${lyrics.verse + 1}`,
      hints: [
        ["Space", "Next word"],
        ["-", "Next syllable"],
        ["Tab", "Next note"],
        ["Shift+Tab", "Previous note"],
        ["↑ ↓", "Other verse"],
        ["Esc", "Done"],
      ],
    };
  }
  return forContext(frame.status.context, frame.status, altEnters);
}

function always(stops: boolean): Hint[] {
  return [
    stops ? ["Esc", "Stop"] : ["F5", "Play"],
    ["Ctrl+Z", "Undo"],
    ["F1", "All shortcuts"],
  ];
}

function draw([keys, does]: Hint): HTMLElement {
  const hint = document.createElement("span");
  hint.className = "kc-shortcut";
  const caps = keys === "1 – 6" || keys === "7 – 0" ? [keys.replaceAll(" ", "")] : keys.split(" ");
  // "Ctrl+X C V" and "Ctrl+↑ ↓" are one press with a choice of keys, so they share a cap.
  for (const text of keys.includes("+") ? [keys] : caps) {
    const cap = document.createElement("kbd");
    cap.className = "kc-kbd";
    cap.textContent = text;
    hint.append(cap);
  }
  hint.append(` ${does}`);
  return hint;
}

/** Shows a list of hints, and makes those stand out that were not there before. */
function createList(list: HTMLElement): (hints: Hint[]) => void {
  let shown = new Map<string, HTMLElement>();
  return (hints) => {
    const ids = hints.map((hint) => hint.join("\n"));
    if (ids.length === shown.size && ids.every((id) => shown.has(id))) return;
    const first = shown.size === 0;
    const next = new Map<string, HTMLElement>();
    hints.forEach((hint, i) => {
      let element = shown.get(ids[i]);
      if (!element) {
        const added = (element = draw(hint));
        if (!first) {
          added.classList.add("new");
          window.setTimeout(() => added.classList.remove("new"), NEW_MS);
        }
      }
      next.set(ids[i], element);
    });
    // Elements that stay must not be moved, or their animation would start again.
    for (const [id, element] of shown) if (!next.has(id)) element.remove();
    let at = list.firstElementChild;
    for (const element of next.values()) {
      if (element === at) at = at.nextElementSibling;
      else list.insertBefore(element, at);
    }
    shown = next;
  };
}

export function createHintBar(): { show(state: HintState): void } {
  const bar = document.getElementById("statusbar")!;
  const title = document.getElementById("hint-context")!;
  const showHere = createList(document.getElementById("hint-keys")!);
  const showAlways = createList(document.getElementById("hint-always")!);

  function show(state: HintState): void {
    const { title: name, hints, usual = false } = choose(state);
    if (title.textContent !== name) title.textContent = name;
    bar.classList.toggle("special", !usual);
    // While playing, the first Esc stops that. In a text field it closes the field.
    const typing = state.naming !== null || state.frame.scene.lyric_field !== null;
    const stops = state.playing && !typing;
    showHere(stops ? hints.filter(([keys]) => keys !== "Esc") : hints);
    showAlways(always(stops));
  }

  return { show };
}
