# Models

`selfie_segmentation_landscape.onnx`: MediaPipe Selfie Segmentation (landscape, 256×144) by Google, licensed under
the Apache License 2.0. ONNX conversion from
[onnx-community/mediapipe_selfie_segmentation_landscape](https://huggingface.co/onnx-community/mediapipe_selfie_segmentation_landscape)
(`onnx/model.onnx`, SHA-256 `7a0adcfdb1715d3b0ff0f61486d8a181c33f4a208343a5abfccbc6540e872d24`).
Changed with `downgrade.py` so that the machine learning built into Windows can load it: ONNX IR 7 and
opset 13, with each `HardSwish(x)` written as `x * HardSigmoid(x, 1/6, 0.5)`, which computes the same.
Used on Windows to separate the presenter from the room; the Mac uses Apple Vision.

Input `pixel_values`: RGB from 0 to 1, 1×3×144×256. Output `alphas`: 1×1×144×256, 1 where the person is.
