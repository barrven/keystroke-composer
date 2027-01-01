import { tuplet, type KeyAction } from "./keymap";
import type { StatusSnapshot } from "./types";

/** The menu that a right click on the score opens, for what is selected or under the mouse. */

interface ContextMenuHost {
  canvas: HTMLCanvasElement;
  status(): StatusSnapshot | null;
  /** Selects the note at this place in the window, unless it is selected already. */
  highlight(clientX: number, clientY: number): Promise<void>;
  run(action: KeyAction): void;
  /** Starts typing the lyrics at this place in the window. */
  editLyrics(clientX: number, clientY: number): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface ContextMenu {
  /** Whether a key pressed on `target` belongs to the menu. */
  owns(target: EventTarget | null): boolean;
}

const ACTIONS: Record<string, KeyAction> = {
  cut: { kind: "editor", cmd: { action: "Cut" } },
  copy: { kind: "editor", cmd: { action: "Copy" } },
  paste: { kind: "editor", cmd: { action: "Paste" } },
  transpose: { kind: "transpose" },
  cue: { kind: "editor", cmd: { action: "ToggleCue" } },
  textAbove: { kind: "text", below: false },
  textBelow: { kind: "text", below: true },
  beam: { kind: "editor", cmd: { action: "CycleBeamMode" } },
  beamJoin: { kind: "editor", cmd: { action: "SetBeamMode", mode: "Join" } },
  beamBreak: { kind: "editor", cmd: { action: "SetBeamMode", mode: "Break" } },
  ...Object.fromEntries([2, 3, 4, 5, 6, 7, 8, 9].map((notes) => [`tuplet${notes}`, tuplet(notes)])),
  beamAuto: { kind: "editor", cmd: { action: "SetBeamMode", mode: "Auto" } },
};

export function createContextMenu(host: ContextMenuHost): ContextMenu {
  const menu = document.getElementById("menu-score")!;
  const items = Array.from(menu.querySelectorAll<HTMLButtonElement>("[role=menuitem]"));
  /** Where the click was that opened the menu. */
  let place = { x: 0, y: 0 };
  /** Whether that selected a note, which pasting must not replace. */
  let highlighted = false;
  const enabled = () => items.filter((item) => !item.disabled);

  for (const item of items) {
    item.addEventListener("pointerenter", () => item.focus());
    item.addEventListener("click", () => {
      menu.hidePopover();
      if (item.dataset.score === "lyrics") host.editLyrics(place.x, place.y);
      else {
        if (item.dataset.score === "paste" && highlighted) {
          host.run({ kind: "editor", cmd: { action: "ClearSelection" } });
        }
        host.run(ACTIONS[item.dataset.score!]);
      }
    });
  }

  async function open(x: number, y: number): Promise<void> {
    place = { x, y };
    const before = host.status()?.has_selection ?? false;
    await host.highlight(x, y);
    const status = host.status();
    highlighted = !before && !!status?.has_selection;
    for (const item of items) {
      const does = item.dataset.score!;
      if (does.startsWith("beam")) item.disabled = !status?.has_selection || !status.can_beam;
      else item.disabled = !["paste", "lyrics", "textAbove", "textBelow"].includes(does) && !status?.has_selection;
    }
    document.getElementById("score-beam")!.textContent = status?.beamed ? "Unbeam" : "Beam";
    menu.showPopover();
    menu.style.left = `${Math.max(0, Math.min(x, window.innerWidth - menu.offsetWidth - 4))}px`;
    menu.style.top = `${Math.max(0, Math.min(y, window.innerHeight - menu.offsetHeight - 4))}px`;
    enabled()[0].focus();
  }

  host.canvas.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    const { clientX, clientY } = e;
    if ((e.buttons & 2) === 0) {
      void open(clientX, clientY);
      return;
    }
    // Outside Windows this comes before the button is released, which would close the menu.
    const released = () => window.setTimeout(() => void open(clientX, clientY));
    window.addEventListener("pointerup", released, { once: true });
  });

  menu.addEventListener("contextmenu", (e) => e.preventDefault());
  menu.addEventListener("toggle", (e) => {
    const closed = (e as ToggleEvent).newState === "closed";
    if (closed && !document.querySelector(":popover-open, dialog[open]")) host.focusScore();
  });
  menu.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey) {
      // The shortcuts shown in the menu work while it is open; main.ts runs them.
      if (e.key !== "Control" && e.key !== "Meta") menu.hidePopover();
      return;
    }
    if (e.key === "F5") e.preventDefault(); // would reload the page
    if (e.key === "Tab") {
      e.preventDefault();
      menu.hidePopover();
      return;
    }
    const choices = enabled();
    const at = choices.indexOf(document.activeElement as HTMLButtonElement);
    // The tuplets stand in a row, which the arrows up and down pass in one step.
    const inRow = (item?: Element) => !!item?.closest(".kc-tuplet-row");
    if (["ArrowLeft", "ArrowRight"].includes(e.key) && inRow(choices[at])) {
      e.preventDefault();
      const row = choices.filter(inRow);
      const to = row.indexOf(choices[at]) + (e.key === "ArrowRight" ? 1 : -1);
      row[(to + row.length) % row.length].focus();
      return;
    }
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step !== 0) {
      e.preventDefault();
      let to = at;
      do to = (to + step + choices.length) % choices.length;
      while (inRow(choices[at]) && inRow(choices[to]));
      const first = inRow(choices[to]) ? choices.findIndex(inRow) : to;
      choices[first].focus();
      return;
    }
    const picked = choices.find((item) => item.dataset.key === e.key.toLowerCase());
    if (picked && !e.repeat) {
      e.preventDefault();
      picked.click();
    }
  });

  return { owns: (target) => target instanceof Node && menu.contains(target) };
}
