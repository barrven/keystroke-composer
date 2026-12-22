import { getCurrentWindow } from "@tauri-apps/api/window";
import { message, open, save } from "@tauri-apps/plugin-dialog";
import {
  applyCommand,
  exportPdf,
  isTauriRuntime,
  openScore,
  printLayout,
  saveScore,
} from "./bridge";
import { clearPrintView, preparePrintView } from "./print";
import type { EditorFrame, MusicFontId, PaperSize } from "./types";

/** The first filter is the default. Rust picks the format from the extension. */
const SAVE_FILTERS = [
  { name: "MusicXML", extensions: ["musicxml", "xml"] },
  { name: "Compressed MusicXML", extensions: ["mxl"] },
  { name: "Keystroke Composer", extensions: ["ksc"] },
];
const OPEN_FILTERS = [
  { name: "Scores", extensions: ["musicxml", "xml", "mxl", "nwc", "nwctxt", "ksc"] },
];
/** Longest list a message box can show without outgrowing small screens. */
const MAX_LISTED = 15;

const NEW_SCORE_NAME = "Untitled Score.musicxml";

interface FileHost {
  frame(): EditorFrame | null;
  update(frame: EditorFrame): void;
  toast(text: string): void;
  printSettings(): { paper: PaperSize; musicFont: MusicFontId };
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
      }),

    open: () =>
      run(async () => {
        if (!(await settleUnsaved())) return;
        const path = await open({ title: "Open score", filters: OPEN_FILTERS });
        if (path === null) return;
        const frame = await openScore(path);
        host.update(frame);
        newName = path.replace(/\.[^./\\]+$/, ".musicxml");
        host.toast(`Opened ${basename(path)}`);
        host.showUnsupported(basename(path), frame.unsupported);
      }),

    print: () =>
      run(async () => {
        const { paper, musicFont } = host.printSettings();
        await preparePrintView(await printLayout(paper), paper, musicFont);
        // The view stays in place: the print dialog may still redraw it after this returns.
        window.print();
      }),

    exportPdf: () =>
      run(async () => {
        const { paper, musicFont } = host.printSettings();
        const job = await printLayout(paper);
        const current = host.frame()?.file_path;
        const name = job.title.replace(/[<>:"/\\|?*\x00-\x1f]/g, "").trim() || "Score";
        const path = await save({
          title: "Export as PDF",
          defaultPath: current ? current.replace(/(\.[^./\\]+)?$/, ".pdf") : `${name}.pdf`,
          filters: [{ name: "PDF", extensions: ["pdf"] }],
        });
        if (path === null) return;
        await preparePrintView(job, paper, musicFont);
        try {
          host.toast(`Exported to ${await exportPdf(path, paper)}`);
        } finally {
          clearPrintView();
        }
      }),

    close: () =>
      run(async () => {
        if (await settleUnsaved()) await getCurrentWindow().destroy();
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
