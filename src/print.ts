import { drawPrimitives, type DrawContext } from "./canvas";
import type { MusicFontId, PaperSize, PrintJob } from "./types";

const SVG_NS = "http://www.w3.org/2000/svg";

/**
 * Records canvas drawing calls as SVG elements, so that pages stay sharp at any printer
 * resolution while sharing the editor's drawing code.
 */
class SvgContext implements DrawContext {
  fillStyle: DrawContext["fillStyle"] = "#000";
  strokeStyle: DrawContext["strokeStyle"] = "#000";
  lineWidth = 1;
  lineCap: CanvasLineCap = "butt";
  font = "";
  textAlign: CanvasTextAlign = "left";
  textBaseline: CanvasTextBaseline = "alphabetic";
  private path: string[] = [];

  constructor(private readonly target: SVGElement) {}

  beginPath(): void {
    this.path = [];
  }

  moveTo(x: number, y: number): void {
    this.path.push(`M${num(x)} ${num(y)}`);
  }

  lineTo(x: number, y: number): void {
    this.path.push(`L${num(x)} ${num(y)}`);
  }

  quadraticCurveTo(cx: number, cy: number, x: number, y: number): void {
    this.path.push(`Q${num(cx)} ${num(cy)} ${num(x)} ${num(y)}`);
  }

  bezierCurveTo(ax: number, ay: number, bx: number, by: number, x: number, y: number): void {
    this.path.push(`C${num(ax)} ${num(ay)} ${num(bx)} ${num(by)} ${num(x)} ${num(y)}`);
  }

  closePath(): void {
    this.path.push("Z");
  }

  /** Only full ellipses, which is all the score uses. */
  ellipse(cx: number, cy: number, rx: number, ry: number, rotation: number): void {
    const dx = rx * Math.cos(rotation);
    const dy = rx * Math.sin(rotation);
    const degrees = (rotation * 180) / Math.PI;
    const arc = `A${num(rx)} ${num(ry)} ${num(degrees)} 0 1`;
    this.path.push(
      `M${num(cx - dx)} ${num(cy - dy)}`,
      `${arc} ${num(cx + dx)} ${num(cy + dy)}`,
      `${arc} ${num(cx - dx)} ${num(cy - dy)}Z`,
    );
  }

  /** Only the corners of axis-aligned rounded rectangles, where the arc is a quarter circle. */
  arcTo(x1: number, y1: number, x2: number, y2: number, r: number): void {
    const towards = (from: number, to: number) => from + Math.sign(to - from) * r;
    this.path.push(`Q${num(x1)} ${num(y1)} ${num(towards(x1, x2))} ${num(towards(y1, y2))}`);
  }

  fill(): void {
    this.add("path", { d: this.path.join(""), fill: String(this.fillStyle) });
  }

  stroke(): void {
    this.add("path", {
      d: this.path.join(""),
      fill: "none",
      stroke: String(this.strokeStyle),
      "stroke-width": num(this.lineWidth),
      "stroke-linecap": this.lineCap,
    });
  }

  fillText(text: string, x: number, y: number): void {
    const anchor =
      this.textAlign === "center" ? "middle" : this.textAlign === "right" ? "end" : "start";
    const el = this.add("text", {
      x: num(x),
      y: num(y),
      fill: String(this.fillStyle),
      "text-anchor": anchor,
    });
    el.style.font = this.font;
    el.textContent = text;
  }

  private add(name: "path" | "text", attributes: Record<string, string>): SVGElement {
    const el = document.createElementNS(SVG_NS, name);
    for (const [key, value] of Object.entries(attributes)) el.setAttribute(key, value);
    this.target.append(el);
    return el;
  }
}

function num(value: number): string {
  return String(Math.round(value * 1000) / 1000);
}

/** Fills the print view, which replaces the app on paper and is never shown on screen. */
export async function preparePrintView(
  job: PrintJob,
  paper: PaperSize,
  musicFont: MusicFontId,
): Promise<void> {
  const { layout } = job;
  const pages = layout.pages.map((page) => {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("viewBox", `0 0 ${layout.width} ${layout.height}`);
    for (const block of page.blocks) {
      const group = document.createElementNS(SVG_NS, "g");
      group.setAttribute(
        "transform",
        `translate(${num(block.x)} ${num(block.y)}) scale(${block.scale})`,
      );
      drawPrimitives(new SvgContext(group), block.primitives, layout.staff_space, "print", musicFont);
      svg.append(group);
    }
    return svg;
  });

  const size = document.createElement("style");
  size.textContent =
    `@page { size: ${paper === "Letter" ? "letter" : "A4"} portrait; margin: 0; }` +
    `#print-view svg { width: ${layout.width}pt; height: ${layout.height - 0.5}pt; }`;
  document.getElementById("print-view")!.replaceChildren(size, ...pages);
  // Hidden text doesn't load its font, and printing doesn't wait for one.
  await document.fonts.load(`48px "${musicFont}"`);
}

export function clearPrintView(): void {
  document.getElementById("print-view")!.replaceChildren();
}
