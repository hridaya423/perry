C="node D:/perry-port-shell-spike/launch/ctl.js"
M="powershell -NoProfile -ExecutionPolicy Bypass -File D:/perry-port-shell-spike/launch/measure.ps1"
DEF="--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"
run() { name=$1; shift; printf "%s\r\n" "$@" > launch/env.cmd
  MSYS_NO_PATHCONV=1 schtasks /run /tn PerrySpikeApp >/dev/null; sleep 15
  echo "== $name"; $C state
  $M -Label "$name" -Seconds 60 | grep -E "avg_cpu_pct_core|max_ws|max_private|last_private_ws"
  if [ -n "$OV" ]; then $C stats reset; $C a on; sleep 4; $M -Label "$name-overlay-a" -Seconds 60 | grep -E "avg_cpu_pct_core|max_ws|max_private|last_private_ws"; $C stats; $C a off; fi
  $C state; $C quit; sleep 3; }
run default "rem default"
run low "set PERRY_WV2_LOW=1"
OV=1 run nogpu "set PERRY_WV2_ARGS=$DEF --disable-gpu"
OV= run nogpu-low "set PERRY_WV2_ARGS=$DEF --disable-gpu" "set PERRY_WV2_LOW=1"
rm -f launch/env.cmd
