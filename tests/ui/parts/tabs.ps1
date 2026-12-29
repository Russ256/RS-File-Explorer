# Tabs in the title bar.
$here = Split-Path $folder -Leaf
$main = $app.MainWindowHandle
Check 'there is one tab at first' { (Get-TabNames) -eq $here }
$window = [Native]::Window($main)
Check 'Windows has its three buttons beside it' {
    $right = $window.Left + $window.Width
    # HTMINBUTTON, HTMAXBUTTON and HTCLOSE
    ((120, 75, 30 | ForEach-Object { [Native]::HitTest($main, $right - $_, $window.Top + 15) }) -join ',') -eq '8,9,20'
}
Check 'the rest of the strip is the title bar' {
    [Native]::HitTest($main, $window.Left + 600, $window.Top + 20) -eq 2 # HTCAPTION
}

foreach ($max in $false, $true) { foreach ($off in 120, 75) { foreach ($slow in 0, 60, 300) {
    if ($max) { [Native]::ShowWindow($main, 3) | Out-Null } else { [Native]::ShowWindow($main, 9) | Out-Null }
    Start-Sleep -Milliseconds 700
    $a = [Native]::Window($main); $px = $a.Left + $a.Width - $off - $(if ($max) {8} else {0}); $py = $a.Top + 20
    [Native]::SetCursorPos($px, $py) | Out-Null; Start-Sleep -Milliseconds 300
    $hit = [Native]::HitTest($main, $px, $py)
    [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds $slow
    if ($slow -eq 300) { Save-Screen "diag-$max-$off" }
    [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 700
    $b = [Native]::Window($main)
    Write-Host "DIAG max=$max off=$off slow=$slow hit=$hit zoomed=$([Native]::IsMaximized($main)) before=$($a.Left),$($a.Top),$($a.Width) after=$($b.Left),$($b.Top),$($b.Width)"
} } }
[Native]::ShowWindow($main, 9) | Out-Null; Start-Sleep 1
Save-Screen '31-one-tab'

Send-Keys '^t'
Check 'Ctrl+T opens a tab at Home' { (Get-TabNames) -eq "$here, Home" -and [Native]::Title($main) -like 'Home - *' }
Save-Screen '31-new-tab'
Click-Tab $here
Check 'a click on a tab shows it' { (Find-Item 'one.txt') -and [Native]::ActiveTab($main) -eq 0 }
Send-Keys '^{TAB}'
Check 'Ctrl+Tab goes to the next' { [Native]::ActiveTab($main) -eq 1 -and [Native]::Title($main) -like 'Home - *' }
Send-Keys '^{TAB}'
Check 'and round to the first' { [Native]::ActiveTab($main) -eq 0 -and (Find-Item 'one.txt') }
Send-Keys '^9'
Check 'Ctrl+9 goes to the last' { [Native]::ActiveTab($main) -eq 1 }
Send-Keys '^w'
Check 'Ctrl+W closes it' { (Get-TabNames) -eq $here -and (Find-Item 'one.txt') }

Click-Item 'Alpha' -Right
Save-Screen '31-menu'
Click-Menu 'Open in new tab'
Check 'a folder opens in a tab behind this one' {
    (Get-TabNames) -eq "$here, Alpha" -and [Native]::ActiveTab($main) -eq 0 -and (Find-Item 'one.txt')
}
$row = Find-Item 'Zulu'
Click-Middle ($row.Left + 40) ($row.Top + $row.Height / 2)
Check 'also with the middle mouse button' { (Get-TabNames) -eq "$here, Alpha, Zulu" -and [Native]::ActiveTab($main) -eq 0 }
$row = Find-Item 'one.txt'
Click-Middle ($row.Left + 40) ($row.Top + $row.Height / 2)
Check 'but not a file' { [Native]::Tabs($main).Count -eq 3 }

# Each tab goes on from where it was.
Click-Item 'two.txt'
$place = [Native]::ListPlace($main)
Send-Keys '^2'
Check 'the tab shows its folder' { (Find-Item 'Inner') -and -not (Find-Item 'one.txt') }
Send-Keys '{HOME}{ENTER}'
Check 'which goes somewhere else' { (Get-TabNames) -eq "$here, Inner, Zulu" }
Send-Keys '^1'
Check 'the first tab still has the same item selected' {
    (Find-Item 'two.txt') -and "$([Native]::ListPlace($main))" -eq "$place" -and $place[2] -eq 1
}
Send-Keys '^2'
Send-Keys '%{LEFT}'
Check 'and the second its own way back' { (Find-Item 'Inner') -and (Get-TabNames) -eq "$here, Alpha, Zulu" }
Send-Keys '^1'
Send-Keys '%{LEFT}'
Check 'that the first does not have' { (Find-Item 'one.txt') -and (Get-TabNames) -eq "$here, Alpha, Zulu" }

# A long list stays where it was scrolled to.
New-Item -ItemType Directory "$folder\Alpha\Many" | Out-Null
1..200 | ForEach-Object { Set-Content "$folder\Alpha\Many\item$('{0:000}' -f $_).txt" 'x' }
Send-Keys '^2'
Check 'the folder with many items is listed' { Find-Item 'Many' }
Click-Item 'Many'
Send-Keys '{ENTER}'
Check 'and opens' { Find-Item 'item001.txt' }
Send-Keys '{END}{UP}{UP}'
$place = [Native]::ListPlace($main)
Send-Keys '^1'
Send-Keys '^2'
Check 'a list is still scrolled as it was' { $place[0] -gt 100 -and "$([Native]::ListPlace($main))" -eq "$place" }
Write-Host "      $place, now $([Native]::ListPlace($main))"
Send-Keys '%{UP}'
Remove-Item -Recurse "$folder\Alpha\Many"
Check 'back without them' { (Find-Item 'Inner') -and -not (Find-Item 'Many') }

# Search results stay too.
Send-Keys '^1'
Send-Keys '^f'
Send-Keys 'two{ENTER}'
Wait-Search
Check 'a tab has the name of its search' { (Get-TabNames) -like 'two - Search Results in *, Alpha, Zulu' -and (Find-Item 'two.txt') }
Send-Keys '^3'
Check 'another tab is not searched' { [Native]::Title($main) -like 'Zulu - *' -and -not (Find-Item 'two.txt') }
Rename-Item "$folder\two.txt" 'two b.txt'
Rename-Item "$folder\two b.txt" 'two.txt'
Send-Keys '^1'
Check 'its results are still there' {
    [Native]::Title($main) -like 'two - Search Results*' -and (Find-Item 'two.txt') -and -not (Find-Item 'one.txt')
}
Send-Keys '%{LEFT}'
Check 'and the folder behind them' { (Find-Item 'one.txt') -and (Get-TabNames) -eq "$here, Alpha, Zulu" }

# Files dragged onto a tab.
Set-Content "$folder\carried.txt" 'carried'
Check 'the file to drag is listed' { Find-Item 'carried.txt' }
$x, $y = Get-TabPlace 'Zulu'
Drag-ItemTo 'carried.txt' $x $y '31-dragging-onto-tab'
Check 'a file dropped on a tab goes to its folder' {
    (Test-Path "$folder\Zulu\carried.txt") -and -not (Test-Path "$folder\carried.txt") -and -not (Find-Item 'carried.txt')
}
Check 'and the tab in front stays' { [Native]::ActiveTab($main) -eq 0 }
Undo-Last
Check 'undo that' { (Test-Path "$folder\carried.txt") -and (Find-Item 'carried.txt') }
$row = Find-Item 'carried.txt'
$tab = Get-TabPlace 'Alpha'
# Inner is the only item in Alpha, so the first row.
$list = [Native]::Rows($main) | Sort-Object Top | Select-Object -First 1
Drag-Through @(($row.Left + 40), ($row.Top + 8)), $tab, @(($tab[0] + 4), $tab[1]), @(($list.Left + 40), ($list.Top + 8)) '31-dragged-through-tab' -rest 1300
Check 'a tab opens when files rest on it' { [Native]::ActiveTab($main) -eq 1 }
Check 'and they can be dropped on a folder in it' { Test-Path "$folder\Alpha\Inner\carried.txt" }
Undo-Last
Check 'undo that too' { Test-Path "$folder\carried.txt" }
Send-Keys '^1'
Check 'the file is back in the first tab' { Find-Item 'carried.txt' }
Remove-Item "$folder\carried.txt"

# Tabs follow their folders.
Click-Item 'Zulu'
Send-Keys '{F2}'
Wait-Naming
Send-Keys 'Zebra{ENTER}'
Check 'a tab gets the new name of its folder' { (Get-TabNames) -eq "$here, Alpha, Zebra" }
Undo-Last
Check 'and the old one again' { (Get-TabNames) -eq "$here, Alpha, Zulu" }
New-Item -ItemType Directory "$folder\Gone" | Out-Null
Check 'a folder to take away' { Find-Item 'Gone' }
$row = Find-Item 'Gone'
Click-Middle ($row.Left + 40) ($row.Top + $row.Height / 2)
Remove-Item "$folder\Gone"
Send-Keys '^9'
Check 'a tab whose folder is gone shows the one above' {
    (Get-TabNames) -eq "$here, Alpha, Zulu, $here" -and (Find-Item 'one.txt')
}
Send-Keys '^w'
Check 'the tab before the last is shown when that closes' { [Native]::ActiveTab($main) -eq 2 }
Send-Keys '^1'

# The order of the tabs.
$from, $to = (Get-TabPlace 'Zulu'), (Get-TabPlace $here)
Drag-Through $from, $to '31-dragging-tab'
Check 'a tab is dragged to another place' { (Get-TabNames) -eq "Zulu, $here, Alpha" -and [Native]::ActiveTab($main) -eq 0 }
Check 'and shows its own folder' { [Native]::Title($main) -like 'Zulu - *' -and -not (Find-Item 'one.txt') }

# The tab's menu.
Click-Tab $here -Right
Save-Screen '31-tab-menu'
Check 'a tab has a menu' { "$(Get-Names)" -eq 'Close tab Close other tabs Close tabs to the right Duplicate tab' }
Click-Menu 'Duplicate tab'
Check 'a tab is duplicated beside itself' {
    (Get-TabNames) -eq "Zulu, $here, $here, Alpha" -and [Native]::ActiveTab($main) -eq 2 -and (Find-Item 'one.txt')
}
Click-Tab $here -Right
Click-Menu 'Close tabs to the right'
Check 'those to the right close' { (Get-TabNames) -eq "Zulu, $here" -and [Native]::ActiveTab($main) -eq 1 }
$tab = [Native]::Tabs($main)[0]
Click-At ($tab.Left + $tab.Width - 16) ($tab.Top + $tab.Height / 2)
Check 'the cross closes a tab, also one behind' { (Get-TabNames) -eq $here -and (Find-Item 'one.txt') }

# Out of the window, and into another.
$row = Find-Item 'Alpha'
Click-Middle ($row.Left + 40) ($row.Top + $row.Height / 2)
Check 'a tab to take out' { (Get-TabNames) -eq "$here, Alpha" }
$from = Get-TabPlace 'Alpha'
$out = ($window.Left + 300), ($window.Top + 420)
Drag-Through $from, $out '31-taking-tab-out'
$other = { Get-Process $appName | Where-Object { $_.Id -ne $app.Id -and $_.MainWindowTitle -like 'Alpha - *' } | Select-Object -First 1 }
Check 'a tab dragged out gets a window' { & $other }
Check 'and leaves this one' { (Get-TabNames) -eq $here }
$second = & $other
Start-Sleep -Milliseconds 500
Save-Screen '31-taken-out'
Check 'the new window is under the mouse' {
    $x, $y = Get-TabPlace 'Alpha' $second.MainWindowHandle
    [Math]::Abs($x - $out[0]) -lt 130 -and [Math]::Abs($y - $out[1]) -lt 25
}
$from = Get-TabPlace 'Alpha' $second.MainWindowHandle
$to = Get-TabPlace $here
Drag-Through $from, @(($from[0] + 40), ($from[1] - 60)), @(($to[0] + 100), $to[1]) '31-putting-tab-back' -rest 300
Check 'dropped on the tabs of another window it joins them' {
    (Get-TabNames) -eq "$here, Alpha" -and [Native]::ActiveTab($main) -eq 1 -and (Find-Item 'Inner')
}
Check 'and its own window closes' { $second.HasExited }
Focus-App

# So many that they get narrow.
1..14 | ForEach-Object { Send-Keys '^t' }
Check 'many tabs all fit' {
    $tabs = [Native]::Tabs($main)
    $last = $tabs[-1]
    $tabs.Count -eq 16 -and $last.Left + $last.Width -lt $window.Left + $window.Width - 150
}
Save-Screen '31-many-tabs'
Send-Keys '^1'
Click-Tab $here -Right
Click-Menu 'Close other tabs'
Check 'all others close at once' { (Get-TabNames) -eq $here -and (Find-Item 'one.txt') }

# The title bar still does what one does.
$x, $y = ($window.Left + 600), ($window.Top + 20)
Click-At $x $y
[Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
[Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
Check 'a double click beside the tabs maximizes the window' { [Native]::IsMaximized($main) }
Send-Keys '^t'
Start-Sleep -Milliseconds 300
Save-Screen '31-maximized'
$tab = [Native]::Tabs($main)[0]
Click-At ($tab.Left + 40) 1
Check 'the tabs reach the top of the screen then' { [Native]::ActiveTab($main) -eq 0 -and (Find-Item 'one.txt') }
$area = [Native]::Window($main)
Click-At ($area.Left + $area.Width - 85) 12
Check 'and the button puts it back' { -not [Native]::IsMaximized($main) }
Send-Keys '^9'
Send-Keys '^w'
Check 'one tab at the end' { (Get-TabNames) -eq $here -and (Find-Item 'one.txt') }
