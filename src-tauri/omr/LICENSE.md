# License of the sheet music reader

This folder (`src-tauri/omr/`) is Keystroke Composer's reader for sheet music in PDF files. It is based on [homr](https://github.com/liebharc/homr), and has its own licenses, apart from the rest of the app.

> Uses homr (https://github.com/liebharc/homr), licensed under AGPL-3.0.

## The code

Copyright (C) the homr contributors, and the authors of Keystroke Composer for the changes.

The code here is a port of parts of homr's `homr/` directory from Python to Rust, with changes, together with new code that works closely with it. It is licensed under the [GNU Affero General Public License, version 3](LICENSE-AGPL.txt), with the additional permission that homr gives in its [app permission](LICENSE-EXCEPTION.md). It comes without any warranty, as sections 15 and 16 of the license say.

What was ported, from homr's commit `196e9a65a5593504c9464aad74afb8abc3599187` (December 2026), and changed in December 2026:

| Here | In homr |
| :--- | :--- |
| `symbol.rs`, `triplets.rs` | `transformer/vocabulary.py`, `triplet_restoration.py` |
| `notation/` | `music_xml/`, `music_xml_generator.py` |
| `models.rs`, `reading.rs` | `transformer/` (inference) |
| `systems.rs` | `staff_relations.py` |
| `numbers.rs` | `number_recognition.py` |
| `segments.rs`, `strips.rs`, `parts.rs` | after `segmentation/`, `staff_parsing.py`, `staff_dewarping.py`, mostly rewritten |
| `staves.rs`, `pages.rs`, `image.rs`, `text.rs`, `words.rs`, `wedges.rs`, `workers.rs`, `lib.rs` | new |

None of homr's training code is used. homr itself builds on [oemer](https://github.com/BreezeWhite/oemer) (MIT) and [Polyphonic-TrOMR](https://github.com/NetEase/Polyphonic-TrOMR) (Apache-2.0).

### How it is combined with the app

homr's app permission allows an app to use this code and keep its own license for its other parts, if the following holds:

- **This folder stays under the AGPL with the same permission, and its source is public.** It is, at https://github.com/barrven/keystroke-composer/tree/main/src-tauri/omr.
- **The rest of the app only calls this code and contains none of homr's.** The app hands over a PDF file and gets MusicXML back (`src-tauri/src/pdf_import.rs`). Don't copy or move code from this folder into other parts of the app.
- **The app shows the notice above.** It is in **Help > About**.

## The models

The files in `models/` are neural networks by homr and by PaddleOCR. They are not under the AGPL: homr's are under CC BY-SA 4.0, and PaddleOCR's under Apache-2.0. See [LICENSE-MODELS.md](LICENSE-MODELS.md).

## Other libraries

This code uses [rten](https://github.com/robertknight/rten) to run the models and [hayro](https://github.com/LaurenzV/hayro) to draw PDF pages, both under MIT or Apache-2.0.
