param([int]$X = 460, [int]$Y = 0, [int]$W = 1000, [int]$H = 640, [switch]$Top)
. D:\perry-port-shell-spike\launch\lib.ps1
$f = New-Object System.Windows.Forms.Form
$f.Text = "Click-through target"; $f.StartPosition = "Manual"; $f.FormBorderStyle = "None"; $f.ShowInTaskbar = $false; $f.TopMost = [bool]$Top
$f.Location = New-Object System.Drawing.Point($X, $Y); $f.Size = New-Object System.Drawing.Size($W, $H)
$f.Add_Paint({ param($s, $e)
  $r = New-Object System.Drawing.Rectangle(0, 0, $f.Width, $f.Height)
  $br = New-Object System.Drawing.Drawing2D.LinearGradientBrush($r, [System.Drawing.Color]::FromArgb(214, 196, 178), [System.Drawing.Color]::FromArgb(120, 150, 170), 90.0)
  $e.Graphics.FillRectangle($br, $r) })
$p = New-Object System.Windows.Forms.Panel
$p.Location = New-Object System.Drawing.Point(250, 250); $p.Size = New-Object System.Drawing.Size(500, 300); $p.BackColor = [System.Drawing.Color]::FromArgb(245, 243, 238)
$l = New-Object System.Windows.Forms.Label
$l.Text = "Perry test window (closes by itself in a minute)"; $l.Font = New-Object System.Drawing.Font("Segoe UI Semibold", 11); $l.Location = New-Object System.Drawing.Point(24, 20); $l.AutoSize = $true
$b = New-Object System.Windows.Forms.Button
$b.Text = "Clicked 0"; $b.Font = New-Object System.Drawing.Font("Segoe UI", 14); $b.Size = New-Object System.Drawing.Size(200, 64); $b.Location = New-Object System.Drawing.Point(150, 110)
$b.FlatStyle = "Flat"; $b.BackColor = [System.Drawing.Color]::White
$script:n = 0
$b.Add_Click({ $script:n++; $b.Text = "Clicked $script:n"; $b.BackColor = [System.Drawing.Color]::FromArgb(156, 203, 182); Add-Content "$Root\logs\clicks.log" ("{0:o} click {1}" -f (Get-Date), $script:n) })
$p.Controls.Add($l); $p.Controls.Add($b); $f.Controls.Add($p)
$f.Add_Shown({ $f.Activate(); $q = $b.PointToScreen((New-Object System.Drawing.Point(0, 0))); Set-Content "$Root\logs\target.json" ("{0} {1} {2} {3}" -f $q.X, $q.Y, $b.Width, $b.Height) })
[System.Windows.Forms.Application]::Run($f)
