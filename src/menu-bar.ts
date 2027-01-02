import { tuplet, type KeyAction, type MenuName } from "./keymap";
import type { Accidental, BarlineType, DynamicMarking, EditorCommand } from "./types";

/**
 * The File, Edit, View, Insert and Help menus. File > Export opens the panel in src/export.ts
 * beside it. The theme button at the right of the title bar opens a menu of its own, which is
 * not one of those the arrow keys go through. Items with `data-submenu` open the menu of that id, which is inside their own.
 */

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

function editor(cmd: EditorCommand): KeyAction {
  return { kind: "editor", cmd };
}

/** Insert > Barline and Dynamics set what they name; the keys go through the kinds in turn. */
const barline = (kind: BarlineType) => editor({ action: "SetBarline", kind });
const dynamic = (marking: DynamicMarking) => editor({ action: "SetDynamic", marking });
const accidental = (kind: Accidental) => editor({ action: "ToggleAccidental", accidental: kind });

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
  system: { kind: "theme", to: "system" },
  light: { kind: "theme", to: "light" },
  sage: { kind: "theme", to: "sage" },
  classic: { kind: "theme", to: "classic" },
  dark: { kind: "theme", to: "dark" },
  nordic: { kind: "theme", to: "nordic" },
  synthwave: { kind: "theme", to: "synthwave" },
  strip: { kind: "view", pages: false },
  pages: { kind: "view", pages: true },
  parts: { kind: "parts" },
  arrange: { kind: "arrange" },
  resetArrangement: editor({ action: "ResetArrangement" }),
  barWarnings: { kind: "barWarnings" },
  ...Object.fromEntries(
    [0, 1, 2, 4, 5, 8, 10].map((interval) => [`barNumbers${interval}`, { kind: "barNumbers", interval }]),
  ),
  zoomIn: { kind: "zoom", to: "in" },
  zoomOut: { kind: "zoom", to: "out" },
  zoomReset: { kind: "zoom", to: "reset" },
  Leland: { kind: "font", font: "Leland" },
  Bravura: { kind: "font", font: "Bravura" },
  Petaluma: { kind: "font", font: "Petaluma" },
  settings: { kind: "settings" },
  note: editor({ action: "InsertNote" }),
  chordNote: editor({ action: "AddChordNote" }),
  rest: editor({ action: "InsertRest" }),
  barRests: { kind: "barRests" },
  barline: editor({ action: "InsertBarline" }),
  RepeatStart: barline("RepeatStart"),
  RepeatEnd: barline("RepeatEnd"),
  Double: barline("Double"),
  Final: barline("Final"),
  Single: barline("Single"),
  clef: { kind: "signature", which: "clef" },
  key: { kind: "signature", which: "key" },
  time: { kind: "signature", which: "time" },
  tempo: { kind: "signature", which: "tempo" },
  Sharp: accidental("Sharp"),
  Flat: accidental("Flat"),
  Natural: accidental("Natural"),
  DoubleSharp: accidental("DoubleSharp"),
  DoubleFlat: accidental("DoubleFlat"),
  staccato: editor({ action: "ToggleStaccato" }),
  accent: editor({ action: "ToggleAccent" }),
  tenuto: editor({ action: "ToggleTenuto" }),
  ...Object.fromEntries([2, 3, 4, 5, 6, 7, 8, 9].map((notes) => [`tuplet${notes}`, tuplet(notes)])),
  tie: editor({ action: "ToggleTie" }),
  grace: editor({ action: "ToggleGrace" }),
  slur: editor({ action: "ToggleSlur" }),
  fermata: editor({ action: "ToggleFermata" }),
  stem: editor({ action: "ToggleStem" }),
  cue: editor({ action: "ToggleCue" }),
  lineBreak: editor({ action: "ToggleLineBreak" }),
  Ppp: dynamic("Ppp"),
  Pp: dynamic("Pp"),
  P: dynamic("P"),
  Mp: dynamic("Mp"),
  Mf: dynamic("Mf"),
  F: dynamic("F"),
  Ff: dynamic("Ff"),
  Fff: dynamic("Fff"),
  crescendo: editor({ action: "ToggleHairpin", kind: "Crescendo" }),
  diminuendo: editor({ action: "ToggleHairpin", kind: "Diminuendo" }),
  lyrics: editor({ action: "StartLyrics" }),
  textAbove: { kind: "text", below: false },
  textBelow: { kind: "text", below: true },
  rehearsal: editor({ action: "ToggleRehearsalMark" }),
  rehearsalText: { kind: "rehearsal" },
  ending: { kind: "ending" },
  jumps: { kind: "jumps" },
  shortcuts: { kind: "shortcuts" },
  feedback: { kind: "feedback" },
  about: { kind: "about" },
  github: { kind: "github" },
};

const NAMES: MenuName[] = ["file", "edit", "view", "insert", "help"];
const THEME = "theme" as const;

/** How long the mouse rests on an item before a submenu opens, or closes for that item. */
const OPEN_DELAY = 150;
/** Longer, so that the mouse can cross other items on its way to the submenu. */
const CLOSE_DELAY = 300;

interface Level {
  root: HTMLElement;
  items: HTMLButtonElement[];
}

interface Submenu extends Level {
  opener: HTMLButtonElement;
}

interface Menu extends Level {
  name: MenuName | typeof THEME;
  button: HTMLElement;
  submenus: Submenu[];
}

/** The items of a menu without those of the menus inside it. */
function itemsOf(root: HTMLElement): HTMLButtonElement[] {
  const all = root.querySelectorAll<HTMLButtonElement>(".kc-menu-item");
  return Array.from(all).filter((item) => item.closest(".kc-menu") === root);
}

export function createMenuBar(host: MenuBarHost): MenuBar {
  const exportPanel = document.getElementById("panel-export")!;
  const exportItem = document.getElementById("menu-export")!;
  const menus: Menu[] = [...NAMES, THEME].map((name): Menu => {
    const root = document.getElementById(`menu-${name}`)!;
    const items = itemsOf(root);
    const submenus = items.flatMap((opener) => {
      const inner = document.getElementById(opener.dataset.submenu ?? "");
      return inner ? [{ opener, root: inner, items: itemsOf(inner) }] : [];
    });
    return { name, root, button: document.getElementById(`btn-${name}`)!, items, submenus };
  });
  const bar = menus.filter(({ name }) => name !== THEME);
  const isOpen = (level: Level) => level.root.matches(":popover-open");
  const enabled = (level: Level) => level.items.filter((item) => !item.disabled);

  /** The theme menu starts on the theme in use, the others on their first item. */
  function focusStart(menu: Menu): void {
    const inUse = menu.items.find((item) => item.getAttribute("aria-checked") === "true");
    (menu.name === THEME && inUse ? inUse : enabled(menu)[0]).focus();
  }

  function open(menu: Menu): void {
    if (!isOpen(menu)) menu.root.showPopover();
    focusStart(menu);
  }

  function openSubmenu(menu: Menu, submenu: Submenu): void {
    const { root, opener } = submenu;
    if (isOpen(submenu)) return;
    root.showPopover();
    // Beside its item, or on the other side of the menu when the window ends there.
    const from = menu.root.getBoundingClientRect();
    const { width, height } = root.getBoundingClientRect();
    const right = from.right + 2;
    const left = right + width <= window.innerWidth ? right : Math.max(0, from.left - width - 2);
    const top = Math.min(opener.getBoundingClientRect().top - 6, window.innerHeight - height - 4);
    root.style.left = `${left}px`;
    root.style.top = `${Math.max(0, top)}px`;
  }

  function closeSubmenu(menu: Menu): void {
    menu.submenus.find(isOpen)?.root.hidePopover();
  }

  for (const menu of menus) wire(menu);

  function wire(menu: Menu): void {
    const { root, button, items, submenus } = menu;
    const allItems = [...items, ...submenus.flatMap((submenu) => submenu.items)];

    // Resting the mouse on an item opens its submenu and closes that of another item.
    let hovered: HTMLElement | null = null;
    let timer = 0;
    const hover = (item: HTMLElement | null) => {
      if (item === hovered) return;
      hovered = item;
      clearTimeout(timer);
      if (!item) return;
      const own = submenus.find(({ opener }) => opener === item);
      const current = submenus.find(isOpen);
      if (own === current) return;
      timer = window.setTimeout(
        () => {
          if (!isOpen(menu)) return;
          if (own) openSubmenu(menu, own);
          else closeSubmenu(menu);
        },
        current ? CLOSE_DELAY : OPEN_DELAY,
      );
    };
    root.addEventListener("pointerleave", () => hover(null));

    for (const submenu of submenus) {
      submenu.opener.addEventListener("click", (e) => {
        hover(null);
        openSubmenu(menu, submenu);
        if (e.detail === 0) enabled(submenu)[0].focus(); // from the keyboard
      });
      submenu.root.addEventListener("pointerenter", () => hover(null));
      submenu.root.addEventListener("beforetoggle", (e) => {
        const shown = (e as ToggleEvent).newState === "open";
        submenu.opener.setAttribute("aria-expanded", String(shown));
        // The browser doesn't return the focus when a menu closes inside an open one.
        if (!shown && submenu.root.contains(document.activeElement)) submenu.opener.focus();
      });
    }

    // With one menu open, pointing at the next one opens that.
    button.addEventListener("pointerenter", (e) => {
      if (e.pointerType !== "mouse" || isOpen(menu)) return;
      if (bar.includes(menu) && bar.some(isOpen)) open(menu);
    });

    for (const item of allItems) {
      // One highlight for mouse and keyboard, except while the export choices have the focus.
      // A menu that opens under a resting mouse also sends events, but without movement.
      item.addEventListener("pointermove", (e) => {
        if (e.movementX === 0 && e.movementY === 0) return;
        if (document.activeElement !== item && !exportPanel.matches(":popover-open")) item.focus();
        if (items.includes(item)) hover(item);
      });
      const action = ACTIONS[item.dataset.item ?? ""];
      if (!action) continue;
      item.addEventListener("click", () => {
        root.hidePopover();
        host.run(action);
      });
    }

    root.addEventListener("beforetoggle", (e) => {
      hover(null);
      if ((e as ToggleEvent).newState !== "open") return;
      const anchor = button.getBoundingClientRect();
      if (menu.name === THEME) {
        root.style.left = "auto";
        root.style.right = `${window.innerWidth - anchor.right}px`;
      } else {
        root.style.left = `${anchor.left}px`;
      }
      root.style.top = `${anchor.bottom + 2}px`;
      for (const item of allItems) {
        const { disabled = false, checked } = host.state(item.dataset.item ?? "");
        item.disabled = disabled;
        if (checked !== undefined) item.setAttribute("aria-checked", String(checked));
      }
    });
    root.addEventListener("toggle", (e) => {
      if ((e as ToggleEvent).newState === "open") {
        // Opened by a click on its button, which keeps the focus.
        if (isOpen(menu) && !root.contains(document.activeElement)) focusStart(menu);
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
      const other = bar.find(({ name }) => name[0] === key);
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
    const inner = menu.submenus.find(({ root }) => root.contains(document.activeElement));
    const opened = menu.submenus.find(({ opener }) => opener === document.activeElement);
    if (e.key === "ArrowRight" && opened) {
      e.preventDefault();
      opened.opener.click();
      return;
    }
    if (e.key === "ArrowLeft" && inner) {
      e.preventDefault();
      closeSubmenu(menu);
      return;
    }
    if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      e.preventDefault();
      if (!bar.includes(menu)) return;
      const step = e.key === "ArrowRight" ? 1 : -1;
      open(bar[(bar.indexOf(menu) + step + bar.length) % bar.length]);
      return;
    }
    const choices = enabled(inner ?? menu);
    const at = choices.indexOf(document.activeElement as HTMLButtonElement);
    const next = {
      ArrowDown: (at + 1) % choices.length,
      ArrowUp: (at <= 0 ? choices.length : at) - 1,
      Home: 0,
      End: choices.length - 1,
    }[e.key];
    if (next !== undefined) {
      e.preventDefault();
      if (!inner) closeSubmenu(menu);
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
