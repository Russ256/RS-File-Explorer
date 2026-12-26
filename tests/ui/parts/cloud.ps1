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
Click-InTree 'Pretend Cloud' -Right
Check 'a cloud itself can be opened but not deleted' { (Find-MenuItem 'Open') -and -not (Find-MenuItem 'Delete') }
Check-MenuIcons 'a cloud'
Send-Keys '{ESC}'

Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'back from a cloud' { Find-Item 'one.txt' }
Check 'other folders have no Status column' { (Get-Status 'one.txt') -notlike '*vailable*' }
Save-Screen '22-after-cloud'
Remove-Cloud
# This PC, which may be out of sight in the tree.
Send-Keys '%{UP}'
Send-Keys '%{UP}'
Send-Keys '{F5}'
Check 'a cloud that was removed goes' { -not (Find-InTree 'Pretend Cloud') }
Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'the folder is back' { Find-Item 'one.txt' }
