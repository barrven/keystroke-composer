import { getParts, isTauriRuntime, printLayout } from "./bridge";
import type { PageSetup, PaperSize, PrintOptions } from "./types";

/** The panel that sets what to print and how large, for printing and for PDF export. */

const PAPER_KEY = "kc.paper";
const STAFF_KEY = "kc.staffSize";
const COMMON_STAFF_MM = 7;
const STAFF_SIZES: { mm: number; note?: string }[] = [
  { mm: 4 },
  { mm: 5, note: "small" },
  { mm: 5.5 },
  { mm: 6 },
  { mm: 6.5 },
  { mm: COMMON_STAFF_MM, note: "normal" },
  { mm: 7.5 },
  { mm: 8 },
  { mm: 9, note: "large" },
  { mm: 10 },
  { mm: 12 },
];

export type PrintTarget = "print" | "pdf";

interface PrintHost {
  /** Paper or staff size has changed, which the page view uses too. */
  changed(): void;
  print(options: PrintOptions): void;
  pdf(options: PrintOptions): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface PrintPanel {
  /** Opens the panel with the button for `target` ready to press, or closes it. */
  toggle(target: PrintTarget): void;
  /** Whether a key pressed on `target` belongs to the panel. */
  owns(target: EventTarget | null): boolean;
}

function loadPaper(): PaperSize {
  const saved = localStorage.getItem(PAPER_KEY);
  if (saved === "Letter" || saved === "A4") return saved;
  return /-(US|CA|MX)$/i.test(navigator.language) ? "Letter" : "A4";
}

function loadStaffSize(): number {
  const saved = Number(localStorage.getItem(STAFF_KEY));
  return STAFF_SIZES.some(({ mm }) => mm === saved) ? saved : COMMON_STAFF_MM;
}

/** Paper and staff size as last chosen in the panel. */
export function loadPageSetup(): PageSetup {
  return { paper: loadPaper(), staff_mm: loadStaffSize() };
}

export function createPrintPanel(host: PrintHost): PrintPanel {
  const byId = (id: string) => document.getElementById(id)!;
  const panel = byId("panel-print") as HTMLFormElement;
  const menuButton = byId("btn-file");
  const part = byId("print-part") as HTMLSelectElement;
  const staff = byId("print-staff") as HTMLSelectElement;
  const paper = byId("print-paper") as HTMLSelectElement;
  const summary = byId("print-summary");
  /** Counts the summaries asked for, so that a slow one can't replace a newer one. */
  let asked = 0;
  /** Whether the part was chosen here, because others are hidden on the page. */
  let follows = false;

  staff.replaceChildren(
    ...STAFF_SIZES.map(({ mm, note }) => new Option(`${mm} mm${note ? ` (${note})` : ""}`, String(mm))),
  );
  staff.value = String(loadStaffSize());
  paper.value = loadPaper();

  function options(): PrintOptions {
    return {
      paper: paper.value as PaperSize,
      staff_mm: Number(staff.value),
      staves: JSON.parse(part.value) as number[],
    };
  }

  /**
   * Lists the parts. With some of them hidden on the page, starts with what shows, and otherwise
   * keeps the chosen one if the score still has it.
   */
  async function open(target: PrintTarget): Promise<void> {
    const parts = await getParts();
    const shown = parts.filter((p) => p.shown);
    const hides = shown.length < parts.length;
    const chosen = follows ? undefined : part.selectedOptions[0]?.text;
    follows = hides;
    part.replaceChildren(
      new Option("Full score", "[]"),
      ...(hides && shown.length > 1 ? [new Option("Parts on the page", JSON.stringify(shown.flatMap((p) => p.staves)))] : []),
      // A score with one part has nothing to choose.
      ...(parts.length > 1 ? parts : []).map((p) => new Option(p.name, JSON.stringify(p.staves))),
    );
    const wanted = JSON.stringify(shown.flatMap((p) => p.staves));
    const starts = (o: HTMLOptionElement) => (hides ? o.value === wanted : o.text === chosen);
    part.selectedIndex = Math.max(0, [...part.options].findIndex(starts));
    for (const button of panel.querySelectorAll<HTMLButtonElement>("[data-print]")) {
      button.classList.toggle("primary", button.dataset.print === target);
    }
    panel.showPopover();
    panel.querySelector<HTMLButtonElement>(`[data-print=${target}]`)!.focus();
    void summarize();
  }

  /** Says how many pages it will be, since nothing else shows the effect of the staff size. */
  async function summarize(): Promise<void> {
    if (!isTauriRuntime()) return;
    const request = ++asked;
    const wanted = options();
    let text: string;
    try {
      const { layout } = await printLayout(wanted);
      const count = layout.pages.length;
      text = count === 1 ? "1 page" : `${count} pages`;
      if (layout.staff_mm < wanted.staff_mm - 0.05) {
        text += `. Staves will be ${layout.staff_mm.toFixed(1)} mm, to fit them all on a page.`;
      }
    } catch (err) {
      text = String(err);
    }
    if (request === asked) summary.textContent = text;
  }

  panel.addEventListener("change", () => {
    localStorage.setItem(PAPER_KEY, paper.value);
    localStorage.setItem(STAFF_KEY, staff.value);
    void summarize();
    host.changed();
  });
  panel.addEventListener("submit", (e) => {
    e.preventDefault();
    const target = (e.submitter as HTMLElement | null)?.dataset.print as PrintTarget;
    const chosen = options();
    panel.hidePopover();
    host[target](chosen);
  });
  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    const anchor = menuButton.getBoundingClientRect();
    panel.style.left = `${anchor.left}px`;
    panel.style.top = `${anchor.bottom + 4}px`;
    summary.textContent = "\u00a0"; // keeps the panel's height
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "closed" && !document.querySelector(":popover-open")) {
      host.focusScore();
    }
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key === "F5") e.preventDefault(); // would reload the page
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "p") {
      e.preventDefault(); // the browser would print the page as it is
      if (!e.repeat) panel.hidePopover();
    }
  });

  return {
    toggle: (target) => {
      if (panel.matches(":popover-open")) panel.hidePopover();
      else open(target).catch((err) => host.toast(String(err)));
    },
    owns: (target) => target instanceof Node && panel.contains(target),
  };
}
