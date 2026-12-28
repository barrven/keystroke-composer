import { getVersion } from "@tauri-apps/api/app";
import { isTauriRuntime } from "./bridge";

/**
 * Help > Send Feedback. Posts to the feedback inbox of barrven.com, whose API is described in
 * modules/feedback/docs/api.md of the barrven.com repository.
 */

const ENDPOINT = "https://barrven.com/api/feedback"; // also allowed by the CSP in tauri.conf.json
/** The key is made for this name; the server refuses any other. */
const PRODUCT = "Keystroke Composer";
const TIMEOUT_MS = 20_000;

interface FeedbackHost {
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface FeedbackDialog {
  open(): void;
  /** Whether a key pressed on `target` belongs to the dialog. */
  owns(target: EventTarget | null): boolean;
}

function systemName(): string {
  const agent = navigator.userAgent;
  if (agent.includes("Windows")) return "Windows";
  if (agent.includes("Mac")) return "macOS";
  return agent.includes("Linux") ? "Linux" : "Unknown";
}

/** Sends the feedback, or throws an error with a message for the user. */
async function send(payload: Record<string, string>): Promise<void> {
  let response: Response;
  try {
    response = await fetch(ENDPOINT, {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Feedback-Key": __FEEDBACK_KEY__ },
      body: JSON.stringify(payload),
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
  } catch (err) {
    throw new Error(
      err instanceof DOMException && err.name === "TimeoutError"
        ? "barrven.com did not answer in time. Your feedback may still have arrived."
        : "Could not reach barrven.com. Check your internet connection.",
    );
  }
  if (response.ok) return;
  switch (response.status) {
    case 401:
    case 403:
      throw new Error("This version of the app can no longer send feedback.");
    case 429:
      throw new Error("Too much feedback was sent recently. Try again later.");
    case 413:
    case 422:
      throw new Error("barrven.com did not accept this. Check the message and email address.");
    default:
      throw new Error("barrven.com had a problem. Try again later.");
  }
}

export function createFeedbackDialog(host: FeedbackHost): FeedbackDialog {
  const byId = (id: string) => document.getElementById(id)!;
  const dialog = byId("dialog-feedback") as HTMLDialogElement;
  const form = byId("feedback-form") as HTMLFormElement;
  const type = byId("feedback-type") as HTMLSelectElement;
  const message = byId("feedback-message") as HTMLTextAreaElement;
  const email = byId("feedback-email") as HTMLInputElement;
  const about = byId("feedback-about");
  const error = byId("feedback-error");
  const submit = byId("feedback-send") as HTMLButtonElement;

  const system = systemName();
  let version = "development";
  let sending = false;

  function showError(text: string): void {
    error.textContent = text;
    error.classList.toggle("hidden", text === "");
  }

  function setSending(on: boolean): void {
    sending = on;
    // Not `disabled`: that would drop the focus, and keys would then edit the score behind.
    submit.setAttribute("aria-disabled", String(on));
    submit.textContent = on ? "Sending…" : "Send";
    message.readOnly = on;
    email.readOnly = on;
  }

  async function submitFeedback(): Promise<void> {
    if (sending) return;
    if (!__FEEDBACK_KEY__) {
      showError("This copy of the app was built without a feedback key, so it can't send.");
      return;
    }
    showError("");
    setSending(true);
    try {
      await send({
        product: PRODUCT,
        version,
        client: "native",
        type: type.value,
        message: message.value.trim(),
        contact_email: email.value.trim(),
        platform: system,
      });
      form.reset();
      dialog.close();
      host.toast("Feedback sent. Thank you!");
    } catch (err) {
      const text = err instanceof Error ? err.message : String(err);
      showError(text);
      if (!dialog.open) host.toast(text);
    } finally {
      setSending(false);
    }
  }

  function describe(): void {
    about.textContent =
      `Goes to barrven.com with the app version (${version}) and your system (${system}). ` +
      "Your score is not sent.";
  }

  message.addEventListener("input", () => {
    message.setCustomValidity(message.value.trim() ? "" : "Write a message first.");
  });
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    void submitFeedback();
  });
  byId("feedback-cancel").addEventListener("click", () => dialog.close());
  dialog.addEventListener("close", () => host.focusScore());
  dialog.addEventListener("keydown", (e) => {
    if (e.key === "F5" || e.key === "F1") e.preventDefault(); // would reload the page or open help
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
      e.preventDefault();
      if (!e.repeat) form.requestSubmit();
    }
  });

  return {
    open: () => {
      if (dialog.open) return;
      if (!sending) showError("");
      describe();
      dialog.showModal();
      message.focus();
      if (!isTauriRuntime()) return;
      void getVersion()
        .then((number) => {
          version = number;
          describe();
        })
        .catch(() => {});
    },
    owns: (target) => target instanceof Node && dialog.contains(target),
  };
}
