#!/usr/bin/env bash
# 准备本地 OCR 的三份模型（ADR-0037 D73 第 2、4 点）：从 PyPI 下载 RapidOCR 3.10.0 的 wheel（Apache-2.0），核对 SHA-256，
# 只取出 rapidocr/models/ 下的三份 ONNX 模型（文字检测、方向分类、文字识别），逐个再核对 SHA-256 后放进目标目录。
# 不运行 wheel 里的任何代码，也不装 Python 包。
#
# 版本、地址与哈希和 xtask 的 ocr_models.rs、clairmap-contracts 的 ocr.rs 登记的一致，`cargo xtask` 的测试核对本文件。
#
# 用法：
#   ./.github/scripts/install-ocr-models.sh <目录>
#     产品安装：<目录> 用运行时目录下的 ocr 子目录（`clairmap doctor` 的 OCR 检查给出完整路径）；
#     CI：不给目录时放到运行器的临时目录，并把路径经 GITHUB_ENV 写进 CLAIRMAP_OCR_MODELS（真模型的测试读它）。
set -euo pipefail

wheel_url=https://files.pythonhosted.org/packages/59/07/203065283bba0c5e9c10af3602dc25ab3e59ee54dc2d1d22c8faeabf5ed8/rapidocr-3.10.0-py3-none-any.whl
wheel_sha256=2fc34e26cd0f48514804a94f8832283039c7334076bff60768b1fed9ad068050
# 文件名与 SHA-256，按检测、方向分类、识别的顺序
models=(
  "PP-OCRv6_det_small.onnx 090f04abcd9d9a7498bc4ebf677e4cb9bdce1fe4197ddb7e529f1ef44e1ff94f"
  "ch_ppocr_mobile_v2.0_cls_mobile.onnx e47acedf663230f8863ff1ab0e64dd2d82b838fceb5957146dab185a89d6215c"
  "PP-OCRv6_rec_small.onnx 6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884"
)

dest="${1:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/clairmap-ocr-models}"
mkdir -p "$dest"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

curl -fsSL --retry 3 "$wheel_url" -o "$work/rapidocr.whl"
echo "$wheel_sha256  $work/rapidocr.whl" | sha256sum -c -

for entry in "${models[@]}"; do
  file="${entry%% *}"
  sha256="${entry##* }"
  unzip -p "$work/rapidocr.whl" "rapidocr/models/$file" > "$work/$file"
  echo "$sha256  $work/$file" | sha256sum -c -
  mv "$work/$file" "$dest/$file"
done

if [ $# -eq 0 ] && [ -n "${GITHUB_ENV:-}" ]; then
  echo "CLAIRMAP_OCR_MODELS=$dest" >> "$GITHUB_ENV"
fi
echo "OCR 模型已就绪：$dest"
