set -x
C="node D:/perry-port-shell-spike/launch/ctl.js"
M="powershell -NoProfile -ExecutionPolicy Bypass -File D:/perry-port-shell-spike/launch/measure.ps1"
rm -f logs/spike.log
MSYS_NO_PATHCONV=1 schtasks /run /tn PerrySpikeApp; sleep 15
$C state
$M -Label idle-rest -Seconds 60
$C notch peek; sleep 3
$M -Label notch-peek -Seconds 60
$C notch close; sleep 2
$C stats reset; $C a on; sleep 4
$M -Label overlay-a -Seconds 60
$C stats > logs/stats-a.json; $C a off; sleep 2
$C stats reset; $C b on; sleep 4
$M -Label overlay-b -Seconds 60
$C stats > logs/stats-b.json; $C b off; sleep 10
$M -Label idle-after -Seconds 60
$C state
