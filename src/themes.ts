/**
 * The color themes and which one is in use. The colors are in two places: `[data-theme]` in
 * src/design-system.css for the window, and `PALETTES` in src/canvas.ts for the score.
 */

const THEMES = ["light", "sage", "classic", "dark", "nordic", "synthwave"] as const;

export type Theme = (typeof THEMES)[number];
/** `system` is Light or Dark, whichever the computer is set to. */
export type ThemeChoice = Theme | "system";

const CHOICE_KEY = "kc.theme";

export interface ThemeControl {
  /** The theme that shows, never `system`. */
  current(): Theme;
  choice(): ThemeChoice;
  choose(next: ThemeChoice): void;
}

function loadChoice(): ThemeChoice {
  const saved = localStorage.getItem(CHOICE_KEY);
  if (saved === "system") return saved;
  return THEMES.find((theme) => theme === saved) ?? "dark";
}

/** Also runs the list in the settings panel. The menus are in src/menu-bar.ts. */
export function createThemes(host: { changed(): void }): ThemeControl {
  const list = document.getElementById("setting-theme") as HTMLSelectElement;
  const systemDark = window.matchMedia("(prefers-color-scheme: dark)");

  let choice = loadChoice();

  function current(): Theme {
    if (choice !== "system") return choice;
    return systemDark.matches ? "dark" : "light";
  }

  function show(): void {
    document.documentElement.dataset.theme = current();
    list.value = choice;
    host.changed();
  }

  function choose(next: ThemeChoice): void {
    choice = next;
    localStorage.setItem(CHOICE_KEY, next);
    show();
  }

  list.addEventListener("change", () => choose(list.value as ThemeChoice));
  systemDark.addEventListener("change", () => {
    if (choice === "system") show();
  });

  show();
  return { current, choice: () => choice, choose };
}
