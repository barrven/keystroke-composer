# AGENTS.md

Single source of truth for AI coding assistants working in this repository (Claude Code, Codex, Cursor, Antigravity, Copilot, OpenCode, etc.).

## Start of Session

1. Read `STATUS.md` for current milestone progress, settled decisions, and known gotchas.
2. Reference `keystroke-composer-spec.md` for architectural goals and format details.
3. Keep changes small, focused, and aligned with the current milestone.

## Architecture Invariants

- **Strict separation of concerns:**
  - `src-tauri/src/` owns the canonical `Score` AST, editing commands, undo/redo stack, file I/O (`.musicxml` by default, `.mxl`, `.ksc`, `.nwctxt`/`.nwc` and `.mscz`/`.mscx` and `.musx` import, future `.mid`), spatial layout engine, and (Milestone 2+) SoundFont audio engine.
  - `src/` is a thin **Vanilla TypeScript + HTML5 2D Canvas** client. Do **not** introduce heavy UI frameworks (React, Vue, Svelte, etc.) or duplicate musical/layout rules in TypeScript.
- **Stream-based AST:** Each `Staff` holds a flat `Vec<StaffItem>` (NoteWorthy-style), not nested measure trees. Resolve diatonic `Pos` relative to the current clef's center line (`0` = center line: Bass D3, Treble B4, Alto C4, Tenor A3).
- **Keyboard-first editing:** No modal dialogs required during composition. Every core action must be reachable via single keystrokes or simple `Ctrl` chords.
- **IPC performance:** Prefer compact draw-primitive payloads (glyphs + coordinates) from Rust to Canvas; avoid shipping heavy full-score JSON on every keystroke once scores grow.

## Coding Conventions

- **Rust (`src-tauri/`):**
  - Keep core domain modules (`model`, `editor`, `layout`, `ksc`) decoupled from Tauri command wrappers in `lib.rs` so they compile and run cleanly under `cargo test` without WebView dependencies.
  - Add focused unit tests alongside new AST, pitch, layout, or parser logic.
  - Use explicit, versioned serialization for `.ksc` (`format_version` field).
- **TypeScript (`src/`):**
  - Keep `strict: true` clean (`npm run typecheck`).
  - Keep rendering deterministic and DPR-aware (`window.devicePixelRatio`).
  - Keep `src/keymap.ts` aligned with the spec and `README.md`.

## Commands

```powershell
# Rust unit tests
cd src-tauri && cargo test

# Frontend typecheck & build
npm run typecheck
npm run build

# Tauri dev / release
npm run tauri dev
npm run tauri build
```

## End of Session

- Update `STATUS.md` whenever you complete a feature, make a design decision, or hit a non-obvious gotcha. Keep it concise—don't duplicate git history.
- Keep `README.md` accurate if setup commands, layout, or hotkeys change.
