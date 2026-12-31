"""Prepares the text recognition models for the PDF import: smaller, and for Latin letters only.

    pip install onnx numpy
    python tools/shrink_text_models.py <folder with PP-OCRv6_*_small.onnx> src-tauri/omr/models

The models are PP-OCRv6 small by PaddleOCR, as ONNX files from the `rapidocr` Python package. The
recognition model tells 18,708 characters apart, most of them Chinese; only those in `is_kept` stay,
and their list goes to letters.txt. The weights become 8-bit, as in shrink_omr_models.py.
See src-tauri/omr/LICENSE-MODELS.md for the license.
"""

import os
import sys

import onnx
from onnx import numpy_helper, version_converter

from shrink_omr_models import shrink

FILES = {"PP-OCRv6_det_small.onnx": "text_places.onnx", "PP-OCRv6_rec_small.onnx": "text.onnx"}


def is_kept(character: str) -> bool:
    code = ord(character) if len(character) == 1 else 0
    return 0x20 < code < 0x180 or 0x218 <= code <= 0x21B or character in "–—‘’“”„•…♩♪♫♭♯"


def keep_latin(model: onnx.ModelProto) -> str:
    """Takes the other characters out of the last layer. Returns those that are left."""
    listed = next(p for p in model.metadata_props if p.key == "character")
    characters = listed.value.split("\n")
    kept = [i for i, c in enumerate(characters) if is_kept(c)]
    # The first number means "no character", and the one after all characters is the space.
    columns = [0, *(i + 1 for i in kept), len(characters) + 1]
    for tensor in model.graph.initializer:
        if tensor.dims and tensor.dims[-1] == len(characters) + 2:
            values = numpy_helper.to_array(tensor)[..., columns]
            tensor.CopyFrom(numpy_helper.from_array(values, tensor.name))
    del model.metadata_props[:]
    del model.graph.value_info[:]
    model.graph.output[0].type.tensor_type.shape.dim[-1].dim_value = len(columns)
    return "".join(characters[i] for i in kept)


def main() -> None:
    source, target = sys.argv[1:3]
    for old, new in FILES.items():
        path, output = os.path.join(source, old), os.path.join(target, new)
        model = onnx.load(path)
        if new == "text.onnx":
            with open(os.path.join(target, "letters.txt"), "w", encoding="utf-8", newline="") as file:
                file.write(keep_latin(model))
        model = version_converter.convert_version(model, 13)  # the first with 8-bit weights per channel
        shrink(model)
        onnx.checker.check_model(model)
        onnx.save(model, output)
        print(f"{old} -> {new}: {os.path.getsize(path) // 1000} -> {os.path.getsize(output) // 1000} KB")


if __name__ == "__main__":
    main()
