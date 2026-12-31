# Project Status

Living tracker for **Keystroke Composer**—state, decisions, and learnings in one place. Keep entries concise.

## Current State

- **Active Milestone:** Milestone 2 — SoundFont Audio Engine (`rustysynth` + `cpal`)
- **Status:** Realistic instruments, mixer, auditioning, playhead and hairpins, fermatas and D.C./D.S. work
- **Done:**
  - Read and analyzed `keystroke-composer-spec.md`
  - Established minimal LLM-agnostic doc layout (`AGENTS.md`, `CLAUDE.md` shim, `README.md`, `STATUS.md`)
  - Scaffolded Tauri v2 + Vite + TypeScript project structure (`package.json`, `tsconfig.json`, `vite.config.ts`, `index.html`, `src-tauri/Cargo.toml`, `tauri.conf.json`, `capabilities/default.json`, placeholder `icons/icon.{png,ico}`)
  - Implemented pure-Rust core modules: `model.rs`, `editor.rs`, `layout.rs`, `ksc.rs` + Tauri IPC commands in `lib.rs`
  - Fixed `Ctrl+Enter` chord insertion to attach to the note directly under `cursor.item_index` (only falling back to `item_index - 1` when on the empty trailing slot right after entering a note)
  - Bundled three real SMuFL engraving fonts via `@vexflow-fonts/*`: **Leland** (36 kB), **Bravura** (247 kB), and **Petaluma** (225 kB) with live switcher & exact per-font stem anchor metrics
  - Created `src/design-system.css` with Light ("Studio Paper") and Dark ("Midnight Score") themes, reusable matching UI primitives (`.kc-btn`, `.kc-segmented`, `.kc-badge`, `.kc-kbd`, `.kc-paper`, `.kc-toast`), and frameless custom title bar (`decorations: false`) with wide open drag region
  - Replaced text duration/modifier badges with fixed-width (`38px`-tall) studio readout cards: live SMuFL note preview (`96×38`), live SMuFL clef indicator (`58×38`), `PITCH` (`68×38`), and `BAR` (`60×38`) — zero toolbar jitter
  - Added clean tap-`Alt` note insertion shortcut alongside `Enter`
  - Added automatic beaming plus a per-note manual override (`Beam` toolbar control, `B` key) in `beaming.rs`
  - Beat alignment across staves (`spacing.rs`): notes on the same beat share an x, and barlines line up when the staves have the same number of beats before them
  - Wavy warning at the start of bars whose beats don't match the time signature, per staff; toggle in the View menu
  - Audio playback: `playback.rs` (score -> timeline), `soundfont.rs` (built-in sound), `audio.rs` (engine); `F5` / `Shift+F5` / `Esc`, toolbar play button, per-staff playhead with auto-scroll
  - Playback tempo next to the play button (`Ctrl+Shift+T`, `src/playback-tempo.ts`), for listening only
  - Built-in General MIDI instruments (`soundfont.rs`), and instrument, mute (`F6`) and solo (`Shift+F6`) per staff (`mixer.rs`), in the score setup window (`Ctrl+M`)
  - NoteWorthy import (`nwc/`): `.nwctxt` and `.nwc` through Open, with a list of what was not kept
  - System Open/Save/Save As pickers (`src/files.ts`), unsaved-changes prompts on New, Open and close, and MusicXML (`.musicxml`, `.mxl`) as the default format (`document.rs`, `musicxml/`)
  - Clef, key, time signature and tempo controls (`signatures.rs`, `src/signatures.ts`): `C`, `K`, `M`, `Shift+T` or the toolbar; the music font switcher moved to the View menu
  - Printing (`Ctrl+P`) and PDF export (`Ctrl+Shift+P`): `pagination.rs` breaks the score into systems and pages (Letter or A4), `print.ts` shows them as SVG, `pdf.rs` saves the PDF
  - Lyrics (`lyrics.rs`), grace notes, 64ths and 1st/2nd endings (`endings.rs`): imported from NoteWorthy and MusicXML, drawn, played, printed and saved
  - Hand entry of lyrics (`L`, the Insert menu, double-clicking a word or right-clicking a note; `lyric_entry.rs`, `src/lyrics.ts`), grace notes (`G`), 64ths (`6` twice), endings (`E`, `src/endings.ts`) and repeat signs (`Shift+Tab`)
  - Crescendo and diminuendo wedges (`hairpins.rs`): `H` / `Shift+H`, drawn, printed, played, imported and saved
  - Dynamics by hand (`dynamics.rs`): `P`, `F`, `Shift+P`, `Shift+F` for `ppp` to `fff`, kept below low notes and level with the wedges next to them
  - Selecting with the mouse or `Shift`, copy, cut and paste on one or more staves (`selection.rs`, `src/pointer.ts`); the stage follows the edit cursor (`src/viewport.ts`)
  - File, Edit, View, Insert and Help menus in the title bar (`Alt+F` / `E` / `V` / `I` / `H`, `src/menu-bar.ts`), and a searchable shortcut list (`F1`, `src/help.ts`), which must follow `src/keymap.ts`; the third text of an entry has other words to find it by. Score setup and Settings are only in the menus. **Insert** has everything that can be added, with its key; its barlines and dynamics are set directly (`SetBarline`, `SetDynamic`), where the keys go through the kinds in turn. Web pages open through `openLink` (`src/bridge.ts`), and only those listed in `capabilities/default.json`; **File** is lit while a staff is on mute or solo
  - **Help > Send Feedback** (`src/feedback.ts`): type, message and optional email, posted to the feedback API of barrven.com
  - Export panel (`Ctrl+E`, `src/export.ts`): PDF, NoteWorthy text (`nwc/export.rs`) and MIDI (`midi.rs`)
  - Changing selected notes together (`selected_notes.rs`): transpose by dialog (`Ctrl+T` or right click, `src/transpose.ts`) or keys, durations, ties, articulations, accidentals (`accidentals.rs`) and beams (`selected_beams.rs`, also by right click)
  - Print panel (`Ctrl+P` / `Ctrl+Shift+P`, `src/print-panel.ts`): full score or one part (`parts.rs`), staff size and paper, with the number of pages
  - Score setup window (`Ctrl+I`, `score_setup.rs`, `src/score-setup.ts`): title, composer, and adding, removing, moving, naming, grouping and transposing staves, with the mixer in the same rows
  - Staff groups (`staff_groups.rs`): brace, bracket, or bracket with separate barlines, on screen, in print, and in MusicXML and NoteWorthy text. `Staff.joined` says how a staff is joined to the one drawn above it
  - Double-clicking the title or a staff's name changes it on the page (`src/names.ts`; `LayoutScene::names` says where they are)
  - Fermatas (`U`, `fermatas.rs`) and D.C., D.S., Fine, segno and coda (`D`, `jumps.rs`, `src/jumps.ts`): entered, drawn, printed, played, imported, exported and saved
  - Up to three voices on one staff (`voices.rs`): `Ctrl+1`–`3` or the toolbar, with stems apart; selected, pasted, played, printed, imported and saved
  - Dots and slurs on the highlighted note or the selection (`.`, `Ctrl+.`, `/`), and slurs drawn as one curve over all their notes (`slurs.rs`)
  - Zoom from 25% to 400% (`src/zoom.ts`): `Ctrl` with the wheel, pinch, `Ctrl++` / `Ctrl+-` / `Ctrl+0` or the View menu. The level is kept between sessions, on the computer and not in the score
  - NoteWorthy chords with two rhythms (`nwc/split.rs`), stems (`S`), beams, lyricist, comments and line breaks (`N`, `line_breaks.rs`): imported, drawn, printed, exported and saved
  - Color themes (`src/themes.ts`): Light, Sage, Classic, Dark, Nordic, Synthwave, and System, in the title bar and **View > Theme**
  - Settings window (`Ctrl+,`, `settings.rs`, `src/settings.ts`): volume, sound while entering and changing notes, tapping `Alt`, what new scores start with, and autosave (`recovery.rs`)
  - Tuplets of 2 to 9 parts (`tuplets.rs`) on the selection or the next notes: `T`, `Ctrl+4`–`9`, the right-click and Insert menus; drawn, beamed, played, printed and saved
  - Free text above or below a staff (`texts.rs`, typed in the field of `src/names.ts`): `X` / `Shift+X`, the menus, or double-clicking a text
  - PDF import (`omr/`, `pdf_import.rs`, `src/pdf-import.ts`): notes, lyrics, words, tempo marks and wedges from printed or scanned sheet music, through Open, with progress and a notice to check the result
  - Rehearsal letters, numbers and names (`rehearsal.rs`): `R` for the next one, `Shift+R` or a double click to type it; drawn, printed on every part, imported and saved
  - Bar numbers over every so many bars (`bar_numbers.rs`, **View > Bar Numbers**), on screen and in print
- **Subtasks / Backlog:**
  - [ ] **More from PDF files** — chord names, pedal marks and fingerings; which note a tempo mark counts (now always a quarter or a dotted one); wedges that touch slurs or notes are missed
  - [ ] **Slurs that share a note** — `NoteEvent::slur` only says "slurred to the next", so back-to-back slurs become one
  - [ ] **Print options** — key/time changes announced at the end of the line before
  - [ ] **Model gaps that imports lose** — repeats played more than twice without endings, fermatas with a set length, breath marks, pedal marks, slurs set to go above or below, hidden and muted notes (full list: `Loss` in `nwc/convert.rs`)
  - [ ] **Swells within a held note** — hairpins set the velocity of each note, so one long note doesn't change
  - [ ] **Tempo in other beat units** — tempo is always counted in quarter notes, also in 6/8
  - [ ] **SoundFont picker** — choose an `.sf2` with `tauri-plugin-dialog`, as Open and Save do
  - [ ] **NoteWorthy export can swap voices** — rarely, two voices of one staff come back in the other order (seed 4627 of `random_scores_come_back_the_same`, beyond those it runs)
  - [ ] **More MusicXML notation** — slashes on grace notes and tuplets of 11, 13 and the like are dropped on import

## Decisions

| Date | Decision | Rationale |
| :--- | :--- | :--- |
| 2026-12-21 | **3-doc + shim layout** (`README.md`, `AGENTS.md`, `CLAUDE.md` -> `@AGENTS.md`, `STATUS.md`) | Simplest setup that works across Claude, Gemini, Codex, Cursor, etc. Single source of truth for rules (`AGENTS.md`) and one combined living doc (`STATUS.md`) instead of splitting state/decisions/learnings too early. |
| 2026-12-21 | **`T` toggles Triplet; `3` stays Quarter duration** | Spec Section 4 listed `3` for both Quarter note and Triplet toggle. Keeping `3` strictly for Quarter avoids a hotkey conflict. |
| 2026-12-21 | **Native `.ksc` starts as versioned UTF-8 JSON** (`format_version: 1`) | Spec allows either compact binary or Git-friendly UTF-8 text. Versioned JSON is easy to inspect, diff, and test in Milestone 1; compressed binary (`postcard` + `zstd`) can be added later without changing the AST. |
| 2026-12-21 | **Keep Rust core pure (decoupled from Tauri)** | Putting AST, editing, layout, and `.ksc` I/O in plain Rust modules lets `cargo test` run fast without spinning up Tauri/WebView2. |
| 2026-12-21 | **Vanilla TS + Canvas with browser-dev fallback** | Zero framework overhead matches the spec. Adding a small in-memory fallback in `src/bridge.ts` lets the Canvas UI be tested in a normal browser when Tauri runtime isn't attached. |
| 2026-12-22 | **Bundle Leland, Bravura, and Petaluma SMuFL fonts** | Replacing Windows fallback glyphs with real SMuFL fonts (`@vexflow-fonts/*`, ~508 kB total `.woff2`) fixes all alignment/glyph issues and lets users pick between modern (Leland), classic (Bravura), and jazz/handwritten (Petaluma) engraving live. |
| 2026-12-22 | **Semantic color/font tokens across Rust -> Canvas** | `layout.rs` emits semantic tokens (`"ink"`, `"staff"`, `"accent-soft"`, `"smufl"`) resolved by `canvas.ts` against the active theme and font, so switching Light/Dark mode or future color palettes requires zero Rust recomputation. |
| 2026-12-22 | **Tap `Alt` inserts note (alongside `Enter`)** | Ergonomic thumb trigger near arrow/duration keys. Fires on `keyup` only when no other key, pointer event, or window `blur` occurred, so `Alt+Tab`, `Alt+F4`, `Alt+Enter`, and `AltGr` remain safe. |
| 2026-12-22 | **Beaming is computed at layout time; only overrides are saved** | `NoteEvent.beam` (`Auto`/`Join`/`Break`/`Flag`, relative to the previous note) is omitted from `.ksc` when `Auto`, so old files open unchanged and `format_version` stays 1. `Join` may cross beats, rests and barlines. |
| 2026-12-22 | **FluidR3 GM, reduced to mono and Vorbis, is the built-in SoundFont** | MIT license, so it can ship in a public repo (TimGM6mb is GPL-2). 148 MB becomes 12 MB. `tools/build_soundfont.py` also extends instruments that stopped partway up the keyboard, so no note is silent. |
| 2026-12-22 | **Instruments are unpacked per score** | Unpacked they take 98 MB. The control thread builds a new synthesizer when a score needs more sounds and swaps it in; the audio callback never loads or frees anything. |
| 2026-12-22 | **Staves get synthesizer channels afresh, ignoring the saved channel** | Imported staves can share a channel but not an instrument. Saved channel 10 still means drums. Beyond 15 staves, equal sounds share a channel. |
| 2026-12-22 | **Mute and solo are not saved** | They are for listening, reset on New and Open, and are not undo steps. The instrument is part of the score. |
| 2026-12-22 | **Accidentals apply to their own line/space until the barline** | Standard notation. The spec 6.3 sample keys them by note letter, which would also alter other octaves. |
| 2026-12-22 | **Editing the score stops playback** | The timeline is a snapshot, so the playhead would otherwise point at the wrong notes. Moving the cursor does not stop it. |
| 2026-12-22 | **One playhead per staff; UI polls position at 10 Hz and extrapolates** | Notes now line up by beat, but staves can still be at different places in a repeat. Step times and x positions are sent once, at play. |
| 2026-12-22 | **One timeline for the whole system** | A bar that is short on one staff leaves that staff's later barlines out of line until the beat counts agree again, which matches what playback does. |
| 2026-12-22 | **Short first bars are flagged too; the open last bar only when too long** | A pickup can't be told apart from a miscount. An unfinished last bar is still being entered. |
| 2026-12-22 | **Binary `.nwc` is read into `.nwctxt`-style records first** | One converter serves both formats, and the same piece in both forms can be compared directly. |
| 2026-12-22 | **Imports open unsaved and without a path** | Saving can't overwrite the NoteWorthy original, which holds things the score model drops. |
| 2026-12-22 | **MusicXML is the default save format; `.ksc` still opens and saves** | Replaces the earlier `.ksc` default. Files open in other notation programs. |
| 2026-12-22 | **App-only data goes in `<?keystroke-composer ...?>` instructions** | Keeps a save and reopen lossless (missing final barline, padding bars, manual beaming, slur flags on each chord note) while other programs ignore it. Only honored when the file's `<software>` is this app. |
| 2026-12-22 | **Rust refuses to replace a file it could not fully read** | `save_score` returns `needs_confirmation` until called with `allow_loss`, so no UI path can skip the warning. |
| 2026-12-22 | **Braced staves import as separate staves** | A `Staff` is one linear stream, so this keeps every note. Since 2026-12-29 they are joined by a brace. |
| 2026-12-29 | **Staff groups don't nest** | One join per staff keeps moving and grouping simple. From MusicXML, a piano keeps its brace and otherwise the larger group wins; the import notice names the rest. |
| 2026-12-29 | **Transposing a staff never changes its written notes** | The key follows only while the staff is empty, to match the others. |
| 2026-12-24 | **Each voice is a `Staff` entry of its own, marked `voice`, right after the one it shares its lines with** | Editing, beats and playback work on it as on any staff. Code that means staves as drawn must go by `voices::groups`. |
| 2026-12-24 | **The first voice owns the name, instrument, clefs, signatures, endings and barline kinds** | `voices::sync` copies them to the others after every command and import, so they can't drift apart. |
| 2026-12-22 | **Key and time signatures apply to the whole bar on all staves; clef and tempo from the cursor** | Matches how they are written. Staves are matched by bar number, and transposing staves get their own written key. |
| 2026-12-22 | **A clef change keeps pitches; a key change keeps written notes** | A clef only changes how notes are read. Setting the key after entering notes usually means it was forgotten, so no accidentals are added. |
| 2026-12-22 | **Printed lines break by beat, then by bar** | When a miscounted bar leaves the staves without common barlines for longer than a line, breaks go by bar number, which also brings the staves back together. |
| 2026-12-22 | **PDF and print share one SVG print view, written by WebView2** | Same engine and drawing code for both, with embedded vector fonts and system fonts for any language. PDF export is Windows only; elsewhere the print dialog can save a PDF. |
| 2026-12-22 | **Syllables belong to notes, not to a text per staff** | Unlike NoteWorthy, inserting a note does not shift the words after it. |
| 2026-12-22 | **An ending stores only where it starts** | Its end follows from the barlines: up to the repeat sign, or one bar for the last ending. A staff without endings follows one that has the same repeats. |
| 2026-12-22 | **Grace notes take their time from the next note** | Up to a 32nd each and never more than half of it. At the end of a bar they take it from the note before. |
| 2026-12-23 | **Typed lyrics are sent to Rust as text, one command after the other** | Rust decides which note comes next, so typing and pasting follow the same rules, and fast typing can't get out of order. |
| 2026-12-23 | **A barline changes on all staves, and an ending goes on the top one** | Repeats that differ between staves put playback out of step. Barlines added later at the end of a staff copy the others. |
| 2026-12-23 | **A hairpin without an end mark runs to the next dynamic, hairpin or the end of the staff** | It grows while notes are entered, and one key can start, end, reopen and remove it. |
| 2026-12-23 | **A hairpin that leads to no dynamic changes the level by two steps, and it stays there** | One step (13 velocity) is hard to hear. |
| 2026-12-23 | **`P` and `F` step through their dynamics, then remove them; `Shift` gives `mp` and `mf`** | All eight are one to three presses away without a panel, and a wrong one is fixed with the same key. |
| 2026-12-28 | **A dynamic is under its note and takes no place of its own** | It is an item before the note, in the same bar, that the cursor steps over. It is deleted, copied and cut with that note, and notes entered or pasted before the note don't take it over. |
| 2026-12-23 | **Pasting inserts, like all entry, and staves are matched by bar and beat** | Consistent with the item stream. A staff too short for a paste on several staves gets rests, so the parts stay together. |
| 2026-12-23 | **Opened scores start with the cursor at the beginning** | The view follows the cursor, so starting at the end would open a score on its last bar. |
| 2026-12-23 | **NoteWorthy and MIDI are exports, not save formats** | Neither holds everything in a score, so the score keeps its own file and its unsaved changes. |
| 2026-12-23 | **MIDI export is built from the playback `Timeline`** | The file then can't sound different from the app; whatever playback learns, the export gets too. |
| 2026-12-24 | **Transposing respells the whole staff** | Accidentals last until the barline, so moving a note can change its neighbours. `selected_notes.rs` notes how everything sounds first and then writes only the signs that are needed. Key signatures stay. |
| 2026-12-24 | **With a selection, the duration and articulation keys change it, not the next note** | No second set of keys to learn. |
| 2026-12-24 | **Neighboring staves with the same name print as one part** | Keeps both hands of a piano together without having to mark them. ` (staff 2)` and ` (voice 2)`, which imports add, don't count. |
| 2026-12-30 | **A tempo is always written, also when it equals the one in effect** | Leaving it out looked like the panel did nothing. Its description is part of the mark (`TempoMark`); without one, files hold just the number, as before. |
| 2026-12-24 | **A printed part gets tempo marks and endings from the other staves** | They are written once, on the top staff. Text stays with its staff, because it can't be told whether it is meant for everyone. |
| 2026-12-24 | **Tempo marks and endings move to another staff when theirs is removed or leaves the top** | They hold for the whole score but are written on one staff. |
| 2026-12-24 | **D.C., D.S., Fine and coda marks on any staff hold for all staves** | Staves that jump at different times would come apart. Bars and beats are compared, as for endings. The NoteWorthy export writes them on every staff, because it needs that. |
| 2026-12-24 | **After a D.C. or D.S., no repeats, and the last ending** | The usual reading in print. An imported ending marked `D` wins over the last one. Tempo and dynamics go back to those written at the place it leads to. |
| 2026-12-24 | **A fermata doubles its note, by up to two beats** | Slows the last beat of the note for all staves through `TempoCurve`, so MIDI files hold it too. |
| 2026-12-28 | **Plain eighths beam across two beats; everything else by beat** | Groups of four in 4/4, 2/4 and 2/2, all six in 3/4, and still threes in 6/8. A 16th, triplet or dotted eighth in the same two beats makes both follow the beat, so the beats stay readable. |
| 2026-12-28 | **Feedback is posted by the web view, with a key set at build time** | The barrven.com API allows calls from any origin, so no HTTP library is needed in Rust. The key (`KEYSTROKE_COMPOSER_FEEDBACK_KEY`) only identifies the app, but stays out of the public repo. |
| 2026-12-28 | **`F5` plays from the cursor, `Shift+F5` and the toolbar button from the beginning** | Swapped from the spec at the user's request: hearing the passage being worked on is the common case. |
| 2026-12-30 | **The playback tempo is a part of the written tempo (`EditorState::playback_speed`), applied in the audio callback** | Tempo changes in the score keep their proportions, it can change while playing, and the `Timeline`, playhead times and MIDI export stay in written time. Not saved; reset with another score. |
| 2026-12-28 | **The staves always fill the window; the notes keep their spacing** | The client sends the room it has (`set_view_width`) and Rust lays the page out at least that wide. Longer music still makes the page wider and scrolls. Print is not affected. |
| 2026-12-29 | **A click on the title or a staff's name leaves the cursor where it is** | Renaming something shouldn't lose the place in the music. Dragging from there still selects. |
| 2026-12-29 | **Zoom is in the client; Rust only gets a wider or narrower page to fill** | Scene coordinates stay the same at every size. What the mouse points at stays in place, or the cursor when zooming by keyboard. |
| 2026-12-29 | **The canvas covers only what shows, plus half a window on each side** | Zoomed in, a long score would need a canvas wider than browsers allow (65,535 pixels), which stays blank. |
| 2026-12-29 | **Chords with two rhythms become voices** | The shorter part stays in its voice and the longer one is held in another, up to three in all. The rest of that voice is `StaffItem::Space`: time without a printed rest, drawn as a ghost for the voice with the cursor. A fourth voice doesn't fit, so those chords are still shortened and reported. |
| 2026-12-29 | **Imported stems and beams are only kept where the app would do it differently** | `keep_unusual_stems` and `match_beams` leave the others on automatic, so they follow later edits. |
| 2026-12-29 | **A line break is an item after a barline on the top staff** | It is for printing the full score; single parts break their own lines. Manual note spacing from NoteWorthy is left out, as the app spaces notes itself. |
| 2026-12-29 | **The title bar button is a drop-down of all themes** | At the user's request, in place of the switch between light and dark. It is a menu of `menu-bar.ts` that the arrow keys don't reach from the others. |
| 2026-12-29 | **Settings has what holds for the whole app; how the score looks is only in View** | They used to show the same three things. Settings that Rust needs are in `settings.json` in the app's data folder; the View choices stay in `localStorage`. |
| 2026-12-29 | **Autosave writes a recovery copy, never the score's own file** | Saving stays the user's decision, also for files that would lose content. Each running app locks its own copy in `recovery/`, so a copy whose lock is free was left by a crash. It is only deleted after saving, opening or starting another score, or closing by choice. |
| 2026-12-29 | **The cursor is a blinking caret between the notes, like in a text** (`caret.rs`) | `Enter`, `Space` and paste add at the caret, `Backspace` and `Delete` take what is before or after it. Barlines, clefs and signatures can still be highlighted by themselves (`on_sign`), and nothing is entered on them. A selection hides the caret. The client draws it over the canvas (`LayoutScene::caret`), so blinking redraws nothing. |
| 2026-12-29 | **Marks go on the note after the caret; `Ctrl+Enter`, `B` and `S` change the one before it; dots are for the next note** | Dynamics, lyrics, slurs, fermatas and wedges act on what follows. A chord, beam or stem is about the note just typed. With a selection, all of them act on that. |
| 2026-12-29 | **A whole rest alone in its bar lasts the whole bar, in any time signature** (`bar_rests.rs`) | Standard notation. `Duration::fills_bar` holds the length, worked out in `voices::sync` and never saved, so everything that asks how long a rest is gets the right answer. Next to other notes it is an ordinary whole rest. |
| 2026-12-29 | **One note of a chord is picked inside a selected chord** (`Selection::stepping`, `chord_notes.rs`) | `Up` and `Down` go through all lines and spaces: a note there is the picked one, and elsewhere a ghost note shows what `Ctrl+Enter` adds. `Ctrl+Up/Down`, `Alt+Up/Down` and `Ctrl+Backspace/Delete` then act on that note alone; every other key still acts on the whole chord. A note that moves jumps over the others, because a chord never has two on one line. |
| 2026-12-29 | **The shortcuts at the bottom follow the context** (`context.rs`, `src/hints.ts`) | Rust says what the keys act on (`StatusSnapshot::context`), the client has the keys for each. The bar is colored whenever that isn't plain note entry, and new keys are lit briefly. Hints without room are left out from the end, so put the important ones first. A changed key must be changed there, too. |
| 2026-12-30 | **Accidental keys on a selection change only those notes** (`accidentals.rs`) | Later notes in the bar keep their sound, as when transposing, and get a sign if they need one. Tied notes change together. At a ghost note in a chord the keys are still for the note to be added. |
| 2026-12-30 | **`B` on a selection unbeams if anything is beamed, and otherwise beams everything possible** (`selected_beams.rs`) | At the user's request. Beaming starts from `Auto`, so pressing twice gives normal beams back; notes left over join their neighbor in the bar. Rests and barlines are only crossed when there would be no beam at all. |
| 2026-12-30 | **A right click selects the note under it**, unless it is in the selection | The menu then says what it acts on. Pasting from that menu goes after the note instead of replacing it. |
| 2026-12-30 | **A chord shows each articulation once, opposite the stem** | One per note overlapped. The notes still hold their own marks, so files keep them. With several voices on a staff the marks go beyond the stem, because the other voice is on the notehead side. |
| 2026-12-30 | **A text belongs to the note after it and takes no place, like a dynamic** | Long texts don't push the notes apart; those that would overlap go on lines of their own, and `texts::room` makes the staves leave space. Imported texts keep the side they were on; before, all were drawn below. |
| 2026-12-30 | **Marks above a staff are stacked in a fixed order, each clear of the ink before it** | Notes, slurs, triplet numbers, ending brackets, fermatas, D.C. and the like, tempo marks, texts. Each is only as high as what is under it needs (`ink_top`, `ink_bottom`). `StaffRows` leaves the room, estimated from the whole score. |
| 2026-12-30 | **Moving selected notes, or changing their accidentals, sounds the first note or chord only** (`repitched_item`) | A whole passage at once would be a cluster. With one note of a chord picked, the whole chord sounds, as when adding to it. |
| 2026-12-30 | **Tuplets are on `Ctrl` with the number, from 4 up; `T` stays the triplet** | At the user's request. Plain numbers change durations and accidentals, and `Ctrl+1`–`3` the voice. Notes that don't add up to the parts are refused with a message, also for triplets. |
| 2026-12-30 | **Each note has its own `Duration::tuplet`; which ones belong together is worked out** (`tuplets::groups`) | Nothing can get out of step when notes are added or removed. A tuplet ends once its notes add up to all parts, so an 8th and a 16th count as a full triplet before another 16th and 8th. |
| 2026-12-31 | **A rehearsal mark is an item at the very start of its bar on the top staff, before the signatures** (`rehearsal.rs`) | It moves with its bar. `rehearsal::settle` runs after every command and puts marks back in order when bars were joined or cut. `rehearsal::of` gives them by bar. |
| 2026-12-31 | **Which rehearsal marks count on from each other is worked out, not saved** | One that has the label after that of the mark before it follows it when marks are added, removed or renamed. Works the same for imported files; marks that skip labels, such as bar numbers, stay as they are. |
| 2026-12-31 | **Rehearsal marks are drawn last, above everything else** (`rehearsal::Lane`) | `draw_music` leaves them out, because in print the start of a line is drawn in two parts and the bar number is added after both. |
| 2026-12-31 | **PDF import is homr rewritten in Rust, with its models, built into the app** (`omr/`) | The user's choice over a separate download: the download grows from about 12 to 86 MB, but there is no extra step. Python and its libraries would have been far larger. On 7 scans with known notes it is level with homr (99% of pitches, 98% with length). |
| 2026-12-31 | **`omr/` is a crate of its own, under the AGPL** | homr allows its code in apps under other licenses if that part stays AGPL with its source open, and the app names homr (Help > About). Keep code taken from homr inside `omr/`, and the app's own code out of it. The models are CC BY-SA 4.0; see `omr/LICENSE-MODELS.md`, also for the open question about their training images. |
| 2026-12-31 | **Words in PDF files are read by PaddleOCR's models, not by the operating system** (`omr/src/text.rs`) | 6 MB once other alphabets are taken out, the same result on every system, testable anywhere, and it says where each letter is, which matching syllables to notes needs. Windows' own needs an installed language. |
| 2026-12-31 | **The bar number interval is in `settings.json`, but chosen in the View menu** | It is about how scores look, and Rust needs it for the layout. Numbers are multiples of the interval, over the top staff only. Room for them is always kept, so switching them on doesn't move the music. |

## Learnings / Gotchas

- **Count bars for the reader with `bar_numbers.rs`**, so that the page, the print and the BAR readout agree. A repeat sign right after a barline doesn't open a bar.
- **Never take the canvas's own position for the page's:** the canvas moves along while scrolling. Go through `src/page.ts` between window and score coordinates.
- **New `StaffItem` or `NoteEvent` data must also go through `musicxml/`**, or saving loses it. Extend the random score generator in `musicxml/tests.rs`; it checks that every score survives a save and reopen.
- **A fermata is an item right after its note, rest or barline.** Find it with `fermata_on`, and the start of a bar with `signatures::bar_start`, or new items end up between a barline and its fermata.
- **`score.staves` has an entry per voice, not per staff.** Use `voices::groups` for staves as drawn, and send marks meant for the whole staff to the first voice, or `voices::sync` takes them out again.
- **`cursor.item_index` is the item after the cursor:** use `current_item` for the one before it (just entered), `next_note` for the one after it. Only with `EditorState::on_sign` is the cursor on the item. Tests that set `item_index` on a sign must set `on_sign`, too.
- **Dynamics, texts, hairpin marks and fermatas are items that take no space.** Use `hairpins::item_before` and `skip_marks` when stepping over items, or the cursor seems stuck.
- **Overlaps are tested on random scores** (`layout::overlaps`), on screen and in print. A new kind of mark goes in its dice and in `ink`. Not covered: a tuplet number can still meet a note of another voice on the same staff.
- **Looking at printed pages without the desktop app:** the ignored `write_print_job` test in `pagination.rs` writes what `print_layout` (`job`) and `get_parts` (`parts`) return. Load the built frontend in Chromium with `__TAURI_INTERNALS__.invoke` answering with it, press `Ctrl+P`, and use `page.pdf()`.
- **A color theme is in two places:** `[data-theme]` in `src/design-system.css` and `PALETTES` in `src/canvas.ts`. Keep the paper, ink and accent the same in both.
- **New `DrawPrimitive`s print on their own** if `canvas.ts` draws them with calls in `DrawContext`; also give them an extent in `ink_extent`.
- **Checking MusicXML output:** `KC_SAMPLE_DIR=/tmp/out cargo test write_samples -- --ignored` writes samples to validate against the W3C `musicxml.xsd`.
- **Binary `.nwc` layout** was checked against 113 real files (1.55, 1.70, 1.75, 2.00, 2.01, 2.05), each read to its exact last byte; one piece available as text and as 2.01 binary imports identically. Not verified: 1.30, 1.50, 2.02, 2.1 and 2.5 (no samples, refused with a message unless they embed text), non-Western text encodings, and the marcato/staccatissimo/muted flags. To re-check against your own scores, run the ignored `samples` test in `nwc/tests.rs`.
- **Lyrics and endings in binary `.nwc`** follow music21's description of the format; no real file with either was available to check.
- **Staff spacing varies with lyrics:** take vertical positions from `StaffRows::new` on the whole score, not from `STAFF_GAP`.
- **A menu that closes gives the keyboard back to the score**, which would also close a text field its choice has just opened; `focusUnlessTyping` in `src/main.ts` prevents that.
- **Tauri commands need `connect-src ipc: http://ipc.localhost`** in the CSP of `tauri.conf.json`; without it every first call fails and falls back to a slower path.
- **NoteWorthy text export** is checked by importing it again, not in NoteWorthy itself. NoteWorthy stores beams and stems per note, wants endings on every staff, holds two sets of marks per chord (`Dur`/`Pos` and `Dur2`/`Pos2`, with a fixed stem direction), and sends a repeat without an opening sign back to the last opening sign, section bar or the beginning. `write_exports` in `nwc/export.rs` writes samples to try there.
- **Beam bits in binary `.nwc`:** 1 begins, 2 goes on, 3 ends (some descriptions swap 2 and 3; the order in 121 files settles it). In a chord with two rhythms, the header has the stem of the part that is beamed.
- **Texts from binary `.nwc` go above the staff** (`cresc.` and the like below), because where the format keeps their position isn't checked. `.nwctxt` has it as `Pos`.
- **In NoteWorthy**, a chord with two rhythms advances by the shorter one.
- **Testing a second copy of the app:** `tauri dev` restarts the app on any Rust edit; unsaved work is offered back as of the last autosave. To drive a separate debug build, give it its own `WEBVIEW2_USER_DATA_FOLDER`, and set `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>` for DevTools access.
- **Hearing the app without a sound card:** an ALSA `file` device over `null` in `~/.asoundrc` records what it plays. `null` takes samples as fast as it can, so to play in real time, record into a pipe (`file "|…"`) that reads at the sample rate. WebKitGTK stretches the drop-down panels to the bottom of the window; Chromium doesn't. `KC_SAMPLE_DIR=/tmp/out cargo test write_sound_samples -- --ignored` writes instrument samples as WAV.
- **`rustysynth` needs `opt-level = 3` in dev builds** (set in `Cargo.toml`); unoptimized synthesis risks audible dropouts.
- **Windows linker shadowing (`MSYS2` vs `MSVC`):** On this machine, `C:\msys64\usr\bin\link.exe` appears ahead of MSVC on `PATH`, causing `rustc` to fail with `0xc0000142` / `NtCreateDirectoryObject`. Load VS 2022 Build Tools first (`"C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat"`) before running `cargo` / `npm run tauri dev`.
- **SMuFL codepoints & Bravura metrics:** Until the Bravura font binary and `bravura_metadata.json` are added under `public/fonts/` and `src-tauri/assets/`, the Canvas renderer draws clean fallback primitives/text glyphs so Milestone 1 compiles and renders immediately. Swap to real SMuFL glyphs once assets are bundled.
- **Tauri v2 icons & capabilities:** Tauri v2 requires `src-tauri/capabilities/default.json` and `src-tauri/icons/icon.ico` on Windows (`tauri-build` fails without it). Minimal placeholder icons are in place; replace with final artwork using `npx tauri icon` later.
- **Rust release profile:** Release profile in `Cargo.toml` uses `lto = "fat"`, `codegen-units = 1` and `strip = true` per spec Section 8, but not `panic = "abort"`: `pdf_import.rs` catches panics from damaged PDF files. Dev builds keep defaults for fast iteration.
- **Duplicate/implicit accidentals on ties:** Remember spec Section 6.4 when implementing Milestone 3 (`.nwctxt`/`.nwc`)—tied notes crossing a barline must retain the prior measure's accidental until the tie chain ends.
- **A new `EditorCommand` ends the selection** unless it is listed in `keeps_selection`; selected ranges are item indices, so anything that changes items must end it.
- **State kept per staff outside the score** (mute, solo) must follow `EditorState::staff_ids`, because staves can be added, removed and moved, also by undo.
- **Driving the real app on Linux:** run the debug binary with `npm run dev` under `Xvfb`, and use `xdotool` for keys and mouse. No sound card is needed.
- **`rten` needs its `contrib` feature** for the PDF models, or loading them fails. It also needs `opt-level = 3` in dev builds, as do the PDF crates.
- **The PDF models in `omr/models/` were made smaller** with `tools/shrink_omr_models.py` (homr) and `tools/shrink_text_models.py` (PaddleOCR). Many single-core runs side by side are faster than one run on all cores (`omr/src/workers.rs`).
- **Where the music decoder looks is only roughly where a symbol is.** `omr/src/words.rs` puts the places in order and moves them to the noteheads before it gives out syllables.
