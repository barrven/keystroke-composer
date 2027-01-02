# Keystroke Composer

A lightweight, keyboard-driven desktop sheet music composition and engraving app inspired by NoteWorthy Composer, built with **Rust**, **Tauri v2**, and a thin **HTML5 Canvas + SMuFL (Bravura)** frontend.

Full specification: [keystroke-composer-spec.md](keystroke-composer-spec.md)  
Current progress, decisions, and gotchas: [STATUS.md](STATUS.md)  
AI agent instructions (cross-LLM): [AGENTS.md](AGENTS.md)

## Goals

- Sub-200ms cold startup, minimal memory footprint, and <15 MB bundle (+ SoundFont and the models that read PDF files)
- Mouse-free, linear stream-based keyboard entry around a persistent staff cursor
- Strict separation of **data**, **layout**, **rendering**, and **audio**

## Development Setup

Run all commands from the repository root unless a step says otherwise.

### 1. Install the tools

You need [Git](https://git-scm.com/downloads), [Node.js](https://nodejs.org/) 20 or newer (it includes `npm`), and stable [Rust](https://www.rust-lang.org/tools/install) (tested with 1.99 and newer). Then add what Tauri needs on your system:

- **Windows:** [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload, and Rust's default MSVC toolchain. The app also needs the [WebView2 Runtime](https://developer.microsoft.com/en-us/microsoft-edge/webview2/), which Windows 11 and up-to-date Windows 10 already have.
- **macOS:** the Xcode Command Line Tools, installed with `xcode-select --install`. The app has not been built or run on a Mac yet, and printing and PDF export are not expected to work there.
- **Linux (Debian or Ubuntu):**

  ```sh
  sudo apt update
  sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
    libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev libasound2-dev
  ```

For other systems, see the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/). Open a new terminal after installing, then check that `node --version` and `cargo --version` both work.

### 2. Get the code and its dependencies

```sh
git clone https://github.com/barrven/keystroke-composer.git
cd keystroke-composer
npm install
```

Cargo downloads the Rust dependencies by itself the first time you run or build the app.

### 3. Run the development version

```sh
npm run tauri dev
```

This opens the app in its own window. The first start takes several minutes while Rust compiles; later ones are much faster. Changes in `src/` show up right away. Changes in `src-tauri/` rebuild and restart the app, which then offers the last autosaved copy of an unsaved score. Press `Ctrl+C` in the terminal to stop.

### 4. Build the app

```sh
npm run tauri build
```

This makes an optimized app for the system you run it on, so build on Windows for Windows and on a Mac for macOS. The results are in `src-tauri/target/release/`:

| System | App | Installers, in `bundle/` |
| :--- | :--- | :--- |
| Windows | `keystroke-composer.exe` | `nsis/*-setup.exe` and `msi/*.msi` |
| macOS | `bundle/macos/Keystroke Composer.app` | `dmg/*.dmg` |
| Linux | `keystroke-composer` | `deb/*.deb`, `rpm/*.rpm` and `appimage/*.AppImage` |

To build only the app, without installers, use `npm run tauri build -- --no-bundle`.

### Feedback key

**Help > Send Feedback** posts to the [barrven.com](https://barrven.com) feedback inbox, which needs a key for this app. Create one under Feedback > Keys in the site's admin pages, with the product name `Keystroke Composer`, and set it in the terminal before you run or build the app:

```powershell
$env:KEYSTROKE_COMPOSER_FEEDBACK_KEY = "bvfk_..."
npm run tauri build
```

The key is built into the app, so don't commit it. Without it the app works as usual, but the feedback page says that it can't send.

### Tests and checks

```sh
npm run typecheck   # TypeScript types
npm run build       # Frontend only

cd src-tauri
cargo test --workspace   # Rust tests, including the PDF reader in omr/
```

### If something goes wrong

- **Port 1420 is already in use:** another development version is still running. Close it and try again.
- **Windows, building the `.msi` fails:** turn on **VBSCRIPT** under Settings > System > Optional features.
- **Windows, `link.exe` fails or the wrong one is used:** another `link.exe`, such as the one from MSYS2, comes before Microsoft's on your `PATH`. Run the commands from the **x64 Native Tools Command Prompt for VS**.

## Repository Layout

```text
keystroke-composer/
├── keystroke-composer-spec.md   # Technical spec & roadmap
├── AGENTS.md                    # Single source of truth for AI coding tools
├── CLAUDE.md                    # 1-line import pointing Claude Code to AGENTS.md
├── STATUS.md                    # Living state, decisions, and learnings
├── README.md                    # This file
├── index.html                   # Thin HTML5 Canvas entry point
├── package.json                 # Frontend scripts & dependencies (Vite + TypeScript)
├── tsconfig.json                # Strict TypeScript config
├── vite.config.ts               # Vite bundler config for Tauri v2
├── src/                         # Thin Canvas renderer + keyboard input engine
│   ├── main.ts                  # App bootstrap, input dispatch, RAF loop
│   ├── print.ts                 # Print view: pages as SVG, drawn by canvas.ts
│   ├── canvas.ts                # 2D Canvas staff/glyph/cursor renderer
│   ├── keymap.ts                # NoteWorthy-style single-keystroke bindings
│   ├── lyrics.ts                # Text field for typing lyrics on the score
│   ├── endings.ts               # Ending panel
│   ├── bar-rests.ts             # Panel for several bars of rest
│   ├── jumps.ts                 # D.C., D.S. and coda panel
│   ├── menu-bar.ts              # File, Edit, View and Help menus in the title bar
│   ├── themes.ts                # Color themes, and which one is in use
│   ├── help.ts                  # Keyboard shortcut list and About
│   ├── hints.ts                 # Shortcuts at the bottom of the window, by context
│   ├── settings.ts              # Settings window: sound, note entry, new scores, autosave
│   ├── feedback.ts              # Send Feedback page, posts to barrven.com
│   ├── pdf-import.ts            # Progress of reading a PDF file
│   ├── export.ts                # Export panel, opened from the File menu
│   ├── print-panel.ts           # Print panel: part, staff size and paper
│   ├── score-setup.ts           # Score setup window: title, composer, staves and their sounds
│   ├── playback-tempo.ts        # Tempo for listening only, next to the play button
│   ├── signatures.ts            # Clef, key, time signature and tempo panels
│   ├── context-menu.ts          # Right-click menu of the score
│   ├── transpose.ts             # Transpose dialog
│   ├── names.ts                 # Changing the title, staff names, texts and rehearsal marks where they are
│   ├── pointer.ts               # Clicking and dragging on the score
│   ├── page.ts                  # Size and place of the page in the window; score <-> window coordinates
│   ├── zoom.ts                  # Zooming with the wheel, a pinch or the keyboard
│   ├── viewport.ts              # Keeps the cursor in view
│   ├── types.ts                 # Shared IPC types mirroring Rust layout/state
│   └── bridge.ts                # Tauri IPC wrapper (with mock fallback for browser dev)
└── src-tauri/                   # Rust core + Tauri v2 shell
    ├── Cargo.toml
    ├── tauri.conf.json
    ├── omr/                     # Reads sheet music in PDF files (own license: AGPL, see LICENSE.md in it)
    │   ├── models/              # Trained models from homr and PaddleOCR
    │   └── src/                 # Pages -> staves -> symbols -> MusicXML
    └── src/
        ├── lib.rs               # Tauri command wiring & app builder
        ├── main.rs              # Desktop binary entry point
        ├── model.rs             # Canonical Score / Staff / StaffItem AST
        ├── bar_rests.rs         # Whole rests that stand for an entire bar
        ├── multi_rests.rs       # Bars of rest in a row, drawn as one multi-measure rest
        ├── editor.rs            # Cursor navigation, note/rest/chord entry, undo/redo
        ├── beaming.rs           # Beam grouping (by beat + manual overrides) and geometry
        ├── texts.rs             # Free text above or below a staff
        ├── lyric_entry.rs       # Typing lyrics: which note each syllable goes to
        ├── endings.rs           # 1st/2nd endings, repeat order and barline changes
        ├── rehearsal.rs         # Rehearsal letters and numbers: counting on, entry, drawing
        ├── jumps.rs             # D.C., D.S., Fine, segno and coda: where they lead, entry, drawing
        ├── fermatas.rs          # Fermatas: entry, how long they hold, drawing
        ├── dynamics.rs          # ppp to fff: entry, and drawing them in line with the wedges
        ├── hairpins.rs          # Crescendo and diminuendo wedges: entry, loudness and shape
        ├── score_setup.rs       # Title, composer, lyricist, comments, and adding, moving, grouping and transposing staves
        ├── staff_groups.rs      # Staves joined by a brace or bracket
        ├── selection.rs         # Selecting, copying, cutting and pasting
        ├── accidentals.rs      # Accidentals on selected notes
        ├── selected_beams.rs    # Beaming selected notes
        ├── selected_notes.rs    # Transposing selected notes, and their durations, ties, slurs and articulations
        ├── slurs.rs             # Which notes a slur covers, and drawing it
        ├── bar_numbers.rs       # Counting bars, and the numbers over every so many of them
        ├── line_breaks.rs       # Bars that start a new line in print
        ├── voices.rs            # Up to three voices on one staff: adding them, what they share, stems
        ├── signatures.rs        # Clef, key, time signature and tempo changes
        ├── spacing.rs           # Beat alignment across staves, bars with the wrong beat count
        ├── pagination.rs        # Systems and pages for printing & PDF export
        ├── page_view.rs         # Editing on pages: where each item is, drawing them, what a click means
        ├── parts.rs             # Single parts of a score, for printing
        ├── pdf.rs               # Writes the print view to a PDF file (Windows)
        ├── layout.rs            # Staff spatial layout -> draw primitives & playhead positions
        ├── playback.rs          # Score -> timed note events (ties, accidentals, repeats, tempo)
        ├── soundfont.rs         # Built-in instruments, unpacked as a score needs them
        ├── mixer.rs             # Synthesizer channel per staff, mute and solo
        ├── caret.rs             # Where the cursor stands between notes, and what a click means
        ├── context.rs           # What the keys act on, for the shortcuts at the bottom
        ├── chord_notes.rs       # Picking, moving and deleting one note of a chord
        ├── gm.rs                # General MIDI instrument names
        ├── audio.rs             # Real-time playback engine (rustysynth + cpal)
        ├── nwc/                 # NoteWorthy import (.nwctxt, .nwc) and export (.nwctxt)
        ├── foreign/             # MuseScore import (.mscz, .mscx), by way of MusicXML
        ├── midi.rs              # MIDI file export, from the playback timeline
        ├── settings.rs          # Settings for the whole app, and what a new score starts with
        ├── recovery.rs          # Copies of unsaved work, offered after a crash
        ├── pdf_import.rs        # Opens PDF files through omr/
        ├── document.rs          # Opens and saves files, picking the format by extension
        ├── musicxml/            # MusicXML reading and writing (default save format)
        └── ksc.rs               # Older .ksc format (versioned UTF-8 JSON)
```

## Keyboard Quick Reference

The bar at the bottom of the window names what the keys act on, such as **Entering notes**, **Chord** or **Barline**, and shows the keys for that. Keys that have just come up are lit for a moment. `F5`, `Ctrl+Z` and `F1` (all shortcuts) stay on the right.

| Key | Action |
| :--- | :--- |
| `Up` / `Down` | Move cursor diatonically up/down one line or space. With one note or chord selected, go through the lines and spaces in it: a note there is picked, and elsewhere a ghost note shows what `Ctrl+Enter` adds |
| `Left` / `Right` | Move the cursor between the notes, and onto barlines, clefs and signatures (`Ctrl+Left/Right` jumps to the start of a bar) |
| `Home` / `End` | Start / end of the staff |
| `PageUp` / `PageDown` | Switch active staff |
| `Ctrl+1` / `Ctrl+2` / `Ctrl+3` | Top / middle / bottom voice of the staff, each with its own rhythm |
| `Shift` + any of these | Select while moving; `Shift+Up/Down` also takes in the next staff |
| `Ctrl` + mouse wheel | Zoom in or out at the mouse pointer (also a pinch on a touchpad) |
| `Ctrl++` / `Ctrl+-` / `Ctrl+0` | Zoom in / zoom out / normal size, keeping the cursor in place |
| `V` | Switch between page view and continuous view |
| `I` | Choose which parts show |
| `Shift+V` | Adjust the layout of the pages with the mouse, or stop adjusting it |
| `Ctrl+A` | Select everything |
| `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | Copy / cut / paste |
| `Ctrl+Up` / `Ctrl+Down` | Move the selected notes one step in the key (`Ctrl+Shift` moves them an octave), or only the picked note of a chord |
| `Alt+Up` / `Alt+Down` | Move the selected notes a half step |
| `Ctrl+T` | Transpose the selection by any amount |
| `Enter` / tap `Alt` | Insert note at cursor pitch and selected duration, at the blinking cursor. Does nothing on a highlighted barline, clef or signature |
| `Ctrl+Enter` | Add notehead at cursor pitch to the note before the cursor, or to the selected note or chord |
| `Space` | Insert rest of selected duration, in the same place. A whole rest alone in its bar fills the bar in any time signature |
| `R` | Enter several bars of rest, drawn as one multi-measure rest |
| `Tab` | Insert barline at the cursor; in a middle or bottom voice, go past the one that is there |
| `Shift+Tab` | Cycle the barline at the cursor: single / start repeat / end repeat / double / final |
| `Backspace` / `Delete` | Delete the item before / after the cursor, or the selection or highlighted sign |
| `Ctrl+Backspace` / `Ctrl+Delete` | Delete only the picked note of a chord |
| `1`–`6` | Whole, Half, Quarter, Eighth, Sixteenth, Thirty-second (`6` again for Sixty-fourth) |
| `.` / `Ctrl+.` | Dotted / Double-dotted, for the next note, or on the selected ones |
| `T` | Triplet, for the next notes, or on the selected ones |
| `Ctrl+4`–`Ctrl+9` | Tuplet of that many notes, for the next notes, or on the selected ones |
| `G` | Grace notes on / off, with a duration of their own |
| `Ctrl+G` | Make the note before the cursor, or the selected notes, cue notes: small, and silent in playback. Again for normal ones |
| `L` | Type lyrics, from the note after the cursor on |
| `X` / `Shift+X` | Text above / below the staff, at the note after the cursor |
| `E` | 1st, 2nd, ... ending, from the start of the bar |
| `A` | The next rehearsal letter or number at the start of the bar with the cursor, or take it away |
| `Shift+A` | Type a rehearsal mark: a letter, a number or a name |
| `D` | D.C., D.S., Fine, To Coda, and the segno and coda signs, in the bar with the cursor |
| `U` | Fermata on or off, on the note after the cursor, or on the last one at the end of a bar |
| `H` / `Shift+H` | Start or end a crescendo / diminuendo wedge at the cursor |
| `P` / `F` | *p* / *f* on the note after the cursor; press again for *pp*, *ppp* / *ff*, *fff*, and once more to remove it |
| `Shift+P` / `Shift+F` | *mp* / *mf* on the note after the cursor; press again to remove it |
| `C` | Clef, from the cursor on |
| `K` | Key signature, from the start of the bar |
| `M` | Time signature, from the start of the bar |
| `Shift+T` | Tempo, from the cursor on, with a description such as *Andante* if you like |
| `B` | Cycle beam of the note before the cursor: Auto / Join / Break / Flag. With notes selected, take their beams away, or beam them when none has one |
| `S` | Turn the stem of the note before the cursor, or of the selected notes, around; press again to let it follow the pitch |
| `N` | Start the bar with the cursor on a new line in print, or no longer |
| `7` / `8` / `9` / `0` | Sharp / Flat / Natural / Double-accidental cycle, for the next note, or on the selected ones |
| `;` | Tie, for the next note you enter, or on the selected ones |
| `/` | Slur from the note after the cursor to the next one, or from the next note you enter when there is none |
| `'` / `>` / `_` | Toggle staccato / accent / tenuto, for the next note, or on the selected ones |
| `Ctrl+Z` / `Ctrl+Y` | Undo / Redo |
| `F5` / `Shift+F5` | Play from the cursor / from the beginning |
| `Ctrl+Shift+T` | Tempo for playback only; the score doesn't change |
| `Ctrl+I` | Score setup: title, composer, lyricist, comments, and every staff with its name, group, instrument, transposition, mute and solo |
| `Ctrl+M` | The same window, on the instrument of the staff with the cursor |
| `F6` / `Shift+F6` | Mute / solo the staff with the cursor |
| `Esc` | Stop playback, end the selection, close the import notice |
| `Ctrl+,` | Settings for the whole app: volume, sound while entering and changing notes, tapping `Alt`, new scores and autosave |
| `Alt+F` / `Alt+E` / `Alt+V` / `Alt+I` / `Alt+H` | File / Edit / View / Insert / Help menu. **Insert** lists what you can add, with its key |
| `F1` | List of keyboard shortcuts, with a search by name or key (`Ctrl+F`). `Esc` clears the search, then closes the list |
| `Ctrl+S` / `Ctrl+Shift+S` | Save / Save As |
| `Ctrl+O` / `Ctrl+N` | Open / New score |
| `Ctrl+P` / `Ctrl+Shift+P` | Print / Export as PDF: the full score, one part or the parts that show, staff size and paper |
| `Ctrl+E` | Export as PDF, NoteWorthy text or MIDI |

## Page View

**View > Page View**, or `V`, shows the score on pages while you edit, with the title, line breaks and page breaks it has in print. **View > Continuous View**, or `V` again, goes back to one long line. Everything works the same in both, and the app opens in the view you used last.

The pages have the paper and staff size last chosen in the print panel (`Ctrl+P`). Each view keeps its own zoom. In page view, 100% is the size on paper.

### Choosing which parts show

**View > Show Parts**, or `I`, lists the parts of the score. Clear a check mark to hide that part, or press **Only** to see nothing else, in page view and in continuous view. While something is hidden, the bar at the bottom says how many parts show; click that to choose again.

Hidden parts stay in the score. They still play (`F6` mutes a staff), they are saved and exported, and changes for the whole score, such as a time signature for all staves, reach them too. The print panel starts with the parts that show. Opening another score shows everything again. Both hands of a piano are one part.

### Adjusting the layout

**View > Adjust Layout**, or `Shift+V`, lets you move things on the pages. Notes can't be changed by accident there. `Esc` ends it.

- **Drag** dynamics, wedges, slurs, texts, tempo marks, endings, rehearsal marks, fermatas, lyrics, rests, the title and the credits anywhere.
- **Drag a note** sideways to change the spacing. Everything on that beat goes along. **Drag a barline** to make one bar wider and the other narrower.
- **Drag the lines of the top staff** up or down to move that line of music, and the lines of a lower staff to change its distance from the one above, which is the same on every line.
- `Shift+Click`, or dragging over an empty place, selects several things. `Tab` goes from one to the next, the arrow keys move what is selected a little, and `Shift` with them moves it further.
- `Delete` puts what is selected back where it goes by itself. **View > Reset Layout** does that for everything.

What you move keeps its distance from its note when the music changes. It is undone with `Ctrl+Z`, saved with the score (MusicXML and `.ksc`, for this app only), and printed with the full score. Single parts, continuous view and a page with hidden parts keep the automatic layout.

## Color Themes

The palette button in the title bar and **View > Theme** have three light themes (Light, Sage and Classic) and three dark ones (Dark, Nordic and Synthwave). **System** uses Light or Dark, whichever the computer is set to. Prints and PDFs are always black on white.

## Bar Numbers

**View > Bar Numbers** writes the number over every bar, or every 2nd, 4th, 5th, 8th or 10th, on screen, in print and in PDFs. The choice holds for every score and is kept for the next start. Printed lines always start with their bar number, also when this is off.

## Settings

`Ctrl+,`, or **File > Settings**, has what holds for the whole app. Changes count at once and are kept for the next start. How the score looks (theme, music font, bar numbers, and the wavy warning on bars with the wrong number of beats) is in the **View** menu.

- **Volume** is for everything you hear, on top of the instruments' own levels. Press `F5` in the window to hear it.
- **Play notes as I enter or change them** and **Tapping Alt enters a note** can be turned off.
- **New scores** sets the staves, tempo and composer that `Ctrl+N` and the next start of the app begin with. The open score doesn't change.
- **Autosave** keeps a copy of unsaved work, every minute unless you change it. It never writes to your own file. If the app ends without asking about your changes, the next start offers the copy.

## Title, Composer and Staves

`Ctrl+I`, or **Edit > Score Setup**, opens the score setup window. `Enter` or `Esc` closes it and keeps what you typed.

To change only the title or a staff's name, double-click it on the page. `Enter` keeps it, `Esc` leaves it as it was.

- **Lyricist** is printed under the title. **Comments** are saved with the score but not printed.
- **Add** puts an empty staff below the one with the cursor, in the same opening key and time signature. Type its name right away. **Piano (two staves)** adds a treble and a bass staff joined by a brace.
- The link button groups a staff with the one above it. A group is joined by a brace or a bracket, with barlines through all its staves, or by a bracket with separate barlines for a choir. When you print parts, staves joined by a brace are one part.
- **Transposition** is for instruments that sound higher or lower than written, such as a B♭ clarinet or a horn. It changes what you hear, not the notes on the page. While a staff has no notes yet, its key signature follows, so that it matches the other staves.
- The arrows, or `Alt+Up` / `Alt+Down` in a name, move a staff. A group moves as a whole once the staff is at its edge. The cross removes it with its notes, and undo brings it back.
- Tempo marks and endings hold for the whole score, so they stay when their staff is removed.

## Selecting, Copying and Pasting

Drag over notes to select them, on one staff or several, or hold `Shift` with the keys that move the cursor. The cursor is a blinking line between two notes, as in a text, with a ghost note where `Enter` puts the next one. A click on the left half of a note puts it before that note, and on the right half after it. Clicking a barline, clef or signature highlights that sign, and nothing can be entered on it. While something is selected, the cursor is hidden. `Shift+click` selects up to where you click.

To change one note of a chord, select the chord with `Shift+Left` or `Shift+Right` and go to the note with `Up` or `Down`, or click the notehead. Between the notes, a ghost note shows where `Ctrl+Enter` adds one to the chord, with the length of the chord. `Ctrl+Up/Down` then moves only that note, past the others where they are in its way, and `Ctrl+Backspace` or `Ctrl+Delete` deletes it. Without `Ctrl`, `Backspace` deletes the whole chord.

- Pasting inserts at the cursor and moves what follows along. With something selected, it replaces that.
- Notes copied from several staves go back to those staves when the cursor is on one of them, and otherwise to the cursor's staff and the ones below. A staff that is still too short is filled up with rests.
- Notes keep their pitch when pasted under another clef. The first clef, key and time signature of a staff are never selected.
- What you copied can also be pasted after opening another score, but not in another window of the app.

## Changing Selected Notes

With notes selected, `1`–`6`, `.`, `Ctrl+.`, `T`, `Ctrl+4`–`Ctrl+9`, `7`–`0`, `;`, `/`, `'`, `>`, `_` and `B` change those notes instead of the next one you enter. The dot and articulation keys add theirs to every note, or remove it when all of them have it. A new duration drops the dots. Grace notes keep their duration unless only grace notes are selected.

To make a tuplet, highlight its notes and press `T` for a triplet or `Ctrl+4` to `Ctrl+9` for one of that many notes, or pick a number in the right-click menu, which also has duplets. The notes can have different lengths, as long as they add up to that many equal parts; six eighths become two triplets. The same key takes the tuplet away again. A tuplet of 5, 6 or 7 takes the time of 4, 9 that of 8, 8 that of 6, and 4 or 2 that of 3; in 6/8 and the like, 5, 7 and 9 take the time of 6.

`/` puts one slur over the selected notes of each staff, or removes it when it is there. Slurs that share a note become one.

`7`, `8`, `9` and `0` write their accidental on every selected note, or remove it when all of them have it. With one note of a chord picked, only that note changes. Notes outside the selection keep their sound, so a later note in the bar may get a natural; notes tied to a selected one change with it.

`B` takes the beams of all selected notes away if any has one. Pressed again, it beams all that can be: by the time signature, with single notes left over joined to their neighbor in the bar. The same is in the right-click menu, next to **Join Under One Beam** (one beam per bar), **Start New Beam Here** and **Automatic Beams**. Right-clicking a note that isn't selected selects it.

To transpose, right-click the selection and choose **Transpose…**, or press `Ctrl+T`, and pick how far and which way. `Ctrl+Up/Down` and `Alt+Up/Down` do it without the dialog.

- **Half steps** move every note by exactly the same distance. **Steps in the key** follow the key signature, so a tune stays in its key.
- The key signature stays, and the app writes the accidentals that are needed. Notes outside the selection keep their sound, so they may get or lose an accidental.
- Drum notes don't move.

## Exporting

`Ctrl+E`, or **File > Export**, writes a copy for other programs. Your own file and unsaved changes stay as they are.

- **NoteWorthy text** (`.nwctxt`) is NoteWorthy Composer's text format, not its binary `.nwc`. It is written for version 2.75. Open it there and save it as `.nwc` if you like.
- **MIDI** (`.mid`) has the notes as the app plays them, with repeats written out, and one track per staff. Mute and solo don't affect it.

## Clef, Key, Time Signature and Tempo

`C`, `K`, `M` and `Shift+T`, or the buttons at the left of the toolbar, each open a small panel. Pick with the arrow keys or type a value such as `6/8`, then press `Enter`; `Esc` closes it. Each panel can also change the start of the score, wherever the cursor is.

- Key and time signatures change on every staff unless you turn off **All staves**. A staff that doesn't reach that bar yet is left alone, and the app says so.
- Changing a clef keeps the pitch of the notes after it. Changing the key does not add accidentals, so notes follow the new key.
- A tempo can have a description. Type one, or pick a common one, which also suggests a tempo when the number is outside its usual range. With notes highlighted, the mark goes before the first of them.
- Choosing a clef, key or time signature that was already in effect before the cursor removes the change there. A tempo is always written; to remove one, highlight it and press `Delete`.

## Lyrics

`L`, or **Insert > Lyrics**, opens a text field under the note after the cursor. From the end of the staff it goes to the first note that has no words yet.

- Double-click a word to edit it, in any verse, or the place under a note where a word is missing. Right-clicking a note also offers it.
- `Space` ends a word and `-` ends a syllable; both move to the next note. Notes tied or slurred to the one before, grace notes and rests are passed over. Type `_` for a space inside a syllable.
- Paste a whole verse with hyphens between the syllables to spread it over the notes.
- `Tab` / `Shift+Tab` or the left and right arrow keys step through every note, also the ones that are passed over. `Up` and `Down` change the verse.
- `Esc` or `Enter` goes back to the notes.

## Text

`X` opens a text field above the staff, at the note after the cursor or the first selected one, and `Shift+X` opens one below it. Type anything and press `Enter`; `Esc` leaves things as they were. **Insert** and the right-click menu have both, too.

- `Up` and `Down` move the text above or below the staff while you type.
- Double-click a text to edit it. Clear it to remove it.
- A text belongs to its note: it is copied, cut and deleted with it. Texts that would overlap go on separate lines, and the notes keep their spacing.
- Text is only printed. It doesn't change playback, also when it says "Fine" or "rit."

## Rehearsal Marks

`A` puts a rehearsal mark in a box at the start of the bar with the cursor, and takes it away again. The first one is `A`, and each further one is the next letter. When you add or remove one in between, the letters after it change to match.

- `Shift+A`, or double-clicking a mark, lets you type it. For numbers, type `1` as the first one: the marks after it become numbers, too. A name such as `Solo` is not counted.
- Marks are printed above the top staff and on every part.
- Cutting or deleting a whole bar takes its mark along, and copies have none.
- MusicXML keeps rehearsal marks. NoteWorthy has nothing like them, so the export writes them as bold text.

## Multi-Measure Rests

`R`, or **Insert > Multi-Measure Rest**, enters as many bars of rest as you type. They start at the cursor, or at the next barline when the bar has notes before the cursor. Bars of rest are drawn as one thick bar with their number, also those entered one by one or opened from a file.

- In a full score that takes a rest on every staff, because the bars have to line up. A staff that has already ended doesn't count. In a printed part, only the part's own staves have to rest, so parts have more of them.
- A new clef, key, time signature or tempo, a text, a rehearsal mark, a dynamic, a repeat sign, an ending, a fermata or a new line starts another rest.
- To change one of the bars, move into the rest with `Left` or `Right`. It opens into its single bars and closes again when you leave it. `Ctrl+Left/Right` goes past it, and `Backspace` or `Delete` beside it deletes all of it.
- MusicXML files say where these rests are, so other programs can show them too. NoteWorthy text has the single bars.

## Repeats and Endings

`E`, or the **Bar** button in the toolbar, sets an ending from the start of the bar. Type `1`, `2` or a list such as `1, 2`; the next number is filled in for you. An ending that follows another also gets the repeat sign between them. `Shift+Tab` on or right after a barline changes it on every staff, and barlines you enter later on another staff take over the repeat signs.

`D` opens a panel with the other repeat marks. Press the number of a mark to add it to the bar with the cursor, and again to remove it. The segno and coda signs go at the start of the bar, the others at its end.

- One staff is enough: every staff follows the marks, and they are printed on every part.
- After a D.C. or D.S., repeats are not taken again and only the last ending is played.
- Fine stops the music only after a D.C. or D.S. To Coda also leads on to the coda sign only then. If a score has two coda signs and no To Coda, the first one stands for it.

## Fermatas

`U` puts a fermata on the note or rest after the cursor, or on the last one at the end of a bar, and takes it off again. Fermatas on barlines are kept when a file has them. When played, the note lasts twice as long, but at most two beats longer, and the other staves wait for it.

## Dynamics

`P` writes *p* under the note or rest after the cursor, and `F` writes *f*. No notes move, unless two dynamics would touch. Press the same key again to go on to *pp* and *ppp*, or *ff* and *fff*; the next press removes it. `Shift+P` and `Shift+F` give *mp* and *mf*. Another dynamic key replaces what is there. **Insert > Dynamics** picks any of them directly.

- A dynamic belongs to its own staff and is heard from that note on, up to the next one. Before the first one, notes play as *mf*.
- `H`, some notes and then `F` give a crescendo that ends at the *f*. `Shift+H` and `P` work the same way for a diminuendo.
- On the empty place at the end of a staff, the dynamic waits there for the note you enter next. With notes selected, it goes under the first one.
- The cursor steps over dynamics. Deleting, copying or cutting a note takes its dynamic along.

## Crescendos and Diminuendos

`H` starts a crescendo wedge at the note after the cursor, and `H` again ends it before the cursor. `Shift+H` does the same for a diminuendo. You can press it before entering the notes or go back to notes that are already there.

- With the cursor inside a wedge, its key ends it there, and the other key turns the rest into the opposite wedge.
- Right after a wedge, its key opens it again, to make it longer. At its first note, its key removes it.
- Notes under a wedge get gradually louder or softer when played, up to the dynamic that follows. Without one, the change is two steps, as from *p* to *mf*. A single held note keeps its loudness.

## Sound

Notes sound as you enter them, move them up and down or change their accidentals (unless turned off in the settings; with several notes selected, you hear the first), and `F5` plays the score from the cursor (`Shift+F5` from the beginning). All 128 General MIDI instruments and a drum kit are built in. `Ctrl+M` opens the score setup window, where each staff has an instrument, a mute and a solo button; changes are heard while the score plays. The instrument is saved with the score, mute and solo are not. **File** is lit while a staff is on mute or solo.

**Play at**, next to the play button (`Ctrl+Shift+T`), sets the tempo for listening only, such as to practice slowly. Nothing is written in the score, and printing, saving and MIDI export are not affected.

- Type a tempo, or drag the slider, from a quarter to twice the written tempo. It can be changed while the score plays.
- The number is for the place of the cursor. If the score changes tempo, the whole score is slowed down or sped up by the same percentage, so the changes are still heard.
- The button is lit while the tempo isn't the written one. **As written** goes back to it, and so does opening another score.

To use your own sounds, save any `.sf2` SoundFont as `%APPDATA%\com.keystrokecomposer.app\soundfont.sf2` and restart the app.

The built-in sounds are a reduced [FluidR3 GM](src-tauri/assets/soundfont/LICENSE.txt) by Frank Wen (MIT license), made with `tools/build_soundfont.py`.

## Files

Scores are saved as MusicXML (`.musicxml`) by default, so they also open in MuseScore, Sibelius and similar programs. Save As also offers compressed MusicXML (`.mxl`) and the older `.ksc`.

When a file from another program has notation the app doesn't support, opening it lists what was left out, and saving asks before replacing the original.

## Opening NoteWorthy Files

`Ctrl+O` opens `.nwctxt` text files and `.nwc` files from NoteWorthy Composer 1.55, 1.70, 1.75, 2.00, 2.01, 2.05 and 2.75. The app lists anything it could not keep, such as pedal or breath marks. The import opens as a new unsaved score, so the NoteWorthy file is never overwritten.

## Opening MuseScore Files

`Ctrl+O` opens `.mscz` and `.mscx` files from MuseScore 2, 3 and 4. They are converted to MusicXML on the way in and open as a new unsaved score, so the MuseScore file is never changed. To go back to MuseScore, save as MusicXML and open that there.

- **It keeps:** notes, rests, up to three voices, chords, ties, slurs, tuplets, grace and cue notes, beams and stems set by hand, clefs, key and time signatures, repeats, endings, D.C. and D.S., dynamics, hairpins, tempo marks, texts, rehearsal marks, lyrics, fermatas, line breaks, instruments, transposition, and braces and brackets.
- **It changes:** signs for repeated bars are written out, notes under octave lines are written where they sound, tablature becomes ordinary notes, and a clef with a small 8 becomes a plain clef on a transposed staff.
- **It lists the rest** after opening, such as chord symbols, ornaments or pedal marks.

Files from MuseScore 1 have to be saved by a newer MuseScore first.

## Opening Finale Files

`Ctrl+O` opens `.musx` files, which Finale has used since version 2014. They work like MuseScore files: converted to MusicXML, opened as a new unsaved score, and never changed.

- **It keeps** about the same as from MuseScore files, and beams as they are in Finale. Expressions become dynamics, tempo marks, rehearsal marks or texts.
- **It changes:** notes under octave lines are written where they sound, a time signature that only one staff has is written as tuplets, and a bar with more notes than fit in gets longer.
- **It lists the rest** after opening, such as chord symbols, changes of instrument, or slashes and signs for repeated bars.

Older `.mus` files have to be saved by a newer Finale first, or exported from Finale as MusicXML.

## Opening PDF Files

`Ctrl+O` also opens sheet music in PDF files, printed or scanned. The app reads it on your computer, without the internet, in about 15 to 25 seconds a page, and opens it as a new unsaved score. `Esc` stops it.

- **It reads:** notes, rests, chords, ties, slurs, clefs, key and time signatures, tuplets, repeats, dynamics, crescendo and diminuendo wedges, lyrics of all verses, tempo marks and other words, rehearsal letters and numbers in a box or circle, cue notes, the title, composer and lyricist.
- **It sets up the instruments:** names beside the staves, such as "Trumpet in B♭", "Hr." or "Clarinette en La", give each staff its name, sound and transposition. On a part for one player, the name above the music does. Names can be in English, German, French or Italian. If a score shows all parts in the same key as they sound, they are not transposed; in C major this can't be told, so check it in **Score Setup**.
- **Parts of several players in one file** go on staves of their own, if each starts with the title again. The same holds for a part and the full score. Where bar numbers are printed at the starts of the lines, they keep the parts together: a line with too few or too many bars is corrected, mostly in its rests. Without bar numbers, a bar that was read wrong shifts the rest of its part against the others.
- **It doesn't read:** chord names, pedal marks, fingerings, and words that aren't in Latin letters. Rehearsal letters without a frame are only read if they are large and a page has at least two that follow each other, and numbers without one are not, as they mostly count bars. Tempo marks are taken as quarter notes, or dotted ones.
- **Cue notes**, the small ones that show what another instrument plays, are told apart by the size of their heads and come in small and silent. `Ctrl+G` changes any that were taken for the other kind.
- **Check the result.** On clean scans about 98 of 100 notes come out right. Handwritten, torn or skewed pages do much worse.

To read files without the app: `cd src-tauri && cargo run --release -p omr --example read <folder> <file.pdf>`.

The reader in `src-tauri/omr/` is built on [homr](https://github.com/liebharc/homr), rewritten in Rust, and uses its trained models. Words are read with models by [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR). A small model of this project, trained with `tools/train_signs.py`, checks the clefs and accidentals. The reader has [its own license](src-tauri/omr/LICENSE.md): AGPL-3.0 for the code, with homr's permission to use it in apps under other licenses, CC BY-SA 4.0 for homr's models and Apache-2.0 for PaddleOCR's.

## Roadmap

1. **Milestone 1 — Core Canvas & Keyboard Entry**
2. **Milestone 2 — SoundFont Audio Engine** (`rustysynth` + `cpal`) *(in progress)*
3. **Milestone 3 — NoteWorthy Interop** (import works; `.nwctxt` export remains)
4. **Milestone 4 — MusicXML, MIDI & Print Engraving** (`.musicxml`/`.mxl`, `.mid`, PDF/SVG)
