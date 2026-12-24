import { applyCommand, getScoreSetup } from "./bridge";
import type { ClefType, EditorFrame, ScoreSetup, SetupChange } from "./types";

/** The score setup panel: title, composer, and adding, removing, moving and naming staves. */

interface SetupHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface SetupPanel {
  toggle(): void;
  /** Whether a key pressed on `target` belongs to the panel. */
  owns(target: EventTarget | null): boolean;
}

interface Row {
  root: HTMLElement;
  name: HTMLInputElement;
  clef: HTMLElement;
  up: HTMLButtonElement;
  down: HTMLButtonElement;
  remove: HTMLButtonElement;
}

const UP = "M4 10l4-4 4 4";
const DOWN = "M4 6l4 4 4-4";
const REMOVE = "M4.5 4.5l7 7M11.5 4.5l-7 7";

export function createSetupPanel(host: SetupHost): SetupPanel {
  const byId = (id: string) => document.getElementById(id)!;
  const panel = byId("panel-setup");
  const list = byId("setup-staves");
  const title = byId("setup-title") as HTMLInputElement;
  const composer = byId("setup-composer") as HTMLInputElement;
  const clef = byId("setup-clef") as HTMLSelectElement;
  const rows: Row[] = [];
  /** What each field said when it was filled in, to send only what the user changed. */
  const filled = new Map<HTMLInputElement, string>();
  /** Changes run one after the other, so that a staff's number is right when it is used. */
  let queue: Promise<void> = Promise.resolve();

  const isOpen = () => panel.matches(":popover-open");

  function enqueue(job: () => Promise<void>): void {
    queue = queue.then(job).catch((err) => host.toast(err instanceof Error ? err.message : String(err)));
  }

  /** Sends a change, shows the result, and then lets `after` place the focus. */
  function change(change: SetupChange, after?: (setup: ScoreSetup) => void): void {
    enqueue(async () => {
      host.update(await applyCommand({ action: "EditSetup", change }));
      const setup = await getScoreSetup();
      show(setup);
      if (isOpen()) after?.(setup);
    });
  }

  function commit(field: HTMLInputElement, toChange: (text: string) => SetupChange): void {
    if (!filled.has(field) || filled.get(field) === field.value) return;
    filled.set(field, field.value);
    change(toChange(field.value));
  }

  const commitTitle = () => commit(title, (value) => ({ kind: "Title", value }));
  const commitComposer = () => commit(composer, (value) => ({ kind: "Composer", value }));
  const commitName = (staff: number) =>
    commit(rows[staff].name, (name) => ({ kind: "RenameStaff", value: { staff, name } }));

  function commitAll(): void {
    commitTitle();
    commitComposer();
    rows.forEach((_, i) => commitName(i));
  }

  function fill(field: HTMLInputElement, text: string): void {
    // Text that is being typed stays.
    if (field === document.activeElement && filled.has(field) && filled.get(field) !== field.value) return;
    if (field.value !== text) field.value = text;
    filled.set(field, field.value);
  }

  function iconButton(path: string): HTMLButtonElement {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "kc-btn kc-btn-icon";
    btn.innerHTML =
      '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" ' +
      `stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${path}" /></svg>`;
    return btn;
  }

  function move(from: number, to: number): void {
    if (to < 0 || to >= rows.length) return;
    const focused = document.activeElement;
    const row = rows[from];
    const control = (["name", "up", "down"] as const).find((key) => row[key] === focused) ?? "name";
    commitName(from);
    change({ kind: "MoveStaff", value: { from, to } }, () => {
      const next = rows[to];
      const target = next[control];
      // At the top or bottom, the arrow that was pressed is off.
      if (target instanceof HTMLButtonElement && target.disabled) {
        (control === "up" ? next.down : next.up).focus();
      } else target.focus();
    });
  }

  function createRow(index: number): Row {
    const row: Row = {
      root: document.createElement("div"),
      name: document.createElement("input"),
      clef: document.createElement("span"),
      up: iconButton(UP),
      down: iconButton(DOWN),
      remove: iconButton(REMOVE),
    };
    row.root.className = "kc-setup-row";
    row.root.setAttribute("role", "group");
    row.name.className = "kc-input";
    row.name.type = "text";
    row.name.autocomplete = "off";
    row.name.spellcheck = false;
    row.clef.className = "kc-hint";
    row.root.append(row.name, row.clef, row.up, row.down, row.remove);

    row.name.addEventListener("change", () => commitName(index));
    row.up.addEventListener("click", () => move(index, index - 1));
    row.down.addEventListener("click", () => move(index, index + 1));
    row.remove.addEventListener("click", () => {
      commitAll();
      change({ kind: "RemoveStaff", value: index }, () => {
        const next = rows[Math.min(index, rows.length - 1)];
        (next.remove.disabled ? next.name : next.remove).focus();
      });
    });
    row.name.addEventListener("keydown", (e) => {
      if (!e.altKey || (e.key !== "ArrowUp" && e.key !== "ArrowDown")) return;
      e.preventDefault();
      if (!e.repeat) move(index, index + (e.key === "ArrowUp" ? -1 : 1));
    });
    return row;
  }

  function show(setup: ScoreSetup): void {
    fill(title, setup.title);
    fill(composer, setup.composer);
    while (rows.length > setup.staves.length) {
      const row = rows.pop()!;
      filled.delete(row.name);
      row.root.remove();
    }
    while (rows.length < setup.staves.length) {
      const row = createRow(rows.length);
      rows.push(row);
      list.append(row.root);
    }
    setup.staves.forEach((staff, i) => {
      const row = rows[i];
      const label = staff.name || `Staff ${i + 1}`;
      fill(row.name, staff.name);
      row.clef.textContent = staff.clef;
      row.root.classList.toggle("current", i === setup.current);
      row.root.setAttribute("aria-label", label);
      row.name.setAttribute("aria-label", `Name of staff ${i + 1}`);
      const buttons = [
        [row.up, `Move ${label} up`, i === 0],
        [row.down, `Move ${label} down`, i === setup.staves.length - 1],
        [row.remove, `Remove ${label}`, setup.staves.length === 1],
      ] as const;
      for (const [btn, text, off] of buttons) {
        btn.title = text;
        btn.setAttribute("aria-label", text);
        btn.disabled = off;
      }
    });
  }

  title.addEventListener("change", commitTitle);
  composer.addEventListener("change", commitComposer);
  byId("setup-add").addEventListener("submit", (e) => {
    e.preventDefault();
    commitAll();
    change({ kind: "AddStaff", value: clef.value as ClefType }, (setup) => {
      const { root, name } = rows[setup.current];
      root.scrollIntoView({ block: "nearest" });
      name.select();
    });
  });

  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState === "open") filled.clear();
    else commitAll(); // the fields are still there, so closing never loses what was typed
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "closed") {
      if (!document.querySelector(":popover-open")) host.focusScore();
      return;
    }
    enqueue(async () => {
      show(await getScoreSetup());
      if (isOpen()) title.select();
    });
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key === "F5") e.preventDefault(); // would reload the page
    const key = e.key.toLowerCase();
    if ((e.ctrlKey || e.metaKey) && key === "i") {
      e.preventDefault();
      if (!e.repeat) panel.hidePopover();
      return;
    }
    if (e.target instanceof HTMLInputElement) {
      if (e.key === "Enter") {
        e.preventDefault();
        panel.hidePopover();
      }
      return; // Ctrl+Z undoes typing there
    }
    if ((e.ctrlKey || e.metaKey) && (key === "z" || key === "y")) {
      e.preventDefault();
      const action = key === "y" || e.shiftKey ? "Redo" : "Undo";
      enqueue(async () => {
        host.update(await applyCommand({ action }));
        show(await getScoreSetup());
      });
    }
  });

  return {
    toggle: () => {
      panel.togglePopover();
    },
    owns: (target) => target instanceof Node && panel.contains(target),
  };
}
