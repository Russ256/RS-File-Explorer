# The taskbar button's list has the Quick access links.
Click-Item 'Alpha' -Right
Click-Menu 'Pin to Quick access'
Start-Sleep 3
Click-InShell '*RS File Explorer*' -Right
Check 'a pinned folder is on the list of the taskbar button' { Find-InShell 'Alpha' }
Check 'under its own heading' { Find-InShell 'Quick access' }
Start-Sleep 1
Save-Screen '15-taskbar-list'
Click-InShell 'Alpha'
Check 'clicking it there opens a window at the folder' {
    Get-Process $appName | Where-Object MainWindowTitle -like 'Alpha - *'
}
Start-Sleep -Milliseconds 300
Save-Screen '15-opened-from-taskbar'
Get-Process $appName | Where-Object Id -ne $app.Id | Stop-Process
Focus-App
Click-Item 'Alpha' -Right
Click-Menu 'Unpin from Quick access'
Start-Sleep 3
Click-InShell '*RS File Explorer*' -Right
Start-Sleep 1
Check 'an unpinned folder is gone from the list' {
    (Find-InShell 'Quick access') -and -not (Find-InShell 'Alpha')
}
Save-Screen '15-taskbar-list-unpinned'
Send-Keys '{ESC}'
Focus-App
