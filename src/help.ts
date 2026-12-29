import { getVersion } from "@tauri-apps/api/app";
import { isTauriRuntime, openLink } from "./bridge";

/** The Help dialogs: the list of keyboard shortcuts, and About. */

/** Keep in line with src/keymap.ts and the README. */
const SHORTCUTS: { title: string; keys: [keys: string, does: string][] }[] = [
  {
    title: "Moving around",
    keys: [
      ["↑ ↓", "Up or down a line or space"],
      ["← →", "Previous or next item"],
      ["Ctrl+← →", "Previous or next bar"],
      ["Home / End", "Start or end of the staff"],
      ["PgUp / PgDn", "Staff above or below"],
      ["Ctrl+1 2 3", "Top, middle or bottom voice"],
      ["Ctrl+wheel / Ctrl++ -", "Zoom in or out"],
      ["Ctrl+0", "Normal size"],
    ],
  },
  {
    title: "Entering music",
    keys: [
      ["Enter / tap Alt", "Note"],
      ["Ctrl+Enter", "Add a note to the chord"],
      ["Space", "Rest"],
      ["Tab", "Barline"],
      ["Shift+Tab", "Change the barline"],
      ["Backspace / Delete", "Delete before or at the cursor"],
      ["1 – 6", "Whole note to 32nd, 6 again for a 64th"],
      [". / Ctrl+.", "Dotted, double-dotted (highlighted or next note)"],
      ["T", "Triplet"],
      ["G", "Grace notes"],
      ["7 8 9 0", "Sharp, flat, natural, double"],
    ],
  },
  {
    title: "Marks",
    keys: [
      [";", "Tie the next note"],
      ["/", "Slur the highlighted or selected notes"],
      ["' > _", "Staccato, accent, tenuto"],
      ["P / F", "Soft, loud. Again for softer, louder"],
      ["Shift+P / Shift+F", "mp, mf"],
      ["H / Shift+H", "Crescendo, diminuendo"],
      ["U", "Fermata"],
      ["B", "Beam of the note"],
      ["S", "Turn the stem around, or back"],
      ["N", "Print this bar on a new line"],
      ["L", "Lyrics. Double-click a word to edit it"],
      ["E", "1st, 2nd, ... ending"],
      ["D", "D.C., D.S., Fine and coda"],
    ],
  },
  {
    title: "Clef, key and time",
    keys: [
      ["C", "Clef"],
      ["K", "Key signature"],
      ["M", "Time signature"],
      ["Shift+T", "Tempo"],
    ],
  },
  {
    title: "Selecting and changing",
    keys: [
      ["Shift + move", "Select"],
      ["Ctrl+A", "Select all"],
      ["Ctrl+X C V", "Cut, copy, paste"],
      ["Ctrl+Z / Ctrl+Y", "Undo, redo"],
      ["Ctrl+↑ ↓", "Move by a step in the key"],
      ["Ctrl+Shift+↑ ↓", "Move by an octave"],
      ["Alt+↑ ↓", "Move by a half step"],
      ["Ctrl+T", "Transpose"],
    ],
  },
  {
    title: "Playing",
    keys: [
      ["F5 / Shift+F5", "Play from the cursor, from the start"],
      ["Esc", "Stop"],
      ["F6 / Shift+F6", "Mute, solo the staff"],
      ["Ctrl+M", "Instruments, mute and solo"],
    ],
  },
  {
    title: "Files and windows",
    keys: [
      ["Alt+F E V I H", "File, Edit, View, Insert, Help menu"],
      ["Ctrl+N / Ctrl+O", "New, open"],
      ["Ctrl+S / Ctrl+Shift+S", "Save, save as"],
      ["Ctrl+P / Ctrl+Shift+P", "Print, export as PDF"],
      ["Ctrl+E", "Export"],
      ["Ctrl+I", "Score setup: staves, groups, transposition"],
      ["Ctrl+,", "Settings"],
      ["F1", "This list"],
    ],
  },
];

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

  function github(): void {
    openLink(link.href).catch((err) => host.toast(`Could not open the browser: ${String(err)}`));
  }

  link.addEventListener("click", (e) => {
    e.preventDefault(); // would open the page in place of the app
    github();
  });

  document.getElementById("shortcut-list")!.replaceChildren(
    ...SHORTCUTS.map(({ title, keys }) => {
      const section = document.createElement("section");
      const heading = document.createElement("h3");
      heading.textContent = title;
      const list = document.createElement("dl");
      for (const [key, does] of keys) {
        const term = document.createElement("dt");
        term.textContent = key;
        const text = document.createElement("dd");
        text.textContent = does;
        list.append(term, text);
      }
      section.append(heading, list);
      return section;
    }),
  );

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
      if (!shortcuts.open) shortcuts.showModal();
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
