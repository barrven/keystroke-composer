import { cancelImport, importPdf } from "./bridge";
import type { EditorFrame } from "./types";

/** The window that is open while sheet music is read from a PDF file. */
export function createPdfImport() {
  const dialog = document.getElementById("dialog-import") as HTMLDialogElement;
  const status = document.getElementById("import-status")!;
  const bar = document.getElementById("import-progress") as HTMLProgressElement;
  const cancel = document.getElementById("import-cancel") as HTMLButtonElement;
  let reading = false;

  // Escape and the button both close the dialog. It stays until the reader has stopped.
  function stop(event: Event): void {
    if (!reading) return;
    event.preventDefault();
    cancel.disabled = true;
    status.textContent = "Stopping…";
    void cancelImport();
  }
  dialog.addEventListener("cancel", stop);
  cancel.addEventListener("click", stop);

  return {
    /** Whether a key pressed on `target` belongs to the window. */
    owns: (target: EventTarget | null) => target instanceof Node && dialog.contains(target),

    /** Returns null if the user canceled it. */
    async read(path: string): Promise<EditorFrame | null> {
      reading = true;
      cancel.disabled = false;
      status.textContent = "Getting ready…";
      bar.value = 0;
      dialog.showModal();
      try {
        return await importPdf(path, ({ page, pages, done }) => {
          bar.value = done;
          if (!cancel.disabled) status.textContent = `Page ${page} of ${pages}`;
        });
      } finally {
        reading = false;
        dialog.close();
      }
    },
  };
}
