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

# Favourites, which are Windows' own, so its list has to have them too.
function Get-Favourites { @([Native]::Favourites($app.MainWindowHandle).Name) }
function Get-WindowsFavourites {
    $items = (New-Object -ComObject Shell.Application).NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items()
    @($items | Where-Object { $_.ExtendedProperty('System.Home.IsPinned') -and $_.Path -like "$folder*" } |
        ForEach-Object { Split-Path -Leaf $_.Path })
}
function Click-Favourite([string] $name, [switch] $Right) {
    if (-not (Wait-For { (Get-Favourites) -contains $name })) { throw "$name is not a favourite" }
    Wait-Quiet 250
    $row = [Native]::Favourites($app.MainWindowHandle) | Where-Object Name -eq $name | Select-Object -First 1
    Click-At ($row.Left + 40) ($row.Top + $row.Height / 2) -Right:$Right
}
Check 'Home has no favourites at first, but room for them' {
    [Native]::HasFavourites($app.MainWindowHandle) -and -not (Get-Favourites)
}
Click-Item 'one.txt' -Right
Click-Menu 'Add to Favourites'
Check 'a recent file becomes a favourite' { "$(Get-Favourites)" -eq 'one.txt' }
Check 'for Windows too' { "$(Get-WindowsFavourites)" -eq 'one.txt' }
Check 'it is still a recent file' { Find-Item 'one.txt' }
Click-Favourite 'one.txt'
Wait-Quiet 250
Save-Screen '24-home-favourite'
Send-Keys '{F2}'
Wait-Naming
Save-Screen '24-home-favourite-naming'
Send-Keys '^a'
Send-Keys 'fav.txt{ENTER}'
Check 'rename a favourite' { (Test-Path "$folder\fav.txt") -and "$(Get-Favourites)" -eq 'fav.txt' }
Check 'which Windows then has by its new name' { "$(Get-WindowsFavourites)" -eq 'fav.txt' }
Start-Sleep 1
Check 'and it stays a favourite' { "$(Get-Favourites)" -eq 'fav.txt' }
Undo-Last
Check 'undo that rename of a favourite' {
    (Test-Path "$folder\one.txt") -and "$(Get-Favourites)" -eq 'one.txt' -and "$(Get-WindowsFavourites)" -eq 'one.txt'
}
Click-Favourite 'one.txt' -Right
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
Check 'Home has both favourites, in the order they were added' {
    "$(Get-Favourites)" -eq 'one.txt picture.png'
}
Click-Favourite 'one.txt' -Right
Click-Menu 'Remove from Favourites'
Check 'the first is taken off' { "$(Get-Favourites)" -eq 'picture.png' }
Check 'by Windows too' { "$(Get-WindowsFavourites)" -eq 'picture.png' }
Check 'and is still on the disk' { Test-Path "$folder\one.txt" }
Wait-Quiet 250
Save-Screen '24-home-other-favourite'

foreach ($section in 'Recent', 'Favourites', 'Quick access') {
    $x, $y = [Native]::HomeHeading($app.MainWindowHandle, $section)
    Click-At $x $y
    Check "a click on $section closes it" {
        switch ($section) {
            'Recent' { -not [Native]::HasList($app.MainWindowHandle) }
            'Favourites' { -not [Native]::HasFavourites($app.MainWindowHandle) }
            default { -not [Native]::Tiles($app.MainWindowHandle) }
        }
    }
    Save-Screen "20-home-without-$($section -replace '\W+', '-')"
    Click-At $x $y
    Check "and another opens $section" {
        [Native]::HasList($app.MainWindowHandle) -and [Native]::Tiles($app.MainWindowHandle) -and (Get-Favourites)
    }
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
    $x, $y = [Native]::HomeHeading($app.MainWindowHandle, 'Recent')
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
function Get-Recent { @([Native]::Rows($app.MainWindowHandle).Name) }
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
Check 'Home is then without recent files' {
    -not [Native]::HasList($app.MainWindowHandle) -and [Native]::Tiles($app.MainWindowHandle).Name -contains 'Documents'
}
Check 'but still has the favourites' { "$(Get-Favourites)" -eq 'picture.png' }
Save-Screen '22-home-without-recent-files'
Open-Options 'General'
Click-OptionButton $recentBox
Click-OptionButton $oftenBox
Send-Keys '{ENTER}'
Check 'and has them again' { (Get-Recent) -contains 'one.txt' }
# Windows would go on listing it as a recent file as well.
Click-Favourite 'picture.png' -Right
Click-Menu 'Remove from Favourites'
Check 'the last favourite is taken off' { -not (Get-Favourites) -and -not (Get-WindowsFavourites) }
Open-Options 'General'
Click-OptionButton '&Clear'
Check 'Clear empties the recent files at once' {
    [Native]::HasList($app.MainWindowHandle) -and -not (Get-Recent) -and [Native]::OptionButton('&Clear')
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
Check 'a file used after that is shown, alone' { "$(Get-Recent)" -eq 'picture.png' }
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
