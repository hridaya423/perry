$env:WSL_UTF8=1
Get-Disk | Where-Object BusType -eq 'File Backed Virtual' | Select Number | Out-String
wsl.exe -d Ubuntu -- bash /mnt/c/Users/mukes/verify.sh
wsl.exe -l -v
Get-ChildItem HKCU:\Software\Microsoft\Windows\CurrentVersion\Lxss | ForEach-Object { $p = Get-ItemProperty $_.PSPath; "{0} | {1} | uid {2}" -f $p.DistributionName,$p.BasePath,$p.DefaultUid }
Get-Process | Where-Object { $_.Name -match 'docker' } | Select Name | Out-String
Get-PSDrive C,D | Select Name,@{n='FreeGB';e={[math]::Round($_.Free/1GB,1)}} | Format-Table -Auto | Out-String
