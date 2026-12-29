# OneDrive, for which another cloud stands in, as it needs an account.
Add-Cloud
Write-Host "      attributes: $('here.txt', 'online.txt', 'Papers' | ForEach-Object { '{0} 0x{1:x}' -f $_, (Get-CloudAttributes $_) })"
# This PC, which may be out of sight in the tree.
Send-Keys '%{UP}'
Send-Keys '%{UP}'
Send-Keys '{F5}'
Check 'a cloud is on the left' { Find-InTree 'Pretend Cloud' }
Check 'a cloud is between Home and Quick access' {
    $place = (Find-InTree 'Pretend Cloud').Top
    # Not "home", which is in the tree too.
    $homeRow = [Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -ceq 'Home' | Select-Object -First 1
    $place -gt $homeRow.Top -and $place -lt (Find-InTree 'Desktop').Top
}
Save-Screen '22-cloud-under-home'
Click-InTree 'Pretend Cloud'
Check 'the files of a cloud are listed' { (Find-Item 'here.txt') -and (Find-Item 'online.txt') }
Check 'its tab has its icon, as the address bar does' { (Get-TabIcon) -and (Get-TabIcon) -eq (Get-AddressIcon) }
Write-Host "      tab [$(Get-TabIcon)] address bar [$(Get-AddressIcon)]"
Check 'an online file is shown as one' { (Get-Status 'online.txt') -like '*Available when online*' }
Check 'a downloaded file is shown as one' { (Get-Status 'here.txt') -like '*Available on this device*' }
Write-Host "      $('here.txt', 'online.txt', 'program.exe', 'Papers' | ForEach-Object { "[$_] $(Get-Status $_)" })"
Save-Screen '22-cloud'
# The keyboard is in the navigation pane after the click.
Send-Keys '{RIGHT}'
Check 'a cloud expands where it is' {
    $root, $row = (Find-InTree 'Pretend Cloud'), (Find-InTree 'Papers')
    $row -and $row.Top -gt $root.Top -and $row.Top -lt (Find-InTree 'Videos').Top
}
Save-Screen '22-cloud-expanded'
# The whole navigation pane has one scroll bar, as in Explorer.
function Get-HomeRow { [Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -ceq 'Home' | Select-Object -First 1 }
Check 'the navigation pane is one' { [Native]::Trees($app.MainWindowHandle) -eq 1 }
[Native]::ScrollTree($app.MainWindowHandle, $true)
Check 'Home scrolls with the rest' { -not [Native]::InSight($app.MainWindowHandle, (Get-HomeRow)) }
Save-Screen '22-scrolled-down'
[Native]::ScrollTree($app.MainWindowHandle, $false)
Check 'and back' { [Native]::InSight($app.MainWindowHandle, (Get-HomeRow)) }
Save-Screen '22-scrolled-up'
Set-Content "$cloud\fresh.txt" 'not uploaded yet'
Check 'a new file in a cloud appears' { Find-Item 'fresh.txt' }
New-Item -ItemType Directory "$cloud\Elsewhere" | Out-Null
Check 'a folder made in a cloud by another program appears' { Find-Item 'Elsewhere' }
Remove-Item "$cloud\Elsewhere"
Check 'a folder deleted from a cloud by another program goes' { -not (Find-Item 'Elsewhere') }
Wait-Quiet 250
Write-Host "      [fresh.txt] $(Get-Status 'fresh.txt')"

Click-Item 'here.txt' -Right
Check-MenuIcons 'a file in a cloud'
Click-Menu 'Always keep on this device'
Check 'a file is always kept' { (Get-CloudAttributes 'here.txt') -band 0x80000 }
Check 'a file that is kept is shown as one' { (Get-Status 'here.txt') -like '*Always available on this device*' }
Click-Item 'online.txt' -Right
Check 'an online file has no space to free up' {
    (Find-MenuItem 'Always keep on this device') -and -not (Find-MenuItem 'Free up space')
}
Send-Keys '{ESC}'
Click-Item 'Papers' -Right
Click-Menu 'Always keep on this device'
Check 'a folder is kept with what is in it' {
    (Get-CloudAttributes 'Papers') -band (Get-CloudAttributes 'Papers\paper.txt') -band 0x80000
}
Wait-Quiet 250
Save-Screen '22-cloud-kept'
# The status in the navigation pane, of a folder that has a green one now.
function Test-TreeStatus([string] $name) { Test-IconColor (Find-InTree $name) 'G' 28 }
# Whether a row's icon, or the status on it, has much red (R) or green (G). In the tree the
# icon is before where the row starts.
function Test-IconColor($row, [string] $color, [int] $before = 0) {
    $left = $row.Left - $before
    $area = New-Object System.Drawing.Bitmap 28, $row.Height
    $canvas = [System.Drawing.Graphics]::FromImage($area)
    $canvas.CopyFromScreen($left, $row.Top, 0, 0, $area.Size)
    $other = if ($color -eq 'G') { 'R' } else { 'G' }
    $found = 0
    foreach ($x in 0..($area.Width - 1)) {
        foreach ($y in 0..($area.Height - 1)) {
            $dot = $area.GetPixel($x, $y)
            if ($dot.$color -gt $dot.$other + 90 -and $dot.$color -gt $dot.B + 60) { $found++ }
        }
    }
    $canvas.Dispose()
    $area.Dispose()
    return $found -gt 20
}
[Native]::ShowRow($app.MainWindowHandle, 'Papers')
Check 'a folder with an icon of its own has it in the list' { Test-IconColor (Find-Item 'Shapes') 'R' }
Check 'and in the tree' { Test-IconColor (Find-InTree 'Shapes') 'R' 28 }
Check 'other folders have the usual one' { -not (Test-IconColor (Find-InTree 'Papers') 'R' 28) }
Check 'the navigation pane has no statuses at first' { -not (Test-TreeStatus 'Papers') }
Pick-Options @('Always show availability status') '22-availability-option'
Check 'the option is the one Explorer has' { (Get-Setting 'NavPaneShowAllCloudStates') -eq 1 }
Check 'the navigation pane shows statuses' { Test-TreeStatus 'Papers' }
Save-Screen '22-cloud-tree-statuses'
Set-Setting 'NavPaneShowAllCloudStates' 0
Check 'and stops when it is turned off in Explorer' { -not (Test-TreeStatus 'Papers') }
Click-Item 'here.txt' -Right
Save-Screen '22-cloud-kept-menu'
Click-Menu 'Always keep on this device'
Check 'a file is no longer always kept' { -not ((Get-CloudAttributes 'here.txt') -band 0x180000) }
Click-Item 'here.txt' -Right
Click-Menu 'Free up space'
Check 'the space of a file is to be freed up' { (Get-CloudAttributes 'here.txt') -band 0x100000 }
Check 'nothing was downloaded' { (Get-CloudAttributes 'program.exe') -band 0x400000 }

Click-Item 'Papers'
Send-Keys '{ENTER}'
Check 'a folder in a cloud opens' { Find-Item 'paper.txt' }
# Under This PC the tree would have opened down to it.
Check 'it is shown under the cloud, not under This PC' {
    @([Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -ceq 'Papers').Count -eq 1
}
Save-Screen '22-cloud-folder'
# The address bar starts with OneDrive, the cloud's name and then its folders.
[Native]::ShowRow($app.MainWindowHandle, 'Pretend Cloud')
$x, $y = [Native]::StartArrow($app.MainWindowHandle)
Click-At ($x + 35) $y # what comes after it
Check 'the address bar starts at the cloud' {
    $app.Refresh()
    $app.MainWindowTitle -like 'OneDrive - rsfe-*' -and (Find-Item 'online.txt')
}
Save-Screen '22-cloud-address'
Send-Keys '%{LEFT}'
Check 'back in its folder' { Find-Item 'paper.txt' }
Send-Keys '^+n'
Wait-Naming
Send-Keys 'Fresh{ENTER}'
Check 'a folder can be made in a cloud' { Test-Path "$cloud\Papers\Fresh" }
# By way of the cloud, as a click on the folder that is selected would start naming it.
Click-InTree 'Pretend Cloud'
Click-InTree 'Papers'
Send-Keys '{RIGHT}'
Click-InTree 'Fresh'
Check 'a folder under a cloud opens with a click' { -not (Find-Item 'Fresh') -and -not (Find-Item 'paper.txt') }
Send-Keys '{F2}'
Send-Keys 'Renamed{ENTER}'
Check 'a folder under a cloud is renamed' { (Test-Path "$cloud\Papers\Renamed") -and (Find-InTree 'Renamed') }
Save-Screen '22-cloud-deeper'
Send-Keys '{DELETE}'
Check 'a folder under a cloud is deleted' { -not (Test-Path "$cloud\Papers\Renamed") -and -not (Find-InTree 'Renamed') }
Check 'its parent is shown then' { Find-Item 'paper.txt' }

# The menus of the cloud itself and of a folder in it, as Explorer's navigation pane has them.
$cloudMenu = 'Open in new tab, Open in new window, Pin to Quick access, Compress to..., Copy as path, New, Properties, ' +
    'Always keep on this device, Free up space, *Open in Terminal*, Show more options'
Click-InTree 'Pretend Cloud' -Right
Check "a cloud's menu is Explorer's" { ((Get-Names) -join ', ') -like "Collapse, $cloudMenu" }
Check 'it can be copied, but not cut, renamed or deleted' { (@((Get-MenuButtons).Name) -join ', ') -eq 'Copy' }
Check-MenuIcons 'a cloud'
Save-Screen '22-cloud-menu'
Click-Menu 'Collapse'
Check 'Collapse closes a cloud' { -not [Native]::IsOpen($app.MainWindowHandle, 'Pretend Cloud') }
Click-InTree 'Pretend Cloud' -Right
Click-Menu 'Expand'
Check 'and Expand opens it' { Find-InTree 'Papers' }
Click-InTree 'Pretend Cloud' -Right
Click-MenuButton 'Copy'
Check 'Copy there is of its folder' {
    [System.Windows.Forms.Clipboard]::GetFileDropList() -contains $cloud -and -not (Test-Cut)
}
[System.Windows.Forms.Clipboard]::Clear()
Click-InTree 'Papers' -Right
Check "so is that of a folder in a cloud" {
    (((Get-Names) -replace '^Collapse$', 'Expand') -join ', ') -like "Expand, $cloudMenu"
}
Click-Menu 'New'
Click-Menu 'Folder'
Wait-Naming
Send-Keys 'From menu{ENTER}'
Check 'New there makes a folder in it, and shows it' {
    (Test-Path "$cloud\Papers\From menu") -and (Find-Item 'From menu')
}

# All the options, with the commands of another program and of an app package: Terminal, if there.
$classicCommand = 'HKCU\Software\Classes\Directory\shell\RsfeCloud'
reg.exe add $classicCommand /ve /d 'Cloud test command' /f | Out-Null
reg.exe add "$classicCommand\command" /ve /d 'cmd.exe /c exit' /f | Out-Null
$hasTerminal = [bool] (Get-AppxPackage Microsoft.WindowsTerminal)
foreach ($name in 'Pretend Cloud', 'Papers') {
    Click-InTree $name -Right
    Click-Menu 'Show more options'
    Check "all the options of $name are in Explorer's order" {
        $names = Get-Names
        $script:shown = $names -join ', '
        $at = { param($wanted) [array]::IndexOf($names, $wanted) }
        $own = & $at 'Cloud test command'
        $window = & $at 'Open in new window'
        $names[0] -in 'Expand', 'Collapse' -and $own -gt 0 -and $own -lt $window -and
            $window -eq (& $at 'Pin to Quick access') - 1 -and
            $window -lt (& $at 'Always keep on this device') -and
            $names -notcontains 'Create shortcut' -and ($names[-2..-1] -join ', ') -eq 'New, Properties'
    }
    Write-Host "      $script:shown"
    if ($hasTerminal) { Check "with those of app packages, for $name" { Find-MenuItem 'Open in Terminal' } }
    Check "and none of them twice, for $name" { -not (Get-Names | Group-Object | Where-Object Count -gt 1) }
    Check "and one line at a time between them, for $name" {
        $items = @([Native]::MenuItems() | Where-Object Name)
        $far = foreach ($i in 1..($items.Count - 1)) {
            $above = $items[$i - 1]
            if ($items[$i].Top - $above.Top - $above.Height -gt 0.65 * $above.Height) { $items[$i].Name }
        }
        $script:far = $far -join ', '
        $items.Count -gt 5 -and -not $far
    }
    if ($script:far) { Write-Host "      too far down: $script:far" }
    Save-Screen "22-more-options-$($name -replace ' ', '-')"
    Send-Keys '{ESC}'
    Focus-App
}
reg.exe delete $classicCommand /f | Out-Null

Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'back from a cloud' { Find-Item 'one.txt' }
Check 'other folders have no Status column' { (Get-Status 'one.txt') -notlike '*vailable*' }
Save-Screen '22-after-cloud'

# The app can be opened to it, as File Explorer can to OneDrive.
$main = $app.MainWindowHandle
Open-Options 'General'
Send-Keys '%o'
Send-Keys '%{DOWN}'
Wait-Quiet 250
Save-Screen '22-options-start-list'
Send-Keys 'p{ENTER}'
Wait-Quiet 250
Save-Screen '22-options-start-cloud'
Send-Keys '{ENTER}'
Check 'the app remembers to open to a cloud' {
    $wanted = ([Guid] $cloudClass).ToString('N')
    $saved = @((Get-ItemProperty $own).StartCloud)
    [array]::Reverse($saved)
    (($saved | ForEach-Object { '{0:x2}' -f $_ }) -join '') -eq $wanted
}
Check-Start "OneDrive - rsfe-$PID" '22-opened-to-cloud'
Send-Keys '^t'
Check 'a new tab opens at the cloud too' { (Find-Item 'online.txt') -and [Native]::ActiveTab($main) -eq 1 }
Save-Screen '22-new-tab-at-cloud'
Send-Keys '^w'
Check 'and closes again' { Find-Item 'one.txt' }

Remove-Cloud
# This PC, which may be out of sight in the tree.
Send-Keys '%{UP}'
Send-Keys '%{UP}'
Send-Keys '{F5}'
Check 'a cloud that was removed goes' { -not (Find-InTree 'Pretend Cloud') }
Check-Start 'Home' '22-opened-without-cloud'
foreach ($pick in @('t', 0), @('h', 1)) {
    Open-Options 'General'
    Send-Keys '%o'
    Send-Keys $pick[0]
    Send-Keys '{ENTER}'
    Check "the choice of a cloud can be changed ($($pick[0]))" {
        $saved = Get-ItemProperty $own
        $saved.StartAtHome -eq $pick[1] -and -not ($saved.StartCloud | Where-Object { $_ })
    }
}
Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'the folder is back' { Find-Item 'one.txt' }
