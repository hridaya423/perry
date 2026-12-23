C="node D:/perry-port-shell-spike/launch/ctl.js"
M="powershell -NoProfile -ExecutionPolicy Bypass -File D:/perry-port-shell-spike/launch/measure.ps1"
$C quit; sleep 5
for i in 1 2 3 4 5; do
  rm -f logs/spike.log
  MSYS_NO_PATHCONV=1 schtasks /run /tn PerrySpikeApp >/dev/null
  for j in $(seq 120); do grep -q first_paint logs/spike.log 2>/dev/null && break; sleep 0.5; done
  echo "run $i: $(grep -E "^[0-9.]+ (start|first_paint)" logs/spike.log | tr "\n" " ")"
  sleep 3; $C quit >/dev/null; sleep 6
done
MSYS_NO_PATHCONV=1 schtasks /run /tn PerrySpikeApp >/dev/null; sleep 20
$C notch noblink
$M -Label idle-noblink -Seconds 60 | grep -E "avg_cpu_pct_core|max_ws|max_private|last_private_ws"
$C state
