# Chinese-CLIP ViT-B/16

These files provide local image-text retrieval for Xunji.

- Original project: <https://github.com/OFA-Sys/Chinese-CLIP> (MIT License)
- Base model: <https://huggingface.co/OFA-Sys/chinese-clip-vit-base-patch16>
- ONNX conversion: <https://huggingface.co/Xenova/chinese-clip-vit-base-patch16>
- Included model: `chinese-clip-model-q4.onnx` (4-bit quantized ONNX)
- Included tokenizer/configuration: `tokenizer.json`, `config.json`,
  `preprocessor_config.json`

The model is used only for local, offline image search in Xunji.
