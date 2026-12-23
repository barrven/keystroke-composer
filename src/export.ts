import type { ExportFormat } from "./types";

/** The panel that offers the formats a score can be exported to. */

interface ExportHost {
  pdf(): void;
  score(format: ExportFormat): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface ExportPanel {
  toggle(): void;
  /** Whether a key pressed on `target` belongs to the panel. */
  owns(target: EventTarget | null): boolean;
}

export function createExportPanel(host: ExportHost): ExportPanel {
  const panel = document.getElementById("panel-export")!;
  const button = document.getElementById("btn-export")!;
  const choices = Array.from(panel.querySelectorAll<HTMLButtonElement>("[data-export]"));

  for (const choice of choices) {
    choice.addEventListener("click", () => {
      panel.hidePopover();
      const format = choice.dataset.export!;
      if (format === "pdf") host.pdf();
      else host.score(format as ExportFormat);
    });
  }

  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    const anchor = button.getBoundingClientRect();
    // The button is hidden in narrow windows, where Ctrl+E still opens the panel.
    const right = anchor.width > 0 ? window.innerWidth - anchor.right : 8;
    panel.style.right = `${right}px`;
    panel.style.top = `${document.querySelector(".kc-toolbar")!.getBoundingClientRect().bottom + 2}px`;
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "closed" && !document.querySelector(":popover-open")) {
      host.focusScore();
    }
  });
  panel.addEventListener("keydown", (e) => {
    if (e.key === "F5") e.preventDefault(); // would reload the page
    if (e.ctrlKey || e.metaKey) {
      if (e.key.toLowerCase() === "e") {
        e.preventDefault();
        panel.hidePopover();
      }
      return;
    }
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step !== 0) {
      e.preventDefault();
      const at = choices.indexOf(document.activeElement as HTMLButtonElement);
      choices[(at + step + choices.length) % choices.length].focus();
      return;
    }
    const picked = choices.find((c) => c.dataset.key === e.key.toLowerCase());
    if (picked && !e.repeat) {
      e.preventDefault();
      picked.click();
    }
  });

  return {
    toggle: () => {
      panel.togglePopover();
    },
    owns: (target) => target instanceof Node && panel.contains(target),
  };
}
