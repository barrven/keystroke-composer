import type { ExportFormat } from "./types";

/** The panel that offers the formats a score can be exported to, part of the File menu. */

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
  const menu = document.getElementById("menu-file")!;
  const menuItem = document.getElementById("menu-export")!;
  const menuButton = document.getElementById("btn-file")!;
  const choices = Array.from(panel.querySelectorAll<HTMLButtonElement>("[data-export]"));

  for (const choice of choices) {
    choice.addEventListener("click", () => {
      panel.hidePopover();
      menu.hidePopover();
      const format = choice.dataset.export!;
      if (format === "pdf") host.pdf();
      else host.score(format as ExportFormat);
    });
  }

  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    // Beside its item in the File menu, or in the menu's place when Ctrl+E opens it.
    const inMenu = menu.matches(":popover-open");
    const anchor = (inMenu ? menu : menuButton).getBoundingClientRect();
    panel.style.left = `${inMenu ? anchor.right + 4 : anchor.left}px`;
    panel.style.top = `${inMenu ? menuItem.getBoundingClientRect().top : anchor.bottom + 4}px`;
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState !== "closed") return;
    // The browser doesn't return the focus when a panel closes inside an open menu.
    if (menu.matches(":popover-open")) menuItem.focus();
    else if (!document.querySelector(":popover-open")) host.focusScore();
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
    if (e.key === "ArrowLeft" && menu.matches(":popover-open")) {
      e.preventDefault();
      panel.hidePopover();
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
