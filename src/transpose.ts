import { applyCommand } from "./bridge";
import type { EditorFrame, Interval } from "./types";

/** The dialog that asks how far to move the selected notes, and which way. */

interface TransposeHost {
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface TransposeDialog {
  /** Opens it, or says that nothing is selected. */
  open(hasSelection: boolean): void;
  /** Whether a key pressed on `target` belongs to the dialog. */
  owns(target: EventTarget | null): boolean;
}

type Unit = "semitones" | "steps" | "octaves";

const MAX: Record<Unit, number> = { semitones: 36, steps: 21, octaves: 3 };

const INTERVALS = [
  "unison",
  "half step",
  "whole step",
  "minor third",
  "major third",
  "perfect fourth",
  "tritone",
  "perfect fifth",
  "minor sixth",
  "major sixth",
  "minor seventh",
  "major seventh",
];
const STEPS = ["unison", "second", "third", "fourth", "fifth", "sixth", "seventh"];

function octaves(count: number): string {
  return count === 1 ? "an octave" : `${count} octaves`;
}

function describe(amount: number, unit: Unit): string {
  if (unit === "octaves") return "Every note keeps its name.";
  const names = unit === "steps" ? STEPS : INTERVALS;
  const whole = Math.floor(amount / names.length);
  const rest = amount % names.length;
  const parts = [whole > 0 ? octaves(whole) : "", rest > 0 ? `a ${names[rest]}` : ""];
  const distance = parts.filter(Boolean).join(" and ");
  return unit === "steps"
    ? `By ${distance}, along the notes of the key.`
    : `By exactly ${distance}. The key signature stays.`;
}

export function createTransposeDialog(host: TransposeHost): TransposeDialog {
  const byId = (id: string) => document.getElementById(id)!;
  const dialog = byId("dialog-transpose") as HTMLDialogElement;
  const form = byId("transpose-form") as HTMLFormElement;
  const amount = byId("transpose-amount") as HTMLInputElement;
  const unit = byId("transpose-unit") as HTMLSelectElement;
  const hint = byId("transpose-hint");

  function refresh(): void {
    const kind = unit.value as Unit;
    amount.max = String(MAX[kind]);
    hint.textContent = amount.validity.valid
      ? describe(amount.valueAsNumber, kind)
      : `Type a whole number from 1 to ${MAX[kind]}.`;
  }

  async function apply(): Promise<void> {
    const down = new FormData(form).get("direction") === "down";
    const count = amount.valueAsNumber * (down ? -1 : 1);
    const by: Interval =
      unit.value === "semitones"
        ? { Semitones: count }
        : { Steps: unit.value === "octaves" ? count * 7 : count };
    try {
      host.update(await applyCommand({ action: "Transpose", by }));
    } catch (err) {
      host.toast(String(err));
    }
  }

  form.addEventListener("input", refresh);
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    dialog.close();
    void apply();
  });
  byId("transpose-cancel").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => host.focusScore());
  dialog.addEventListener("keydown", (e) => {
    if (e.key === "F5") e.preventDefault(); // would reload the page
  });

  return {
    open: (hasSelection) => {
      if (!hasSelection) {
        host.toast("Select the notes to transpose first");
        return;
      }
      if (dialog.open) return;
      dialog.showModal();
      refresh();
      amount.select();
    },
    owns: (target) => target instanceof Node && dialog.contains(target),
  };
}
