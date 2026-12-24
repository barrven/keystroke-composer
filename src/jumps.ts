import { applyCommand } from "./bridge";
import type { EditorFrame, FlowMark } from "./types";

/** The panel that puts D.C., D.S., Fine and the segno and coda signs in a bar. */

/** In the order of the number keys, from 1 to 9 and then 0, and of the rows of the panel. */
const MARKS: [FlowMark, string][] = [
  ["DaCapo", "D.C."],
  ["DaCapoAlFine", "D.C. al Fine"],
  ["DaCapoAlCoda", "D.C. al Coda"],
  ["DalSegno", "D.S."],
  ["DalSegnoAlFine", "D.S. al Fine"],
  ["DalSegnoAlCoda", "D.S. al Coda"],
  ["Segno", "Segno sign"],
  ["Fine", "Fine"],
  ["ToCoda", "To Coda"],
  ["Coda", "Coda sign"],
];
const COLUMNS = 3;

interface JumpHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface JumpPanel {
  toggle(): void;
  /** Whether a key pressed on `target` belongs to the panel. */
  owns(target: EventTarget | null): boolean;
  show(frame: EditorFrame): void;
}

export function createJumpPanel(host: JumpHost): JumpPanel {
  const panel = document.getElementById("panel-jumps")!;
  const label = document.getElementById("jumps-label")!;
  const anchor = document.getElementById("bar-badge")!;

  async function apply(mark: FlowMark): Promise<void> {
    panel.hidePopover();
    try {
      host.update(await applyCommand({ action: "ToggleFlowMark", mark }));
    } catch (err) {
      host.toast(String(err));
    }
  }

  const buttons = MARKS.map(([mark, text], i) => {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "kc-choice";
    const key = document.createElement("kbd");
    key.className = "kc-kbd";
    key.textContent = String((i + 1) % 10);
    const name = document.createElement("span");
    name.textContent = text;
    button.append(key, name);
    button.addEventListener("click", () => void apply(mark));
    return button;
  });
  document.getElementById("jump-choices")!.append(...buttons);

  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    const at = anchor.getBoundingClientRect();
    panel.style.left = `${at.left}px`;
    panel.style.top = `${at.bottom + 8}px`;
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "open") buttons[0].focus();
    else if (!document.querySelector(":popover-open")) host.focusScore();
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key === "F5") e.preventDefault(); // would reload the page
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (/^\d$/.test(e.key)) {
      e.preventDefault();
      if (!e.repeat) void apply(MARKS[(Number(e.key) + 9) % 10][0]);
      return;
    }
    if (e.key.toLowerCase() === "d") {
      e.preventDefault();
      if (!e.repeat) panel.hidePopover();
      return;
    }
    const steps: Record<string, number> = {
      ArrowLeft: -1,
      ArrowRight: 1,
      ArrowUp: -COLUMNS,
      ArrowDown: COLUMNS,
    };
    const step = steps[e.key];
    if (step === undefined) return;
    e.preventDefault();
    const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
    buttons[current + step]?.focus();
  });

  return {
    toggle: () => {
      panel.togglePopover();
    },
    owns: (target) => target instanceof Node && panel.contains(target),
    show: ({ status }) => {
      label.textContent = `Repeat marks in bar ${status.bar_number}`;
      MARKS.forEach(([mark], i) => {
        buttons[i].setAttribute("aria-pressed", String(status.flow_marks.includes(mark)));
      });
    },
  };
}
