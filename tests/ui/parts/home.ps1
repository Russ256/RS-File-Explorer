# The Home page. Windows lists recent files that are gone, but the app leaves them out.
Set-Content "$folder\page.html" 'x'
Set-Content "$folder\gone.txt" 'x'
foreach ($name in 'gone.txt', 'picture.png', 'one.txt') {
    [Native]::AddRecent("$folder\$name")
    Start-Sleep 1
}
Remove-Item "$folder\gone.txt"
$computer = Get-AddressIcon
Check 'the address bar starts with a computer in a folder' { $computer }
$x, $y = [Native]::RootRow($app.MainWindowHandle, 'Home')
Click-At $x $y
Check 'Home is in the navigation pane' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
Check 'the address bar starts with a house there' {
    $icon = Get-AddressIcon
    $icon -and $icon -ne $computer
}
Check 'the arrow after the icon is in the middle of the bar' {
    $rows = (Get-AddressIcon 25) -split ' ' | ForEach-Object { [Math]::Floor([int]$_ / 16) } | Measure-Object -Minimum -Maximum
    Write-Host "      rows $($rows.Minimum) to $($rows.Maximum) of 0 to 15"
    $rows.Maximum - $rows.Minimum -ge 6 -and [Math]::Abs($rows.Maximum + $rows.Minimum - 15) -le 2
}
$startX, $startY = [Native]::StartArrow($app.MainWindowHandle)
Click-At $startX $startY
Check 'the arrow after the icon lists the places to start at' { (Find-MenuItem 'Home') -and (Find-MenuItem 'This PC') }
Save-Screen '20-address-start-menu'
Click-Menu 'This PC'
Check 'This PC opens from there' { $app.Refresh(); $app.MainWindowTitle -like 'This PC - *' }
Click-At $startX $startY
Click-Menu 'Home'
Check 'and so does Home' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
# The first link is under the line, which can't be picked.
Click-At $x ($y + 32)
Check 'a click on the line under Home does nothing' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
Click-At $x $y
Send-Keys '{DOWN}{ENTER}'
Check 'the arrow keys go over the line' { $app.Refresh(); $app.MainWindowTitle -like '*Desktop - *' }
Send-Keys '{UP}{ENTER}'
Check 'both ways' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
Check 'it has the Quick access folders' {
    $names = [Native]::Tiles($app.MainWindowHandle).Name
    $names -contains 'Documents' -and $names -contains 'Downloads'
}
Check 'and the recent files, the latest first' {
    $names = @([Native]::Rows($app.MainWindowHandle).Name)
    $names[0] -eq 'one.txt' -and $names[1] -eq 'picture.png' -and $names -notcontains 'gone.txt'
}
Write-Host "      $([Native]::Tiles($app.MainWindowHandle).Name -join ', ') / $([Native]::Rows($app.MainWindowHandle).Name -join ', ')"
Wait-Quiet 250
Save-Screen '20-home'
[Native]::AddRecent("$folder\page.html")
Check 'a file that is used appears there' { @([Native]::Rows($app.MainWindowHandle).Name)[0] -eq 'page.html' }

# Favourites, which are in the same place as the recent files, with buttons to choose. They are
# Windows' own, so its list has to have them too.
function Get-Files { @([Native]::Rows($app.MainWindowHandle).Name) }
function Get-WindowsFavourites {
    $items = (New-Object -ComObject Shell.Application).NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items()
    @($items | Where-Object { $_.ExtendedProperty('System.Home.IsPinned') -and $_.Path -like "$folder*" } |
        ForEach-Object { Split-Path -Leaf $_.Path })
}
function Click-HomeButton([string] $name) {
    $x, $y = [Native]::HomeButton($app.MainWindowHandle, $name -eq 'Favourites')
    Click-At $x $y
}
# The buttons with much more blue than red in them, which is the one that is picked.
function Get-PickedButton {
    $dot = New-Object System.Drawing.Bitmap 1, 1
    $canvas = [System.Drawing.Graphics]::FromImage($dot)
    $picked = foreach ($name in 'Recent', 'Favourites') {
        $x, $y = [Native]::HomeButton($app.MainWindowHandle, $name -eq 'Favourites')
        # Above the text.
        $canvas.CopyFromScreen($x, $y - 11, 0, 0, $dot.Size)
        $color = $dot.GetPixel(0, 0)
        if ($color.B - $color.R -gt 80) { $name }
    }
    $canvas.Dispose()
    $dot.Dispose()
    "$picked"
}
Check 'Home shows the recent files at first' { (Get-PickedButton) -eq 'Recent' }
Click-HomeButton 'Favourites'
Check 'the Favourites button shows those instead, and there are none yet' {
    (Get-PickedButton) -eq 'Favourites' -and [Native]::HasList($app.MainWindowHandle) -and -not (Get-Files)
}
Wait-Quiet 250
Save-Screen '24-home-no-favourites'
Click-HomeButton 'Recent'
Check 'the Recent button shows the recent files again' {
    (Get-PickedButton) -eq 'Recent' -and (Find-Item 'one.txt')
}
Click-Item 'one.txt' -Right
Click-Menu 'Add to Favourites'
Check 'a recent file becomes a favourite for Windows' { "$(Get-WindowsFavourites)" -eq 'one.txt' }
Check 'it is still a recent file' { Find-Item 'one.txt' }
Click-HomeButton 'Favourites'
Check 'and is under Favourites, alone' { "$(Get-Files)" -eq 'one.txt' }
Click-Item 'one.txt'
Wait-Quiet 250
Save-Screen '24-home-favourite'
Send-Keys '{F2}'
Wait-Naming
Send-Keys '^a'
Send-Keys 'fav.txt{ENTER}'
Check 'rename a favourite' { (Test-Path "$folder\fav.txt") -and "$(Get-Files)" -eq 'fav.txt' }
Check 'which Windows then has by its new name' { "$(Get-WindowsFavourites)" -eq 'fav.txt' }
Start-Sleep 1
Check 'and it stays a favourite' { "$(Get-Files)" -eq 'fav.txt' }
Undo-Last
Check 'undo that rename of a favourite' {
    (Test-Path "$folder\one.txt") -and "$(Get-Files)" -eq 'one.txt' -and "$(Get-WindowsFavourites)" -eq 'one.txt'
}
Click-Item 'one.txt' -Right
Check-MenuIcons 'a favourite'
Check 'a favourite can be taken off' {
    (Find-MenuItem 'Remove from Favourites') -and -not (Find-MenuItem 'Add to Favourites')
}
Click-Menu 'Open file location'
Check 'a favourite leads to its folder' {
    $app.Refresh()
    $app.MainWindowTitle -like '*rsfe-test-*' -and (Find-Item 'Alpha')
}
Click-Item 'Alpha' -Right
Check 'a folder can be pinned but not be a favourite' {
    (Find-MenuItem 'Pin to Quick access') -and -not (Find-MenuItem 'Add to Favourites')
}
Send-Keys '{ESC}'
# Changed by another program while that is in front, and with no Home page here to update.
$other = Start-Process $Exe -PassThru
Check 'another window is in front' {
    $other.Refresh()
    $other.MainWindowHandle -ne 0 -and [Native]::GetForegroundWindow() -eq $other.MainWindowHandle
}
[Native]::ToggleFavourite("$folder\one.txt") | Out-Null
Check 'Windows took the favourite off' { -not (Get-WindowsFavourites) }
# Until the app has heard of it.
Start-Sleep 1
$other | Stop-Process
Focus-App
Start-Sleep 1
Click-Item 'one.txt' -Right
Check 'the menu knows that when the app is used again' { Find-MenuItem 'Add to Favourites' }
Click-Menu 'Add to Favourites'
Check 'and can make it one again' { "$(Get-WindowsFavourites)" -eq 'one.txt' }
Click-Item 'picture.png'
Click-Button 'See more'
Click-Menu 'Add to Favourites'
Check 'a file in a folder becomes a favourite from See more' {
    (Get-WindowsFavourites) -contains 'picture.png'
}
Click-Item 'one.txt' -Right
Check 'the menu knows a favourite in its folder' { Find-MenuItem 'Remove from Favourites' }
Send-Keys '{ESC}'
Send-Keys '%{LEFT}'
Check 'Home still shows the favourites, in the order they were added' {
    "$(Get-Files)" -eq 'one.txt picture.png' -and (Get-PickedButton) -eq 'Favourites'
}
Click-Item 'one.txt' -Right
Click-Menu 'Remove from Favourites'
Check 'the first is taken off' { "$(Get-Files)" -eq 'picture.png' }
Check 'by Windows too' { "$(Get-WindowsFavourites)" -eq 'picture.png' }
Check 'and is still on the disk' { Test-Path "$folder\one.txt" }

foreach ($files in $true, $false) {
    $section = if ($files) { 'the files' } else { 'Quick access' }
    $x, $y = [Native]::HomeHeading($app.MainWindowHandle, $files)
    Click-At $x $y
    Check "a click on the arrow of $section closes them" {
        if ($files) { -not [Native]::HasList($app.MainWindowHandle) }
        else { -not [Native]::Tiles($app.MainWindowHandle) }
    }
    Save-Screen "20-home-without-$($section -replace '\W+', '-')"
    Click-At $x $y
    Check "and another opens $section" {
        [Native]::HasList($app.MainWindowHandle) -and [Native]::Tiles($app.MainWindowHandle) -and (Get-Files)
    }
}
$x, $y = [Native]::HomeHeading($app.MainWindowHandle, $true)
Click-At $x $y
Check 'the files are closed again' { -not [Native]::HasList($app.MainWindowHandle) }
Click-HomeButton 'Recent'
Check 'a button also opens them' {
    [Native]::HasList($app.MainWindowHandle) -and (Get-Files) -contains 'one.txt' -and (Get-PickedButton) -eq 'Recent'
}

function Click-Tile([string] $name, [switch] $Right) {
    $tile = [Native]::Tiles($app.MainWindowHandle) | Where-Object Name -eq $name | Select-Object -First 1
    if (-not $tile) { throw "$name is not on the Home page" }
    Click-At ($tile.Left + 60) ($tile.Top + $tile.Height / 2) -Right:$Right
}
# Off the tiles: a tooltip is a window of its own, which Refresh takes for the app's.
function Leave-Tile {
    [Native]::SetCursorPos(5, 5) | Out-Null
    Start-Sleep -Milliseconds 500
}
Click-Tile 'Documents'
Wait-Quiet 250
Save-Screen '20-home-tile-selected'
Leave-Tile
Send-Keys '{ENTER}'
Check 'a tile opens its folder' { $app.Refresh(); $app.MainWindowTitle -like '*Documents - *' }
Check 'without the tiles' { -not [Native]::Tiles($app.MainWindowHandle) }
Wait-Quiet 250
Save-Screen '20-left-home'
Send-Keys '%{LEFT}'
Check 'Back returns to Home' {
    $app.Refresh()
    $app.MainWindowTitle -like 'Home - *' -and (Find-Item 'one.txt')
}
Click-Tile 'Downloads' -Right
Check-MenuIcons 'a tile on Home'
Send-Keys '{ESC}'
Leave-Tile

Click-Item 'one.txt'
Send-Keys '{F2}'
Wait-Naming
Send-Keys '^a'
Send-Keys 'used.txt{ENTER}'
Check 'rename a recent file' { (Test-Path "$folder\used.txt") -and (Find-Item 'used.txt') }
Start-Sleep 2
Check 'it stays on the list' { (Find-Item 'used.txt') -and -not (Find-Item 'one.txt') }
Undo-Last
Check 'undo that rename on Home' { (Test-Path "$folder\one.txt") -and (Find-Item 'one.txt') }
Start-Sleep 1
Click-Item 'page.html'
Send-Keys '{DELETE}'
if (-not (Wait-For { -not (Test-Path "$folder\page.html") } 3)) { Send-Keys '{ENTER}' }
Check 'delete a recent file' { -not (Test-Path "$folder\page.html") -and -not (Find-Item 'page.html') }
Undo-Last
# Windows itself takes a deleted file off the list, and doesn't put it back.
Check 'and undo that' { Test-Path "$folder\page.html" }
$listed = (New-Object -ComObject Shell.Application).NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items()
Write-Host "      Windows lists: $(@($listed | ForEach-Object Path) -join ', ')"
Start-Sleep 1
Click-Item 'picture.png' -Right
Check-MenuIcons 'a recent file'
Click-Menu 'Open file location'
Check 'a recent file leads to its folder' {
    $app.Refresh()
    $app.MainWindowTitle -like '*rsfe-test-*' -and (Find-Item 'Alpha')
}
Leave-Tile
Send-Keys '^+2'
Send-Keys '{END}'
Send-Keys '%{LEFT}'
Check 'Home again' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }
Check 'with the recent files in sight' {
    $row = Find-Item 'one.txt'
    $x, $y = [Native]::HomeHeading($app.MainWindowHandle, $true)
    $row.Top -gt $y -and $row.Top -lt $y + 200
}
Click-Button 'View'
Check 'Home has two views' {
    (Find-MenuItem 'Tiles') -and (Find-MenuItem 'Content') -and -not (Find-MenuItem 'Details')
}
Save-Screen '20-home-view-menu'
Send-Keys '{ESC}'
Save-Screen '20-home-from-large-icons'
Send-Keys '%{RIGHT}'
Check 'the folder still has its own view' { Test-Thumbnail }
Save-Screen '20-folder-with-its-view'
Send-Keys '^+6'
Send-Keys '%{LEFT}'
# The folders are beside each other in tiles, and under each other in content.
function Test-Rows {
    $tiles = @([Native]::Tiles($app.MainWindowHandle))
    $tiles.Count -gt 3 -and @($tiles.Left | Sort-Object -Unique).Count -eq 1
}
Click-Button 'View'
Click-Menu 'Content'
Check 'Home in the content view has rows' { Test-Rows }
Wait-Quiet 250
Save-Screen '20-home-content'
$rows = [Native]::Tiles($app.MainWindowHandle)
Write-Host "      $(($rows | ForEach-Object { "$($_.Name) $($_.Left),$($_.Top) $($_.Width)x$($_.Height)" }) -join '; ')"
Click-Tile 'Pictures'
Wait-Quiet 250
Save-Screen '20-home-content-selected'
Leave-Tile
Send-Keys '{DOWN}{UP}{ENTER}'
Check 'a row opens its folder' { $app.Refresh(); $app.MainWindowTitle -like '*Pictures - *' }
Send-Keys '%{LEFT}'
Check 'Home is still in the content view' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' -and (Test-Rows) }
Send-Keys '^+7'
Check 'and goes back to tiles' { [Native]::Tiles($app.MainWindowHandle) -and -not (Test-Rows) }
Wait-Quiet 250
Save-Screen '20-home-tiles-again'
Send-Keys '^f'
Send-Keys 'zzznone{ENTER}'
Check 'a search on Home is of This PC' {
    $app.Refresh()
    $app.MainWindowTitle -like 'zzznone - Search Results in This PC*'
}
Send-Keys '%{LEFT}'
Check 'and Back returns from it' { $app.Refresh(); $app.MainWindowTitle -like 'Home - *' }

# In a low window it doesn't fit, and scrolls as one.
$window = $app.MainWindowHandle
$height = [Native]::SetHeight($window, 420)
foreach ($view in 'tiles', 'content') {
    if ($view -eq 'content') { Send-Keys '^+8' }
    Check "Home is in $view" { (Test-Rows) -eq ($view -eq 'content') }
    Check "Home in $view has one scroll bar" { [Native]::ScrollBars($window) -eq 'page' }
    Click-Tile 'Documents'
    Leave-Tile
    Send-Keys '{HOME}'
    Check "$view start at the top" { [Native]::Scrolled($window) -eq 0 }
    Wait-Quiet 250
    Save-Screen "23-home-$view-top"
    $before = [Native]::Tiles($window)[0].Top
    $tile = [Native]::Tiles($window)[0]
    [Native]::SetCursorPos($tile.Left + 60, $tile.Top + 10) | Out-Null
    [Native]::mouse_event(0x800, 0, 0, [uint32]::MaxValue - 119, [UIntPtr]::Zero)
    Check "the wheel over the folders scrolls all of it in $view" {
        $by = [Native]::Scrolled($window)
        $by -gt 0 -and [Native]::Tiles($window)[0].Top -eq $before - $by
    }
    Leave-Tile
    Wait-Quiet 250
    Save-Screen "23-home-$view-scrolled"
    Send-Keys '{HOME}'
    Check "the keyboard brings $view back" { [Native]::Scrolled($window) -eq 0 }
}
[Native]::SetHeight($window, $height) | Out-Null
Check 'in a higher one the lists have none either' { [Native]::ScrollBars($window) -in '', 'page' }
Wait-Quiet 250
Save-Screen '23-home-content-high-again'
Send-Keys '^+7'

# Privacy, which isn't shared with File Explorer.
function Get-Shown { "$((Get-ItemProperty $explorerKey).ShowRecent) $((Get-ItemProperty $explorerKey).ShowFrequent)" }
$explorers = Get-Shown
$recentBox = 'Show &recently used files'
$oftenBox = 'Show &frequently used folders'
Open-Options 'General'
Check 'recent files and folders used often are shown at first' {
    [Native]::OptionButton($recentBox)[3] -eq 1 -and [Native]::OptionButton($oftenBox)[3] -eq 1
}
Save-Screen '22-privacy'
Click-OptionButton $recentBox
Click-OptionButton $oftenBox
Send-Keys '{ENTER}'
Check 'the app remembers not to show them' {
    (Get-ItemProperty $own).ShowRecent -eq 0 -and (Get-ItemProperty $own).ShowFrequent -eq 0
}
Check 'Home then has only the favourites' {
    "$(Get-Files)" -eq 'picture.png' -and [Native]::Tiles($app.MainWindowHandle).Name -contains 'Documents'
}
Check 'and no buttons' { -not (Get-PickedButton) }
Wait-Quiet 250
Save-Screen '22-home-without-recent-files'
Open-Options 'General'
Click-OptionButton $recentBox
Click-OptionButton $oftenBox
Send-Keys '{ENTER}'
Check 'and has them again' { (Get-Files) -contains 'one.txt' }
# Windows would go on listing it as a recent file as well.
Click-HomeButton 'Favourites'
Check 'the last favourite is listed' { "$(Get-Files)" -eq 'picture.png' }
Click-Item 'picture.png' -Right
Click-Menu 'Remove from Favourites'
Check 'the last favourite is taken off' { -not (Get-Files) -and -not (Get-WindowsFavourites) }
Click-HomeButton 'Recent'
Check 'the recent files are back before they are cleared' { (Get-Files) -contains 'one.txt' }
Open-Options 'General'
Click-OptionButton '&Clear'
Check 'Clear empties the recent files at once' {
    [Native]::HasList($app.MainWindowHandle) -and -not (Get-Files) -and [Native]::OptionButton('&Clear')
}
Save-Screen '22-cleared'
Send-Keys '{ESC}'
Check 'so are the folders used often' {
    [Native]::Tiles($app.MainWindowHandle).Name -notcontains (Split-Path -Leaf $folder)
}
Check 'the pinned folders stay' { [Native]::Tiles($app.MainWindowHandle).Name -contains 'Documents' }
Check 'File Explorer keeps its own choices' { (Get-Shown) -eq $explorers }
Check 'its lists, which are the same, are cleared too' {
    $shell = (New-Object -ComObject Shell.Application).Namespace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}')
    $paths = @($shell.Items() | ForEach-Object Path)
    $paths.Count -and -not ($paths -like "$folder*")
}
Start-Sleep 1
[Native]::AddRecent("$folder\picture.png")
Check 'a file used after that is shown, alone' { "$(Get-Files)" -eq 'picture.png' }
Save-Screen '22-used-after-clearing'

# What it opens to.
function Check-Start([string] $title) {
    $new = Start-Process $Exe -PassThru
    Check "it opens to $title" { $new.Refresh(); $new.MainWindowTitle -like "$title - *" }
    Start-Sleep -Milliseconds 300
    Save-Screen "21-opened-to-$($title -replace '\W+', '-')"
    $new | Stop-Process
    Focus-App
}
# What is seen of Home while the app opens: it shouldn't be blank and fill in later. Looks at the
# place of the first folder's icon as often as it can, from when the window is there.
function Watch-Opening {
    $time = [Diagnostics.Stopwatch]::StartNew()
    $new = Start-Process $Exe -PassThru
    while (-not ($place = [Native]::OpenedPage($new.Id)) -and $time.ElapsedMilliseconds -lt 10000) { }
    $shown = $time.ElapsedMilliseconds
    $seen = New-Object System.Drawing.Bitmap 100, 100
    $canvas = [System.Drawing.Graphics]::FromImage($seen)
    $white = [System.Drawing.Color]::White.ToArgb()
    $blank = $filled = 0
    $last = $shown
    while ($place -and $time.ElapsedMilliseconds -lt $shown + 1500) {
        $canvas.CopyFromScreen($place[0], $place[1], 0, 0, $seen.Size)
        # Beside the folders it is always white, but not until the window has faded in.
        if ($seen.GetPixel(4, 75).ToArgb() -ne $white) { continue }
        $icon = foreach ($x in 45, 55, 65, 75) { foreach ($y in 60, 70, 80, 90) { $seen.GetPixel($x, $y).ToArgb() } }
        if ($icon -ne $white) { $filled++ } else { $blank++; $last = $time.ElapsedMilliseconds }
    }
    $canvas.Dispose()
    $seen.Dispose()
    Write-Host "      shown after $shown ms, then blank $blank times, until $last ms, and filled $filled times"
    $new | Stop-Process
    Focus-App
    $filled -and -not $blank
}
$opened = 1..5 | ForEach-Object { Watch-Opening }
Check 'Home is there as soon as the window is' { $opened -notcontains $false }
Send-Keys '^+8'
Check-Start 'Home'
Send-Keys '^+7'
Open-Options 'General'
Send-Keys '%o'
Send-Keys 't'
Save-Screen '21-options-this-pc'
Send-Keys '{ENTER}'
Check 'the app remembers to open to This PC' { (Get-ItemProperty $own).StartAtHome -eq 0 }
Check-Start 'This PC'
$x, $y = [Native]::RootRow($app.MainWindowHandle, 'Home')
Click-At $x $y -Right
Click-Menu 'Open in new window'
Check 'Home opens in a new window all the same' {
    Get-Process $appName | Where-Object { $_.Id -ne $app.Id -and $_.MainWindowTitle -like 'Home - *' }
}
Get-Process $appName | Where-Object Id -ne $app.Id | Stop-Process
Focus-App
Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'back in the folder after Home' { Find-Item 'one.txt' }
