param([string]$Label, [int]$Seconds = 60)
$ErrorActionPreference = "Stop"
$cores = (Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors
$root = Get-Process perry-shell-spike | Select-Object -First 1
function Tree {
  $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name, CommandLine
  $ids = @($root.Id); $more = $true
  while ($more) { $more = $false; foreach ($p in $all) { if ($ids -contains $p.ParentProcessId -and -not ($ids -contains $p.ProcessId)) { $ids += $p.ProcessId; $more = $true } } }
  $all | Where-Object { $ids -contains $_.ProcessId }
}
function Sample($procs) {
  $cpu = 0.0; $ws = 0; $pv = 0; $n = 0; $per = @{}; $wsp = 0
  $ids = $procs | ForEach-Object { $_.ProcessId }
  foreach ($q in (Get-CimInstance Win32_PerfRawData_PerfProc_Process -Property IDProcess, WorkingSetPrivate)) { if ($ids -contains $q.IDProcess) { $wsp += $q.WorkingSetPrivate } }
  foreach ($p in $procs) { $g = Get-Process -Id $p.ProcessId -ErrorAction SilentlyContinue; if ($g) { $cpu += $g.TotalProcessorTime.TotalMilliseconds; $ws += $g.WorkingSet64; $pv += $g.PrivateMemorySize64; $n++; $per[$p.ProcessId] = @($g.TotalProcessorTime.TotalMilliseconds, $g.WorkingSet64, $g.PrivateMemorySize64) } }
  [pscustomobject]@{ t = [Diagnostics.Stopwatch]::GetTimestamp() / [Diagnostics.Stopwatch]::Frequency * 1000; cpu = $cpu; ws = $ws; pv = $pv; wsp = $wsp; n = $n; per = $per }
}
$procs = Tree
$first = Sample $procs; $prev = $first; $rows = @(); $wsmax = 0; $pvmax = 0; $wspmax = 0; $cpumax = 0
for ($i = 1; $i -le $Seconds; $i++) {
  Start-Sleep -Milliseconds 1000
  if ($i % 10 -eq 0) { $procs = Tree }
  $s = Sample $procs
  $c = ($s.cpu - $prev.cpu) / ($s.t - $prev.t) * 100
  $rows += [pscustomobject]@{ i = $i; cpu_pct_core = [math]::Round($c, 3); ws_mb = [math]::Round($s.ws / 1MB, 1); private_mb = [math]::Round($s.pv / 1MB, 1); private_ws_mb = [math]::Round($s.wsp / 1MB, 1); procs = $s.n }
  if ($s.ws -gt $wsmax) { $wsmax = $s.ws }; if ($s.pv -gt $pvmax) { $pvmax = $s.pv }; if ($s.wsp -gt $wspmax) { $wspmax = $s.wsp }; if ($c -gt $cpumax) { $cpumax = $c }
  $prev = $s
}
$avg = ($prev.cpu - $first.cpu) / ($prev.t - $first.t) * 100
$per = foreach ($p in $procs) {
  $a = $first.per[$p.ProcessId]; $b = $prev.per[$p.ProcessId]
  $type = if ($p.CommandLine -match "--type=([a-z-]+)") { $matches[1] } elseif ($p.Name -like "msedgewebview2*") { "browser" } else { "app" }
  if ($b) { [pscustomobject]@{ pid = $p.ProcessId; name = $p.Name; type = $type; cpu_pct_core = if ($a) { [math]::Round(($b[0] - $a[0]) / ($prev.t - $first.t) * 100, 3) } else { $null }; ws_mb = [math]::Round($b[1] / 1MB, 1); private_mb = [math]::Round($b[2] / 1MB, 1) } }
}
$sum = [pscustomobject]@{ label = $Label; seconds = $Seconds; cores = $cores; avg_cpu_pct_core = [math]::Round($avg, 3); avg_cpu_pct_machine = [math]::Round($avg / $cores, 4); max_cpu_pct_core = [math]::Round($cpumax, 3); max_ws_mb = [math]::Round($wsmax / 1MB, 1); max_private_mb = [math]::Round($pvmax / 1MB, 1); max_private_ws_mb = [math]::Round($wspmax / 1MB, 1); last_private_ws_mb = $rows[-1].private_ws_mb; last_ws_mb = $rows[-1].ws_mb; last_private_mb = $rows[-1].private_mb; procs = $prev.n; per_process = $per }
$rows | Export-Csv -NoTypeInformation "D:\perry-port-shell-spike\logs\measure-$Label.csv"
$sum | ConvertTo-Json -Depth 4 | Set-Content "D:\perry-port-shell-spike\logs\measure-$Label.json"
$sum | ConvertTo-Json -Depth 4
