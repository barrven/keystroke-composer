# Licenses of the recognition models

The files in `models/` (in the installed app, the folder `models`) are neural networks from two projects, homr for the music and PaddleOCR for the words, and a small one of this project's own.

## homr

`segmentation.onnx`, `encoder.onnx`, `decoder.onnx`, `staff_relations.onnx` and `numbers.onnx`:

> homr model weights by the homr contributors, https://github.com/liebharc/homr, licensed under CC BY-SA 4.0

The license is the [Creative Commons Attribution-ShareAlike 4.0 International License](https://creativecommons.org/licenses/by-sa/4.0/legalcode).

### What was changed

These files were renamed. Four of them were made smaller by rounding their weights to 8-bit numbers with `tools/shrink_omr_models.py`. Nothing was trained further. The changed files are shared under the same license, CC BY-SA 4.0.

| File | homr's file | Changed |
| :--- | :--- | :--- |
| `segmentation.onnx` | `segnet_308-3296ccd40960f90ca6ab9c035cca945675d30a0f.onnx` | 8-bit weights |
| `encoder.onnx` | `encoder_pytorch_model_617-b37c78a93962ecd3b4d64c17c1e4e9452e695497.onnx` | 8-bit weights |
| `decoder.onnx` | `decoder_pytorch_model_617-b37c78a93962ecd3b4d64c17c1e4e9452e695497.onnx` | only the name |
| `staff_relations.onnx` | `staff_relations_pdmx2-cc40992a36690003f7ed2bebe197016f19242fa6.onnx` | 8-bit weights |
| `numbers.onnx` | `numbers_v1.onnx` | 8-bit weights |

### What that means

- You may copy, use and change these files, also commercially, if you credit homr as above, say what you changed, and share changed versions under the same license.
- The app that contains them keeps its own license, because it uses them as separate files.
- The files are not encrypted or locked, and must stay that way.

### An open question

homr lists the [data its models were trained with](https://github.com/liebharc/homr/blob/main/LICENSE_FAQ.md#model-weights). Two of the networks started from general image networks trained on ImageNet, whose terms allow non-commercial research. Whether such terms carry over to a network trained from them is not settled. Look into this before selling the app.

## PaddleOCR

`text_places.onnx`, `text.onnx` and `letters.txt` are the PP-OCRv6 small models by [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR), copyright Baidu and the PaddlePaddle authors, in the ONNX form that [RapidOCR](https://github.com/RapidAI/RapidOCR) distributes. They are licensed under the [Apache License 2.0](LICENSE-APACHE.txt), which also allows commercial use.

They were changed with `tools/shrink_text_models.py`: the weights are 8-bit numbers, and the model that reads the letters only knows Latin ones, some signs and digits.

| File | Original |
| :--- | :--- |
| `text_places.onnx` | `PP-OCRv6_det_small.onnx` |
| `text.onnx` | `PP-OCRv6_rec_small.onnx` |
| `letters.txt` | the list of characters in `PP-OCRv6_rec_small.onnx` |

## This project's own

`signs.onnx` finds clefs and accidentals. It was trained from nothing with `tools/train_signs.py`, only on pictures which that script draws: no sheet music, no other model and nothing from homr went into it. It has the same license as the folder `omr`. The pictures were drawn with the music fonts Bravura, Leland, Petaluma and Emmentaler, which are under the SIL Open Font License; the file contains none of them.
