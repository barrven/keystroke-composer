import type { ScorePage } from "./page";
import type { EditorFrame } from "./types";

/** Scrolls the stage so that the cursor stays in view on scores larger than the window. */

/** Room to keep between the cursor and the sides of the stage. */
const SIDE_ROOM = 120;
/** Moves that follow each other faster than this don't glide, or the cursor would run ahead. */
const GLIDE_AFTER_MS = 250;

export interface CursorView {
  /** Takes note of a new frame. Call `follow` once it is drawn. */
  show(frame: EditorFrame): void;
  /** Scrolls if the cursor has moved since the last call; with `hold`, only takes note. */
  follow(hold: boolean): void;
  /** Goes to the cursor at once the next time, wherever it is. */
  jump(): void;
}

export function createCursorView(stage: HTMLElement, page: ScorePage): CursorView {
  let frame: EditorFrame | null = null;
  let place = "";
  let moved = false;
  let lastScroll = 0;
  let jumps = false;

  function show(next: EditorFrame): void {
    const { staff_index, item_index, pos } = next.status;
    const { x, y } = next.scene.cursor;
    const now = [next.file_path, staff_index, item_index, pos, x, y].join();
    moved ||= now !== place;
    place = now;
    frame = next;
  }

  function follow(hold: boolean): void {
    if (!frame || !moved) return;
    moved = false;
    const jumping = jumps;
    jumps = false;
    if (hold) return;

    const cursor = frame.scene.cursor;
    const view = stage.getBoundingClientRect();
    const at = page.toWindow(cursor.x, cursor.y);
    const height = cursor.height * page.zoom();
    const room = Math.min(SIDE_ROOM, stage.clientWidth / 4);
    const x = at.x - view.left;
    const top = at.y - view.top;

    // Sideways, leave most of the view for the direction the cursor is going in.
    let left = 0;
    if (x > stage.clientWidth - room) left = x - stage.clientWidth * 0.4;
    else if (x < room) left = x - stage.clientWidth * 0.6;
    let down = 0;
    if (top < 0 || height > stage.clientHeight) down = top;
    else down = Math.max(0, top + height - stage.clientHeight);

    const before = [stage.scrollLeft, stage.scrollTop];
    const maxLeft = stage.scrollWidth - stage.clientWidth;
    const maxTop = stage.scrollHeight - stage.clientHeight;
    const target = [
      Math.max(0, Math.min(maxLeft, before[0] + left)),
      Math.max(0, Math.min(maxTop, before[1] + down)),
    ];
    if (Math.abs(target[0] - before[0]) < 1 && Math.abs(target[1] - before[1]) < 1) return;
    const now = performance.now();
    const behavior = now - lastScroll > GLIDE_AFTER_MS && !jumping ? "smooth" : "instant";
    lastScroll = now;
    stage.scrollTo({ left: target[0], top: target[1], behavior });
  }

  function jump(): void {
    jumps = true;
    moved = true;
  }

  return { show, follow, jump };
}
