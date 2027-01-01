/** How large the score is shown: Ctrl with the mouse wheel, a pinch on a touchpad, or the keyboard. */

const ZOOM_KEYS = { strip: "kc.zoom", pages: "kc.pageZoom" };
const STEPS = [0.25, 0.33, 0.5, 0.67, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4];
const MIN = STEPS[0];
const MAX = STEPS[STEPS.length - 1];

/** A notch of a mouse wheel moves at least this far, a touchpad less at a time. */
const NOTCH = 30;
/** Pixels that a line counts for, in browsers that report the wheel in lines. */
const LINE = 33;

export type ZoomChange = "in" | "out" | "reset";

/** One long line of music, or pages. Each keeps its own level. */
export type ViewKind = keyof typeof ZOOM_KEYS;

interface ZoomHost {
  stage: HTMLElement;
  /** The level has changed. */
  changed(): void;
}

export interface Zoom {
  /** 1 is the normal size. */
  level(): number;
  /** The place in the window to keep still: the mouse, or null after a change by keyboard. */
  anchor(): { x: number; y: number } | null;
  change(to: ZoomChange): void;
  /** Goes to the level of a view. Returns whether that view has had one before. */
  use(view: ViewKind): boolean;
  /** Sets the level without telling the user. */
  start(level: number): void;
}

function loadLevel(view: ViewKind): number | null {
  const saved = Number(localStorage.getItem(ZOOM_KEYS[view]));
  return saved >= MIN && saved <= MAX ? saved : null;
}

export function createZoom(host: ZoomHost, initialView: ViewKind): Zoom {
  let view = initialView;
  let level = loadLevel(view) ?? 1;
  let anchor: { x: number; y: number } | null = null;

  function set(next: number, at: { x: number; y: number } | null): void {
    anchor = at;
    level = Math.max(MIN, Math.min(MAX, next));
    localStorage.setItem(ZOOM_KEYS[view], String(level));
    host.changed();
  }

  function step(to: "in" | "out"): number {
    const next =
      to === "in" ? STEPS.find((s) => s > level) : STEPS.filter((s) => s < level).pop();
    return next ?? level;
  }

  // Not passive, because the browser would zoom the whole app.
  host.stage.addEventListener(
    "wheel",
    (e) => {
      // Touchpads report a pinch as the wheel with Ctrl.
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const delta = e.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? e.deltaY : e.deltaY * LINE;
      if (delta === 0) return;
      const next =
        Math.abs(delta) < NOTCH ? level * Math.exp(-delta / 100) : step(delta < 0 ? "in" : "out");
      set(next, { x: e.clientX, y: e.clientY });
    },
    { passive: false },
  );

  return {
    level: () => level,
    anchor: () => anchor,
    change: (to) => set(to === "reset" ? 1 : step(to), null),
    use: (next) => {
      view = next;
      const saved = loadLevel(view);
      level = saved ?? 1;
      anchor = null;
      return saved !== null;
    },
    start: (next) => {
      level = Math.max(MIN, Math.min(MAX, next));
      localStorage.setItem(ZOOM_KEYS[view], String(level));
    },
  };
}
