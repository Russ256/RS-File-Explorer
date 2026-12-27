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
