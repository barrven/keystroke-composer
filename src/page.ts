import type { LayoutScene } from "./types";

/**
 * Where the page is in the window, and how large. Everything that turns a place on the page (scene
 * coordinates, as Rust uses them) into a place in the window, or back, goes through here.
 */

interface Point {
  x: number;
  y: number;
}

/** The part of the page that the canvas covers, in CSS pixels from the corner of the page. */
export interface PageView {
  zoom: number;
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface ScorePage {
  /** Pixels per unit of the scene. */
  zoom(): number;
  /** The zoom level the user has chosen, which the page is shown at now. */
  level(): number;
  toScene(clientX: number, clientY: number): Point;
  toWindow(x: number, y: number): Point;
  /** Gives the page the size of the scene. */
  fit(scene: LayoutScene): void;
  /** Changes the size, keeping what is at `anchor` in the window there. */
  zoomTo(level: number, scene: LayoutScene, anchor: Point): void;
  /** Moves the canvas to the part of the page that shows. It must be drawn right after. */
  place(): PageView;
  /** Whether the canvas still covers what shows, with some room to scroll. */
  covered(): boolean;
}

/** How far the canvas goes on past each side of the stage, as a part of the stage's size. */
const OVERSCAN = 0.5;

export function createScorePage(
  stage: HTMLElement,
  canvas: HTMLCanvasElement,
  initialLevel: number,
): ScorePage {
  const paper = canvas.parentElement!;
  let level = initialLevel;
  /** The level together with the scale of the scene. */
  let zoom = level;
  let placed: PageView | null = null;
  const sheets: HTMLElement[] = [];
  paper.style.setProperty("--kc-zoom", String(zoom));

  /** The corner of the page in the window, inside its border. */
  function corner(): Point {
    const box = paper.getBoundingClientRect();
    return { x: box.left + paper.clientLeft, y: box.top + paper.clientTop };
  }

  function toScene(clientX: number, clientY: number): Point {
    const { x, y } = corner();
    return { x: (clientX - x) / zoom, y: (clientY - y) / zoom };
  }

  function toWindow(x: number, y: number): Point {
    const at = corner();
    return { x: at.x + x * zoom, y: at.y + y * zoom };
  }

  function fit(scene: LayoutScene): void {
    zoom = level * scene.scale;
    paper.style.setProperty("--kc-zoom", String(zoom));
    paper.classList.toggle("pages", scene.pages.length > 0);
    showSheets(scene);
    const border = 2 * paper.clientLeft;
    paper.style.width = `${Math.round(scene.width * zoom) + border}px`;
    paper.style.height = `${Math.round(scene.height * zoom) + border}px`;
  }

  /** In page view, the sheets of paper are behind the canvas, which is clear then. */
  function showSheets({ pages }: LayoutScene): void {
    while (sheets.length > pages.length) sheets.pop()!.remove();
    while (sheets.length < pages.length) {
      const sheet = document.createElement("div");
      sheet.className = "kc-sheet";
      paper.insertBefore(sheet, canvas);
      sheets.push(sheet);
    }
    pages.forEach(({ x, y, width, height }, i) => {
      const { style } = sheets[i];
      style.left = `${Math.round(x * zoom)}px`;
      style.top = `${Math.round(y * zoom)}px`;
      style.width = `${Math.round(width * zoom)}px`;
      style.height = `${Math.round(height * zoom)}px`;
    });
  }

  /** What shows of the page, going on past each side by `overscan`, in CSS pixels. */
  function visible(overscan: number): { left: number; top: number; right: number; bottom: number } {
    const view = stage.getBoundingClientRect();
    const { x, y } = corner();
    const sideways = view.width * overscan;
    const upright = view.height * overscan;
    const clamp = (at: number, end: number) => Math.max(0, Math.min(end, at));
    return {
      left: clamp(view.left - x - sideways, paper.clientWidth),
      top: clamp(view.top - y - upright, paper.clientHeight),
      right: clamp(view.right - x + sideways, paper.clientWidth),
      bottom: clamp(view.bottom - y + upright, paper.clientHeight),
    };
  }

  function place(): PageView {
    const { left, top, right, bottom } = visible(OVERSCAN);
    // On whole pixels of the screen, or the browser would blur the canvas.
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    const down = (at: number) => Math.floor(at * dpr) / dpr;
    const up = (at: number) => Math.ceil(at * dpr) / dpr;
    placed = {
      zoom,
      left: down(left),
      top: down(top),
      width: up(right) - down(left),
      height: up(bottom) - down(top),
    };
    canvas.style.left = `${placed.left}px`;
    canvas.style.top = `${placed.top}px`;
    return placed;
  }

  return {
    zoom: () => zoom,
    level: () => level,
    toScene,
    toWindow,
    fit,
    zoomTo: (next, scene, anchor) => {
      const held = toScene(anchor.x, anchor.y);
      level = next;
      fit(scene);
      const now = toWindow(held.x, held.y);
      stage.scrollBy({ left: now.x - anchor.x, top: now.y - anchor.y, behavior: "instant" });
    },
    place,
    covered: () => {
      if (!placed) return false;
      const need = visible(OVERSCAN / 2);
      return (
        need.left >= placed.left &&
        need.top >= placed.top &&
        need.right <= placed.left + placed.width &&
        need.bottom <= placed.top + placed.height
      );
    },
  };
}
