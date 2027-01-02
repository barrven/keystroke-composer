import { getVersion } from "@tauri-apps/api/app";
import { isTauriRuntime, openLink } from "./bridge";

/** The Help dialogs: the list of keyboard shortcuts, and About. */

/** Keep in line with src/keymap.ts and the README. `also` has other words to find a shortcut by. */
const SHORTCUTS: { title: string; keys: [keys: string, does: string, also?: string][] }[] = [
  {
    title: "Moving around",
    keys: [
      ["↑ ↓", "Up or down a line or space, also inside a selected chord", "arrow move cursor pitch"],
      ["← →", "Before or after a note, or onto a sign", "arrow move cursor left right note"],
      ["Ctrl+← →", "Previous or next bar", "arrow move cursor left right measure"],
      ["Home / End", "Start or end of the staff", "beginning"],
      ["PgUp / PgDn", "Staff above or below", "page up down"],
      ["Ctrl+1 2 3", "Top, middle or bottom voice", "voices"],
      ["Ctrl+wheel / Ctrl++ -", "Zoom in or out", "bigger smaller"],
      ["Ctrl+0", "Normal size", "zoom reset 100%"],
    ],
  },
  {
    title: "Entering music",
    keys: [
      ["Enter / tap Alt", "Note", "insert add enter"],
      ["Ctrl+Enter", "Add a note to the chord before the cursor, or to the selected one"],
      ["Space", "Rest"],
      ["R", "Several bars of rest", "multi-measure multibar multiple measures"],
      ["Tab", "Barline", "bar line measure"],
      ["Shift+Tab", "Change the barline", "bar line repeat sign double final"],
      ["Backspace / Delete", "Delete before or after the cursor", "remove erase"],
      ["Ctrl+Backspace / Delete", "Delete the picked note of a chord", "remove erase"],
      ["1 – 6", "Whole note to 32nd, 6 again for a 64th", "half quarter eighth 8th sixteenth 16th duration length"],
      [". / Ctrl+.", "Dotted, double-dotted (next or selected notes)", "dots"],
      ["T", "Triplet (next or selected notes)", "tuplet"],
      ["Ctrl+4 5 6 7 8 9", "Tuplet of that many (next or selected notes)", "quadruplet quintuplet sextuplet septuplet triplet"],
      ["G", "Grace notes"],
      ["Ctrl+G", "Cue note: small and silent. Again for a normal one (last or selected notes)", "small mute ossia"],
      ["7 8 9 0", "Sharp, flat, natural, double (next or selected notes)", "accidental"],
    ],
  },
  {
    title: "Marks",
    keys: [
      [";", "Tie the next note you enter, or the selected notes"],
      ["/", "Slur the note after the cursor, or the selected notes"],
      ["' > _", "Staccato, accent, tenuto (next or selected notes)", "articulation"],
      ["P / F", "Soft, loud. Again for softer, louder", "dynamics volume piano forte pp ppp ff fff"],
      ["Shift+P / Shift+F", "mp, mf", "dynamics volume mezzo piano forte"],
      ["H / Shift+H", "Crescendo, diminuendo", "hairpin wedge decrescendo dynamics"],
      ["U", "Fermata", "hold pause"],
      ["B", "Beam of the note before the cursor. Unbeam or beam selected notes", "join break flag"],
      ["S", "Turn the stem around, or back", "flip direction up down"],
      ["N", "Print this bar on a new line", "line break system"],
      ["L", "Lyrics. Double-click a word to edit it", "words text verse"],
      ["X / Shift+X", "Text above, below the staff. Double-click a text to edit it", "words box free expression comment"],
      ["A", "Next rehearsal letter or number, or remove it", "rehearsal mark box section"],
      ["Shift+A", "Type a rehearsal mark. 1 changes letters to numbers", "rehearsal mark box section name"],
      ["E", "1st, 2nd, ... ending", "first second volta repeat"],
      ["D", "D.C., D.S., Fine and coda", "da capo dal segno jump repeat"],
    ],
  },
  {
    title: "Clef, key and time",
    keys: [
      ["C", "Clef", "treble bass alto tenor"],
      ["K", "Key signature", "sharps flats"],
      ["M", "Time signature", "meter"],
      ["Shift+T", "Tempo and its description", "speed bpm andante allegro presto"],
    ],
  },
  {
    title: "Selecting and changing",
    keys: [
      ["Shift + move", "Select", "selection highlight arrow"],
      ["Ctrl+A", "Select all"],
      ["Ctrl+X C V", "Cut, copy, paste"],
      ["Ctrl+Z / Ctrl+Y", "Undo, redo"],
      ["Ctrl+↑ ↓", "Move by a step in the key, also one picked note", "transpose pitch diatonic"],
      ["Ctrl+Shift+↑ ↓", "Move by an octave", "transpose pitch"],
      ["Alt+↑ ↓", "Move by a half step", "transpose pitch semitone chromatic"],
      ["Ctrl+T", "Transpose"],
    ],
  },
  {
    title: "Playing",
    keys: [
      ["F5 / Shift+F5", "Play from the cursor, from the start", "playback listen"],
      ["Esc", "Stop", "playback cancel"],
      ["Ctrl+Shift+T", "Tempo for playback only", "speed bpm slow down practice"],
      ["F6 / Shift+F6", "Mute, solo the staff", "silence"],
      ["Ctrl+M", "Instruments, mute and solo", "mixer sound volume"],
    ],
  },
  {
    title: "Files and windows",
    keys: [
      ["Alt+F E V I H", "File, Edit, View, Insert, Help menu"],
      ["Ctrl+N / Ctrl+O", "New, open", "file score import"],
      ["Ctrl+S / Ctrl+Shift+S", "Save, save as", "file score"],
      ["Ctrl+P / Ctrl+Shift+P", "Print, export as PDF"],
      ["Ctrl+E", "Export", "pdf midi noteworthy"],
      ["Ctrl+I", "Score setup: staves, groups, transposition", "title composer staff part"],
      ["V", "Page view, continuous view", "pages paper print layout switch"],
      ["I", "Choose which parts show", "instruments hide staff staves view only display"],
      ["Shift+V", "Adjust the layout of the pages", "arrange move position drag mouse spacing print engraving"],
      ["Ctrl+,", "Settings", "options preferences theme font"],
      ["F1", "This list", "help keyboard shortcuts"],
    ],
  },
];

const MODIFIERS = /^(?:(?:ctrl|shift|alt)\+)*/;
const ARROWS: Record<string, string> = { "↑": "up", "↓": "down", "←": "left", "→": "right" };

/** Lower case, with arrows by name and "Ctrl + S" or "control s" as "ctrl+s". */
function normalize(text: string): string {
  return text
    .toLowerCase()
    .replace(/[↑↓←→]/g, (arrow) => ARROWS[arrow] ?? arrow)
    .replace(/[‘’]/g, "'")
    .replace(/\bcontrol\b/g, "ctrl")
    .replace(/\b(ctrl|shift|alt)(?:\s*\+\s*|\s+)(?=\S)/g, "$1+")
    .trim();
}

/** Each key on its own: "Ctrl+X C V" is ctrl+x, ctrl+c and ctrl+v, and "1 – 6" is 1 to 6. */
function singleKeys(keys: string): string[] {
  return keys.split(" / ").flatMap((part) => {
    const range = /^(\d) – (\d)$/.exec(part);
    if (range) {
      const first = Number(range[1]);
      return Array.from({ length: Number(range[2]) - first + 1 }, (_, i) => String(first + i));
    }
    const [head = "", ...rest] = normalize(part).split(/\s+/);
    const modifiers = MODIFIERS.exec(head)?.[0] ?? "";
    return [head, ...rest.map((key) => modifiers + key)];
  });
}

const wordsOf = (text: string): string[] => text.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(Boolean);

interface Entry {
  keys: string[];
  words: string[];
  /** Words of the section's title. */
  title: string[];
}

/** The entries that `query` finds, by key ("ctrl+s", "g") or by the start of each word. */
function search<T extends Entry>(entries: T[], query: string): T[] {
  const terms = normalize(query).split(/\s+/).filter(Boolean);
  if (terms.length === 0) return entries;

  const hasKey = (entry: Entry, term: string) =>
    entry.keys.some((key) =>
      term.length === 1
        ? key === term || key.endsWith(`+${term}`)
        : key.startsWith(term) || key.includes(`+${term}`),
    );
  const hasWord = (words: string[], term: string) => {
    const parts = wordsOf(term); // "double-dotted" is two words
    return parts.length > 0 && parts.every((part) => words.some((word) => word.startsWith(part)));
  };

  // A single character is a key first, and "ctrl+s" is that key before the start of "ctrl+shift".
  // A section's title counts only when nothing else is found, or "clef" would find all of
  // "Clef, key and time".
  const attempts: ((entry: Entry, term: string) => boolean)[] = [
    (entry, term) => hasKey(entry, term) || hasWord(entry.words, term),
    (entry, term) => hasKey(entry, term) || hasWord([...entry.words, ...entry.title], term),
  ];
  if (terms.length === 1) {
    if (terms[0]?.length === 1) attempts.unshift(hasKey);
    else if (terms[0]?.includes("+")) attempts.unshift((entry, term) => entry.keys.includes(term));
  }
  for (const matches of attempts) {
    const found = entries.filter((entry) => terms.every((term) => matches(entry, term)));
    if (found.length > 0) return found;
  }
  return [];
}

interface HelpHost {
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface HelpDialogs {
  shortcuts(): void;
  about(): void;
  /** Opens the page of the app's source code in the browser. */
  github(): void;
  /** Whether a key pressed on `target` belongs to a dialog. */
  owns(target: EventTarget | null): boolean;
}

export function createHelpDialogs(host: HelpHost): HelpDialogs {
  const shortcuts = document.getElementById("dialog-shortcuts") as HTMLDialogElement;
  const about = document.getElementById("dialog-about") as HTMLDialogElement;
  const version = document.getElementById("about-version")!;
  const link = document.getElementById("about-github") as HTMLAnchorElement;

  function show(url: string): void {
    openLink(url).catch((err) => host.toast(`Could not open the browser: ${String(err)}`));
  }
  const github = () => show(link.href);

  for (const page of about.querySelectorAll("a")) {
    page.addEventListener("click", (e) => {
      e.preventDefault(); // would open the page in place of the app
      show(page.href);
    });
  }

  const searchBox = document.getElementById("shortcut-search") as HTMLInputElement;
  const scroller = document.getElementById("shortcut-scroll")!;
  const nothing = document.getElementById("shortcut-none")!;
  const entries: (Entry & { row: HTMLElement })[] = [];

  const sections = SHORTCUTS.map(({ title, keys }) => {
    const section = document.createElement("section");
    const heading = document.createElement("h3");
    heading.textContent = title;
    const list = document.createElement("dl");
    for (const [key, does, also = ""] of keys) {
      const row = document.createElement("div");
      const term = document.createElement("dt");
      for (const part of key.split(" / ")) {
        const cap = document.createElement("kbd");
        cap.className = "kc-kbd";
        cap.textContent = part;
        term.append(cap, " ");
      }
      const text = document.createElement("dd");
      text.textContent = does;
      row.append(term, text);
      list.append(row);
      entries.push({
        row,
        keys: singleKeys(key),
        words: wordsOf(`${does} ${also}`),
        title: wordsOf(title),
      });
    }
    section.append(heading, list);
    return section;
  });
  document.getElementById("shortcut-list")!.replaceChildren(...sections);

  function filter(): void {
    const found = new Set(search(entries, searchBox.value));
    for (const entry of entries) entry.row.hidden = !found.has(entry);
    for (const section of sections) {
      section.hidden = !section.querySelector("dl > div:not([hidden])");
    }
    nothing.textContent = found.size > 0 ? "" : `No shortcuts match “${searchBox.value.trim()}”.`;
    scroller.scrollTop = 0;
  }

  searchBox.addEventListener("input", filter);
  searchBox.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    const page = scroller.clientHeight * 0.9;
    const scroll = { ArrowUp: -40, ArrowDown: 40, PageUp: -page, PageDown: page }[e.key];
    if (scroll !== undefined) scroller.scrollBy({ top: scroll });
    else if (e.key === "Escape" && searchBox.value) {
      searchBox.value = "";
      filter();
    } else if (e.key !== "Enter") return; // Enter would close the dialog
    e.preventDefault();
  });
  shortcuts.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || e.key.toLowerCase() !== "f") return;
    e.preventDefault(); // would open the web view's own search
    searchBox.select();
  });

  for (const dialog of [shortcuts, about]) {
    dialog.addEventListener("close", () => host.focusScore());
    dialog.addEventListener("click", (e) => {
      if (e.target === dialog) dialog.close(); // on the backdrop
    });
    dialog.addEventListener("keydown", (e) => {
      if (e.key === "F5") e.preventDefault(); // would reload the page
      if (e.key !== "F1") return;
      e.preventDefault();
      if (!e.repeat) dialog.close();
    });
  }

  return {
    shortcuts: () => {
      if (shortcuts.open) return;
      searchBox.value = "";
      filter();
      scroller.style.height = "";
      shortcuts.showModal();
      // Keeps its size, so the search box stays put while the list gets shorter.
      scroller.style.height = `${scroller.offsetHeight}px`;
    },
    about: () => {
      if (about.open) return;
      about.showModal();
      if (!isTauriRuntime()) return;
      void getVersion()
        .then((number) => (version.textContent = `Version ${number}`))
        .catch(() => {});
    },
    github,
    owns: (target) =>
      target instanceof Node && (shortcuts.contains(target) || about.contains(target)),
  };
}
