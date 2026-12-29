import type { LayoutScene } from "./types";

/** The blinking line between two notes, over the canvas so that blinking redraws nothing. */
export function createCaret(): { show(scene: LayoutScene): void } {
  const line = document.getElementById("score-caret")!;

  function show({ caret }: LayoutScene): void {
    line.classList.toggle("hidden", !caret);
    if (!caret) return;
    line.style.left = `${caret.x}px`;
    line.style.top = `${caret.y}px`;
    line.style.height = `${caret.height}px`;
    // Each key starts the blinking anew, so the line is visible while it moves.
    for (const blinking of line.getAnimations()) blinking.currentTime = 0;
  }

  return { show };
}
