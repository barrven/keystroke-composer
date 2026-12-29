/**
 * The color themes and which one is in use. The colors are in two places: `[data-theme]` in
 * src/design-system.css for the window, and `PALETTES` in src/canvas.ts for the score.
 */

const THEMES = {
  light: { name: "Light", dark: false },
  sage: { name: "Sage", dark: false },
  classic: { name: "Classic", dark: false },
  dark: { name: "Dark", dark: true },
  nordic: { name: "Nordic", dark: true },
  synthwave: { name: "Synthwave", dark: true },
} as const;

export type Theme = keyof typeof THEMES;
/** `system` is Light or Dark, whichever the computer is set to. */
export type ThemeChoice = Theme | "system";

const CHOICE_KEY = "kc.theme";
const LAST_LIGHT_KEY = "kc.theme.light";
const LAST_DARK_KEY = "kc.theme.dark";

export interface ThemeControl {
  /** The theme that shows, never `system`. */
  current(): Theme;
  choice(): ThemeChoice;
  choose(next: ThemeChoice): void;
}

function isTheme(value: string | null): value is Theme {
  return value !== null && Object.keys(THEMES).includes(value);
}

function loadChoice(): ThemeChoice {
  const saved = localStorage.getItem(CHOICE_KEY);
  return saved === "system" || isTheme(saved) ? saved : "dark";
}

/** Runs the button in the title bar and the list in the settings panel. */
export function createThemes(host: { changed(): void; focusScore(): void }): ThemeControl {
  const button = document.getElementById("btn-theme") as HTMLButtonElement;
  const sun = document.getElementById("icon-sun")!;
  const moon = document.getElementById("icon-moon")!;
  const list = document.getElementById("setting-theme") as HTMLSelectElement;
  const systemDark = window.matchMedia("(prefers-color-scheme: dark)");

  let choice = loadChoice();

  function current(): Theme {
    if (choice !== "system") return choice;
    return systemDark.matches ? "dark" : "light";
  }

  /** Where the button leads: the last theme used of the other brightness. */
  function opposite(): Theme {
    const dark = !THEMES[current()].dark;
    const last = localStorage.getItem(dark ? LAST_DARK_KEY : LAST_LIGHT_KEY);
    if (isTheme(last) && THEMES[last].dark === dark) return last;
    return dark ? "dark" : "light";
  }

  function show(): void {
    const theme = current();
    const { dark } = THEMES[theme];
    document.documentElement.dataset.theme = theme;
    sun.classList.toggle("hidden", !dark);
    moon.classList.toggle("hidden", dark);
    const label = `Switch to the ${THEMES[opposite()].name} theme`;
    button.title = label;
    button.setAttribute("aria-label", label);
    list.value = choice;
    host.changed();
  }

  function choose(next: ThemeChoice): void {
    choice = next;
    localStorage.setItem(CHOICE_KEY, next);
    if (next !== "system") {
      localStorage.setItem(THEMES[next].dark ? LAST_DARK_KEY : LAST_LIGHT_KEY, next);
    }
    show();
  }

  button.addEventListener("click", () => {
    choose(opposite());
    host.focusScore();
  });
  list.addEventListener("change", () => choose(list.value as ThemeChoice));
  systemDark.addEventListener("change", () => {
    if (choice === "system") show();
  });

  // Also remembers a theme saved before there were several of each brightness.
  choose(choice);
  return { current, choice: () => choice, choose };
}
