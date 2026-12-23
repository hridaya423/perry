# A lab window whose content has no accessibility tree, twin of the Linux drills' xmessage note:
# a borderless-content form at 1000,600 that paints its text itself.
# win-bare.ps1 [text] [-Full]   (-Full: borderless and covering the whole screen, as a fullscreen video or game)
param([string]$Text = 'Lab note without accessibility', [switch]$Full)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$form = New-Object Windows.Forms.Form
$form.Text = 'Lab note'
$form.StartPosition = 'Manual'
$form.Bounds = New-Object Drawing.Rectangle 1000, 600, 320, 130
$form.BackColor = [Drawing.Color]::White
if ($Full) { $form.FormBorderStyle = 'None'; $form.Bounds = [Windows.Forms.Screen]::PrimaryScreen.Bounds; $form.BackColor = [Drawing.Color]::FromArgb(30, 60, 90) }
$form.Add_Paint({ param($sender, $event) $event.Graphics.DrawString($Text, (New-Object Drawing.Font 'Segoe UI', 11), [Drawing.Brushes]::Black, 12, 24) })
[Windows.Forms.Application]::Run($form)
