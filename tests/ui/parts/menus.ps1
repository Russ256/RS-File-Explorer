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
