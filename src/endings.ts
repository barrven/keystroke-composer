import { applyCommand } from "./bridge";
import type { EditorFrame } from "./types";

/** The panel that sets the 1st, 2nd, ... ending of a bar. */

const MAX_NUMBER = 8;

interface EndingHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface EndingPanel {
  toggle(): void;
  /** Whether a key pressed on `target` belongs to the panel. */
  owns(target: EventTarget | null): boolean;
  show(frame: EditorFrame): void;
}

/** Reads "1", "1, 2" or "1-3". Returns `null` when it isn't a list of endings. */
export function parseEnding(text: string): number[] | null {
  const numbers: number[] = [];
  for (const part of text.replace(/\s*-\s*/g, "-").split(/[\s,.]+/).filter(Boolean)) {
    const match = /^(\d)(?:-(\d))?$/.exec(part);
    if (!match) return null;
    const first = Number(match[1]);
    const last = Number(match[2] ?? match[1]);
    if (first < 1 || last > MAX_NUMBER || last < first) return null;
    for (let n = first; n <= last; n++) numbers.push(n);
  }
  return numbers.length > 0 ? numbers : null;
}

export function createEndingPanel(host: EndingHost): EndingPanel {
  const byId = (id: string) => document.getElementById(id)!;
  const panel = byId("panel-ending");
  const button = byId("bar-badge");
  const input = byId("ending-input") as HTMLInputElement;
  const error = byId("ending-error");
  const remove = byId("ending-remove");
  let frame: EditorFrame | null = null;

  async function apply(numbers: number[]): Promise<void> {
    panel.hidePopover();
    try {
      host.update(await applyCommand({ action: "SetEnding", numbers }));
    } catch (err) {
      host.toast(String(err));
    }
  }

  byId("ending-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const numbers = parseEnding(input.value);
    error.classList.toggle("hidden", numbers !== null);
    if (numbers) void apply(numbers);
    else input.select();
  });
  remove.addEventListener("click", () => void apply([]));

  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open" || !frame) return;
    const s = frame.status;
    const anchor = button.getBoundingClientRect();
    panel.style.left = `${anchor.left}px`;
    panel.style.top = `${anchor.bottom + 8}px`;
    byId("ending-label").textContent = `Ending from bar ${s.bar_number}`;
    input.value = s.ending || String(s.next_ending);
    remove.classList.toggle("hidden", s.ending === null);
    error.classList.add("hidden");
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "open") input.select();
    else if (!document.querySelector(":popover-open")) host.focusScore();
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key === "F5") e.preventDefault(); // would reload the page
  });

  return {
    toggle: () => {
      panel.togglePopover();
    },
    owns: (target) => target instanceof Node && panel.contains(target),
    show: (next) => {
      frame = next;
    },
  };
}
