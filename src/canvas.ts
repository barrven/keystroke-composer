import type { PageView } from "./page";
import type { Theme } from "./themes";
import type {
  Accidental,
  ClefType,
  DrawPrimitive,
  LayoutScene,
  MusicFontId,
  StatusSnapshot,
} from "./types";

interface SmuflMetrics {
  stemUpSeX: number; // in staff spaces from notehead left origin
  stemDownNwX: number; // in staff spaces from notehead left origin
  stemThickness: number; // in staff spaces
}

// Derived directly from @vexflow-fonts/*/metadata.json
const FONT_METRICS: Record<MusicFontId, SmuflMetrics> = {
  Leland: { stemUpSeX: 1.3, stemDownNwX: 0, stemThickness: 0.1 },
  Bravura: { stemUpSeX: 1.18, stemDownNwX: 0, stemThickness: 0.12 },
  Petaluma: { stemUpSeX: 1.336, stemDownNwX: 0, stemThickness: 0.12 },
};

const FLAG_UP: Record<number, string> = {
  1: "\u{E240}",
  2: "\u{E242}",
  3: "\u{E244}",
  4: "\u{E246}",
};

const FLAG_DOWN: Record<number, string> = {
  1: "\u{E241}",
  2: "\u{E243}",
  3: "\u{E245}",
  4: "\u{E247}",
};

const NOTEHEAD_WHOLE = "\u{E0A2}";
const NOTEHEAD_HALF = "\u{E0A3}";
const NOTEHEAD_BLACK = "\u{E0A4}";
const AUG_DOT = "\u{E1E7}";

const ACC_GLYPH: Record<Accidental, string> = {
  DoubleFlat: "\u{E264}",
  Flat: "\u{E260}",
  Natural: "\u{E261}",
  Sharp: "\u{E262}",
  DoubleSharp: "\u{E263}",
};

const ART_ACCENT_BELOW = "\u{E4A1}";
const ART_STACCATO_BELOW = "\u{E4A3}";
const ART_TENUTO_BELOW = "\u{E4A5}";

const CLEF_GLYPH: Record<ClefType, string> = {
  Treble: "\u{E050}",
  Bass: "\u{E062}",
  Alto: "\u{E05C}",
  Tenor: "\u{E05C}",
  Percussion: "\u{E069}",
};

/** Highlight behind the note, chord, or rest a staff is currently playing. */
export interface Playhead {
  x: number;
  y: number;
  height: number;
}

interface ScorePalette {
  paper: string;
  ink: string;
  muted: string;
  staff: string;
  accent: string;
  accentSoft: string;
  accentBorder: string;
  accentGhost: string;
  playhead: string;
  selection: string;
  warning: string;
}

/** The canvas calls that drawing a score needs. Printing implements them to produce SVG. */
export type DrawContext = Pick<
  CanvasRenderingContext2D,
  | "fillStyle"
  | "strokeStyle"
  | "lineWidth"
  | "lineCap"
  | "font"
  | "textAlign"
  | "textBaseline"
  | "beginPath"
  | "moveTo"
  | "lineTo"
  | "quadraticCurveTo"
  | "bezierCurveTo"
  | "arcTo"
  | "closePath"
  | "fillText"
> & {
  ellipse(
    x: number,
    y: number,
    rx: number,
    ry: number,
    rotation: number,
    startAngle: number,
    endAngle: number,
  ): void;
  fill(): void;
  stroke(): void;
};

const PALETTES: Record<Theme | "print", ScorePalette> = {
  print: {
    paper: "#fff",
    ink: "#000",
    muted: "#000",
    staff: "#000",
    accent: "#000",
    accentSoft: "none",
    accentBorder: "none",
    accentGhost: "none",
    playhead: "none",
    selection: "none",
    warning: "none",
  },
  light: {
    paper: "#fdfcf9",
    ink: "#17191d",
    muted: "#646c7a",
    staff: "#5a606d",
    accent: "#2563eb",
    accentSoft: "rgba(37, 99, 235, 0.08)",
    accentBorder: "rgba(37, 99, 235, 0.38)",
    accentGhost: "rgba(37, 99, 235, 0.42)",
    playhead: "rgba(22, 163, 74, 0.26)",
    selection: "rgba(37, 99, 235, 0.2)",
    warning: "#d97706",
  },
  dark: {
    paper: "#161920",
    ink: "#e9ecf2",
    muted: "#8b94a5",
    staff: "#596274",
    accent: "#60a5fa",
    accentSoft: "rgba(96, 165, 250, 0.13)",
    accentBorder: "rgba(96, 165, 250, 0.46)",
    accentGhost: "rgba(96, 165, 250, 0.5)",
    playhead: "rgba(74, 222, 128, 0.32)",
    selection: "rgba(96, 165, 250, 0.3)",
    warning: "#f59e0b",
  },
  sage: {
    paper: "#fbfcf6",
    ink: "#1b2a20",
    muted: "#56675a",
    staff: "#5f7063",
    accent: "#3a7a55",
    accentSoft: "rgba(58, 122, 85, 0.08)",
    accentBorder: "rgba(58, 122, 85, 0.38)",
    accentGhost: "rgba(58, 122, 85, 0.42)",
    playhead: "rgba(217, 148, 30, 0.3)",
    selection: "rgba(58, 122, 85, 0.2)",
    warning: "#b45309",
  },
  classic: {
    paper: "#ffffff",
    ink: "#000000",
    muted: "#4f4f4f",
    staff: "#4a4a4a",
    accent: "#1f3a93",
    accentSoft: "rgba(31, 58, 147, 0.08)",
    accentBorder: "rgba(31, 58, 147, 0.38)",
    accentGhost: "rgba(31, 58, 147, 0.42)",
    playhead: "rgba(22, 163, 74, 0.3)",
    selection: "rgba(31, 58, 147, 0.2)",
    warning: "#b45309",
  },
  nordic: {
    paper: "#2b303b",
    ink: "#e5e9f0",
    muted: "#a3afc3",
    staff: "#6f7d96",
    accent: "#88c0d0",
    accentSoft: "rgba(136, 192, 208, 0.13)",
    accentBorder: "rgba(136, 192, 208, 0.46)",
    accentGhost: "rgba(136, 192, 208, 0.5)",
    playhead: "rgba(163, 190, 140, 0.3)",
    selection: "rgba(136, 192, 208, 0.3)",
    warning: "#ebcb8b",
  },
  synthwave: {
    paper: "#1f162d",
    ink: "#f3ecff",
    muted: "#a896cb",
    staff: "#6f5e98",
    accent: "#ff7edb",
    accentSoft: "rgba(255, 126, 219, 0.13)",
    accentBorder: "rgba(255, 126, 219, 0.46)",
    accentGhost: "rgba(255, 126, 219, 0.5)",
    playhead: "rgba(54, 249, 246, 0.3)",
    selection: "rgba(255, 126, 219, 0.3)",
    warning: "#fede5d",
  },
};

function resolveColor(token: string, palette: ScorePalette): string {
  switch (token) {
    case "ink":
      return palette.ink;
    case "muted":
      return palette.muted;
    case "staff":
      return palette.staff;
    case "accent":
      return palette.accent;
    case "accent-soft":
      return palette.accentSoft;
    case "accent-border":
      return palette.accentBorder;
    case "accent-ghost":
      return palette.accentGhost;
    case "selection":
      return palette.selection;
    case "warning":
      return palette.warning;
    default:
      return token;
  }
}

export function resolveFont(role: string, size: number, musicFont: MusicFontId): string {
  switch (role) {
    case "smufl":
      return `${size}px "${musicFont}", "Leland", "Bravura", serif`;
    case "title":
      return `600 ${size}px Georgia, "Times New Roman", serif`;
    case "serif":
    case "lyric":
      return `${size}px Georgia, "Times New Roman", serif`;
    case "italic":
      return `italic ${size}px Georgia, serif`;
    case "rehearsal":
      return `700 ${size}px "Inter", "Segoe UI Variable Text", system-ui, sans-serif`;
    case "ui":
    default:
      return `500 ${size}px "Inter", "Segoe UI Variable Text", system-ui, sans-serif`;
  }
}

/**
 * Stateless, DPR-aware HTML5 2D Canvas renderer for Rust-generated draw primitives.
 * Draws only the part of the page in `view`: a canvas as wide as a long score would be too large.
 * Resolves semantic colors and SMuFL font metrics instantaneously on theme/font change.
 */
export function renderScene(
  canvas: HTMLCanvasElement,
  ctx: CanvasRenderingContext2D,
  scene: LayoutScene,
  view: PageView,
  theme: Theme,
  musicFont: MusicFontId,
  playheads: readonly Playhead[] = [],
  showBarWarnings = true,
): void {
  const palette = PALETTES[theme];
  const dpr = Math.max(1, window.devicePixelRatio || 1);

  const targetW = Math.round(view.width * dpr);
  const targetH = Math.round(view.height * dpr);
  if (canvas.width !== targetW || canvas.height !== targetH) {
    canvas.width = targetW;
    canvas.height = targetH;
  }
  canvas.style.width = `${view.width}px`;
  canvas.style.height = `${view.height}px`;

  ctx.save();
  if (scene.pages.length > 0) {
    ctx.clearRect(0, 0, targetW, targetH); // the sheets of paper are behind the canvas
  } else {
    ctx.fillStyle = palette.paper;
    ctx.fillRect(0, 0, targetW, targetH);
  }
  ctx.translate(-Math.round(view.left * dpr), -Math.round(view.top * dpr));
  ctx.scale(dpr * view.zoom, dpr * view.zoom);

  for (const head of playheads) {
    drawRoundedRect(ctx, head.x - 13, head.y, 26, head.height, 6);
    ctx.fillStyle = palette.playhead;
    ctx.fill();
  }

  const primitives = showBarWarnings
    ? [...scene.primitives, ...scene.bar_warnings]
    : scene.primitives;
  drawPrimitives(ctx, primitives, scene.staff_space, theme, musicFont);

  ctx.restore();
}

export function drawPrimitives(
  ctx: DrawContext,
  primitives: readonly DrawPrimitive[],
  staffSpace: number,
  theme: Theme | "print",
  musicFont: MusicFontId,
): void {
  for (const p of primitives) {
    drawPrimitive(ctx, p, PALETTES[theme], FONT_METRICS[musicFont], staffSpace, musicFont);
  }
}

function drawRoundedRect(
  ctx: DrawContext,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
): void {
  const radius = Math.min(r, w / 2, h / 2);
  ctx.beginPath();
  ctx.moveTo(x + radius, y);
  ctx.arcTo(x + w, y, x + w, y + h, radius);
  ctx.arcTo(x + w, y + h, x, y + h, radius);
  ctx.arcTo(x, y + h, x, y, radius);
  ctx.arcTo(x, y, x + w, y, radius);
  ctx.closePath();
}

function stemWidth(metrics: SmuflMetrics, staffSpace: number): number {
  return Math.max(1.2, metrics.stemThickness * staffSpace);
}

function stemCenterX(
  noteheadX: number,
  up: boolean,
  metrics: SmuflMetrics,
  staffSpace: number,
): number {
  const halfStem = stemWidth(metrics, staffSpace) * 0.5;
  return up
    ? noteheadX + metrics.stemUpSeX * staffSpace - halfStem
    : noteheadX + metrics.stemDownNwX * staffSpace + halfStem;
}

function drawPrimitive(
  ctx: DrawContext,
  p: DrawPrimitive,
  palette: ScorePalette,
  metrics: SmuflMetrics,
  staffSpace: number,
  musicFont: MusicFontId,
): void {
  switch (p.type) {
    case "Line": {
      ctx.beginPath();
      ctx.strokeStyle = resolveColor(p.color, palette);
      ctx.lineWidth = p.width;
      ctx.lineCap = "round";
      ctx.moveTo(p.x1, p.y1);
      ctx.lineTo(p.x2, p.y2);
      ctx.stroke();
      break;
    }
    case "Rect": {
      drawRoundedRect(ctx, p.x, p.y, p.w, p.h, p.radius);
      if (p.fill) {
        ctx.fillStyle = resolveColor(p.fill, palette);
        ctx.fill();
      }
      if (p.stroke) {
        ctx.strokeStyle = resolveColor(p.stroke, palette);
        ctx.lineWidth = 1;
        ctx.stroke();
      }
      break;
    }
    case "Ellipse": {
      ctx.beginPath();
      ctx.ellipse(p.cx, p.cy, p.rx, p.ry, p.rotation, 0, Math.PI * 2);
      if (p.fill) {
        ctx.fillStyle = resolveColor(p.fill, palette);
        ctx.fill();
      }
      if (p.stroke) {
        ctx.strokeStyle = resolveColor(p.stroke, palette);
        ctx.lineWidth = p.stroke_width || 1;
        ctx.stroke();
      }
      break;
    }
    case "ArcCurve": {
      ctx.beginPath();
      ctx.strokeStyle = resolveColor(p.color, palette);
      ctx.lineWidth = p.width;
      ctx.lineCap = "round";
      ctx.moveTo(p.x1, p.y1);
      ctx.quadraticCurveTo(p.cx, p.cy, p.x2, p.y2);
      ctx.stroke();
      break;
    }
    case "Text": {
      ctx.fillStyle = resolveColor(p.color, palette);
      ctx.font = resolveFont(p.font, p.size, musicFont);
      ctx.textAlign = p.align;
      ctx.textBaseline = "alphabetic";
      ctx.fillText(p.text, p.x, p.y);
      break;
    }
    case "NoteStem": {
      const space = staffSpace * p.scale;
      const stemW = stemWidth(metrics, space);
      const sx = stemCenterX(p.notehead_x, p.up, metrics, space);
      const color = resolveColor(p.color, palette);

      ctx.beginPath();
      ctx.strokeStyle = color;
      ctx.lineWidth = stemW;
      ctx.lineCap = "butt";
      ctx.moveTo(sx, p.y_start);
      ctx.lineTo(sx, p.y_end);
      ctx.stroke();

      if (p.flag_count > 0) {
        const flag = (p.up ? FLAG_UP : FLAG_DOWN)[p.flag_count];
        if (flag) {
          ctx.fillStyle = color;
          ctx.font = resolveFont("smufl", space * 4, musicFont);
          ctx.textAlign = "left";
          ctx.textBaseline = "alphabetic";
          ctx.fillText(flag, sx - stemW * 0.5, p.y_end);
        }
      }
      break;
    }
    case "Brace": {
      const { x, top, bottom, width: w } = p;
      const mid = (top + bottom) / 2;
      const h = bottom - top;
      const tip = x - w;
      ctx.beginPath();
      ctx.fillStyle = resolveColor(p.color, palette);
      ctx.moveTo(x, top);
      ctx.bezierCurveTo(tip - w * 0.9, top + h * 0.2, x + w * 0.6, mid - h * 0.135, tip, mid);
      ctx.bezierCurveTo(x + w * 0.6, mid + h * 0.135, tip - w * 0.9, bottom - h * 0.2, x, bottom);
      ctx.bezierCurveTo(tip - w * 0.4, bottom - h * 0.2, x + w * 1.0, mid + h * 0.135, tip, mid);
      ctx.bezierCurveTo(x + w * 1.0, mid - h * 0.135, tip - w * 0.4, top + h * 0.2, x, top);
      ctx.closePath();
      ctx.fill();
      break;
    }
    case "Beam": {
      const space = staffSpace * p.scale;
      const halfStem = stemWidth(metrics, space) * 0.5;
      const left = stemCenterX(p.x1, p.up, metrics, space) - halfStem;
      const right = stemCenterX(p.x2, p.up, metrics, space) + halfStem;
      const inward = p.up ? p.thickness : -p.thickness;

      ctx.beginPath();
      ctx.fillStyle = resolveColor(p.color, palette);
      ctx.moveTo(left, p.y1);
      ctx.lineTo(right, p.y2);
      ctx.lineTo(right, p.y2 + inward);
      ctx.lineTo(left, p.y1 + inward);
      ctx.closePath();
      ctx.fill();
      break;
    }
  }
}

/**
 * Renders a fixed-size miniature engraved preview of the exact note that will be
 * inserted on Enter (duration, dots, tuplet, accidental, articulations, tie/slur),
 * using the currently active SMuFL font and theme palette.
 */
export function renderNotePreview(
  canvas: HTMLCanvasElement,
  ctx: CanvasRenderingContext2D,
  status: StatusSnapshot,
  theme: Theme,
  musicFont: MusicFontId,
): void {
  const palette = PALETTES[theme];
  const metrics = FONT_METRICS[musicFont];
  const dpr = Math.max(1, window.devicePixelRatio || 1);
  const cssW = 96;
  const cssH = 38;

  const targetW = Math.round(cssW * dpr);
  const targetH = Math.round(cssH * dpr);
  if (canvas.width !== targetW || canvas.height !== targetH) {
    canvas.width = targetW;
    canvas.height = targetH;
    canvas.style.width = `${cssW}px`;
    canvas.style.height = `${cssH}px`;
  }

  ctx.save();
  ctx.scale(dpr, dpr);
  ctx.clearRect(0, 0, cssW, cssH);

  const staffSpace = 7.0;
  const em = staffSpace * 4;
  const isWhole = status.duration_base === "Whole";
  const cy = isWhole ? 20 : 27;
  const noteheadX = 40;

  // Subtle miniature staff lines for immediate pitch/note context
  ctx.beginPath();
  ctx.strokeStyle = palette.accentBorder;
  ctx.globalAlpha = 0.28;
  ctx.lineWidth = 0.85;
  for (const offset of [-staffSpace, 0, staffSpace]) {
    const ly = Math.round(cy + offset) + 0.5;
    if (ly >= 6 && ly <= cssH - 4) {
      ctx.moveTo(8, ly);
      ctx.lineTo(cssW - 8, ly);
    }
  }
  ctx.stroke();
  ctx.globalAlpha = 1;

  const ink = palette.accent;
  const smuflFont = resolveFont("smufl", em, musicFont);

  if (status.grace) {
    // Smaller, but standing on the same line
    ctx.translate(noteheadX * 0.4, cy * 0.4);
    ctx.scale(0.6, 0.6);
  }

  // Accidental (left of notehead)
  if (status.accidental) {
    ctx.fillStyle = ink;
    ctx.font = smuflFont;
    ctx.textAlign = "right";
    ctx.textBaseline = "alphabetic";
    ctx.fillText(ACC_GLYPH[status.accidental], noteheadX - 3, cy);
  }

  // Notehead
  const head =
    status.duration_base === "Whole"
      ? NOTEHEAD_WHOLE
      : status.duration_base === "Half"
        ? NOTEHEAD_HALF
        : NOTEHEAD_BLACK;

  ctx.fillStyle = ink;
  ctx.font = smuflFont;
  ctx.textAlign = "left";
  ctx.textBaseline = "alphabetic";
  ctx.fillText(head, noteheadX, cy);

  // Stem & flag
  const flagCount =
    status.duration_base === "Eighth"
      ? 1
      : status.duration_base === "Sixteenth"
        ? 2
        : status.duration_base === "ThirtySecond"
          ? 3
          : status.duration_base === "SixtyFourth"
            ? 4
            : 0;

  let dotStartX = noteheadX + (isWhole ? 14 : metrics.stemUpSeX * staffSpace + 4);
  if (!isWhole) {
    const stemW = Math.max(1.1, metrics.stemThickness * staffSpace);
    const sx = noteheadX + metrics.stemUpSeX * staffSpace - stemW * 0.5;
    const yStart = cy - 1.2;
    const yEnd = cy - 20;

    ctx.beginPath();
    ctx.strokeStyle = ink;
    ctx.lineWidth = stemW;
    ctx.lineCap = "butt";
    ctx.moveTo(sx, yStart);
    ctx.lineTo(sx, yEnd);
    ctx.stroke();

    if (flagCount > 0) {
      const flag = FLAG_UP[flagCount];
      if (flag) {
        ctx.fillStyle = ink;
        ctx.font = smuflFont;
        ctx.textAlign = "left";
        ctx.textBaseline = "alphabetic";
        ctx.fillText(flag, sx - stemW * 0.5, yEnd);
      }
      dotStartX = Math.max(dotStartX, sx + 9);
    }
  }

  // Augmentation dots
  for (let d = 0; d < status.dots; d++) {
    ctx.fillStyle = ink;
    ctx.font = smuflFont;
    ctx.textAlign = "left";
    ctx.textBaseline = "alphabetic";
    ctx.fillText(AUG_DOT, dotStartX + d * 5, cy - staffSpace * 0.15);
  }

  // Tuplet number
  if (status.tuplet) {
    ctx.fillStyle = ink;
    ctx.font = resolveFont("italic", 9.5, musicFont);
    ctx.textAlign = "center";
    ctx.textBaseline = "alphabetic";
    ctx.fillText(String(status.tuplet), noteheadX - 6, isWhole ? 11 : 12);
  }

  // Articulations below notehead
  const headCenterX = noteheadX + (isWhole ? 5.5 : metrics.stemUpSeX * staffSpace * 0.5);
  let ay = cy + 6;
  ctx.fillStyle = ink;
  ctx.font = smuflFont;
  ctx.textAlign = "center";
  ctx.textBaseline = "alphabetic";
  if (status.staccato) {
    ctx.fillText(ART_STACCATO_BELOW, headCenterX, ay);
    ay += 4;
  }
  if (status.tenuto) {
    ctx.fillText(ART_TENUTO_BELOW, headCenterX, ay);
    ay += 4;
  }
  if (status.accent) {
    ctx.fillText(ART_ACCENT_BELOW, headCenterX, ay + 1);
  }

  // Tie / slur preview arc
  if (status.tie || status.slur) {
    ctx.beginPath();
    ctx.strokeStyle = status.tie ? ink : palette.muted;
    ctx.lineWidth = 1.2;
    ctx.lineCap = "round";
    ctx.moveTo(headCenterX + 4, cy + 4);
    ctx.quadraticCurveTo(headCenterX + 14, cy + 10, headCenterX + 24, cy + 4);
    ctx.stroke();
  }

  ctx.restore();
}

/**
 * Renders a fixed-size miniature SMuFL clef indicator on 5 faint staff lines,
 * matching the active music font and theme palette.
 */
export function renderClefPreview(
  canvas: HTMLCanvasElement,
  ctx: CanvasRenderingContext2D,
  clef: ClefType,
  theme: Theme,
  musicFont: MusicFontId,
): void {
  const palette = PALETTES[theme];
  const dpr = Math.max(1, window.devicePixelRatio || 1);
  const cssW = 58;
  const cssH = 38;

  const targetW = Math.round(cssW * dpr);
  const targetH = Math.round(cssH * dpr);
  if (canvas.width !== targetW || canvas.height !== targetH) {
    canvas.width = targetW;
    canvas.height = targetH;
    canvas.style.width = `${cssW}px`;
    canvas.style.height = `${cssH}px`;
  }

  ctx.save();
  ctx.scale(dpr, dpr);
  ctx.clearRect(0, 0, cssW, cssH);

  const staffSpace = 5.0;
  const staffTop = 9;

  ctx.beginPath();
  ctx.strokeStyle = palette.staff;
  ctx.globalAlpha = 0.35;
  ctx.lineWidth = 0.85;
  for (let line = 0; line < 5; line++) {
    const ly = Math.round(staffTop + line * staffSpace) + 0.5;
    ctx.moveTo(8, ly);
    ctx.lineTo(cssW - 8, ly);
  }
  ctx.stroke();
  ctx.globalAlpha = 1;

  const gy =
    clef === "Treble"
      ? staffTop + 3 * staffSpace
      : clef === "Bass" || clef === "Tenor"
        ? staffTop + 1 * staffSpace
        : staffTop + 2 * staffSpace;

  ctx.fillStyle = palette.ink;
  ctx.font = resolveFont("smufl", staffSpace * 4, musicFont);
  ctx.textAlign = "center";
  ctx.textBaseline = "alphabetic";
  ctx.fillText(CLEF_GLYPH[clef], cssW * 0.5, gy);

  ctx.restore();
}
