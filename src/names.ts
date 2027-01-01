import { applyCommand } from "./bridge";
import { resolveFont } from "./canvas";
import { TEXT_SHORTCUTS } from "./lyrics";
import type { ScorePage } from "./page";
import type { EditorCommand, EditorFrame, Labeled, NameLabel } from "./types";

/**
 * Changing the title, the staff names, the texts and the rehearsal marks where they are, by
 * double-clicking them, and typing new texts and rehearsal marks.
 */

interface NameHost {
  canvas: HTMLCanvasElement;
  page: ScorePage;
  /** Runs before the field opens. */
  ready(): Promise<void>;
  update(frame: EditorFrame): void;
  /** The field was opened or closed. */
  toggled(): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface NameField {
  /** Whether a name is being typed. */
  active(): boolean;
  /** What is being typed. */
  typing(): Labeled["kind"] | null;
  /** Opens the field for a text at the cursor, or for the one that is there. */
  addText(below: boolean): void;
  /** Opens the field for the rehearsal mark of the cursor's bar, with the next one filled in if there is none. */
  editRehearsal(): void;
  /** Keeps the text and closes the field. */
  finish(): Promise<void>;
  show(frame: EditorFrame): void;
  /** Whether there is a name at this place in the window. */
  at(clientX: number, clientY: number): boolean;
}

/** Room around a name that still counts as the name. */
const REACH = 4;
/** Width of the place to double-click where a name was left empty. */
const EMPTY_WIDTH = 120;
/** Names that show smaller are typed at this size, to stay readable. */
const MIN_TYPING_SIZE = 12;
/** Padding and border of the field, as in the style sheet. */
const FIELD_INSET = 6;

/** Ctrl shortcuts that stay in the field, besides those of the lyrics. */
const FIELD_SHORTCUTS = [...TEXT_SHORTCUTS, "z", "y", "home", "end", "arrowup", "arrowdown", "control", "meta"];

/** How much of a text is to the left of its label's `x`. */
const BEFORE_X = { left: 0, center: 0.5, right: 1 };

/** Whether two labels are the same one, whatever its text is. */
function same(a: Labeled, b: Labeled): boolean {
  if (a.kind === "Text" && b.kind === "Text") return a.staff === b.staff && a.index === b.index;
  if (a.kind === "Rehearsal" && b.kind === "Rehearsal") return a.bar === b.bar;
  if (a.kind === "Staff" && b.kind === "Staff") return a.staff === b.staff;
  if (a.kind === "Group" && b.kind === "Group") return a.staff === b.staff;
  return a.kind === b.kind;
}

function describe(what: Labeled): string {
  if (what.kind === "Title") return "Title";
  if (what.kind === "Staff") return `Name of staff ${what.staff + 1}`;
  if (what.kind === "Group") return `Name of the staves from staff ${what.staff + 1}`;
  if (what.kind === "Rehearsal") return `Rehearsal mark of bar ${what.bar + 1}`;
  return `Text ${what.below ? "below" : "above"} staff ${what.staff + 1}`;
}

export function createNameField(host: NameHost): NameField {
  const { canvas, page } = host;
  const input = document.getElementById("name-input") as HTMLInputElement;
  const measure = document.createElement("canvas").getContext("2d")!;
  let labels: NameLabel[] = [];
  /** The texts above and below the staff at the cursor. */
  let atCursor: NameLabel[] = [];
  let rehearsal: NameLabel | null = null;
  let nextRehearsal = "";
  let editing: NameLabel | null = null;
  /** The side that a text being typed is on. */
  let below = false;
  /** The side it was on before. */
  let wasBelow = false;
  let queue: Promise<void> = Promise.resolve();

  function metrics(label: NameLabel, size = label.size): TextMetrics {
    // Names are in text fonts, so the music font doesn't matter.
    measure.font = resolveFont(label.font, size, "Leland");
    return measure.measureText(label.drawn);
  }

  function find(clientX: number, clientY: number): NameLabel | undefined {
    const { x, y } = page.toScene(clientX, clientY);
    return labels.find((label) => {
      const width = label.drawn.trim() ? metrics(label).width : EMPTY_WIDTH;
      const left = label.x - width * BEFORE_X[label.align];
      return (
        x >= left - REACH &&
        x <= left + width + REACH &&
        y >= label.y - label.size - REACH &&
        y <= label.y + label.size * 0.25 + REACH
      );
    });
  }

  /** Puts the field over the name, with its text on the same baseline. */
  function place(label: NameLabel): void {
    const size = Math.max(label.size, MIN_TYPING_SIZE / page.zoom());
    const text = metrics(label, size);
    const height = Math.ceil(size * 1.5) + 2;
    const baseline = (height + text.fontBoundingBoxAscent - text.fontBoundingBoxDescent) / 2;
    const before = BEFORE_X[label.align];
    const left = label.x - FIELD_INSET * (1 - 2 * before);
    input.style.font = resolveFont(label.font, size, "Leland");
    input.style.height = `${height}px`;
    input.style.left = `${left}px`;
    input.style.top = `${label.y - baseline}px`;
    // Never narrower than the drawn name, which would show beside it.
    input.style.minWidth = `${Math.max(EMPTY_WIDTH, text.width + 2 * FIELD_INSET)}px`;
    // The field grows away from the end that stays in place.
    input.style.textAlign = label.align;
    input.style.transform = before ? `translateX(${-100 * before}%)` : "";
    input.style.maxWidth = before ? "" : `calc(100% - ${left}px)`;
  }

  function open(label: NameLabel, value = label.text): void {
    editing = label;
    place(label);
    input.value = value;
    below = label.what.kind === "Text" && label.what.below;
    wasBelow = below;
    input.setAttribute("aria-label", describe(label.what));
    input.classList.remove("hidden");
    input.focus({ preventScroll: true });
    input.select();
    if (label.what.kind === "Text" || label.what.kind === "Rehearsal") input.scrollIntoView({ block: "nearest", inline: "nearest" });
    host.toggled();
  }

  /** Moves a text being typed to the other side of the staff. */
  function moveText(to: "above" | "below"): void {
    if (editing?.what.kind !== "Text") return;
    below = to === "below";
    editing = onSide(editing);
    place(editing);
    input.setAttribute("aria-label", describe(editing.what));
    input.scrollIntoView({ block: "nearest", inline: "nearest" });
  }

  /** The label with a text on the side chosen while typing. */
  function onSide(label: NameLabel): NameLabel {
    const { what } = label;
    if (what.kind !== "Text") return label;
    return { ...label, y: below ? what.below_y : what.above_y, what: { ...what, below } };
  }

  function close(): void {
    const hadFocus = document.activeElement === input;
    editing = null;
    input.classList.add("hidden");
    if (hadFocus) host.focusScore();
    host.toggled();
  }

  function command(what: Labeled, typed: string): EditorCommand {
    switch (what.kind) {
      case "Title":
        return { action: "EditSetup", change: { kind: "Title", value: typed } };
      case "Staff":
        return { action: "EditSetup", change: { kind: "RenameStaff", value: { staff: what.staff, name: typed } } };
      case "Group":
        return { action: "EditSetup", change: { kind: "RenameGroup", value: { staff: what.staff, name: typed } } };
      case "Rehearsal":
        return { action: "SetRehearsalMark", bar: what.bar, text: typed };
      case "Text":
        return { action: "SetText", staff: what.staff, index: what.index, text: typed, below: what.below };
    }
  }

  function finish(): Promise<void> {
    if (!editing) return queue;
    const { what, text } = editing;
    const typed = input.value.trim();
    close();
    if (typed === text.trim() && (typed === "" || below === wasBelow)) return queue;
    const cmd = command(what, typed);
    queue = queue
      .then(async () => host.update(await applyCommand(cmd)))
      .catch((err) => host.toast(String(err)));
    return queue;
  }

  canvas.addEventListener("dblclick", (e) => {
    if (e.button !== 0 || !find(e.clientX, e.clientY)) return;
    e.preventDefault();
    const { clientX, clientY } = e;
    void host.ready().then(() => {
      const label = find(clientX, clientY);
      if (label) open(label);
    });
  });

  input.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    const key = e.key.toLowerCase();
    if (["enter", "tab", "escape", "alt"].includes(key)) {
      e.preventDefault(); // Alt alone would open the window menu
      e.stopPropagation();
      if (key === "escape") close();
      else if (key !== "alt") void finish();
      return;
    }
    if (editing?.what.kind === "Text" && (key === "arrowup" || key === "arrowdown")) {
      e.preventDefault();
      e.stopPropagation();
      moveText(key === "arrowup" ? "above" : "below");
      return;
    }
    // Other shortcuts of the app end typing. AltGr also reports Ctrl, and types a character.
    const shortcut = (e.ctrlKey || e.metaKey) && !e.altKey && !FIELD_SHORTCUTS.includes(key);
    if (!shortcut && !/^f\d/.test(key)) e.stopPropagation();
  });

  input.addEventListener("blur", () => {
    // Not when the whole window loses the keyboard
    if (document.hasFocus()) void finish();
  });

  return {
    active: () => editing !== null,
    typing: () => editing?.what.kind ?? null,
    addText: (side) => {
      const label = atCursor[side ? 1 : 0];
      if (label) open(label);
    },
    editRehearsal: () => {
      if (rehearsal) open(rehearsal, rehearsal.text || nextRehearsal);
    },
    finish,
    show: (frame) => {
      labels = frame.scene.names;
      atCursor = frame.scene.text_at_cursor;
      rehearsal = frame.scene.rehearsal_at_cursor;
      nextRehearsal = frame.status.next_rehearsal;
      if (!editing) return;
      const { what } = editing;
      const label = [...labels, ...atCursor, ...(rehearsal ? [rehearsal] : [])].find((l) => same(l.what, what));
      if (!label) return close();
      editing = onSide(label);
      place(editing);
    },
    at: (clientX, clientY) => find(clientX, clientY) !== undefined,
  };
}
