# Linux, first with a real distribution if there is one that Windows itself can read.
$realLinux = '\\wsl.localhost\rsfe-linux'
$installed = Get-ChildItem $linuxKey -ErrorAction SilentlyContinue |
    Where-Object { $_.GetValue('DistributionName') -eq 'rsfe-linux' }
$why = 'none is installed'
if ($installed) {
    try { Get-ChildItem $realLinux -ErrorAction Stop | Out-Null; $why = '' } catch { $why = "$_" }
}
if (-not $why) {
    Send-Keys '^l'
    Send-Keys '\\wsl.localhost{ENTER}'
    Check 'Linux lists the real distribution' { Find-Item 'rsfe-linux' }
    Click-InTree 'Linux'
    Send-Keys '{RIGHT}'
    Click-InTree 'rsfe-linux'
    Check 'the files of a distribution are listed' { (Find-Item 'etc') -and (Find-Item 'home') }
    Save-Screen '20-linux-files'
    Click-Item 'home'
    Send-Keys '{ENTER}'
    Check 'a Linux folder opens' { $app.Refresh(); $app.MainWindowTitle -like 'home -*' }
    Send-Keys '^+n'
    Wait-Naming
    Send-Keys 'made here{ENTER}'
    Check 'a folder can be made in Linux' { (Find-Item 'made here') -and (Test-Path "$realLinux\home\made here") }
    Send-Keys '^l'
    Send-Keys '/etc{ENTER}'
    Check 'a path typed as in Linux works' { Find-Item 'passwd' }
    Check 'links that lead nowhere in Windows are listed' { Find-Item 'mtab' }
    Save-Screen '20-linux-etc'
    Send-Keys '%{UP}'
    Send-Keys '%{UP}'
    Check 'up from a distribution is Linux' { $app.Refresh(); $app.MainWindowTitle -like 'Linux -*' }
} else {
    Write-Host "SKIP  the files of a Linux distribution: $why"
    Add-Result ':heavy_minus_sign: Skipped' "the files of a Linux distribution: $why"
}

# Then with one that only looks installed.
New-Item $fakeLinux -Force | Out-Null
Set-ItemProperty $fakeLinux 'DistributionName' 'Pretend-1.0'
Set-ItemProperty $fakeLinux 'State' 1 -Type DWord
Send-Keys '^l'
Send-Keys '\\wsl.localhost{ENTER}'
Send-Keys '{F5}'
Check 'Linux lists a new distribution' {
    $app.Refresh()
    $app.MainWindowTitle -like 'Linux -*' -and (Find-Item 'Pretend-1.0')
}
Check 'Linux is in the tree' { Find-InTree 'Linux' }
Save-Screen '20-linux'
Click-Item 'Pretend-1.0' -Right
Check 'a distribution can be opened but not deleted' {
    (Find-MenuItem 'Open') -and -not (Find-MenuItem 'Delete')
}
Check-MenuIcons 'a Linux distribution'
Send-Keys '{ESC}'
Click-InTree 'Linux' -Right
Check-MenuIcons 'Linux'
Send-Keys '{ESC}'
Send-Keys '^+2'
Wait-Quiet 250
Save-Screen '20-linux-large-icons'
Send-Keys '^+6'
Remove-Item $fakeLinux
Send-Keys '{F5}'
Check 'a distribution that was removed goes' { -not (Find-Item 'Pretend-1.0') }
Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'back from Linux' { Find-Item 'one.txt' }
