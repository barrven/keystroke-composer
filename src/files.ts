import { getCurrentWindow } from "@tauri-apps/api/window";
import { message, open, save } from "@tauri-apps/plugin-dialog";
import {
  applyCommand,
  discardWork,
  exportPdf,
  exportScore,
  findUnsavedWork,
  finishSession,
  isTauriRuntime,
  openScore,
  printLayout,
  recoverWork,
  saveScore,
} from "./bridge";
import { clearPrintView, preparePrintView } from "./print";
import type { EditorFrame, ExportFormat, MusicFontId, PrintOptions } from "./types";

/** The first filter is the default. Rust picks the format from the extension. */
const SAVE_FILTERS = [
  { name: "MusicXML", extensions: ["musicxml", "xml"] },
  { name: "Compressed MusicXML", extensions: ["mxl"] },
  { name: "Keystroke Composer", extensions: ["ksc"] },
];
const SCORES = ["musicxml", "xml", "mxl", "mscz", "mscx", "musx", "nwc", "nwctxt", "ksc"];
const OPEN_FILTERS = [
  { name: "Scores and PDF", extensions: [...SCORES, "pdf"] },
  { name: "Scores", extensions: SCORES },
  { name: "Sheet music as PDF", extensions: ["pdf"] },
];
const EXPORTS: Record<ExportFormat, { name: string; extension: string }> = {
  NoteWorthy: { name: "NoteWorthy text", extension: "nwctxt" },
  Midi: { name: "MIDI", extension: "mid" },
};
/** Longest list a message box can show without outgrowing small screens. */
const MAX_LISTED = 15;

const NEW_SCORE_NAME = "Untitled Score.musicxml";

interface FileHost {
  frame(): EditorFrame | null;
  update(frame: EditorFrame): void;
  toast(text: string): void;
  musicFont(): MusicFontId;
  /** Reads a PDF file and shows how far it is. Returns null if the user canceled it. */
  readPdf(path: string): Promise<EditorFrame | null>;
  /** Asks to compare a score with the PDF file that it was read from. */
  showProofreading(fileName: string): void;
  /** Lists what an opened file had that the score could not keep. Hides the list when empty. */
  showUnsupported(fileName: string, unsupported: string[]): void;
}

export function basename(filePath: string): string {
  const parts = filePath.split(/[/\\]/);
  return parts[parts.length - 1] || filePath;
}

/** New, Open, Save, Save As, printing and closing, with the system's own file pickers. */
export function createFileActions(host: FileHost) {
  // Shortcuts still reach the page while a system dialog is open, so allow one action at a time.
  let busy = false;
  /** Name offered when the score has no file of its own yet. */
  let newName = NEW_SCORE_NAME;
  /** The file the score was read from, whatever it is saved as since. */
  let openedPath: string | null = null;

  async function run(action: () => Promise<void>): Promise<void> {
    if (busy) return;
    if (!isTauriRuntime()) {
      host.toast("Files need the desktop app (npm run tauri dev).");
      return;
    }
    busy = true;
    try {
      await action();
    } catch (err) {
      const text = err instanceof Error ? err.message : String(err);
      await message(text, { title: "Keystroke Composer", kind: "error" }).catch(() =>
        host.toast(text),
      );
    } finally {
      busy = false;
    }
  }

  /** A name next to the score's own file, or one made from `title` when it has none. */
  function exportName(title: string, extension: string, part: string | null = null): string {
    const allowed = (text: string) => text.replace(/[<>:"/\\|?*\x00-\x1f]/g, "").trim();
    const ending = `${part ? ` - ${allowed(part)}` : ""}.${extension}`;
    const current = host.frame()?.file_path;
    if (current) return current.replace(/(\.[^./\\]+)?$/, () => ending);
    return `${allowed(title) || "Score"}${ending}`;
  }

  /** Returns whether the score was saved. */
  async function saveCurrent(as: boolean): Promise<boolean> {
    const current = host.frame()?.file_path ?? null;
    if (current !== null && !as) return saveTo(current);
    return saveToPicked(current ?? newName);
  }

  async function saveToPicked(suggested: string): Promise<boolean> {
    const path = await save({
      title: "Save score",
      defaultPath: suggested,
      filters: SAVE_FILTERS,
    });
    return path !== null && saveTo(path);
  }

  async function saveTo(path: string): Promise<boolean> {
    let outcome = await saveScore(path, false);
    if (outcome.needs_confirmation) {
      const answer = await message(
        `Keystroke Composer can't keep everything in ${basename(path)}. ` +
          `Replacing the file will remove:\n\n${bulletList(outcome.frame.unsupported)}`,
        {
          title: "Replace the original file?",
          kind: "warning",
          buttons: { yes: "Save a copy", no: "Replace", cancel: "Cancel" },
        },
      );
      if (answer === "Save a copy") return saveToPicked(copyName(path));
      if (answer !== "Replace") return false;
      outcome = await saveScore(path, true);
    }
    host.update(outcome.frame);
    host.toast(`Saved to ${outcome.frame.file_path}`);
    return true;
  }

  /** Offers to save unsaved work. Returns whether it is fine to go on. */
  async function settleUnsaved(): Promise<boolean> {
    const frame = host.frame();
    if (!frame?.status.dirty) return true;
    const name = frame.file_path ? basename(frame.file_path) : "this score";
    const answer = await message(`Save your changes to ${name}?`, {
      title: "Unsaved changes",
      kind: "warning",
      buttons: { yes: "Save", no: "Don't save", cancel: "Cancel" },
    });
    if (answer === "Save") return saveCurrent(false);
    return answer === "Don't save";
  }

  return {
    save: (as: boolean) =>
      run(async () => {
        await saveCurrent(as);
      }),

    newScore: () =>
      run(async () => {
        if (!(await settleUnsaved())) return;
        host.update(await applyCommand({ action: "NewScore" }));
        host.showUnsupported("", []);
        newName = NEW_SCORE_NAME;
        openedPath = null;
      }),

    open: () =>
      run(async () => {
        if (!(await settleUnsaved())) return;
        const path = await open({ title: "Open score", filters: OPEN_FILTERS });
        if (path === null) return;
        const isPdf = /\.pdf$/i.test(path);
        const frame = isPdf ? await host.readPdf(path) : await openScore(path);
        if (frame === null) return;
        host.update(frame);
        newName = path.replace(/\.[^./\\]+$/, ".musicxml");
        openedPath = path;
        host.toast(`Opened ${basename(path)}`);
        if (isPdf) host.showProofreading(basename(path));
        else host.showUnsupported(basename(path), frame.unsupported);
      }),

    print: (options: PrintOptions) =>
      run(async () => {
        await preparePrintView(await printLayout(options), options.paper, host.musicFont());
        // The view stays in place: the print dialog may still redraw it after this returns.
        window.print();
      }),

    exportPdf: (options: PrintOptions) =>
      run(async () => {
        const { paper } = options;
        const job = await printLayout(options);
        const path = await save({
          title: "Export as PDF",
          defaultPath: exportName(job.title, "pdf", job.part),
          filters: [{ name: "PDF", extensions: ["pdf"] }],
        });
        if (path === null) return;
        await preparePrintView(job, paper, host.musicFont());
        try {
          host.toast(`Exported to ${await exportPdf(path, paper)}`);
        } finally {
          clearPrintView();
        }
      }),

    exportAs: (format: ExportFormat) =>
      run(async () => {
        const { name, extension } = EXPORTS[format];
        const path = await save({
          title: `Export as ${name}`,
          defaultPath: exportName(basename(newName).replace(/\.[^.]+$/, ""), extension),
          filters: [{ name, extensions: [extension] }],
        });
        if (path === null) return;
        if (openedPath !== null && path.toLowerCase() === openedPath.toLowerCase()) {
          throw new Error(
            `${basename(path)} is the file this score was opened from, and it can hold more than ` +
              "an export does. Nothing was exported. Choose another name.",
          );
        }
        const exported = await exportScore(path, format);
        const notes = exported.differences.length
          ? `. Different there: ${exported.differences.join("; ")}`
          : "";
        host.toast(`Exported to ${exported.path}${notes}`);
      }),

    close: () =>
      run(async () => {
        if (!(await settleUnsaved())) return;
        // At worst, the next start offers work that is already saved.
        await finishSession().catch(() => {});
        await getCurrentWindow().destroy();
      }),

    /** Offers work that was not saved when the app ended by itself, one score after the other. */
    offerRecovery: () =>
      run(async () => {
        for (;;) {
          const found = await findUnsavedWork();
          if (!found) return;
          const name = found.file_path ? basename(found.file_path) : found.title || "Untitled Score";
          const when = new Date(found.saved_at * 1000).toLocaleString([], {
            dateStyle: "medium",
            timeStyle: "short",
          });
          const answer = await message(
            `The app closed before your changes to ${name} were saved. There is a copy from ${when}.`,
            {
              title: "Recover unsaved work?",
              kind: "warning",
              buttons: { yes: "Recover", no: "Delete the copy", cancel: "Ask me later" },
            },
          );
          if (answer === "Recover") {
            host.update(await recoverWork(found.id));
            host.toast(`Recovered ${name}. Save it to keep it.`);
            return;
          }
          if (answer !== "Delete the copy") return;
          await discardWork(found.id);
        }
      }),
  };
}

/** `song.musicxml` becomes `song (copy).musicxml`. */
function copyName(path: string): string {
  return path.replace(/(\.[^./\\]+)?$/, " (copy)$1");
}

function bulletList(items: string[]): string {
  const lines = items.slice(0, MAX_LISTED).map((item) => `\u2022 ${item}`);
  if (items.length > MAX_LISTED) lines.push(`and ${items.length - MAX_LISTED} more`);
  return lines.join("\n");
}
