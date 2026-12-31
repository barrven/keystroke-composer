import { applyCommand } from "./bridge";
import type { EditorFrame } from "./types";

/** The panel that enters several bars of rest at once. */

/** As `MAX_BARS` in multi_rests.rs. */
const MAX_BARS = 200;

interface BarRestHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface BarRestPanel {
  toggle(): void;
  /** Whether a key pressed on `target` belongs to the panel. */
  owns(target: EventTarget | null): boolean;
}

export function createBarRestPanel(host: BarRestHost): BarRestPanel {
  const byId = (id: string) => document.getElementById(id)!;
  const panel = byId("panel-bar-rests");
  const input = byId("bar-rests-input") as HTMLInputElement;
  const error = byId("bar-rests-error");

  async function enter(bars: number): Promise<void> {
    panel.hidePopover();
    try {
      host.update(await applyCommand({ action: "InsertBarRests", bars }));
    } catch (err) {
      host.toast(String(err));
    }
  }

  byId("bar-rests-form").addEventListener("submit", (e) => {
    e.preventDefault();
    const text = input.value.trim();
    const bars = /^\d+$/.test(text) ? Number(text) : 0;
    const valid = bars >= 1 && bars <= MAX_BARS;
    error.classList.toggle("hidden", valid);
    if (valid) void enter(bars);
    else input.select();
  });

  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    const anchor = byId("bar-badge").getBoundingClientRect();
    panel.style.left = `${anchor.left}px`;
    panel.style.top = `${anchor.bottom + 8}px`;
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
  };
}
