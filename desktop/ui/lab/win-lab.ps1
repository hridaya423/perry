# Loads win-lab.cs, the drill guard and the lab-only screenshot, once per PowerShell process.
if (-not ('PerryLab' -as [type])) {
    Add-Type -TypeDefinition (Get-Content -Raw (Join-Path $PSScriptRoot 'win-lab.cs')) -ReferencedAssemblies System.Windows.Forms, System.Drawing
}
