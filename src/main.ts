import "@vexflow-fonts/leland/index.css";
import "@vexflow-fonts/bravura/index.css";
import "@vexflow-fonts/petaluma/index.css";
import "./design-system.css";

import { getCurrentWindow } from "@tauri-apps/api/window";
import { applyCommand, getFrame, isTauriRuntime, loadKsc, saveKsc } from "./bridge";
import { renderClefPreview, renderNotePreview, renderScene } from "./canvas";
import { mapKeyEvent } from "./keymap";
import type { BeamMode, EditorFrame, MusicFontId, ThemeMode } from "./types";

const THEME_KEY = "kc.theme";
const FONT_KEY = "kc.musicFont";

const canvas = document.getElementById("score-canvas") as HTMLCanvasElement;
const ctx = canvas.getContext("2d");
if (!ctx) {
  throw new Error("2D canvas context unavailable");
}
const context: CanvasRenderingContext2D = ctx;

const elDocName = document.getElementById("doc-name")!;
const elDirtyDot = document.getElementById("dirty-dot")!;
const previewWrap = document.getElementById("note-preview-wrap")!;
const previewCanvas = document.getElementById("note-preview-canvas") as HTMLCanvasElement;
const previewCtx = previewCanvas.getContext("2d");
if (!previewCtx) {
  throw new Error("2D preview canvas context unavailable");
}
const pCtx: CanvasRenderingContext2D = previewCtx;
const clefBadge = document.getElementById("clef-badge")!;
const clefCanvas = document.getElementById("clef-preview-canvas") as HTMLCanvasElement;
const clefCtx = clefCanvas.getContext("2d");
if (!clefCtx) {
  throw new Error("2D clef canvas context unavailable");
}
const cCtx: CanvasRenderingContext2D = clefCtx;
const elPitch = document.getElementById("status-pitch")!;
const elBar = document.getElementById("status-bar")!;
const barBadge = document.getElementById("bar-badge")!;
const elUndo = document.getElementById("btn-undo") as HTMLButtonElement;
const elRedo = document.getElementById("btn-redo") as HTMLButtonElement;
const elThemeBtn = document.getElementById("btn-theme") as HTMLButtonElement;
const elSun = document.getElementById("icon-sun")!;
const elMoon = document.getElementById("icon-moon")!;
const elToast = document.getElementById("toast")!;
const fontButtons = Array.from(
  document.querySelectorAll<HTMLButtonElement>("[data-font]"),
);

const beamControl = document.getElementById("beam-control")!;
const beamButtons = Array.from(
  document.querySelectorAll<HTMLButtonElement>("[data-beam]"),
);

let currentFrame: EditorFrame | null = null;
let toastTimer: number | null = null;
let renderQueued = false;

let theme: ThemeMode = loadTheme();
let musicFont: MusicFontId = loadMusicFont();

function loadTheme(): ThemeMode {
  const saved = localStorage.getItem(THEME_KEY);
  if (saved === "light" || saved === "dark") return saved;
  return "dark";
}

function loadMusicFont(): MusicFontId {
  const saved = localStorage.getItem(FONT_KEY);
  if (saved === "Leland" || saved === "Bravura" || saved === "Petaluma") {
    return saved;
  }
  return "Leland";
}

function applyTheme(next: ThemeMode): void {
  theme = next;
  document.documentElement.dataset.theme = next;
  localStorage.setItem(THEME_KEY, next);
  elSun.classList.toggle("hidden", next !== "dark");
  elMoon.classList.toggle("hidden", next !== "light");
  elThemeBtn.title =
    next === "dark" ? "Switch to light mode" : "Switch to dark mode";
  scheduleRender();
}

function applyMusicFont(next: MusicFontId): void {
  musicFont = next;
  localStorage.setItem(FONT_KEY, next);
  for (const btn of fontButtons) {
    btn.setAttribute("aria-pressed", String(btn.dataset.font === next));
  }
  void document.fonts.load(`48px "${next}"`).then(() => scheduleRender());
  scheduleRender();
}

function scheduleRender(): void {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    if (currentFrame) {
      renderScene(canvas, context, currentFrame.scene, theme, musicFont);
      renderNotePreview(previewCanvas, pCtx, currentFrame.status, theme, musicFont);
      renderClefPreview(clefCanvas, cCtx, currentFrame.status.clef, theme, musicFont);
    }
  });
}

function basename(filePath: string): string {
  const parts = filePath.split(/[/\\]/);
  return parts[parts.length - 1] || filePath;
}

function describeEntry(frame: EditorFrame): string {
  const s = frame.status;
  const parts: string[] = [];
  if (s.dots === 1) parts.push("Dotted");
  if (s.dots === 2) parts.push("Double-dotted");
  parts.push(s.duration_label);
  if (s.triplet) parts.push("triplet");
  if (s.accidental) parts.push(s.accidental.toLowerCase());
  if (s.staccato) parts.push("staccato");
  if (s.tenuto) parts.push("tenuto");
  if (s.accent) parts.push("accent");
  if (s.tie) parts.push("tie");
  if (s.slur) parts.push("slur");
  return parts.join(" ");
}

function updateUI(frame: EditorFrame): void {
  currentFrame = frame;
  const s = frame.status;

  elDocName.textContent = frame.file_path ? basename(frame.file_path) : "Untitled Score";
  elDirtyDot.classList.toggle("hidden", !s.dirty);

  const label = describeEntry(frame);
  previewWrap.title = `Next note: ${label}`;
  previewCanvas.setAttribute("aria-label", label);

  clefBadge.title = `${s.staff_name} (${s.clef} clef)`;
  clefCanvas.setAttribute("aria-label", `${s.clef} clef`);
  elPitch.textContent = s.pitch_label;
  elBar.textContent = String(s.bar_number);
  barBadge.title = `Bar ${s.bar_number} · Item ${s.item_index}/${s.item_count}`;
  beamControl.title =
    s.beam_mode === null ? "Move the cursor to an eighth note or shorter to set its beam" : "";
  for (const btn of beamButtons) {
    btn.disabled = s.beam_mode === null;
    btn.setAttribute("aria-pressed", String(btn.dataset.beam === s.beam_mode));
  }
  elUndo.disabled = !s.can_undo;
  elRedo.disabled = !s.can_redo;
  scheduleRender();
}

function showToast(msg: string): void {
  elToast.textContent = msg;
  elToast.classList.remove("hidden");
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
  }
  toastTimer = window.setTimeout(() => {
    elToast.classList.add("hidden");
  }, 2400);
}

async function handleSave(): Promise<void> {
  const defaultPath = currentFrame?.file_path ?? "untitled.ksc";
  const path = window.prompt("Save score as (.ksc path):", defaultPath);
  if (!path) return;
  try {
    const frame = await saveKsc(path);
    updateUI(frame);
    showToast(`Saved ${basename(path)}`);
  } catch (err) {
    showToast(String(err));
  }
}

async function handleOpen(): Promise<void> {
  const path = window.prompt("Open score (.ksc path):", currentFrame?.file_path ?? "");
  if (!path) return;
  try {
    const frame = await loadKsc(path);
    updateUI(frame);
    showToast(`Opened ${basename(path)}`);
  } catch (err) {
    showToast(String(err));
  }
}

function wireWindowControls(): void {
  if (!isTauriRuntime()) return;
  const win = getCurrentWindow();

  document.getElementById("win-min")?.addEventListener("click", () => {
    void win.minimize();
  });
  document.getElementById("win-max")?.addEventListener("click", () => {
    void win.toggleMaximize();
  });
  document.getElementById("win-close")?.addEventListener("click", () => {
    void win.close();
  });
}

// Wire toolbar controls
elThemeBtn.addEventListener("click", () => {
  applyTheme(theme === "dark" ? "light" : "dark");
  canvas.focus();
});

for (const btn of fontButtons) {
  btn.addEventListener("click", () => {
    const id = btn.dataset.font as MusicFontId | undefined;
    if (id) {
      applyMusicFont(id);
      showToast(`Music font: ${id}`);
    }
    canvas.focus();
  });
}

for (const btn of beamButtons) {
  btn.addEventListener("click", () => {
    void applyCommand({ action: "SetBeamMode", mode: btn.dataset.beam as BeamMode })
      .then(updateUI)
      .catch((err) => showToast(String(err)));
    canvas.focus();
  });
}

elUndo.addEventListener("click", () => {
  void applyCommand({ action: "Undo" })
    .then(updateUI)
    .catch((err) => showToast(String(err)));
  canvas.focus();
});

elRedo.addEventListener("click", () => {
  void applyCommand({ action: "Redo" })
    .then(updateUI)
    .catch((err) => showToast(String(err)));
  canvas.focus();
});

// Tap-Alt state machine: inserts a note on clean Alt key release while
// ignoring Alt+key combos (Alt+Tab, Alt+F4, Alt+Enter, etc.) and key repeats.
let altTapArmed = false;

window.addEventListener("blur", () => {
  altTapArmed = false;
});

window.addEventListener("pointerdown", () => {
  altTapArmed = false;
});

window.addEventListener("keydown", (e) => {
  if (e.key === "Alt") {
    if (!e.repeat && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
      altTapArmed = true;
    } else {
      altTapArmed = false;
    }
    e.preventDefault();
    return;
  }

  // Any other key pressed while Alt is held cancels the standalone Alt tap.
  if (altTapArmed) {
    altTapArmed = false;
  }

  const action = mapKeyEvent(e);
  if (!action) return;
  e.preventDefault();

  if (action.kind === "save") {
    void handleSave();
    return;
  }
  if (action.kind === "open") {
    void handleOpen();
    return;
  }
  void applyCommand(action.cmd)
    .then(updateUI)
    .catch((err) => showToast(String(err)));
});

window.addEventListener("keyup", (e) => {
  if (e.key === "Alt" && altTapArmed) {
    altTapArmed = false;
    e.preventDefault();
    void applyCommand({ action: "InsertNote" })
      .then(updateUI)
      .catch((err) => showToast(String(err)));
  }
});

window.addEventListener("resize", () => scheduleRender());

// Bootstrap
wireWindowControls();
applyTheme(theme);
applyMusicFont(musicFont);
canvas.focus();

// Preload all bundled SMuFL fonts so switching is instant
void Promise.all([
  document.fonts.load('48px "Leland"'),
  document.fonts.load('48px "Bravura"'),
  document.fonts.load('48px "Petaluma"'),
]).then(() => scheduleRender());

void getFrame()
  .then(updateUI)
  .catch((err) => showToast(String(err)));
