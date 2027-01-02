import "@vexflow-fonts/leland/index.css";
import "@vexflow-fonts/bravura/index.css";
import "@vexflow-fonts/petaluma/index.css";
import "./design-system.css";
import "./print.css";

import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  applyCommand,
  getFrame,
  setView,
  isTauriRuntime,
  play,
  playbackPosition,
  stopPlayback,
} from "./bridge";
import { createArranger } from "./arrange";
import { renderClefPreview, renderNotePreview, renderScene, type Playhead } from "./canvas";
import { createContextMenu } from "./context-menu";
import { createBarRestPanel } from "./bar-rests";
import { createEndingPanel } from "./endings";
import { createJumpPanel } from "./jumps";
import { createExportPanel } from "./export";
import { createFeedbackDialog } from "./feedback";
import { basename, createFileActions } from "./files";
import { createPdfImport } from "./pdf-import";
import { createHelpDialogs } from "./help";
import { createHintBar } from "./hints";
import { mapKeyEvent, type KeyAction } from "./keymap";
import { createLyricsField } from "./lyrics";
import { createMenuBar, type ItemState } from "./menu-bar";
import { createPlaybackTempo } from "./playback-tempo";
import { createScorePointer } from "./pointer";
import { createNameField } from "./names";
import { createScorePage } from "./page";
import { createPartsPanel } from "./parts";
import { createPrintPanel, loadPageSetup } from "./print-panel";
import { createSetupWindow } from "./score-setup";
import { createSettingsWindow } from "./settings";
import { createSignaturePanels } from "./signatures";
import type {
  BeamMode,
  EditorFrame,
  MusicFontId,
  PageSetup,
  PlayheadTrack,
  Voice,
} from "./types";
import { createThemes } from "./themes";
import { createTransposeDialog } from "./transpose";
import { createCaret } from "./caret";
import { createCursorView } from "./viewport";
import { createZoom } from "./zoom";

const FONT_KEY = "kc.musicFont";
const PAGE_VIEW_KEY = "kc.pageView";
const BAR_WARNINGS_KEY = "kc.barWarnings";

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
const clefBadge = document.getElementById("btn-clef")!;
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
const elPlay = document.getElementById("btn-play") as HTMLButtonElement;
const elPlayIcon = document.getElementById("icon-play")!;
const elStopIcon = document.getElementById("icon-stop")!;
const stage = document.getElementById("canvas-wrap")!;
const elToast = document.getElementById("toast")!;
const elImportNotice = document.getElementById("import-notice")!;
const elImportNoticeTitle = document.getElementById("import-notice-title")!;
const elImportNoticeList = document.getElementById("import-notice-list")!;
const elImportNoticeText = document.getElementById("import-notice-text")!;
const elImportNoticeClose = document.getElementById("import-notice-close")!;

const beamControl = document.getElementById("beam-control")!;
const beamButtons = Array.from(
  document.querySelectorAll<HTMLButtonElement>("[data-beam]"),
);

const voiceButtons = Array.from(
  document.querySelectorAll<HTMLButtonElement>("[data-voice]"),
);

let pageView = localStorage.getItem(PAGE_VIEW_KEY) === "on";

const zoom = createZoom({
  stage,
  changed: () => {
    showToast(`Zoom ${Math.round(zoom.level() * 100)}%`);
    void fitToStage();
  },
}, pageView ? "pages" : "strip");
const page = createScorePage(stage, canvas, zoom.level());
const cursorView = createCursorView(stage, page);
const caret = createCaret();
const hintBar = createHintBar();

let currentFrame: EditorFrame | null = null;
let toastTimer: number | null = null;
let renderQueued = false;

interface Playback {
  tracks: PlayheadTrack[];
  /** Last position reported by the audio engine, and when it was received. */
  seconds: number;
  receivedAt: number;
  /** Index of the current step in each track, -1 when that staff is not sounding. */
  active: number[];
}

/** Room over the line that is played, when the page scrolls to it. */
const LINE_MARGIN = 48;

/** How often to re-sync with the audio engine; positions in between are extrapolated. */
const POSITION_POLL_MS = 100;

let playback: Playback | null = null;

const themes = createThemes({ changed: scheduleRender });
let musicFont: MusicFontId = loadMusicFont();
let showBarWarnings = localStorage.getItem(BAR_WARNINGS_KEY) !== "off";

function loadMusicFont(): MusicFontId {
  const saved = localStorage.getItem(FONT_KEY);
  if (saved === "Leland" || saved === "Bravura" || saved === "Petaluma") {
    return saved;
  }
  return "Leland";
}

function setBarWarnings(show: boolean): void {
  showBarWarnings = show;
  localStorage.setItem(BAR_WARNINGS_KEY, show ? "on" : "off");
  scheduleRender();
}

/** Shows the score on pages or on one long line, with the cursor in view. */
function setPageView(pages: boolean): void {
  if (pages === pageView) return;
  if (arranger.state()) endArranging();
  pageView = pages;
  localStorage.setItem(PAGE_VIEW_KEY, pages ? "on" : "off");
  showToast(pages ? "Page view" : "Continuous view");
  void fitToStage();
}

/** Which view to go back to when the layout is adjusted. */
let pagesBefore = pageView;

function somePartsHidden(): boolean {
  const status = currentFrame?.status;
  return status !== undefined && status.parts_shown < status.parts;
}

/** Starts or ends moving things on the page, which needs page view and all parts. */
function toggleArranging(): void {
  if (arranger.state()) {
    endArranging();
    setPageView(pagesBefore);
  } else if (somePartsHidden()) {
    showToast("Show all parts to adjust the layout");
    return;
  } else {
    pagesBefore = pageView;
    setPageView(true);
    arranger.set(true);
    showToast("Drag anything on the page to move it");
  }
  showHints();
  void fitToStage();
}

function endArranging(): void {
  arranger.set(false);
  showHints();
}

async function setBarNumbers(interval: number): Promise<void> {
  try {
    await settings.change({ bar_number_interval: interval });
  } catch (err) {
    showToast(String(err)); // not kept for the next start, but in use
  }
  updateUI(await getFrame());
}

function applyMusicFont(next: MusicFontId): void {
  musicFont = next;
  localStorage.setItem(FONT_KEY, next);
  void document.fonts.load(`48px "${next}"`).then(() => scheduleRender());
  scheduleRender();
}

function scheduleRender(): void {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    if (currentFrame) {
      page.fit(currentFrame.scene);
      renderScene(
        canvas,
        context,
        { ...currentFrame.scene, primitives: [...currentFrame.scene.primitives, ...arranger.marks()] },
        page.place(),
        themes.current(),
        musicFont,
        currentPlayheads(),
        showBarWarnings,
      );
      // The playhead, the lyrics field and the mouse each keep their own place in view.
      cursorView.follow(playback !== null || lyrics.active() || pointer.active() || arranger.state() !== null);
      renderNotePreview(previewCanvas, pCtx, currentFrame.status, themes.current(), musicFont);
      renderClefPreview(clefCanvas, cCtx, currentFrame.status.clef, themes.current(), musicFont);
    }
  });
}

function describeEntry(frame: EditorFrame): string {
  const s = frame.status;
  const parts: string[] = [];
  if (s.dots === 1) parts.push("Dotted");
  if (s.dots === 2) parts.push("Double-dotted");
  parts.push(s.duration_label);
  if (s.grace) parts.push("grace note");
  if (s.tuplet) parts.push(s.tuplet === 3 ? "triplet" : `tuplet of ${s.tuplet}`);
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
  arranger.show(frame.scene);
  if (playback && frame.playhead) playback.tracks = frame.playhead;
  cursorView.show(frame);
  caret.show(frame.scene);
  const s = frame.status;

  elDocName.textContent = frame.file_path ? basename(frame.file_path) : "Untitled Score";
  elDocName.title = frame.file_path ?? "Not saved yet";
  elDirtyDot.classList.toggle("hidden", !s.dirty);

  const label = describeEntry(frame);
  previewWrap.title = `Next note: ${label}`;
  previewCanvas.setAttribute("aria-label", label);

  clefBadge.title = `${s.staff_name}: ${s.clef} clef (C to change)`;
  clefCanvas.setAttribute("aria-label", `${s.clef} clef`);
  elPitch.textContent = s.pitch_label;
  elBar.textContent = String(s.bar_number);
  barBadge.title = `Bar ${s.bar_number} · Item ${s.item_index}/${s.item_count} (E for an ending, D for D.C., D.S. and coda)`;
  beamControl.title =
    s.can_beam ? "" : "Move the cursor to an eighth note or shorter, or select some, to set the beam";
  for (const btn of beamButtons) {
    btn.disabled = !s.can_beam;
    btn.setAttribute("aria-pressed", String(btn.dataset.beam === s.beam_mode));
  }
  voiceButtons.forEach((btn, i) => {
    const voice = btn.dataset.voice as Voice;
    const used = s.voices.includes(voice);
    btn.setAttribute("aria-pressed", String(voice === s.voice));
    btn.classList.toggle("unused", !used);
    btn.title = `${used ? "Go to" : "Add"} the ${voice.toLowerCase()} voice of this staff (Ctrl+${i + 1})`;
  });
  signatures.show(frame);
  playbackTempo.show(frame);
  endings.show(frame);
  jumps.show(frame);
  lyrics.show(frame);
  names.show(frame);
  setup.sync();
  partsPanel.show(frame);
  showHints();
  if (s.notice) showToast(s.notice);
  elUndo.disabled = !s.can_undo;
  elRedo.disabled = !s.can_redo;
  scheduleRender();
}

/** Brings the shortcuts at the bottom in line with what the keys do now. */
function showHints(): void {
  if (!currentFrame) return;
  hintBar.show({
    frame: currentFrame,
    naming: names.typing(),
    playing: playback !== null,
    arranging: arranger.state(),
    altEnters: settings.current().alt_enters_note,
  });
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

/** Lists what an opened file lost. Stays until closed, without blocking the keyboard. */
function showImportNotice(fileName: string, unsupported: string[]): void {
  elImportNotice.classList.toggle("hidden", unsupported.length === 0);
  elImportNoticeText.classList.add("hidden");
  elImportNoticeTitle.textContent = `Not fully kept from ${fileName}`;
  elImportNoticeList.replaceChildren(
    ...unsupported.map((phrase) => {
      const item = document.createElement("li");
      item.textContent = phrase;
      return item;
    }),
  );
}

/** Nothing that was read from a picture is certain. Stays until closed, like the list above. */
function showProofreadingNotice(fileName: string): void {
  elImportNotice.classList.remove("hidden");
  elImportNoticeText.classList.remove("hidden");
  elImportNoticeTitle.textContent = `Read from ${fileName}`;
  elImportNoticeList.replaceChildren();
}

function currentPlayheads(): Playhead[] {
  if (!playback) return [];
  const heads: Playhead[] = [];
  playback.tracks.forEach((track, i) => {
    const step = track.steps[playback!.active[i]];
    if (step) heads.push({ x: step.x, y: step.y, height: track.height });
  });
  return heads;
}

function activeStep(track: PlayheadTrack, seconds: number): number {
  if (seconds >= track.end_seconds) return -1;
  let low = 0;
  let high = track.steps.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (track.steps[mid].seconds <= seconds) low = mid + 1;
    else high = mid;
  }
  return low - 1;
}

/** Scrolls the stage when the playhead gets close to its right edge or is out of view. */
function followPlayhead(heads: Playhead[]): void {
  if (heads.length === 0) return;
  const view = stage.getBoundingClientRect();
  if (currentFrame?.scene.pages.length) {
    followDownThePage(heads, view);
    return;
  }
  const x = Math.max(...heads.map((h) => h.x));
  const onScreen = page.toWindow(x, 0).x;
  if (onScreen > view.right - 120 || onScreen < view.left + 40) {
    stage.scrollBy({ left: onScreen - view.left - view.width * 0.25, behavior: "smooth" });
  }
}

/** On pages, brings the line that is played to the top once it isn't all in view. */
function followDownThePage(heads: Playhead[], view: DOMRect): void {
  const { x, y } = page.toWindow(Math.max(...heads.map((h) => h.x)), Math.min(...heads.map((h) => h.y)));
  const bottom = page.toWindow(0, Math.max(...heads.map((h) => h.y + h.height))).y;
  const fits = bottom - y < view.height - 2 * LINE_MARGIN;
  const outside = y < view.top || (fits ? bottom > view.bottom : y > view.top + LINE_MARGIN + 1);
  const aside = x > view.right - 40 || x < view.left + 40;
  if (!outside && !aside) return;
  stage.scrollBy({
    left: aside ? x - view.left - view.width * 0.25 : 0,
    top: outside ? y - view.top - LINE_MARGIN : 0,
    behavior: "smooth",
  });
}

function setPlayback(next: Playback | null): void {
  playback = next;
  const playing = next !== null;
  elPlayIcon.classList.toggle("hidden", playing);
  elStopIcon.classList.toggle("hidden", !playing);
  elPlay.title = playing ? "Stop (Esc)" : "Play from the beginning (Shift+F5)";
  elPlay.setAttribute("aria-label", playing ? "Stop" : "Play");
  showHints();
  scheduleRender();
}

function animatePlayback(session: Playback): void {
  if (playback !== session) return;
  const passed = (performance.now() - session.receivedAt) / 1000;
  const seconds = session.seconds + passed * playbackTempo.speed();
  const active = session.tracks.map((track) => activeStep(track, seconds));
  if (active.some((step, i) => step !== session.active[i])) {
    session.active = active;
    followPlayhead(currentPlayheads());
    scheduleRender();
  }
  requestAnimationFrame(() => animatePlayback(session));
}

async function pollPlayback(session: Playback): Promise<void> {
  while (playback === session) {
    const seconds = await playbackPosition().catch(() => null);
    if (playback !== session) return;
    if (seconds === null) {
      setPlayback(null);
      return;
    }
    session.seconds = seconds;
    session.receivedAt = performance.now();
    await new Promise((resolve) => window.setTimeout(resolve, POSITION_POLL_MS));
  }
}

async function handlePlay(fromCursor: boolean): Promise<void> {
  try {
    const { start_seconds, tracks } = await play(fromCursor);
    const session: Playback = {
      tracks,
      seconds: start_seconds,
      receivedAt: performance.now(),
      active: tracks.map(() => -1),
    };
    setPlayback(session);
    animatePlayback(session);
    void pollPlayback(session);
  } catch (err) {
    showToast(err instanceof Error ? err.message : String(err));
  }
}

function handleStop(): void {
  setPlayback(null);
  void stopPlayback();
}

const pdfImport = createPdfImport();
const files = createFileActions({
  frame: () => currentFrame,
  update: updateUI,
  toast: showToast,
  musicFont: () => musicFont,
  readPdf: pdfImport.read,
  showProofreading: showProofreadingNotice,
  showUnsupported: showImportNotice,
});

const settings = createSettingsWindow({
  changed: showHints,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const feedback = createFeedbackDialog({
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const signatures = createSignaturePanels({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const playbackTempo = createPlaybackTempo({
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const endings = createEndingPanel({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const barRests = createBarRestPanel({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const jumps = createJumpPanel({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const exportPanel = createExportPanel({
  pdf: () => printPanel.toggle("pdf"),
  score: (format) => void files.exportAs(format),
  focusScore: () => canvas.focus(),
});

const printPanel = createPrintPanel({
  changed: () => void fitToStage(),
  print: (options) => void files.print(options),
  pdf: (options) => void files.exportPdf(options),
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const partsPanel = createPartsPanel({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

/** For menus, which close after their choice may already have opened a text field. */
function focusUnlessTyping(): void {
  if (!lyrics.active() && !names.active()) canvas.focus();
}

const menuBar = createMenuBar({
  run: (action) => void finishTyping().then(() => runAction(action, false)),
  state: menuItemState,
  focusScore: focusUnlessTyping,
});

const help = createHelpDialogs({
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const lyrics = createLyricsField({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const names = createNameField({
  canvas,
  page,
  ready: () => lyrics.finish(),
  toggled: showHints,
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

// Before `createScorePointer`, as it takes the mouse while the layout is adjusted.
const arranger = createArranger({
  canvas,
  stage,
  page,
  update: updateUI,
  toast: showToast,
  changed: () => {
    showHints();
    scheduleRender();
  },
});

/** Keeps what is being typed on the score. */
async function finishTyping(): Promise<void> {
  await lyrics.finish();
  await names.finish();
}

const setup = createSetupWindow({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const transposeDialog = createTransposeDialog({
  update: updateUI,
  toast: showToast,
  focusScore: () => canvas.focus(),
});

const contextMenu = createContextMenu({
  canvas,
  status: () => currentFrame?.status ?? null,
  highlight: (x, y) => pointer.highlight(x, y),
  run: (action) => void finishTyping().then(() => runAction(action, false)),
  editLyrics: (x, y) => pointer.editLyrics(x, y),
  focusScore: focusUnlessTyping,
});

const pointer = createScorePointer({
  canvas,
  stage,
  page,
  ready: finishTyping,
  onName: names.at,
  onWord: lyrics.at,
  update: updateUI,
  toast: showToast,
});

function menuItemState(item: string): ItemState {
  const status = currentFrame?.status;
  switch (item) {
    case "undo":
      return { disabled: !status?.can_undo };
    case "redo":
      return { disabled: !status?.can_redo };
    case "cut":
    case "copy":
    case "transpose":
      return { disabled: !status?.has_selection };
    case "system":
    case "light":
    case "sage":
    case "classic":
    case "dark":
    case "nordic":
    case "synthwave":
      return { checked: themes.choice() === item };
    case "strip":
      return { checked: !pageView };
    case "pages":
      return { checked: pageView };
    case "arrange":
      return { checked: arranger.state() !== null, disabled: somePartsHidden() };
    case "parts":
      return { disabled: (status?.parts ?? 1) < 2 };
    case "resetArrangement":
      return { disabled: !status?.arranged };
    case "barWarnings":
      return { checked: showBarWarnings };
    case "Leland":
    case "Bravura":
    case "Petaluma":
      return { checked: musicFont === item };
    case "Sharp":
    case "Flat":
    case "Natural":
    case "DoubleSharp":
    case "DoubleFlat":
      // At a ghost note in a chord they are for the note to be added.
      return {
        checked: status?.accidental === item && (!status.has_selection || status.context === "GhostNote"),
      };
    // With a selection these change its notes, not the next note.
    case "staccato":
    case "accent":
    case "tenuto":
    case "tie":
    case "grace":
      return { checked: !!status?.[item] && !status.has_selection };
    default:
      if (item.startsWith("barNumbers")) {
        return { checked: item === `barNumbers${settings.current().bar_number_interval}` };
      }
      if (item.startsWith("tuplet")) {
        return { checked: status?.tuplet === Number(item.slice(-1)) && !status.has_selection };
      }
      return {};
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
  void win.onCloseRequested((event) => {
    // Closing goes through the unsaved-changes check, which ends by destroying the window.
    event.preventDefault();
    void finishTyping().then(() => files.close());
  });
}

// Wire toolbar controls
elPlay.addEventListener("click", () => {
  if (playback) handleStop();
  else void handlePlay(false);
  canvas.focus();
});

for (const btn of beamButtons) {
  btn.addEventListener("click", () => {
    void applyCommand({ action: "SetBeamMode", mode: btn.dataset.beam as BeamMode })
      .then(updateUI)
      .catch((err) => showToast(String(err)));
    canvas.focus();
  });
}

for (const btn of voiceButtons) {
  btn.addEventListener("click", () => {
    void finishTyping()
      .then(() => applyCommand({ action: "SelectVoice", voice: btn.dataset.voice as Voice }))
      .then(updateUI)
      .catch((err) => showToast(String(err)));
    canvas.focus();
  });
}

elImportNoticeClose.addEventListener("click", () => {
  elImportNotice.classList.add("hidden");
  elImportNoticeClose.blur();
});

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
  // While a panel has focus, its controls get the keys (Space toggles, Esc closes).
  if (signatures.owns(e.target) || endings.owns(e.target) || exportPanel.owns(e.target)) return;
  if (jumps.owns(e.target) || barRests.owns(e.target)) return;
  if (playbackTempo.owns(e.target) && e.key !== "F5") return; // to hear the tempo
  if (transposeDialog.owns(e.target)) return;
  if (contextMenu.owns(e.target) && !e.ctrlKey && !e.metaKey) return;
  if (printPanel.owns(e.target) || partsPanel.owns(e.target)) return;
  // The score setup window leaves the playback keys alone, to listen while changing sounds.
  if (setup.owns(e.target) && !["F5", "F6"].includes(e.key)) return;
  if (settings.owns(e.target) && e.key !== "F5") return; // to hear the volume
  if (help.owns(e.target) || feedback.owns(e.target) || pdfImport.owns(e.target)) return;
  if (menuBar.owns(e.target) && !e.ctrlKey && !e.metaKey) return;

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

  if (arranger.key(e)) {
    e.preventDefault();
    return;
  }

  const action = mapKeyEvent(e);
  if (!action) return;
  e.preventDefault();

  const typing = lyrics.active() || names.active();
  if (!typing || action.kind === "zoom") runAction(action, e.repeat);
  else void finishTyping().then(() => runAction(action, e.repeat));
});

/** What changes the notes would do so at a cursor that doesn't show while the layout is adjusted. */
function needsCursor(action: KeyAction): boolean {
  const kinds = ["text", "rehearsal", "signature", "ending", "barRests", "jumps", "transpose"];
  if (action.kind !== "editor") return kinds.includes(action.kind);
  return !["Undo", "Redo", "ResetArrangement"].includes(action.cmd.action);
}

function runAction(action: KeyAction, repeat: boolean): void {
  if (arranger.state()) {
    if (arranger.dragging()) return;
    if (needsCursor(action)) {
      if (!repeat) showToast("To edit notes, leave Adjust Layout with Esc");
      return;
    }
    if (action.kind === "stop" && !playback) {
      toggleArranging();
      return;
    }
  }
  if (action.kind === "arrange") {
    if (!repeat) toggleArranging();
    return;
  }
  if (action.kind === "parts") {
    if (repeat) return;
    if ((currentFrame?.status.parts ?? 1) < 2) {
      showToast("This score has only one part");
      return;
    }
    if (arranger.state()) toggleArranging();
    partsPanel.toggle();
    return;
  }
  if (action.kind === "menu") {
    if (!repeat) menuBar.toggle(action.which);
    return;
  }
  if (action.kind === "exit") {
    void files.close();
    return;
  }
  if (action.kind === "theme") {
    themes.choose(action.to);
    return;
  }
  if (action.kind === "view") {
    if (!repeat) setPageView(action.pages ?? !pageView);
    return;
  }
  if (action.kind === "barWarnings") {
    setBarWarnings(!showBarWarnings);
    return;
  }
  if (action.kind === "barNumbers") {
    void setBarNumbers(action.interval);
    return;
  }
  if (action.kind === "zoom") {
    zoom.change(action.to);
    return;
  }
  if (action.kind === "font") {
    applyMusicFont(action.font);
    return;
  }
  if (action.kind === "shortcuts") {
    if (!repeat) help.shortcuts();
    return;
  }
  if (action.kind === "feedback") {
    feedback.open();
    return;
  }
  if (action.kind === "about") {
    help.about();
    return;
  }
  if (action.kind === "github") {
    help.github();
    return;
  }
  if (action.kind === "save") {
    if (!repeat) void files.save(action.as);
    return;
  }
  if (action.kind === "open") {
    if (!repeat) void files.open();
    return;
  }
  if (action.kind === "print") {
    if (!repeat) printPanel.toggle("print");
    return;
  }
  if (action.kind === "exportPdf") {
    if (!repeat) printPanel.toggle("pdf");
    return;
  }
  if (action.kind === "export") {
    if (!repeat) exportPanel.toggle();
    return;
  }
  if (action.kind === "new") {
    if (!repeat) void files.newScore();
    return;
  }
  if (action.kind === "settings") {
    if (!repeat) settings.toggle();
    return;
  }
  if (action.kind === "setup") {
    if (!repeat) setup.open(action.at);
    return;
  }
  if (action.kind === "mute" || action.kind === "solo") {
    if (!repeat) setup.toggleCurrent(action.kind, currentFrame?.status.staff_index ?? 0);
    return;
  }
  if (action.kind === "signature") {
    if (!repeat) signatures.toggle(action.which);
    return;
  }
  if (action.kind === "playbackTempo") {
    if (!repeat) playbackTempo.toggle();
    return;
  }
  if (action.kind === "rehearsal") {
    if (!repeat) names.editRehearsal();
    return;
  }
  if (action.kind === "text") {
    if (!repeat) names.addText(action.below);
    return;
  }
  if (action.kind === "ending") {
    if (!repeat) endings.toggle();
    return;
  }
  if (action.kind === "barRests") {
    if (!repeat) barRests.toggle();
    return;
  }
  if (action.kind === "jumps") {
    if (!repeat) jumps.toggle();
    return;
  }
  if (action.kind === "transpose") {
    if (!repeat) transposeDialog.open(currentFrame?.status.has_selection ?? false);
    return;
  }
  if (action.kind === "play") {
    if (!repeat) void handlePlay(action.fromCursor);
    return;
  }
  if (action.kind === "stop") {
    elImportNotice.classList.add("hidden");
    if (playback || !currentFrame?.status.has_selection) {
      handleStop();
      return;
    }
    action = { kind: "editor", cmd: { action: "ClearSelection" } };
  }
  if (repeat && ["Copy", "Cut", "Paste", "PressDynamic", "CycleBeamMode", "CycleDoubleAccidental"].includes(action.cmd.action)) return;
  // Held down, a toggle would flicker, and on a selection fill the undo history.
  if (repeat && action.cmd.action.startsWith("Toggle")) return;
  void applyCommand(action.cmd)
    .then(updateUI)
    .catch((err) => showToast(String(err)));
}

window.addEventListener("keyup", (e) => {
  if (e.key === "Alt" && altTapArmed) {
    altTapArmed = false;
    e.preventDefault();
    if (!settings.current().alt_enters_note || arranger.state()) return;
    void applyCommand({ action: "InsertNote" })
      .then(updateUI)
      .catch((err) => showToast(String(err)));
  }
});

window.addEventListener("resize", () => scheduleRender());

/** Room for the page in the stage; `sent` and `pages` are what the score was last laid out for. */
const view = { now: 0, sent: 0, pages: null as PageSetup | null, arranging: false, sending: false };

/** What stays in place when zooming: what the mouse points at, or else the cursor if it shows. */
function zoomAnchor(frame: EditorFrame): { x: number; y: number } {
  const mouse = zoom.anchor();
  if (mouse) return mouse;
  const view = stage.getBoundingClientRect();
  const { x, y, height } = frame.scene.cursor;
  const cursor = page.toWindow(x, y + height / 2);
  const shows =
    cursor.x >= view.left && cursor.x <= view.right && cursor.y >= view.top && cursor.y <= view.bottom;
  return shows ? cursor : { x: view.left + view.width / 2, y: view.top + view.height / 2 };
}

/** The level at which a page fills the width of the window, unless that would be very large. */
function levelToFit({ width, scale }: EditorFrame["scene"]): number {
  return Math.min(MAX_FIRST_LEVEL, Math.floor(((view.now - SCROLL_BAR) / (width * scale)) * 100) / 100);
}

/** Room for the scroll bar that pages need. */
const SCROLL_BAR = 18;

/** Page view starts no larger than this in a wide window. */
const MAX_FIRST_LEVEL = 1.5;

/**
 * Has the score laid out for the view and, on one line, with staves as wide as the stage at the
 * current zoom. The zoom changes together with the layout for it. Widths and levels passed while a
 * call is on its way are skipped.
 */
async function fitToStage(): Promise<void> {
  if (view.sending) return;
  view.sending = true;
  try {
    for (;;) {
      const pages = pageView ? loadPageSetup() : null;
      const switched = (pages === null) !== (view.pages === null);
      const seen = switched ? zoom.use(pages ? "pages" : "strip") : true;
      // One long line starts at the normal size, pages at the width of the window.
      const fit = pages !== null && !seen;
      const level = zoom.level();
      // Pages don't depend on the window.
      const width = pages ? view.sent : Math.floor(view.now / level);
      const arranging = arranger.state() !== null;
      const same =
        arranging === view.arranging && width === view.sent && pages?.paper === view.pages?.paper && pages?.staff_mm === view.pages?.staff_mm;
      if (same && level === page.level() && currentFrame) break;
      view.sent = width;
      view.pages = pages;
      view.arranging = arranging;
      const frame = same && currentFrame ? currentFrame : await setView(width, pages, arranging);
      if (fit) zoom.start(levelToFit(frame.scene));
      const next = fit ? zoom.level() : level;
      if (next !== page.level()) page.zoomTo(next, frame.scene, zoomAnchor(frame));
      if (switched) cursorView.jump();
      // Only the page has changed, so messages in the status must not show again.
      if (currentFrame) showPage(frame);
      else updateUI(frame);
    }
  } catch (err) {
    showToast(String(err));
  } finally {
    view.sending = false;
  }
}

/** Shows the same score laid out differently. */
function showPage(frame: EditorFrame): void {
  currentFrame = frame;
  arranger.show(frame.scene);
  if (playback && frame.playhead) playback.tracks = frame.playhead;
  cursorView.show(frame);
  caret.show(frame.scene);
  lyrics.show(frame);
  names.show(frame);
  scheduleRender();
}

stage.addEventListener("scroll", () => {
  if (!page.covered()) scheduleRender();
});

// Also notices a scroll bar that takes some of the room.
new ResizeObserver(([entry]) => {
  const paper = canvas.parentElement!;
  const border = paper.offsetWidth - paper.clientWidth;
  view.now = Math.max(0, Math.floor(entry.contentRect.width) - border);
  void fitToStage();
  if (!page.covered()) scheduleRender();
}).observe(stage);

// Bootstrap
wireWindowControls();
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
  .then(() => (isTauriRuntime() ? files.offerRecovery() : undefined))
  .catch((err) => showToast(String(err)));

if (isTauriRuntime()) {
  void listen<string>("autosave-failed", (e) => showToast(e.payload));
}
