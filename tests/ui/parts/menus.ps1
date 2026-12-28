# The spacing of the menus and their submenus.
Click-Item 'one.txt' -Right
Click-Menu 'Open with'
Check-MenuSpacing 'Open with'
Send-Keys '{ESC}{ESC}'
Click-Item 'events.log' -Right
Click-Menu 'Open with'
Check-MenuSpacing 'Open with for a log'
Send-Keys '{ESC}{ESC}'
$x, $y = [Native]::EmptySpace($app.MainWindowHandle)
Click-At $x $y -Right
Click-Menu 'New'
Check-MenuSpacing 'New on the right-click menu'
Send-Keys '{ESC}{ESC}'
Click-Button 'New'
Check-MenuSpacing 'New'
Send-Keys '{ESC}'
foreach ($submenu in 'More', 'Group by') {
    Click-Button 'Sort'
    Click-Menu $submenu
    Check-MenuSpacing "Sort, $submenu"
    if ($submenu -eq 'Group by') {
        Check 'greyed items without icons have nothing beside them' {
            # The one on the submenu.
            $item = Find-MenuItem 'Ascending'
            $row = New-Object System.Drawing.Bitmap 24, 1
            $canvas = [System.Drawing.Graphics]::FromImage($row)
            $canvas.CopyFromScreen($item.Left + 2, $item.Top + $item.Height / 2, 0, 0, $row.Size)
            -not (0..23 | Where-Object { $row.GetPixel($_, 0).GetBrightness() -lt 0.95 })
        }
    }
    Send-Keys '{ESC}{ESC}'
}
Click-Button 'View'
Click-Menu 'Show'
Check-MenuSpacing 'View, Show'
Send-Keys '{ESC}{ESC}'
Click-Button 'See more'
Check-MenuSpacing 'See more'
Send-Keys '{ESC}'
$x, $y = [Native]::Heading($app.MainWindowHandle)
Click-At $x $y -Right
Check-MenuSpacing 'the column headings'
Send-Keys '{ESC}'

# Compress to, which Windows does in a process of its own.
Add-Type -AssemblyName System.IO.Compression.FileSystem
Click-Item 'Alpha' -Right
Click-Menu 'Compress to...'
Check-MenuSpacing 'Compress to'
Save-Screen '16-compress-to'
Click-Menu 'ZIP File'
Wait-Naming
Send-Keys 'packed{ENTER}'
Check 'Compress to makes a ZIP file, which can be named' {
    if (-not (Test-Path "$folder\packed.zip")) { return $false }
    $zip = [System.IO.Compression.ZipFile]::OpenRead("$folder\packed.zip")
    try { "$($zip.Entries.FullName)" -like 'Alpha*' } finally { $zip.Dispose() }
}
Undo-Last
Check 'and that can be undone' { Find-Item 'Alpha.zip' }
Undo-Last
Check 'as can making it' { -not (Find-Item 'Alpha.zip') -and -not (Test-Path "$folder\Alpha.zip") }
foreach ($kind in 'TAR', '7z') {
    Click-Item 'one.txt' -Right
    Click-Menu 'Compress to...'
    Click-Menu "$kind File"
    Wait-Naming
    Send-Keys '{ESC}'
    $archive = "one.$($kind.ToLower())"
    Check "and a $kind file" { (Find-Item $archive) -and (Get-Item "$folder\$archive").Length -gt 0 }
    Remove-Item "$folder\$archive"
    Check "the $kind file is gone" { -not (Find-Item $archive) }
}

# Size to fit. The columns are Name, Date modified, Type and Size.
function Get-Widths { 0..3 | ForEach-Object { [Native]::ColumnWidth($app.MainWindowHandle, $_) } }
function Set-Widths([int[]] $widths) {
    0..3 | ForEach-Object { [Native]::SetColumnWidth($app.MainWindowHandle, $_, $widths[$_]) }
    Wait-Quiet
}
$widthsBefore = Get-Widths
$long = "$folder\a long name, to see how wide its column becomes.txt"
Set-Content $long 'x'
Check 'the long name is listed' { Find-Item (Split-Path -Leaf $long) }
Set-Widths 90, 20, 20, 20
Click-At $x $y -Right
Check 'a heading has both ways to size to fit, first on its menu' {
    $names = @([Native]::MenuItems().Name | Where-Object { $_ })
    $names[0] -eq 'Size Column to Fit' -and $names[1] -eq 'Size All Columns to Fit'
}
Click-Menu 'Size Column to Fit'
Check 'Size Column to Fit widens that column' { (Get-Widths)[0] -gt 200 }
Check 'and leaves the others' { "$((Get-Widths)[1..3])" -eq '20 20 20' }
$fitted = (Get-Widths)[0]
# Wider than its text, but with empty space left after the headings.
Set-Widths 450, 20, 20, 20
$endX, $endY = [Native]::AfterHeadings($app.MainWindowHandle)
Click-At $endX $endY -Right
Check 'the space after the headings only has the one for all columns' {
    (Find-MenuItem 'Size All Columns to Fit') -and -not (Find-MenuItem 'Size Column to Fit')
}
Save-Screen '16-size-all-columns'
Click-Menu 'Size All Columns to Fit'
Check 'Size All Columns to Fit narrows a wide column' { (Get-Widths)[0] -eq $fitted }
Check 'and widens the narrow ones' { -not ((Get-Widths)[1..3] | Where-Object { $_ -lt 40 }) }
Write-Host "      widths: $(Get-Widths)"
Save-Screen '16-columns-fitted'
Remove-Item $long
Check 'the long name is gone' { -not (Find-Item (Split-Path -Leaf $long)) }
# Only the rows in sight count.
$many = "$folder\Many"
New-Item -ItemType Directory $many | Out-Null
1..99 | ForEach-Object { Set-Content "$many\$_.txt" 'x' }
Set-Content "$many\zzz $('long ' * 20).txt" 'x'
Click-Item 'Many'
Send-Keys '{ENTER}'
Check 'the folder with many items opens' { Find-Item '1.txt' }
Click-At $x $y -Right
Click-Menu 'Size Column to Fit'
Check 'a long name out of sight does not count' { (Get-Widths)[0] -lt 200 }
Write-Host "      widths: $(Get-Widths)"
Check 'and the heading is not cut off' { (Get-Widths)[0] -gt 50 }
Save-Screen '16-column-fitted-to-short-names'
# The list stays where it is.
function Get-Place { [Native]::ListPlace($app.MainWindowHandle) }
Click-Item '1.txt'
Send-Keys '{PGDN}{PGDN}{PGDN}'
$top, $focused, $selected, $count = Get-Place
Write-Host "      at ${top}: item $focused of $count"
Check 'the list is scrolled down' { $top -gt 5 -and $selected -eq 1 -and $count -eq 100 }
Send-Keys '{F5}'
Check 'F5 leaves the list and the selection where they were' {
    "$(Get-Place)" -eq "$top $focused $selected $count"
}
Send-Keys '{DELETE}'
Check 'and so does deleting an item, with the next one in its place' {
    "$(Get-Place)" -eq "$top $focused 0 99"
}
Write-Host "      now $(Get-Place)"
Save-Screen '16-place-after-delete'
Send-Keys '^z'
Check 'and undoing that' { $now = Get-Place; $now[0] -eq $top -and $now[2] -eq 0 -and $now[3] -eq 100 }
Write-Host "      now $(Get-Place)"
Set-Content "$folder\pasted.txt" 'x'
Set-Clipboard -Path "$folder\pasted.txt"
Send-Keys '^v'
Check 'and pasting' {
    $now = Get-Place
    (Test-Path "$many\pasted.txt") -and $now[0] -eq $top -and $now[2] -eq 0 -and $now[3] -eq 101
}
Write-Host "      now $(Get-Place)"
Remove-Item "$folder\pasted.txt"
Send-Keys '%{LEFT}'
Check 'back in the folder' { Find-Item 'Many' }
Remove-Item -Recurse $many
Check 'and the many items are gone' { -not (Find-Item 'Many') }
Set-Widths $widthsBefore
$x, $y = [Native]::DriveArrow($app.MainWindowHandle)
Click-At $x $y
Check-MenuSpacing 'the address bar'
Send-Keys '{ESC}'
$x, $y = [Native]::ThisPCArrow($app.MainWindowHandle)
Click-At $x $y
Check 'the arrow after This PC lists the drives by name' { [Native]::MenuItems() | Where-Object Name -like '* (C:)' }
Save-Screen '16-address-drives'
Send-Keys '{ESC}'
$x, $y = [Native]::ThisPC($app.MainWindowHandle)
Click-At $x $y
Check 'a click on This PC before the drive opens it' { $app.Refresh(); $app.MainWindowTitle -like 'This PC - *' }
Send-Keys '%{LEFT}'
Check 'and Back returns to the folder' { Find-Item 'one.txt' }

# Group by. The types are folder, program, picture and text document, which .log files are too.
Group-By 'Type'
Check 'Group by Type makes 4 groups' { [Native]::Groups($app.MainWindowHandle) -eq 4 }
Check 'the rows are in the order of their groups' {
    $names = [Native]::Rows($app.MainWindowHandle).Name
    $picture = [array]::IndexOf($names, 'picture.png')
    $picture -ge 0 -and $picture -lt [array]::IndexOf($names, 'one.txt')
}
Save-Screen '8-group-by-type'
Send-Keys '^+5'
Wait-Quiet 250
Save-Screen '9-group-by-in-list-view'
Send-Keys '^+6'
Group-By '(None)'
Check 'Group by (None) takes the groups away' {
    $names = [Native]::Rows($app.MainWindowHandle).Name
    [Native]::Groups($app.MainWindowHandle) -eq 0 -and
        [array]::IndexOf($names, 'one.txt') -lt [array]::IndexOf($names, 'picture.png')
}

# Choose details is on the Sort menu too, so that it can be found in views without headings.
Send-Keys '^+7'
Click-Button 'Sort'
Click-Menu 'More'
Click-Menu 'Choose details...'
Start-Sleep 1
Save-Screen '16-choose-details'
Send-Keys '{DOWN 4} {ENTER}'
Send-Keys '^+6'
Check 'a column chosen in the tiles view is in the details view' {
    (Get-Status 'one.txt') -match 'Date created'
}
$x, $y = [Native]::Heading($app.MainWindowHandle)
Click-At $x $y -Right
Click-Menu 'Date created'
Check 'and the menu of the headings takes it away' { (Get-Status 'one.txt') -notmatch 'Date created' }
