# The lab's test window on Windows, twin of notes.py: a WinForms editor with a File, Edit and Help
# menu that writes its text to <file> on every change. -Password adds a password box below the
# text, which writes what it receives to <file>.password. -Canvas adds a painted Send button with
# no accessibility element below the text; a click inside it writes "send x,y" to <file>.canvas.
# notes.ps1 <file> [title] [-Password] [-Canvas]
param([Parameter(Mandatory)][string]$Path, [string]$Title = 'Lab Notes', [switch]$Password, [switch]$Canvas)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
[Windows.Forms.Application]::EnableVisualStyles()
$form = New-Object Windows.Forms.Form
$form.Text = $Title
$form.StartPosition = 'Manual'
$form.Bounds = New-Object Drawing.Rectangle 400, 200, 640, 420
$menu = New-Object Windows.Forms.MenuStrip
foreach ($top in @(@('File', 'New', 'Open', 'Save', 'Quit'), @('Edit', 'Undo', 'Copy', 'Paste'), @('Help', 'About'))) {
    $item = New-Object Windows.Forms.ToolStripMenuItem $top[0]
    foreach ($name in $top[1..($top.Count - 1)]) { [void]$item.DropDownItems.Add($name) }
    [void]$menu.Items.Add($item)
}
$text = New-Object Windows.Forms.TextBox
$text.Multiline = $true
$text.AccessibleName = 'Notes'
$text.Font = New-Object Drawing.Font 'Segoe UI', 12
$text.Dock = 'Fill'
if (Test-Path $Path) { $text.Text = [IO.File]::ReadAllText($Path) }
$text.Add_TextChanged({ [IO.File]::WriteAllText($Path, $text.Text) })
$form.Controls.Add($text)
if ($Password) {
    $secret = New-Object Windows.Forms.TextBox
    $secret.UseSystemPasswordChar = $true
    $secret.AccessibleName = 'Password'
    $secret.Dock = 'Bottom'
    $secret.Add_TextChanged({ [IO.File]::WriteAllText("$Path.password", $secret.Text) })
    $form.Controls.Add($secret)
    $form.Add_Shown({ $secret.Focus() })
}
if ($Canvas) {
    $board = New-Object Windows.Forms.Panel
    $board.Dock = 'Bottom'
    $board.Height = 120
    $board.BackColor = [Drawing.Color]::FromArgb(245, 245, 245)
    $button = New-Object Drawing.Rectangle 460, 34, 140, 52
    $board.Add_Paint({
        param($sender, $paint)
        $paint.Graphics.SmoothingMode = 'AntiAlias'
        $paint.Graphics.FillRectangle((New-Object Drawing.SolidBrush ([Drawing.Color]::FromArgb(46, 160, 67))), $button)
        $font = New-Object Drawing.Font 'Segoe UI', 14, ([Drawing.FontStyle]::Bold)
        $format = New-Object Drawing.StringFormat
        $format.Alignment = 'Center'
        $format.LineAlignment = 'Center'
        $paint.Graphics.DrawString('Send', $font, [Drawing.Brushes]::White, [Drawing.RectangleF]$button, $format)
    })
    $board.Add_MouseClick({
        param($sender, $click)
        if ($button.Contains($click.Location)) { [IO.File]::WriteAllText("$Path.canvas", "send $($click.X),$($click.Y)") }
    })
    $form.Controls.Add($board)
}
$form.Controls.Add($menu)
$form.MainMenuStrip = $menu
$form.Add_Shown({ $form.TopMost = $true; $form.TopMost = $false; $form.Activate() })
[Windows.Forms.Application]::Run($form)
