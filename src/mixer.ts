import { applyCommand, getInstruments, getMixer, toggleMute, toggleSolo } from "./bridge";
import type { EditorFrame, InstrumentFamily, MixerStaff } from "./types";

/** The mixer panel: instrument, mute and solo of each staff. Every rule about them is in Rust. */

const DRUMS = "drums";

interface MixerHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface MixerPanel {
  toggle(): void;
  /** Mutes or solos the staff with the cursor. */
  toggleCurrent(which: "mute" | "solo", staffIndex: number): void;
  /** Whether a key pressed on `target` belongs to the open panel. */
  owns(target: EventTarget | null): boolean;
  /** Shows changes made elsewhere, such as undo or opening a score. */
  sync(): void;
}

interface Row {
  /** What the staff is called in commands: its first voice in the score. */
  staffIndex: number;
  root: HTMLElement;
  name: HTMLElement;
  instrument: HTMLSelectElement;
  mute: HTMLButtonElement;
  solo: HTMLButtonElement;
}

export function createMixerPanel(host: MixerHost): MixerPanel {
  const panel = document.getElementById("panel-mixer")!;
  const list = document.getElementById("mixer-staves")!;
  const menuButton = document.getElementById("btn-view")!;
  const menuItem = document.querySelector<HTMLElement>("[data-item=mixer]")!;
  let families: InstrumentFamily[] = [];
  let rows: Row[] = [];
  /** Some staff is muted or solo, so the View menu and its Mixer item are lit. */
  let active = false;

  const isOpen = () => panel.matches(":popover-open");
  const fail = (err: unknown) => host.toast(err instanceof Error ? err.message : String(err));

  function instrumentPicker(): HTMLSelectElement {
    const select = document.createElement("select");
    select.className = "kc-mixer-instrument";
    for (const family of families) {
      const group = document.createElement("optgroup");
      group.label = family.name;
      family.instruments.forEach((name, i) => {
        group.append(new Option(name, String(family.first_program + i)));
      });
      select.append(group);
    }
    const drums = document.createElement("optgroup");
    drums.label = "Drums";
    drums.append(new Option("Drum kit", DRUMS));
    select.append(drums);
    return select;
  }

  function toggleButton(label: string): HTMLButtonElement {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "kc-seg-item";
    btn.textContent = label;
    return btn;
  }

  function createRow(): Row {
    const row: Row = {
      staffIndex: 0,
      root: document.createElement("div"),
      name: document.createElement("span"),
      instrument: instrumentPicker(),
      mute: toggleButton("Mute"),
      solo: toggleButton("Solo"),
    };
    row.root.className = "kc-mixer-row";
    row.root.setAttribute("role", "group");
    row.name.className = "kc-mixer-name";
    const buttons = document.createElement("div");
    buttons.className = "kc-segmented";
    buttons.append(row.mute, row.solo);
    row.root.append(row.name, row.instrument, buttons);

    row.mute.addEventListener("click", () => void toggleMute(row.staffIndex).then(show).catch(fail));
    row.solo.addEventListener("click", () => void toggleSolo(row.staffIndex).then(show).catch(fail));
    row.instrument.addEventListener("change", () => {
      const drums = row.instrument.value === DRUMS;
      const program = drums ? 0 : Number(row.instrument.value);
      void applyCommand({ action: "SetInstrument", staff_index: row.staffIndex, program, drums })
        .then(host.update)
        .catch(fail);
    });
    return row;
  }

  function show(staves: MixerStaff[]): void {
    active = staves.some((s) => s.muted || s.solo);
    for (const el of [menuButton, menuItem]) el.classList.toggle("lit", active);
    menuButton.title = active ? "View menu (Alt+V): a staff is on mute or solo" : "View menu (Alt+V)";
    if (families.length === 0) return; // never opened, so there is nothing to fill in

    // Rows are reused, which keeps the keyboard focus where it is.
    while (rows.length > staves.length) rows.pop()!.root.remove();
    while (rows.length < staves.length) {
      const row = createRow();
      rows.push(row);
      list.append(row.root);
    }
    staves.forEach((staff, i) => {
      const row = rows[i];
      row.staffIndex = staff.staff_index;
      row.name.textContent = staff.name;
      row.name.title = staff.name;
      row.root.setAttribute("aria-label", staff.name);
      row.instrument.setAttribute("aria-label", `Instrument of ${staff.name}`);
      row.instrument.value = staff.drums ? DRUMS : String(staff.program);
      row.mute.setAttribute("aria-pressed", String(staff.muted));
      row.solo.setAttribute("aria-pressed", String(staff.solo));
    });
  }

  async function refresh(): Promise<void> {
    if (families.length === 0) families = await getInstruments();
    show(await getMixer());
  }

  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "closed") {
      host.focusScore();
      return;
    }
    void refresh()
      .then(() => {
        if (isOpen()) rows[0]?.instrument.focus();
      })
      .catch(fail);
  });

  return {
    toggle: () => panel.togglePopover(),
    toggleCurrent(which, staffIndex) {
      void (which === "mute" ? toggleMute() : toggleSolo())
        .then((staves) => {
          show(staves);
          const staff = staves.filter((s) => s.staff_index <= staffIndex).pop();
          if (!staff) return;
          const on = which === "mute" ? staff.muted : staff.solo;
          const label = which === "mute" ? "Mute" : "Solo";
          host.toast(`${label} ${on ? "on" : "off"}: ${staff.name}`);
        })
        .catch(fail);
    },
    owns: (target) => panel.contains(target as Node),
    sync() {
      if (isOpen()) void refresh().catch(fail);
      else if (active) void getMixer().then(show).catch(fail);
    },
  };
}
