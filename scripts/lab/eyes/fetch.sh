#!/usr/bin/env bash
# Runs on the Windows PC (Git Bash): ssh win-pc 'bash -s' < scripts/lab/eyes/fetch.sh
set -euo pipefail
R=/d/perry-eyes
mkdir -p "$R/llama" "$R/models" "$R/downloads"
L=https://github.com/ggml-org/llama.cpp/releases/download/b13584
for z in llama-b13584-bin-win-cuda-12.4-x64.zip cudart-llama-bin-win-cuda-12.4-x64.zip; do
  curl -sfL --retry 10 --retry-all-errors -C - -o "$R/downloads/$z" "$L/$z"
  unzip -oq "$R/downloads/$z" -d "$R/llama"
done
H=https://huggingface.co/eschatialabs/Deixis-4B-GGUF/resolve/main
for f in Deixis-4B-Q4_K_M.gguf mmproj-Deixis-4B-F16.gguf; do
  curl -sfL --retry 10 --retry-all-errors -C - -o "$R/models/$f" "$H/$f"
done
(cd "$R/models" && sha256sum *.gguf)
echo DONE
