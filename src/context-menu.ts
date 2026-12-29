import type { KeyAction } from "./keymap";

/** The menu that a right click on the score opens, for what is selected or under the mouse. */

interface ContextMenuHost {
  canvas: HTMLCanvasElement;
  hasSelection(): boolean;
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
};

export function createContextMenu(host: ContextMenuHost): ContextMenu {
  const menu = document.getElementById("menu-score")!;
  const items = Array.from(menu.querySelectorAll<HTMLButtonElement>("[role=menuitem]"));
  /** Where the click was that opened the menu. */
  let place = { x: 0, y: 0 };
  const enabled = () => items.filter((item) => !item.disabled);

  for (const item of items) {
    item.addEventListener("pointerenter", () => item.focus());
    item.addEventListener("click", () => {
      menu.hidePopover();
      if (item.dataset.score === "lyrics") host.editLyrics(place.x, place.y);
      else host.run(ACTIONS[item.dataset.score!]);
    });
  }

  function open(x: number, y: number): void {
    place = { x, y };
    for (const item of items) {
      const needsSelection = !["paste", "lyrics"].includes(item.dataset.score!);
      item.disabled = needsSelection && !host.hasSelection();
    }
    menu.showPopover();
    menu.style.left = `${Math.max(0, Math.min(x, window.innerWidth - menu.offsetWidth - 4))}px`;
    menu.style.top = `${Math.max(0, Math.min(y, window.innerHeight - menu.offsetHeight - 4))}px`;
    enabled()[0].focus();
  }

  host.canvas.addEventListener("contextmenu", (e) => {
    e.preventDefault();
    const { clientX, clientY } = e;
    if ((e.buttons & 2) === 0) {
      open(clientX, clientY);
      return;
    }
    // Outside Windows this comes before the button is released, which would close the menu.
    const released = () => window.setTimeout(() => open(clientX, clientY));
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
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step !== 0) {
      e.preventDefault();
      choices[(at + step + choices.length) % choices.length].focus();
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
