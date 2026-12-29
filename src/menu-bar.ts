import type { KeyAction, MenuName } from "./keymap";

/** The File, Edit, View and Help menus. File > Export opens the panel in src/export.ts beside it. */

/** What an item shows for the score and settings as they are now. */
export interface ItemState {
  disabled?: boolean;
  checked?: boolean;
}

interface MenuBarHost {
  run(action: KeyAction): void;
  state(item: string): ItemState;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface MenuBar {
  toggle(menu: MenuName): void;
  /** Whether a key pressed on `target` belongs to a menu. */
  owns(target: EventTarget | null): boolean;
}

const ACTIONS: Record<string, KeyAction> = {
  new: { kind: "new" },
  open: { kind: "open" },
  save: { kind: "save", as: false },
  saveAs: { kind: "save", as: true },
  print: { kind: "print" },
  exit: { kind: "exit" },
  undo: { kind: "editor", cmd: { action: "Undo" } },
  redo: { kind: "editor", cmd: { action: "Redo" } },
  cut: { kind: "editor", cmd: { action: "Cut" } },
  copy: { kind: "editor", cmd: { action: "Copy" } },
  paste: { kind: "editor", cmd: { action: "Paste" } },
  delete: { kind: "editor", cmd: { action: "DeleteAt" } },
  selectAll: { kind: "editor", cmd: { action: "SelectAll" } },
  transpose: { kind: "transpose" },
  setup: { kind: "setup", at: "title" },
  dark: { kind: "theme" },
  barWarnings: { kind: "barWarnings" },
  zoomIn: { kind: "zoom", to: "in" },
  zoomOut: { kind: "zoom", to: "out" },
  zoomReset: { kind: "zoom", to: "reset" },
  Leland: { kind: "font", font: "Leland" },
  Bravura: { kind: "font", font: "Bravura" },
  Petaluma: { kind: "font", font: "Petaluma" },
  settings: { kind: "settings" },
  shortcuts: { kind: "shortcuts" },
  feedback: { kind: "feedback" },
  about: { kind: "about" },
  github: { kind: "github" },
};

const NAMES: MenuName[] = ["file", "edit", "view", "help"];

interface Menu {
  name: MenuName;
  root: HTMLElement;
  button: HTMLElement;
  items: HTMLButtonElement[];
}

export function createMenuBar(host: MenuBarHost): MenuBar {
  const exportPanel = document.getElementById("panel-export")!;
  const exportItem = document.getElementById("menu-export")!;
  const menus: Menu[] = NAMES.map((name) => {
    const root = document.getElementById(`menu-${name}`)!;
    return {
      name,
      root,
      button: document.getElementById(`btn-${name}`)!,
      items: Array.from(root.querySelectorAll<HTMLButtonElement>(".kc-menu-item")),
    };
  });
  const isOpen = (menu: Menu) => menu.root.matches(":popover-open");
  const enabled = (menu: Menu) => menu.items.filter((item) => !item.disabled);

  function open(menu: Menu): void {
    if (!isOpen(menu)) menu.root.showPopover();
    enabled(menu)[0].focus();
  }

  for (const menu of menus) wire(menu);

  function wire(menu: Menu): void {
    const { root, button, items } = menu;

    // With one menu open, pointing at the next one opens that.
    button.addEventListener("pointerenter", (e) => {
      if (e.pointerType === "mouse" && !isOpen(menu) && menus.some(isOpen)) open(menu);
    });

    for (const item of items) {
      // One highlight for mouse and keyboard, except while the export choices have the focus.
      // A menu that opens under a resting mouse also sends events, but without movement.
      item.addEventListener("pointermove", (e) => {
        if (e.movementX === 0 && e.movementY === 0) return;
        if (document.activeElement !== item && !exportPanel.matches(":popover-open")) item.focus();
      });
      const action = ACTIONS[item.dataset.item ?? ""];
      if (!action) continue;
      item.addEventListener("click", () => {
        root.hidePopover();
        host.run(action);
      });
    }

    root.addEventListener("beforetoggle", (e) => {
      if ((e as ToggleEvent).newState !== "open") return;
      const anchor = button.getBoundingClientRect();
      root.style.left = `${anchor.left}px`;
      root.style.top = `${anchor.bottom + 2}px`;
      for (const item of items) {
        const { disabled = false, checked } = host.state(item.dataset.item ?? "");
        item.disabled = disabled;
        if (checked !== undefined) item.setAttribute("aria-checked", String(checked));
      }
    });
    root.addEventListener("toggle", (e) => {
      if ((e as ToggleEvent).newState === "open") {
        // Opened by a click on its button, which keeps the focus.
        if (isOpen(menu) && !root.contains(document.activeElement)) enabled(menu)[0].focus();
      } else if (!document.querySelector(":popover-open, dialog[open]")) {
        host.focusScore();
      }
    });
    root.addEventListener("keydown", (e) => onKey(menu, e));
  }

  function onKey(menu: Menu, e: KeyboardEvent): void {
    if (e.ctrlKey || e.metaKey) {
      // The shortcuts shown in the menu work while it is open; main.ts runs them.
      if (e.key !== "Control" && e.key !== "Meta") menu.root.hidePopover();
      return;
    }
    if (e.key === "F5" || e.key === "F1") e.preventDefault(); // would reload the page or open help
    const key = e.key.toLowerCase();
    if (e.altKey) {
      const other = menus.find(({ name }) => name[0] === key);
      if (!other) return;
      e.preventDefault();
      if (e.repeat) return;
      if (other === menu) menu.root.hidePopover();
      else open(other);
      return;
    }
    if (e.key === "Tab") {
      e.preventDefault();
      menu.root.hidePopover();
      return;
    }
    if (e.key === "ArrowRight" && document.activeElement === exportItem) {
      e.preventDefault();
      exportItem.click();
      return;
    }
    if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      e.preventDefault();
      const step = e.key === "ArrowRight" ? 1 : -1;
      open(menus[(menus.indexOf(menu) + step + menus.length) % menus.length]);
      return;
    }
    const choices = enabled(menu);
    const at = choices.indexOf(document.activeElement as HTMLButtonElement);
    const next = {
      ArrowDown: (at + 1) % choices.length,
      ArrowUp: (at <= 0 ? choices.length : at) - 1,
      Home: 0,
      End: choices.length - 1,
    }[e.key];
    if (next !== undefined) {
      e.preventDefault();
      choices[next].focus();
      return;
    }
    const picked = choices.find((item) => item.dataset.key === key);
    if (picked && !e.repeat) {
      e.preventDefault();
      picked.click();
    }
  }

  return {
    toggle: (name) => {
      const menu = menus.find((m) => m.name === name)!;
      if (isOpen(menu)) menu.root.hidePopover();
      else open(menu);
    },
    owns: (target) => target instanceof Node && menus.some(({ root }) => root.contains(target)),
  };
}
