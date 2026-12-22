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

## Dexter-1 and DeepSeek V4.1 Flash (2026-12-22)

`real-*` files use 38 requests (28 present, 10 absent) over 7 screenshots of real Mac apps. The pictures are
not in the repo because they show a real desktop. Boxes came from the accessibility tree, checked by eye.

| Model | Real: found | Real: absent refused | Synthetic: found | Synthetic: absent refused | Time per look |
|---|---|---|---|---|---|
| DeepSeek 1214 Ultra-fast, cloud | 25/28 | 7/10 | 18/18 | 4/6 | 0.65 s |
| DeepSeek 1017 Ultra-fast, cloud | 26/28 | 8/10 | 15/18 | 4/6 | 0.6 s |
| Deixis-4B, RTX 4070 Ti | 25/28 | 8/10 | 18/18 | 4/6 | 1 to 2.5 s |
| Dexter-1, plain wording | 17/28 | 0/10 | 10/18 | 2/6 | 0.67 s a step, 2 or 3 steps |
| Dexter-1, instructions written to its guide | 22/28 | 4/10 | not run | not run | same |

- Dexter ran at commit 12c36012 in a simulated loop on still pictures, without its Linux-only fast kernels. The
  GPU was shared, so its times are high; a third-party Windows port reports 147 ms a step.
- DeepSeek saw the window with everything personal painted out. Deixis saw the full 1920x1080 screen. Dexter
  saw a 1366x768 crop around the window; the full screen (13 of 25 before the run was stopped) and a shrunk
  screen (15/28) were worse.
- `confirm_bench.py`: a second, zoomed-in look at each DeepSeek 1214 answer refused all 8 wrong points and
  accepted 33 of 43 right ones, 0.57 s median. On a larger sample of 173 points this did not hold: the best
  wording accepted 97 of 117 right points and 5 of 56 wrong ones.

## What Perry ships (2026-12-22)

`App/Tools/WindowEyes.swift` is used only when accessibility describes nothing in the window.

1. Vision reads the window's text on the Mac. One exact match is pressed with no cloud call.
2. If the user allowed pictures, three looks go out at once: a strict question to 1214 and 1017, and
   DeepSeek's own pointing format to 1214. Each point gets a 340-point close-up, and Perry presses only when two
   close-ups land within 8 points of each other.
3. One press, then proof that the window changed. Hovering and tooltips do not count.

Two looks agreeing from afar was not enough. On 28 new requests in Blender's icon bars it pressed the wrong
neighbour 7 times. The 90 pictures are the 62 above plus those 28; the rule was chosen on the same 90, so the
last row flatters it.

| Rule, 90 pictures (66 present, 24 absent) | Found | Wrong press | Absent refused | Median |
|---|---|---|---|---|
| Agreement from afar | 52 | 9 | 24 | 0.86 s |
| Two close-ups agree, tuned offline | 56 | 0 | 24 | 1.4 s |
| Two close-ups agree, shipped code on the mini | 55 | 1 | 24 | 1.6 s |

Live in Blender 5.0 on the mini (M4), request to press: 0.13 to 0.16 s for a label when the window was read while the
user talked, 0.6 s when it was not, and 1.7 to 2.3 s for an unlabelled icon. Screenshots confirmed 6 of 6
presses in the last icon run, with one icon missed and one absent item refused.

Rerun: set `PERRY_EYES_PICTURES` (folders with a `manifest.json`) or `PERRY_EYES_APP` and `PERRY_EYES_GOALS`, and
run `WindowEyesLiveTests` through `scripts/test-on-mini.sh`.

- A model that can see is needed for step 2. With one model for both tiers the two strict looks are the same look.
- Reading 1366-pixel text works in one pass. Above that, two overlapping bands found 30 of 30 Blender labels
  and one pass found 11.
