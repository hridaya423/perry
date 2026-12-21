$app = @(Get-Process perry-shell-spike -ErrorAction SilentlyContinue | ForEach-Object Id)
"app pids: $app"
Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | ForEach-Object {
  $d = if ($_.CommandLine -match 'user-data-dir="?([^" ]+)') { $matches[1] } else { '' }
  $t = if ($_.CommandLine -match '--type=([a-z-]+)') { $matches[1] } else { 'browser' }
  "{0} parent={1} type={2} data={3}" -f $_.ProcessId, $_.ParentProcessId, $t, $d
}
