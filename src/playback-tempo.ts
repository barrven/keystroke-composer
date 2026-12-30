import { setPlaybackSpeed } from "./bridge";
import type { EditorFrame } from "./types";

/** The tempo next to the play button, which is for listening only and not part of the score. */

const MIN_SPEED = 0.25;
const MAX_SPEED = 2;

interface PlaybackTempoHost {
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface PlaybackTempo {
  toggle(): void;
  /** Part of the written tempo that the score is played at. */
  speed(): number;
  /** Whether a key pressed on `target` belongs to the open panel. */
  owns(target: EventTarget | null): boolean;
  show(frame: EditorFrame): void;
}

export function createPlaybackTempo(host: PlaybackTempoHost): PlaybackTempo {
  const byId = (id: string) => document.getElementById(id)!;
  const panel = byId("panel-playback-tempo");
  const button = byId("btn-playback-tempo");
  const input = byId("playback-tempo-input") as HTMLInputElement;
  const slider = byId("playback-speed") as HTMLInputElement;
  const reset = byId("playback-tempo-reset") as HTMLButtonElement;
  const error = byId("playback-tempo-error");
  let speed = 1;
  /** Tempo of the score at the cursor. */
  let written = 120;

  const bpm = () => Math.round(written * speed);

  function render(): void {
    const percent = `${Math.round(speed * 100)}%`;
    byId("status-playback-tempo").textContent = String(bpm());
    button.classList.toggle("changed", speed !== 1);
    const as = speed === 1 ? "as written" : `${percent} of the written tempo`;
    button.title = `Playback tempo: ${bpm()}, ${as}. The score doesn't change (Ctrl+Shift+T to set)`;
    button.setAttribute("aria-label", `Playback tempo ${bpm()}, ${as}`);
    byId("playback-speed-value").textContent = percent;
    reset.disabled = speed === 1;
  }

  /** Brings the fields in line with the speed. */
  function fill(): void {
    input.value = String(bpm());
    slider.value = String(speed * 100);
    error.classList.add("hidden");
  }

  async function change(next: number): Promise<void> {
    speed = next;
    render();
    try {
      await setPlaybackSpeed(next);
    } catch (err) {
      host.toast(String(err));
    }
  }

  /** Plays at the typed tempo. Returns whether it is one the score can be played at. */
  function applyTyped(): boolean {
    const typed = Number(input.value);
    // Unchanged, the speed stays, which the rounded tempo may not give exactly.
    if (input.value !== "" && typed === bpm()) {
      error.classList.add("hidden");
      return true;
    }
    const min = Math.ceil(written * MIN_SPEED);
    const max = Math.floor(written * MAX_SPEED);
    const valid = Number.isInteger(typed) && typed >= min && typed <= max;
    error.textContent = `Use a whole number from ${min} to ${max}`;
    error.classList.toggle("hidden", valid);
    if (!valid) return false;
    slider.value = String((typed / written) * 100);
    void change(typed / written);
    return true;
  }

  input.addEventListener("change", applyTyped);
  byId("playback-tempo-form").addEventListener("submit", (e) => {
    e.preventDefault();
    if (applyTyped()) panel.hidePopover();
    else input.select();
  });
  slider.addEventListener("input", () => {
    void change(Number(slider.value) / 100);
    input.value = String(bpm());
    error.classList.add("hidden");
  });
  reset.addEventListener("click", () => {
    void change(1);
    fill();
    input.select();
  });

  panel.addEventListener("beforetoggle", (e) => {
    if ((e as ToggleEvent).newState !== "open") return;
    fill();
    const anchor = button.getBoundingClientRect();
    panel.style.left = `${anchor.left}px`;
    panel.style.top = `${anchor.bottom + 8}px`;
  });
  panel.addEventListener("toggle", (e) => {
    if ((e as ToggleEvent).newState === "open") {
      const room = window.innerWidth - panel.offsetWidth - 8;
      panel.style.left = `${Math.max(8, Math.min(panel.offsetLeft, room))}px`;
      input.select();
    } else if (!document.querySelector(":popover-open")) host.focusScore();
  });
  panel.addEventListener("keydown", (e) => {
    // Plays, with what has been typed so far.
    if (e.key === "F5" && e.target === input) applyTyped();
  });

  return {
    toggle: () => {
      panel.togglePopover();
    },
    speed: () => speed,
    owns: (target) => target instanceof Node && panel.contains(target),
    show: (frame) => {
      speed = frame.status.playback_speed;
      written = frame.status.tempo_bpm;
      render();
    },
  };
}
