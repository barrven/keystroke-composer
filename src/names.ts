import { applyCommand } from "./bridge";
import { resolveFont } from "./canvas";
import { TEXT_SHORTCUTS } from "./lyrics";
import type { ScorePage } from "./page";
import type { EditorFrame, NameLabel, SetupChange } from "./types";

/** Changing the title and the staff names where they are, by double-clicking them. */

interface NameHost {
  canvas: HTMLCanvasElement;
  page: ScorePage;
  /** Runs before the field opens. */
  ready(): Promise<void>;
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface NameField {
  /** Whether a name is being typed. */
  active(): boolean;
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

export function createNameField(host: NameHost): NameField {
  const { canvas, page } = host;
  const input = document.getElementById("name-input") as HTMLInputElement;
  const measure = document.createElement("canvas").getContext("2d")!;
  let labels: NameLabel[] = [];
  let editing: NameLabel | null = null;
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
      return (
        x >= label.x - REACH &&
        x <= label.x + width + REACH &&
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
    const left = label.x - FIELD_INSET;
    input.style.font = resolveFont(label.font, size, "Leland");
    input.style.height = `${height}px`;
    input.style.left = `${left}px`;
    input.style.top = `${label.y - baseline}px`;
    // Never narrower than the drawn name, which would show beside it.
    input.style.minWidth = `${Math.max(EMPTY_WIDTH, text.width + 2 * FIELD_INSET)}px`;
    input.style.maxWidth = `calc(100% - ${left}px)`;
  }

  function open(label: NameLabel): void {
    editing = label;
    place(label);
    input.value = label.text;
    input.setAttribute("aria-label", label.staff === null ? "Title" : `Name of staff ${label.staff + 1}`);
    input.classList.remove("hidden");
    input.focus({ preventScroll: true });
    input.select();
  }

  function close(): void {
    const hadFocus = document.activeElement === input;
    editing = null;
    input.classList.add("hidden");
    if (hadFocus) host.focusScore();
  }

  function finish(): Promise<void> {
    if (!editing) return queue;
    const { staff, text } = editing;
    const typed = input.value.trim();
    close();
    if (typed === text.trim()) return queue;
    const change: SetupChange =
      staff === null
        ? { kind: "Title", value: typed }
        : { kind: "RenameStaff", value: { staff, name: typed } };
    queue = queue
      .then(async () => host.update(await applyCommand({ action: "EditSetup", change })))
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

  canvas.addEventListener("pointermove", (e) => {
    canvas.style.cursor = e.buttons === 0 && find(e.clientX, e.clientY) ? "text" : "";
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
    finish,
    show: (frame) => {
      labels = frame.scene.names;
      if (!editing) return;
      const { staff } = editing;
      const label = labels.find((l) => l.staff === staff);
      if (!label) return close();
      editing = label;
      place(label);
    },
    at: (clientX, clientY) => find(clientX, clientY) !== undefined,
  };
}
