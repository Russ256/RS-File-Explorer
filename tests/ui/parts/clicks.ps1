# Browse folders, which isn't shared with File Explorer.
Set-Setting 'ShowStatusBar' 1
Set-Content "$folder\page.html" 'x'
Check 'a page is listed' { Find-Item 'page.html' }
$explorers = (Get-ItemProperty "$explorerKey\CabinetState" -ErrorAction SilentlyContinue).Settings
Open-Options 'General'
Check 'folders open in the same window at first' {
    [Native]::OptionButton('Open each folder in the sa&me window')[3] -eq 1
}
Save-Screen '18-general-same'
Click-OptionButton 'Open each folder in its own &window'
Save-Screen '18-general'
Send-Keys '{ENTER}'
Check 'the app remembers that folders get their own window' {
    (Get-ItemProperty $own).OpenInOwnWindow -eq 1
}
Check 'File Explorer keeps its own choice' {
    "$explorers" -eq "$((Get-ItemProperty "$explorerKey\CabinetState").Settings)"
}
Click-Item 'page.html' # not the selected one, which a click would start naming
Send-Keys '{HOME}' # to Alpha
Send-Keys '{ENTER}'
Check 'a folder opens in a window of its own' {
    Get-Process $appName | Where-Object { $_.Id -ne $app.Id -and $_.MainWindowTitle -like '*Alpha - *' }
}
Check 'and the first window stays where it was' { Find-Item 'one.txt' }
Start-Sleep -Milliseconds 300
Save-Screen '18-own-window'
Get-Process $appName | Where-Object Id -ne $app.Id | Stop-Process
Focus-App
Open-Options 'General'
Click-OptionButton 'Open each folder in the sa&me window'
Send-Keys '{ENTER}'

Click-Item 'one.txt'
Send-Keys '{HOME}' # to Alpha
Send-Keys '{ENTER}'
Check 'open a folder' { Find-Item 'Inner' }
Send-Keys '%{UP}'
Check 'back up from it' { Find-Item 'one.txt' }

# Click items as follows, which isn't shared either.
$explorers = if ((Get-ItemProperty $explorerKey).ShellState) {
    [BitConverter]::ToString((Get-ItemProperty $explorerKey).ShellState)
}
$byBrowser = 'Underline icon titles consistent with my &browser'
$byPointing = 'Underline icon titles only when I &point at them'
Open-Options 'General'
Check 'items open with a double click at first' {
    [Native]::OptionButton('&Double-click to open an item (single-click to select)')[3] -eq 1
}
Check 'with no choice of underlines' {
    [Native]::OptionButton($byBrowser)[2] -eq 0 -and [Native]::OptionButton($byPointing)[2] -eq 0
}
Save-Screen '19-double-click'
Click-OptionButton '&Single-click to open an item (point to select)'
Check 'with a single click there is one' {
    [Native]::OptionButton($byBrowser)[2] -eq 1 -and [Native]::OptionButton($byPointing)[2] -eq 1 -and
        [Native]::OptionButton($byPointing)[3] -eq 1
}
Save-Screen '19-single-click'
Send-Keys '{ENTER}'
Check 'the app remembers the single click' {
    (Get-ItemProperty $own).SingleClick -eq 1 -and (Get-ItemProperty $own).UnderlineAsBrowser -eq 0
}
Point-Item 'Zulu'
Save-Screen '19-pointed-at'
foreach ($view in @(7, 'tiles'), @(8, 'content'), @(6, 'details')) {
    Send-Keys "^+$($view[0])"
    Wait-Quiet 250
    Point-Item 'Zulu'
    Point-Item 'events.log'
    Save-Screen "19-pointed-at-in-$($view[1])"
}
Send-Keys '{HOME}' # Zulu may be out of sight
Point-Item 'Zulu'
Send-Keys '{F2}'
Wait-Naming
Send-Keys 'Zulu 2{ENTER}'
Check 'pointing at an item selects it' { (Find-Item 'Zulu 2') -and (Test-Path "$folder\Zulu 2") }
Send-Keys '^z'
Check 'undo that rename' { (Find-Item 'Zulu') -and (Test-Path "$folder\Zulu") }
[Native]::keybd_event(0x11, 0, 0, [UIntPtr]::Zero)
Click-Item 'Alpha'
[Native]::keybd_event(0x11, 0, 2, [UIntPtr]::Zero)
Check 'Ctrl and a click opens nothing' { Find-Item 'one.txt' }
Click-Item 'Alpha'
Check 'a single click opens a folder' { Find-Item 'Inner' }
Send-Keys '%{UP}'
Check 'and back up' { Find-Item 'one.txt' }
# The second click lands on what the first one opened.
$row = Find-Item 'Alpha'
Avoid-DoubleClick ($row.Left + 40) ($row.Top + $row.Height / 2)
[Native]::SetCursorPos($row.Left + 40, $row.Top + $row.Height / 2) | Out-Null
foreach ($click in 1, 2) {
    [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 100
}
Wait-Quiet 250
Check 'a double click opens it only once' { Find-Item 'Inner' }
Save-Screen '19-double-clicked'
Send-Keys '%{UP}'
Open-Options 'General'
Click-OptionButton $byBrowser
Send-Keys '{ENTER}'
Point-Item 'Zulu'
Save-Screen '19-all-underlined'
foreach ($view in @(7, 'tiles'), @(8, 'content'), @(2, 'large-icons'), @(6, 'details')) {
    Send-Keys "^+$($view[0])"
    Wait-Quiet 250
    Save-Screen "19-underlined-$($view[1])"
}
Open-Options 'General'
Click-OptionButton '&Double-click to open an item (single-click to select)'
Send-Keys '{ENTER}'
Send-Keys '^+7'
Wait-Quiet 250
Point-Item 'Zulu'
Point-Item 'events.log'
Save-Screen '19-pointed-at-with-double-click'
Send-Keys '^+6'
Wait-Quiet 250
Click-Item 'page.html'
Check 'a click only selects again' {
    (Find-Item 'one.txt') -and -not (Get-Process msedge -ErrorAction SilentlyContinue |
        Where-Object MainWindowTitle -like '*page*')
}
Check 'and File Explorer still has its own clicks' {
    $now = (Get-ItemProperty $explorerKey).ShellState
    "$explorers" -eq "$(if ($now) { [BitConverter]::ToString($now) })"
}
Send-Keys '{HOME}' # to Alpha
Send-Keys '{ENTER}'
Check 'Enter opens it' { Find-Item 'Inner' }
Save-Screen '5-inner-folder'
Send-Keys '%{UP}'
Check 'back in the folder at the end' { Find-Item 'one.txt' }
