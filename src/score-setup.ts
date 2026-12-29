import { applyCommand, getInstruments, getScoreSetup, toggleMute, toggleSolo } from "./bridge";
import type {
  ClefType,
  EditorFrame,
  InstrumentFamily,
  MixerStaff,
  ScoreSetup,
  SetupChange,
  SetupStaff,
  StaffJoin,
} from "./types";

/**
 * The score setup window: title, composer, lyricist, comments, and the staves with their names, groups and sounds.
 * Every rule about them is in Rust.
 */

interface SetupHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface SetupWindow {
  /** Opens it on the title, or on the sound of the staff with the cursor. */
  open(at: "title" | "sound"): void;
  /** Mutes or solos the staff with the cursor. */
  toggleCurrent(which: "mute" | "solo", staffIndex: number): void;
  /** Whether a key pressed on `target` is for the window. While open, it gets them all. */
  owns(target: EventTarget | null): boolean;
  /** Shows changes made elsewhere, such as undo or opening a score. */
  sync(): void;
}

type TextField = HTMLInputElement | HTMLTextAreaElement;

interface Row {
  root: HTMLElement;
  /** Shown over the first staff of a group. */
  group: HTMLElement;
  style: HTMLSelectElement;
  join: HTMLButtonElement;
  name: HTMLInputElement;
  clef: HTMLElement;
  instrument: HTMLSelectElement;
  transposition: HTMLSelectElement;
  mute: HTMLButtonElement;
  solo: HTMLButtonElement;
  up: HTMLButtonElement;
  down: HTMLButtonElement;
  remove: HTMLButtonElement;
}

const DRUMS = "drums";
const PIANO = "Piano";

const LINK = "M6.6 9.4l2.8-2.8M7 4.8l1.2-1.2a3 3 0 0 1 4.2 4.2L11.2 9M9 11.2l-1.2 1.2a3 3 0 0 1-4.2-4.2L4.8 7";
const UP = "M4 10l4-4 4 4";
const DOWN = "M4 6l4 4 4-4";
const REMOVE = "M4.5 4.5l7 7M11.5 4.5l-7 7";

const STYLES: [StaffJoin, string][] = [
  ["Brace", "Brace, shared barlines"],
  ["Bracket", "Bracket, shared barlines"],
  ["Choir", "Bracket, separate barlines"],
];

/** Half steps from the written to the sounding note. */
const TRANSPOSITIONS: [number, string][] = [
  [0, "As written"],
  [-2, "B♭ clarinet, trumpet (2 lower)"],
  [-3, "A clarinet (3 lower)"],
  [-5, "G alto flute (5 lower)"],
  [-7, "F horn, English horn (7 lower)"],
  [-9, "E♭ alto sax (9 lower)"],
  [-12, "Guitar, double bass (octave lower)"],
  [-14, "B♭ tenor sax, bass clarinet (14 lower)"],
  [-21, "E♭ baritone sax (21 lower)"],
  [3, "E♭ clarinet (3 higher)"],
  [12, "Piccolo, xylophone (octave higher)"],
  [24, "Glockenspiel (2 octaves higher)"],
];

function transpositionLabel(semitones: number): string {
  const count = Math.abs(semitones);
  return `${count} half step${count === 1 ? "" : "s"} ${semitones < 0 ? "lower" : "higher"}`;
}

function setValue(select: HTMLSelectElement, value: string, label: () => string): void {
  if (!Array.from(select.options).some((o) => o.value === value)) select.append(new Option(label(), value));
  select.value = value;
}

export function createSetupWindow(host: SetupHost): SetupWindow {
  const byId = (id: string) => document.getElementById(id)!;
  const dialog = byId("dialog-setup") as HTMLDialogElement;
  const list = byId("setup-staves");
  const title = byId("setup-title") as HTMLInputElement;
  const composer = byId("setup-composer") as HTMLInputElement;
  const lyricist = byId("setup-lyricist") as HTMLInputElement;
  const comments = byId("setup-comments") as HTMLTextAreaElement;
  const kind = byId("setup-kind") as HTMLSelectElement;
  const menuButton = byId("btn-file");
  const menuTitle = menuButton.title;
  const menuItem = document.querySelector<HTMLElement>("[data-item=setup]")!;
  const rows: Row[] = [];
  let staves: SetupStaff[] = [];
  let families: InstrumentFamily[] | null = null;
  /** What each field said when it was filled in, to send only what the user changed. */
  const filled = new Map<TextField, string>();
  /** Changes run one after the other, so that a staff's number is right when it is used. */
  let queue: Promise<void> = Promise.resolve();
  /** The score is being updated from here, which shows the result itself. */
  let updating = false;
  /** Some staff is muted or solo, so the File menu and its item are lit. */
  let silenced = false;

  function enqueue(job: () => Promise<void>): void {
    queue = queue.then(job).catch((err) => host.toast(err instanceof Error ? err.message : String(err)));
  }

  function update(frame: EditorFrame): void {
    updating = true;
    try {
      host.update(frame);
    } finally {
      updating = false;
    }
  }

  async function refresh(): Promise<void> {
    show(await getScoreSetup());
  }

  /** Sends a change, shows the result, and then lets `after` place the focus. */
  function change(change: SetupChange, after?: (setup: ScoreSetup) => void): void {
    enqueue(async () => {
      update(await applyCommand({ action: "EditSetup", change }));
      const setup = await getScoreSetup();
      show(setup);
      if (dialog.open) after?.(setup);
    });
  }

  function commit(field: TextField, toChange: (text: string) => SetupChange): void {
    if (!filled.has(field) || filled.get(field) === field.value) return;
    filled.set(field, field.value);
    change(toChange(field.value));
  }

  const commitTitle = () => commit(title, (value) => ({ kind: "Title", value }));
  const commitComposer = () => commit(composer, (value) => ({ kind: "Composer", value }));
  const commitLyricist = () => commit(lyricist, (value) => ({ kind: "Lyricist", value }));
  const commitComments = () => commit(comments, (value) => ({ kind: "Comments", value }));
  const commitName = (staff: number) =>
    commit(rows[staff].name, (name) => ({ kind: "RenameStaff", value: { staff, name } }));

  function commitAll(): void {
    commitTitle();
    commitComposer();
    commitLyricist();
    commitComments();
    rows.forEach((_, i) => commitName(i));
  }

  function fill(field: TextField, text: string): void {
    // Text that is being typed stays.
    if (field === document.activeElement && filled.has(field) && filled.get(field) !== field.value) return;
    if (field.value !== text) field.value = text;
    filled.set(field, field.value);
  }

  function button(className: string, content: string): HTMLButtonElement {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = className;
    btn.innerHTML = content;
    return btn;
  }

  function iconButton(path: string): HTMLButtonElement {
    return button(
      "kc-btn kc-btn-icon",
      '<svg viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" ' +
        `stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${path}" /></svg>`,
    );
  }

  function picker(groups: [label: string, options: [value: string, label: string][]][]): HTMLSelectElement {
    const select = document.createElement("select");
    select.className = "kc-setup-pick";
    for (const [label, options] of groups) {
      const items = options.map(([value, text]) => new Option(text, value));
      if (!label) {
        select.append(...items);
        continue;
      }
      const group = document.createElement("optgroup");
      group.label = label;
      group.append(...items);
      select.append(group);
    }
    return select;
  }

  function instrumentPicker(): HTMLSelectElement {
    return picker([
      ...(families ?? []).map((family): [string, [string, string][]] => [
        family.name,
        family.instruments.map((name, i) => [String(family.first_program + i), name]),
      ]),
      ["Drums", [[DRUMS, "Drum kit"]]],
    ]);
  }

  function transpositionPicker(): HTMLSelectElement {
    const known = new Set(TRANSPOSITIONS.map(([semitones]) => semitones));
    const others = Array.from({ length: 23 }, (_, i) => i - 11).filter((n) => !known.has(n));
    return picker([
      ["", TRANSPOSITIONS.map(([semitones, label]) => [String(semitones), label])],
      ["Other", others.map((n) => [String(n), transpositionLabel(n)])],
    ]);
  }

  function move(staff: number, up: boolean): void {
    if (staff + (up ? -1 : 1) < 0 || staff + (up ? -1 : 1) >= rows.length) return;
    const focused = document.activeElement;
    const { id } = staves[staff];
    const control = (["name", "up", "down"] as const).find((key) => rows[staff][key] === focused) ?? "name";
    commitName(staff);
    change({ kind: "MoveStaff", value: { staff, up } }, () => {
      const row = rows[staves.findIndex((s) => s.id === id)];
      if (!row) return;
      const target = row[control];
      // At the top or bottom, the arrow that was pressed is off.
      if (target instanceof HTMLButtonElement && target.disabled) {
        (control === "up" ? row.down : row.up).focus();
      } else target.focus();
      row.root.scrollIntoView({ block: "nearest" });
    });
  }

  function createRow(index: number): Row {
    const row: Row = {
      root: document.createElement("div"),
      group: document.createElement("label"),
      style: picker([["", STYLES]]),
      join: iconButton(LINK),
      name: document.createElement("input"),
      clef: document.createElement("span"),
      instrument: instrumentPicker(),
      transposition: transpositionPicker(),
      mute: button("kc-seg-item", "Mute"),
      solo: button("kc-seg-item", "Solo"),
      up: iconButton(UP),
      down: iconButton(DOWN),
      remove: iconButton(REMOVE),
    };
    row.root.className = "kc-setup-staff";
    row.root.setAttribute("role", "group");
    row.group.className = "kc-setup-group kc-hint";
    row.group.append("Group joined by", row.style);
    row.join.classList.add("kc-setup-join");
    row.name.className = "kc-input";
    row.name.type = "text";
    row.name.autocomplete = "off";
    row.name.spellcheck = false;
    row.clef.className = "kc-hint";
    const heard = document.createElement("div");
    heard.className = "kc-segmented";
    heard.append(row.mute, row.solo);
    const line = document.createElement("div");
    line.className = "kc-setup-row";
    line.append(row.join, row.name, row.clef, row.instrument, row.transposition, heard, row.up, row.down, row.remove);
    row.root.append(row.group, line);

    row.join.addEventListener("click", () =>
      change({ kind: "JoinStaff", value: { staff: index, joined: staves[index].joined === "Apart" } }),
    );
    row.style.addEventListener("change", () =>
      change({ kind: "SetGroupStyle", value: { staff: index, style: row.style.value as StaffJoin } }),
    );
    row.transposition.addEventListener("change", () =>
      change({
        kind: "SetTransposition",
        value: { staff: index, semitones: Number(row.transposition.value) },
      }),
    );
    row.instrument.addEventListener("change", () => {
      const drums = row.instrument.value === DRUMS;
      const program = drums ? 0 : Number(row.instrument.value);
      const { id } = staves[index];
      enqueue(async () => {
        const staff = staves.find((s) => s.id === id);
        if (!staff) return;
        update(await applyCommand({ action: "SetInstrument", staff_index: staff.staff_index, program, drums }));
        await refresh();
      });
    });
    for (const [btn, toggle] of [[row.mute, toggleMute], [row.solo, toggleSolo]] as const) {
      btn.addEventListener("click", () => {
        const { id } = staves[index];
        enqueue(async () => {
          const staff = staves.find((s) => s.id === id);
          if (!staff) return;
          await toggle(staff.staff_index);
          await refresh();
        });
      });
    }
    row.name.addEventListener("change", () => commitName(index));
    row.up.addEventListener("click", () => move(index, true));
    row.down.addEventListener("click", () => move(index, false));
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
      if (!e.repeat) move(index, e.key === "ArrowUp");
    });
    return row;
  }

  function light(shown: MixerStaff[]): void {
    silenced = shown.some((s) => s.muted || s.solo);
    for (const el of [menuButton, menuItem]) el.classList.toggle("lit", silenced);
    menuButton.title = silenced ? `${menuTitle}: a staff is on mute or solo` : menuTitle;
  }

  function show(setup: ScoreSetup): void {
    light(setup.staves);
    if (families === null) return; // never opened, so there is nothing to fill in
    staves = setup.staves;
    fill(title, setup.title);
    fill(composer, setup.composer);
    fill(lyricist, setup.lyricist);
    fill(comments, setup.comments);
    while (rows.length > staves.length) {
      const row = rows.pop()!;
      filled.delete(row.name);
      row.root.remove();
    }
    while (rows.length < staves.length) {
      const row = createRow(rows.length);
      rows.push(row);
      list.append(row.root);
    }
    staves.forEach((staff, i) => {
      const row = rows[i];
      const label = staff.name || `Staff ${i + 1}`;
      const joined = staff.joined !== "Apart";
      const below = staves[i + 1]?.joined ?? "Apart";
      const leads = !joined && below !== "Apart";
      fill(row.name, staff.name);
      row.clef.textContent = staff.clef;
      row.instrument.value = staff.drums ? DRUMS : String(staff.program);
      setValue(row.transposition, String(staff.transposition), () => transpositionLabel(staff.transposition));
      row.mute.setAttribute("aria-pressed", String(staff.muted));
      row.solo.setAttribute("aria-pressed", String(staff.solo));
      row.group.hidden = !leads;
      if (leads) row.style.value = below;
      row.root.classList.toggle("current", i === setup.current);
      row.root.classList.toggle("grouped", joined || leads);
      row.root.classList.toggle("joined", joined);
      row.root.setAttribute("aria-label", label);
      row.name.setAttribute("aria-label", `Name of staff ${i + 1}`);
      row.instrument.setAttribute("aria-label", `Instrument of ${label}`);
      row.transposition.setAttribute("aria-label", `Transposition of ${label}`);
      row.transposition.title = "How far from the written notes this staff sounds";
      row.join.setAttribute("aria-pressed", String(joined));
      const buttons = [
        [row.join, `${joined ? "Separate" : "Group"} ${label} ${joined ? "from" : "with"} the staff above`, i === 0],
        [row.up, `Move ${label} up`, i === 0],
        [row.down, `Move ${label} down`, i === staves.length - 1],
        [row.remove, `Remove ${label}`, staves.length === 1],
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
  lyricist.addEventListener("change", commitLyricist);
  comments.addEventListener("change", commitComments);
  byId("setup-add").addEventListener("submit", (e) => {
    e.preventDefault();
    commitAll();
    const added: SetupChange =
      kind.value === PIANO ? { kind: "AddPiano" } : { kind: "AddStaff", value: kind.value as ClefType };
    change(added, (setup) => {
      const { root, name } = rows[setup.current];
      root.scrollIntoView({ block: "nearest" });
      name.select();
    });
  });
  byId("setup-done").addEventListener("click", () => dialog.close());

  dialog.addEventListener("close", () => {
    commitAll(); // closing never loses what was typed
    host.focusScore();
  });
  dialog.addEventListener("pointerdown", (e) => {
    if (e.target !== dialog) return;
    const { left, right, top, bottom } = dialog.getBoundingClientRect();
    const inside = e.clientX >= left && e.clientX < right && e.clientY >= top && e.clientY < bottom;
    if (!inside) {
      e.preventDefault();
      dialog.close();
    }
  });
  dialog.addEventListener("keydown", (e) => {
    const key = e.key.toLowerCase();
    const command = e.ctrlKey || e.metaKey;
    if (command && (key === "i" || key === "m")) {
      e.preventDefault();
      if (!e.repeat) dialog.close();
      return;
    }
    if (e.target instanceof HTMLTextAreaElement) return;
    if (e.target instanceof HTMLInputElement) {
      if (e.key === "Enter") {
        e.preventDefault();
        dialog.close();
      }
      return; // Ctrl+Z undoes typing there
    }
    if (command && (key === "z" || key === "y")) {
      e.preventDefault();
      const action = key === "y" || e.shiftKey ? "Redo" : "Undo";
      enqueue(async () => {
        update(await applyCommand({ action }));
        await refresh();
      });
    }
  });

  return {
    open(at) {
      if (dialog.open) return;
      filled.clear();
      dialog.showModal();
      enqueue(async () => {
        families ??= await getInstruments();
        const setup = await getScoreSetup();
        show(setup);
        if (!dialog.open) return;
        const row = rows[setup.current];
        row?.root.scrollIntoView({ block: "nearest" });
        if (at === "sound" && row) row.instrument.focus();
        else title.select();
      });
    },
    toggleCurrent(which, staffIndex) {
      enqueue(async () => {
        const shown = await (which === "mute" ? toggleMute() : toggleSolo());
        light(shown);
        if (dialog.open) await refresh();
        const staff = shown.filter((s) => s.staff_index <= staffIndex).pop();
        if (!staff) return;
        const on = which === "mute" ? staff.muted : staff.solo;
        const label = which === "mute" ? "Mute" : "Solo";
        host.toast(`${label} ${on ? "on" : "off"}: ${staff.name}`);
      });
    },
    // Also the key that has just closed it
    owns: (target) => dialog.open || (target instanceof Node && dialog.contains(target)),
    sync() {
      if (!updating && (dialog.open || silenced)) enqueue(refresh);
    },
  };
}
