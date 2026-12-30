import { applyCommand } from "./bridge";
import type { ScorePage } from "./page";
import type { EditorCommand, EditorFrame } from "./types";

/** Clicking and dragging on the score. Rust decides which notes that means. */

interface PointerHost {
  canvas: HTMLCanvasElement;
  /** The scrolling area around the canvas. */
  stage: HTMLElement;
  page: ScorePage;
  /** Runs before anything else reaches the score. */
  ready(): Promise<void>;
  /** Whether a name is there, on which a click leaves the cursor where it is. */
  onName(clientX: number, clientY: number): boolean;
  /** Whether a word of the lyrics is at this place on the page. */
  onWord(x: number, y: number): boolean;
  update(frame: EditorFrame): void;
  toast(message: string): void;
}

/** Less than this is a click by an unsteady hand. */
const DRAG_DISTANCE = 4;
/** Dragging this close to the edge of the stage scrolls it. */
const SCROLL_ZONE = 48;
const MAX_SCROLL_STEP = 18;

interface Press {
  id: number;
  /** Where it began, in scene coordinates, which stay put while the stage scrolls. */
  x: number;
  y: number;
  /** The same, not rounded. */
  start: { x: number; y: number };
  extend: boolean;
  dragging: boolean;
  /** Last position in the window. */
  clientX: number;
  clientY: number;
}

export interface ScorePointer {
  /** Whether a button is held down on the score. */
  active(): boolean;
  /** Starts typing the lyrics of the word or note at this place in the window. */
  editLyrics(clientX: number, clientY: number): void;
  /** Selects the note at this place in the window, unless it is selected already. */
  highlight(clientX: number, clientY: number): Promise<void>;
}

export function createScorePointer(host: PointerHost): ScorePointer {
  const { canvas, stage, page } = host;
  let press: Press | null = null;
  /** Only the newest command matters while one is on its way. */
  let next: EditorCommand | null = null;
  let sending = false;

  async function send(cmd: EditorCommand): Promise<void> {
    next = cmd;
    if (sending) return;
    sending = true;
    try {
      await host.ready();
      while (next) {
        const current: EditorCommand = next;
        next = null;
        host.update(await applyCommand(current));
      }
    } catch (err) {
      host.toast(String(err));
    } finally {
      sending = false;
    }
  }

  function scenePoint(clientX: number, clientY: number): { x: number; y: number } {
    const { x, y } = page.toScene(clientX, clientY);
    return { x: Math.round(x), y: Math.round(y) };
  }

  function drag(p: Press): void {
    const { x, y } = scenePoint(p.clientX, p.clientY);
    void send(
      p.extend
        ? { action: "PointAt", x, y, extend: true }
        : { action: "SelectArea", x1: p.x, y1: p.y, x2: x, y2: y },
    );
  }

  /** How far to scroll for a pointer at `at`, between the edges of the stage. */
  function scrollStep(at: number, start: number, end: number): number {
    const over = at < start + SCROLL_ZONE ? at - start - SCROLL_ZONE : Math.max(0, at - end + SCROLL_ZONE);
    return Math.max(-1, Math.min(1, over / SCROLL_ZONE)) * MAX_SCROLL_STEP;
  }

  function scrollWhileDragging(p: Press): void {
    if (press !== p) return;
    const view = stage.getBoundingClientRect();
    const { scrollLeft, scrollTop } = stage;
    stage.scrollBy(
      scrollStep(p.clientX, view.left, view.right),
      scrollStep(p.clientY, view.top, view.bottom),
    );
    if (stage.scrollLeft !== scrollLeft || stage.scrollTop !== scrollTop) drag(p);
    requestAnimationFrame(() => scrollWhileDragging(p));
  }

  canvas.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || press) return;
    const { x, y } = scenePoint(e.clientX, e.clientY);
    press = {
      id: e.pointerId,
      x,
      y,
      start: page.toScene(e.clientX, e.clientY),
      extend: e.shiftKey,
      dragging: false,
      clientX: e.clientX,
      clientY: e.clientY,
    };
    canvas.setPointerCapture(e.pointerId);
    if (!e.shiftKey && host.onName(e.clientX, e.clientY)) return;
    void send({ action: "PointAt", x, y, extend: e.shiftKey });
  });

  // Sent like the clicks before it, so that none of them arrives later and ends the typing.
  canvas.addEventListener("dblclick", (e) => {
    if (e.button !== 0 || e.shiftKey || host.onName(e.clientX, e.clientY)) return;
    const { x, y } = scenePoint(e.clientX, e.clientY);
    void send({ action: "EditLyricAt", x, y, or_note: false });
  });

  canvas.addEventListener("pointermove", (e) => {
    const { x, y } = scenePoint(e.clientX, e.clientY);
    const onText = e.buttons === 0 && (host.onName(e.clientX, e.clientY) || host.onWord(x, y));
    canvas.style.cursor = onText ? "text" : "";
    if (!press || e.pointerId !== press.id) return;
    press.clientX = e.clientX;
    press.clientY = e.clientY;
    if (!press.dragging) {
      const at = page.toScene(e.clientX, e.clientY);
      const moved = Math.hypot(at.x - press.start.x, at.y - press.start.y) * page.zoom();
      if (moved < DRAG_DISTANCE) return;
      press.dragging = true;
      scrollWhileDragging(press);
    }
    drag(press);
  });

  for (const type of ["pointerup", "pointercancel"] as const) {
    canvas.addEventListener(type, (e) => {
      if (e.pointerId === press?.id) press = null;
    });
  }

  return {
    active: () => press !== null,
    editLyrics: (clientX, clientY) => {
      void send({ action: "EditLyricAt", ...scenePoint(clientX, clientY), or_note: true });
    },
    highlight: async (clientX, clientY) => {
      try {
        await host.ready();
        host.update(await applyCommand({ action: "HighlightAt", ...scenePoint(clientX, clientY) }));
      } catch (err) {
        host.toast(String(err));
      }
    },
  };
}
