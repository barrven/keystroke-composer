"""Shrinks homr's ONNX models for the PDF import by storing their weights as 8-bit integers.

    pip install onnx numpy
    python tools/shrink_omr_models.py <folder with homr's .onnx files> src-tauri/omr/models

Every large weight becomes an int8 tensor followed by a DequantizeLinear node, so the network
itself still calculates with floats. homr's decoder already has 8-bit weights and is copied as is.
See src-tauri/omr/LICENSE-MODELS.md for where the models come from and their license.
"""

import glob
import os
import shutil
import sys

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper

# homr's file name starts with -> name used here
NAMES = {
    "segnet_": "segmentation.onnx",
    "encoder_": "encoder.onnx",
    "decoder_": "decoder.onnx",
    "staff_relations_": "staff_relations.onnx",
    "numbers_": "numbers.onnx",
}
SMALLEST = 512


def shrink(model: onnx.ModelProto) -> None:
    graph = model.graph
    nodes = []
    for tensor in list(graph.initializer):
        if tensor.data_type != TensorProto.FLOAT:
            continue
        values = numpy_helper.to_array(tensor)
        if values.size < SMALLEST or values.ndim < 2:
            continue
        axis = 0 if values.ndim > 2 else values.ndim - 1
        others = tuple(i for i in range(values.ndim) if i != axis)
        scale = np.abs(values).max(axis=others) / 127
        scale[scale == 0] = 1
        shape = [-1 if i == axis else 1 for i in range(values.ndim)]
        small = np.round(values / scale.reshape(shape)).astype(np.int8)
        name = tensor.name
        graph.initializer.remove(tensor)
        graph.initializer.append(numpy_helper.from_array(small, name + "_i8"))
        graph.initializer.append(numpy_helper.from_array(scale.astype(np.float32), name + "_scale"))
        nodes.append(
            helper.make_node("DequantizeLinear", [name + "_i8", name + "_scale"], [name], axis=axis)
        )
    for node in reversed(nodes):
        graph.node.insert(0, node)


def main() -> None:
    source, target = sys.argv[1:3]
    os.makedirs(target, exist_ok=True)
    for path in sorted(glob.glob(os.path.join(source, "**", "*.onnx"), recursive=True)):
        base = os.path.basename(path)
        name = next((new for old, new in NAMES.items() if base.startswith(old)), None)
        if name is None or "fp16" in base or "_argmax" in base:
            continue
        output = os.path.join(target, name)
        if name == "decoder.onnx":
            shutil.copyfile(path, output)
        else:
            model = onnx.load(path)
            shrink(model)
            onnx.checker.check_model(model)
            onnx.save(model, output)
        print(f"{base} -> {name}: {os.path.getsize(path) // 1000} -> {os.path.getsize(output) // 1000} KB")


if __name__ == "__main__":
    main()
