import type { KeyAction } from "./keymap";

/** The File menu. Its Export item opens the panel in src/export.ts beside it. */

interface FileMenuHost {
  run(action: KeyAction): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface FileMenu {
  toggle(): void;
  /** Whether a key pressed on `target` belongs to the menu. */
  owns(target: EventTarget | null): boolean;
}

const ACTIONS: Record<string, KeyAction> = {
  new: { kind: "new" },
  open: { kind: "open" },
  save: { kind: "save", as: false },
  saveAs: { kind: "save", as: true },
  print: { kind: "print" },
};

export function createFileMenu(host: FileMenuHost): FileMenu {
  const menu = document.getElementById("menu-file")!;
  const button = document.getElementById("btn-file")!;
  const exportPanel = document.getElementById("panel-export")!;
  const exportItem = document.getElementById("menu-export")!;
  const items = Array.from(menu.querySelectorAll<HTMLButtonElement>("[role=menuitem]"));

  for (const item of items) {
    // One highlight for mouse and keyboard, except while the export choices have the focus.
    item.addEventListener("pointerenter", () => {
      if (!exportPanel.matches(":popover-open")) item.focus();
    });
    const action = ACTIONS[item.dataset.file ?? ""];
    if (!action) continue;
    item.addEventListener("click", () => {
      menu.hidePopover();
      host.run(action);
    });
  }

  menu.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    const anchor = button.getBoundingClientRect();
    menu.style.left = `${anchor.left}px`;
    menu.style.top = `${anchor.bottom + 4}px`;
  });
  menu.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "closed" && !document.querySelector(":popover-open")) {
      host.focusScore();
    }
  });
  menu.addEventListener("keydown", (e) => {
    if (e.ctrlKey || e.metaKey) {
      // The shortcuts shown in the menu work while it is open; main.ts runs them.
      if (e.key !== "Control" && e.key !== "Meta") menu.hidePopover();
      return;
    }
    if (e.key === "F5") e.preventDefault(); // would reload the page
    const key = e.key.toLowerCase();
    if (e.key === "Tab" || (e.altKey && key === "f")) {
      e.preventDefault();
      if (!e.repeat) menu.hidePopover();
      return;
    }
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = {
      ArrowDown: (at + 1) % items.length,
      ArrowUp: (at <= 0 ? items.length : at) - 1,
      Home: 0,
      End: items.length - 1,
    }[e.key];
    if (next !== undefined) {
      e.preventDefault();
      items[next].focus();
      return;
    }
    const picked =
      e.key === "ArrowRight" && document.activeElement === exportItem
        ? exportItem
        : items.find((item) => item.dataset.key === key);
    if (picked && !e.repeat) {
      e.preventDefault();
      picked.click();
    }
  });

  return {
    toggle: () => {
      menu.togglePopover();
    },
    owns: (target) => target instanceof Node && menu.contains(target),
  };
}
