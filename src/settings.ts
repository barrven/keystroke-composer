import { changeSettings, getSettings, tryVolume } from "./bridge";
import type { Settings, StartingStaves } from "./types";

/**
 * File > Settings: what holds for the whole app. How the score looks is in the View menu. Every
 * change is applied and saved at once.
 */

interface SettingsHost {
  changed(settings: Settings): void;
  toast(message: string): void;
  /** Gives the keyboard back to the score. */
  focusScore(): void;
}

export interface SettingsWindow {
  toggle(): void;
  current(): Settings;
  /** For the settings that are not in the window but in the View menu. */
  change(changes: Partial<Settings>): Promise<void>;
  /** Whether a key pressed on `target` belongs to the window. */
  owns(target: EventTarget | null): boolean;
}

/** The same as `Settings::default` in Rust, for the moment before the saved ones arrive. */
const USUAL: Settings = {
  entry_sounds: true,
  volume: 100,
  alt_enters_note: true,
  autosave_seconds: 60,
  bar_number_interval: 0,
  new_score: { staves: "TrebleAndBass", tempo: 120, composer: "" },
};

export function createSettingsWindow(host: SettingsHost): SettingsWindow {
  const byId = (id: string) => document.getElementById(id)!;
  const dialog = byId("dialog-settings") as HTMLDialogElement;
  const volume = byId("setting-volume") as HTMLInputElement;
  const volumeText = byId("setting-volume-text");
  const entrySounds = byId("setting-entry-sounds") as HTMLInputElement;
  const altEntersNote = byId("setting-alt") as HTMLInputElement;
  const staves = byId("setting-staves") as HTMLSelectElement;
  const tempo = byId("setting-tempo") as HTMLInputElement;
  const composer = byId("setting-composer") as HTMLInputElement;
  const autosave = byId("setting-autosave") as HTMLSelectElement;

  let settings = USUAL;

  function show(): void {
    volume.value = String(settings.volume);
    volumeText.textContent = `${settings.volume}%`;
    entrySounds.checked = settings.entry_sounds;
    altEntersNote.checked = settings.alt_enters_note;
    staves.value = settings.new_score.staves;
    tempo.value = String(settings.new_score.tempo);
    composer.value = settings.new_score.composer;
    const seconds = String(settings.autosave_seconds);
    if (![...autosave.options].some((o) => o.value === seconds)) {
      autosave.add(new Option(`Every ${seconds} seconds`, seconds)); // set in the file by hand
    }
    autosave.value = seconds;
  }

  function take(next: Settings): void {
    settings = next;
    show();
    host.changed(next);
  }

  /** What the window says now. A tempo that isn't one stays as it was. */
  function entered(): Settings {
    return {
      ...settings,
      entry_sounds: entrySounds.checked,
      volume: Number(volume.value),
      alt_enters_note: altEntersNote.checked,
      autosave_seconds: Number(autosave.value),
      new_score: {
        staves: staves.value as StartingStaves,
        tempo: tempo.value !== "" && tempo.checkValidity() ? Number(tempo.value) : settings.new_score.tempo,
        composer: composer.value,
      },
    };
  }

  function apply(): void {
    take(entered());
    changeSettings(settings).catch((err) => host.toast(String(err)));
  }

  volume.addEventListener("input", () => {
    volumeText.textContent = `${volume.value}%`;
    tryVolume(Number(volume.value)).catch((err) => host.toast(String(err)));
  });
  dialog.addEventListener("change", apply);
  byId("settings-form").addEventListener("submit", (e) => {
    e.preventDefault();
    dialog.close();
  });
  dialog.addEventListener("close", () => {
    // Esc closes the window without the event for a field that was still being typed in.
    if (JSON.stringify(entered()) !== JSON.stringify(settings)) apply();
    host.focusScore();
  });
  dialog.addEventListener("keydown", (e) => {
    if (e.key === "F1") e.preventDefault(); // would open help
    if ((e.ctrlKey || e.metaKey) && e.key === ",") {
      e.preventDefault();
      if (!e.repeat) dialog.close();
    }
  });

  getSettings()
    .then((saved) => saved && take(saved))
    .catch((err) => host.toast(String(err)));

  return {
    toggle: () => {
      if (dialog.open) {
        dialog.close();
        return;
      }
      show();
      dialog.showModal();
      volume.focus();
    },
    current: () => settings,
    change: (changes) => {
      take({ ...settings, ...changes });
      return changeSettings(settings);
    },
    owns: (target) => target instanceof Node && dialog.contains(target),
  };
}
