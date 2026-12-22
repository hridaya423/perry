# Vision fallback experiment (2026-12-21/22)

Deixis-4B Q4_K_M + F16 projector, llama.cpp b13584 (CUDA 12.4), RTX 4070 Ti, everything in `D:/perry-eyes`.

```sh
scripts/lab/eyes/serve.sh          # start; tunnels 127.0.0.1:18080 to the PC
scripts/lab/eyes/serve.sh stop     # free the GPU
python3 scripts/lab/eyes/make_testset.py /tmp/eyes-testset
python3 scripts/lab/eyes/bench.py /tmp/eyes-testset --task click
```

`fetch.sh` re-downloads the server and weights. Remove everything with `ssh win-pc 'rm -rf /d/perry-eyes'`.

Raw rows are in `results/`: `mac-*` went over the tunnel, `pc-*` ran on the PC against localhost.
The GPU and D: disk were shared with Blender and Strobe jobs, so timings carry that noise.
