import { applyCommand, getParts } from "./bridge";
import type { EditorFrame, Part } from "./types";

/** The panel that chooses which parts are on the page, and the note at the bottom when some aren't. */

interface PartsHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface PartsPanel {
  toggle(): void;
  /** Takes note of a new frame. */
  show(frame: EditorFrame): void;
  /** Whether a key pressed on `target` belongs to the panel. */
  owns(target: EventTarget | null): boolean;
}

export function createPartsPanel(host: PartsHost): PartsPanel {
  const byId = (id: string) => document.getElementById(id)!;
  const panel = byId("panel-parts");
  const list = byId("parts-list");
  const all = byId("parts-all") as HTMLButtonElement;
  const note = byId("parts-shown");
  let boxes: { part: Part; input: HTMLInputElement }[] = [];

  function fill(parts: Part[]): void {
    const rows = parts.map((part) => {
      const row = document.createElement("div");
      const label = document.createElement("label");
      const input = document.createElement("input");
      const name = document.createElement("span");
      const only = document.createElement("button");
      input.type = "checkbox";
      input.checked = part.shown;
      name.textContent = part.name;
      name.title = part.name;
      label.append(input, name);
      only.type = "button";
      only.className = "kc-btn";
      only.textContent = "Only";
      only.setAttribute("aria-label", `Show only ${part.name}`);
      input.addEventListener("change", () => void apply());
      only.addEventListener("click", () => check((other) => other === part));
      row.append(label, only);
      return { part, input, row };
    });
    boxes = rows;
    list.replaceChildren(...rows.map(({ row }) => row));
    limit();
  }

  /** The last part that shows can't be hidden. */
  function limit(): void {
    const checked = boxes.filter(({ input }) => input.checked);
    for (const { input } of boxes) input.disabled = checked.length === 1 && input.checked;
    all.disabled = checked.length === boxes.length;
  }

  function check(shows: (part: Part) => boolean): void {
    for (const { part, input } of boxes) input.checked = shows(part);
    void apply();
  }

  async function apply(): Promise<void> {
    const focused = document.activeElement;
    limit();
    // A control that was just disabled has lost the keyboard.
    if (panel.contains(focused) && (focused as HTMLButtonElement).disabled) panel.focus();
    const staves = boxes.flatMap(({ part, input }) => (input.checked ? part.staves : []));
    try {
      host.update(await applyCommand({ action: "ShowParts", staves }));
    } catch (err) {
      host.toast(String(err));
    }
  }

  async function open(): Promise<void> {
    fill(await getParts());
    panel.showPopover();
    (boxes.find(({ input }) => !input.disabled)?.input ?? panel).focus();
  }

  function toggle(): void {
    if (panel.matches(":popover-open")) panel.hidePopover();
    else open().catch((err) => host.toast(String(err)));
  }

  all.addEventListener("click", () => check(() => true));
  note.addEventListener("click", toggle);
  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    const anchor = byId("btn-view").getBoundingClientRect();
    panel.style.left = `${anchor.left}px`;
    panel.style.top = `${anchor.bottom + 4}px`;
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "closed" && !document.querySelector(":popover-open")) host.focusScore();
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key === "F5") e.preventDefault(); // would reload the page
    if (e.key.toLowerCase() === "i" && !e.ctrlKey && !e.metaKey && !e.altKey && !e.repeat) {
      e.preventDefault();
      panel.hidePopover();
    }
  });

  return {
    toggle,
    show: ({ status }) => {
      note.classList.toggle("hidden", status.parts_shown === status.parts);
      note.textContent = `${status.parts_shown} of ${status.parts} parts shown`;
    },
    owns: (target) => target instanceof Node && panel.contains(target),
  };
}
