import { applyCommand } from "./bridge";
import type { ScorePage } from "./page";
import type { DrawPrimitive, EditorFrame, LayoutElement, LayoutScene, Movable } from "./types";

/**
 * Adjusting the layout: selecting things on the page with the mouse or `Tab`, and moving them.
 * Rust says what can be moved, where it is and how far it may go (`arrange.rs`). What is selected
 * is only known here.
 */

interface ArrangeHost {
  canvas: HTMLCanvasElement;
  stage: HTMLElement;
  page: ScorePage;
  update(frame: EditorFrame): void;
  toast(message: string): void;
  /** What is selected, or how it shows, has changed. */
  changed(): void;
}

/** What is selected, for the shortcuts at the bottom. */
export interface Arranging {
  /** What to call it, or null when nothing is selected. */
  name: string | null;
  sideways: boolean;
  upright: boolean;
}

export interface Arranger {
  /** What is selected while the layout is adjusted, and null otherwise. */
  state(): Arranging | null;
  set(on: boolean): void;
  /** Takes note of a new frame. */
  show(scene: LayoutScene): void;
  /** Handles a key, and returns whether it was one for this. */
  key(e: KeyboardEvent): boolean;
  /** Whether the mouse is moving something. */
  dragging(): boolean;
  /** What to draw over the page. */
  marks(): DrawPrimitive[];
}

/** Less than this is a click by an unsteady hand. */
const DRAG_DISTANCE = 4;
/** How far from something it can still be picked, in pixels. */
const REACH = 3;
/** Rust counts in tenths of a unit of the scene. */
const PER_UNIT = 10;
/** What an arrow key moves by, and with Shift: a twelfth and half of a staff space. */
const STEP = 10;
const LARGE_STEP = 60;
/** Room around something that `Tab` brings into view. */
const VIEW_MARGIN = 60;

interface Point {
  x: number;
  y: number;
}

interface Press {
  id: number;
  from: Point;
  to: Point;
  /** Where everything that is dragged was, or null when an area is selected. */
  starts: Movable[] | null;
  /** What was selected before the area. */
  before: Set<string>;
  moved: boolean;
  /** Whether the undo step for this drag is made. */
  begun: boolean;
}

const idOf = (element: LayoutElement): string => JSON.stringify(element);

/** A staff takes up all of its line, so selecting an area leaves staves out. */
const isStaff = ({ axis }: Movable): boolean => axis === "Upright";

export function createArranger(host: ArrangeHost): Arranger {
  const { canvas, stage, page } = host;
  let active = false;
  let movables: Movable[] = [];
  let selected = new Set<string>();
  let hovered: string | null = null;
  let press: Press | null = null;
  /** The newest of the moves that wait for the one on its way. */
  let waiting: (() => Promise<EditorFrame>) | null = null;
  let sending = false;

  async function send(move: () => Promise<EditorFrame>): Promise<void> {
    waiting = move;
    if (sending) return;
    sending = true;
    try {
      while (waiting) {
        const next: () => Promise<EditorFrame> = waiting;
        waiting = null;
        host.update(await next());
      }
    } catch (err) {
      host.toast(String(err));
    } finally {
      sending = false;
    }
  }

  /** Each element once, although notes on one beat are in several places. */
  function chosen(): Movable[] {
    const seen = new Set<string>();
    return movables.filter(({ element }) => {
      const id = idOf(element);
      if (!selected.has(id) || seen.has(id)) return false;
      seen.add(id);
      return true;
    });
  }

  function select(ids: Set<string>): void {
    selected = ids;
    host.changed();
  }

  function at(e: PointerEvent): Point {
    return page.toScene(e.clientX, e.clientY);
  }

  /** The smallest thing at a point, as the larger ones have room elsewhere to pick them. */
  function find({ x, y }: Point): Movable | null {
    const reach = REACH / page.zoom();
    const here = movables.filter(
      (m) => x >= m.x - reach && x <= m.x + m.w + reach && y >= m.y - reach && y <= m.y + m.h + reach,
    );
    return here.reduce<Movable | null>((a, b) => (a && a.w * a.h <= b.w * b.h ? a : b), null);
  }

  function inArea({ from, to, before }: Press): Set<string> {
    const [left, right] = [Math.min(from.x, to.x), Math.max(from.x, to.x)];
    const [top, bottom] = [Math.min(from.y, to.y), Math.max(from.y, to.y)];
    const inside = movables.filter(
      (m) => !isStaff(m) && m.x < right && m.x + m.w > left && m.y < bottom && m.y + m.h > top,
    );
    return new Set([...before, ...inside.map((m) => idOf(m.element))]);
  }

  /** Moves what was at `starts` by this much from there. */
  function moveBy(starts: Movable[], dx: number, dy: number, goesOn: () => boolean): void {
    const moves = starts.map((m) => ({ element: m.element, dx: m.dx + Math.round(dx / m.scale), dy: m.dy + Math.round(dy / m.scale) }));
    void send(() => applyCommand({ action: "Arrange", moves, goes_on: goesOn() }));
  }

  function drag(p: Press): void {
    if (!p.starts) {
      select(inArea(p));
      return;
    }
    moveBy(p.starts, (p.to.x - p.from.x) * PER_UNIT, (p.to.y - p.from.y) * PER_UNIT, () => {
      const begun = p.begun;
      p.begun = true;
      return begun;
    });
  }

  /** Listens on the stage, before the canvas gets the events for editing notes. */
  function listen(type: "pointerdown" | "pointermove" | "pointerup" | "pointercancel", run: (e: PointerEvent) => void): void {
    stage.addEventListener(
      type,
      (e) => {
        if (!active || e.target !== canvas) return;
        e.stopPropagation();
        run(e);
      },
      { capture: true },
    );
  }

  listen("pointerdown", (e) => {
    if (e.button !== 0 || press) return;
    canvas.focus({ preventScroll: true });
    canvas.setPointerCapture(e.pointerId);
    const from = at(e);
    const target = find(from);
    const id = target && idOf(target.element);
    const before = e.shiftKey ? new Set(selected) : new Set<string>();
    if (id === null) {
      select(before);
    } else if (e.shiftKey) {
      if (!before.delete(id)) before.add(id);
      select(before);
    } else if (!selected.has(id)) {
      select(new Set([id]));
    }
    const starts = id !== null && selected.has(id) ? chosen() : null;
    // Taking something out of the selection with Shift is only a click.
    if (id !== null && !starts) return;
    press = { id: e.pointerId, from, to: from, starts, before, moved: false, begun: false };
  });

  listen("pointermove", (e) => {
    const here = at(e);
    if (!press) {
      const target = find(here);
      const id = target && idOf(target.element);
      canvas.style.cursor = !target
        ? ""
        : { Both: "move", Sideways: "ew-resize", Upright: "ns-resize" }[target.axis];
      if (id !== hovered) {
        hovered = id;
        host.changed();
      }
      return;
    }
    if (e.pointerId !== press.id) return;
    press.to = here;
    const moved = Math.hypot(here.x - press.from.x, here.y - press.from.y) * page.zoom();
    if (!press.moved && moved < DRAG_DISTANCE) return;
    press.moved = true;
    drag(press);
  });

  for (const type of ["pointerup", "pointercancel"] as const) {
    listen(type, (e) => {
      if (e.pointerId !== press?.id) return;
      press = null;
      host.changed();
    });
  }

  for (const type of ["dblclick", "contextmenu"] as const) {
    stage.addEventListener(
      type,
      (e) => {
        if (!active || e.target !== canvas) return;
        e.stopPropagation();
        e.preventDefault();
      },
      { capture: true },
    );
  }

  /** Selects the next or previous thing on the page and brings it into view. */
  function step(by: 1 | -1): void {
    const ids = [...new Set(movables.map((m) => idOf(m.element)))];
    if (ids.length === 0) return;
    const now = ids.findIndex((id) => selected.has(id));
    const next = now < 0 ? (by > 0 ? 0 : ids.length - 1) : (now + by + ids.length) % ids.length;
    select(new Set([ids[next]]));
    const { x, y, w, h } = chosen()[0];
    const view = stage.getBoundingClientRect();
    const [start, end] = [page.toWindow(x, y), page.toWindow(x + w, y + h)];
    const into = (from: number, to: number, low: number, high: number) =>
      from < low + VIEW_MARGIN ? from - low - VIEW_MARGIN : Math.max(0, Math.min(to - high + VIEW_MARGIN, from - low - VIEW_MARGIN));
    stage.scrollBy({
      left: into(start.x, end.x, view.left, view.right),
      top: into(start.y, end.y, view.top, view.bottom),
    });
  }

  function key(e: KeyboardEvent): boolean {
    if (!active || e.ctrlKey || e.metaKey || e.altKey) return false;
    // A drag goes on from where it began, so nothing else may move things now.
    if (press) return true;
    const size = e.shiftKey ? LARGE_STEP : STEP;
    const arrows: Record<string, [number, number]> = {
      ArrowLeft: [-size, 0],
      ArrowRight: [size, 0],
      ArrowUp: [0, -size],
      ArrowDown: [0, size],
    };
    const arrow = arrows[e.key];
    if (arrow) {
      // While a key is held down, the page may still be catching up.
      if (selected.size > 0 && !sending) moveBy(chosen(), arrow[0], arrow[1], () => e.repeat);
      return true;
    }
    switch (e.key) {
      case "Tab":
        step(e.shiftKey ? -1 : 1);
        return true;
      case "Delete":
      case "Backspace": {
        const moves = chosen().filter((m) => m.dx !== 0 || m.dy !== 0).map((m) => ({ element: m.element, dx: 0, dy: 0 }));
        if (moves.length > 0 && !e.repeat) {
          void send(() => applyCommand({ action: "Arrange", moves, goes_on: false }));
        }
        return true;
      }
      case "Escape":
        if (selected.size === 0) return false;
        select(new Set());
        return true;
      default:
        return false;
    }
  }

  function outline({ x, y, w, h }: Movable, fill: string | null): DrawPrimitive {
    const room = 2;
    return {
      type: "Rect",
      x: x - room,
      y: y - room,
      w: w + 2 * room,
      h: h + 2 * room,
      radius: 3,
      fill,
      stroke: "accent-border",
    };
  }

  function marks(): DrawPrimitive[] {
    if (!active) return [];
    const out: DrawPrimitive[] = [];
    for (const movable of movables) {
      const id = idOf(movable.element);
      if (selected.has(id)) out.push(outline(movable, "accent-soft"));
      else if (id === hovered && !press) out.push(outline(movable, null));
    }
    if (press?.moved && !press.starts) {
      const { from, to } = press;
      out.push({
        type: "Rect",
        x: Math.min(from.x, to.x),
        y: Math.min(from.y, to.y),
        w: Math.abs(to.x - from.x),
        h: Math.abs(to.y - from.y),
        radius: 0,
        fill: "selection",
        stroke: "accent-border",
      });
    }
    return out;
  }

  return {
    state: () => {
      if (!active) return null;
      const all = chosen();
      const name = all.length > 1 ? `${all.length} selected` : (all[0]?.name ?? null);
      return {
        name,
        sideways: all.some((m) => m.axis !== "Upright"),
        upright: all.some((m) => m.axis !== "Sideways"),
      };
    },
    set: (on) => {
      active = on;
      selected = new Set();
      hovered = null;
      press = null;
      canvas.style.cursor = "";
    },
    show: (scene) => {
      movables = scene.movables;
      const there = new Set(movables.map((m) => idOf(m.element)));
      selected = new Set([...selected].filter((id) => there.has(id)));
    },
    key,
    dragging: () => press !== null,
    marks,
  };
}
