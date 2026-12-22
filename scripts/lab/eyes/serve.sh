#!/usr/bin/env bash
# From the Mac: scripts/lab/eyes/serve.sh   (serves on 127.0.0.1:18080 here; nothing listens on the network)
# Stop:         scripts/lab/eyes/serve.sh stop
set -euo pipefail
if [[ ${1:-} == stop ]]; then
  exec ssh -o ControlPath=none win-pc "powershell -NoProfile -Command \"Get-Process llama-server -ErrorAction SilentlyContinue | Where-Object Path -like 'D:\\perry-eyes\\*' | Stop-Process -Force\""
fi
exec ssh -o ControlPath=none -o ExitOnForwardFailure=yes -L 18080:127.0.0.1:18080 win-pc \
  '/d/perry-eyes/llama/llama-server.exe -m D:/perry-eyes/models/Deixis-4B-Q4_K_M.gguf --mmproj D:/perry-eyes/models/mmproj-Deixis-4B-F16.gguf --host 127.0.0.1 --port 18080 -ngl 99 -c 8192 -np 1 --cache-ram 0 --no-webui 2>&1 | tee /d/perry-eyes/server.log'
