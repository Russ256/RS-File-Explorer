# The basics: About, copying, renaming, deleting, New, Open with and the right-click menus.
Click-Button 'See more'
Save-Screen 'about-menu'
Send-Keys 'b'
$version = (Get-Item $Exe).VersionInfo.ProductVersion
$repository = [regex]::Match((Get-Content "$PSScriptRoot\..\..\..\Cargo.toml" -Raw), '(?m)^repository = "(.+?)"').Groups[1].Value
# What is in the About box, or nothing if it isn't open.
function Get-AboutParts {
    $title = New-Object System.Windows.Automation.PropertyCondition (
        [System.Windows.Automation.AutomationElement]::NameProperty), 'About RS File Explorer'
    # A window with an owner is under that one.
    $main = [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
    $box = $main.FindFirst('Children', $title)
    if (-not $box) { $box = [System.Windows.Automation.AutomationElement]::RootElement.FindFirst('Children', $title) }
    if ($box) { $box.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition) }
}
# The text with the link, which UI Automation doesn't list as a part of its own. The smallest, as
# what the text is in can have its name too.
function Find-AboutLink {
    Get-AboutParts | Where-Object { $repository -and $_.Current.Name.Contains($repository) } |
        Sort-Object { $_.Current.BoundingRectangle.Width * $_.Current.BoundingRectangle.Height } |
        Select-Object -First 1
}
# The programs that were started with the address of the repository, as a browser is.
function Get-Browsers {
    @(Get-CimInstance Win32_Process | Where-Object { $repository -and "$($_.CommandLine)".Contains($repository) })
}
Check 'About shows the version' {
    Get-AboutParts | Where-Object { $_.Current.Name -match "Version $([regex]::Escape($version))(\s|$)" }
}
Check 'About has the address of the repository' { Find-AboutLink }
if (-not (Find-AboutLink)) {
    Get-AboutParts | ForEach-Object { Write-Host "      $($_.Current.ClassName): $($_.Current.Name)" }
}
Save-Screen 'about'
$browsersBefore = (Get-Browsers).ProcessId
$link = Find-AboutLink
if ($link) {
    # The link is the last line of the text, at the left.
    $place = $link.Current.BoundingRectangle
    Write-Host "      the text is at $place"
    Click-At ($place.Left + 40) ($place.Bottom - 8)
}
Check 'the link opens the repository in the browser' { Get-Browsers | Where-Object ProcessId -notin $browsersBefore }
Save-Screen 'about-link'
Get-Browsers | Where-Object ProcessId -notin $browsersBefore | ForEach-Object {
    Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue
}
Check 'About stays open meanwhile' { Find-AboutLink }
# The box has the keyboard, not the window it belongs to, which can't be put in front now.
if ($link) { (Get-AboutParts | Where-Object { $_.Current.ClassName -match 'Button' } | Select-Object -First 1).SetFocus() }
Send-Keys '{ESC}'
Check 'Esc closes About' { -not (Get-AboutParts) }
Focus-App

Click-Item 'one.txt'
Send-Keys '^c'
Send-Keys '^v'
Check 'copy and paste' { Test-Path "$folder\one - Copy.txt" }

Click-Item 'two.txt'
Send-Keys '{F2}'
Wait-Naming
Send-Keys '^a'
Send-Keys 'three.txt{ENTER}'
# The list changes when the app is done, a little after the disk. Keys are lost until then.
Check 'rename' { (Find-Item 'three.txt') -and (Test-Path "$folder\three.txt") -and -not (Test-Path "$folder\two.txt") }
Undo-Last
Check 'undo a rename' { (Find-Item 'two.txt') -and (Test-Path "$folder\two.txt") }

# AltGr+E, which types a letter on many keyboards, is Ctrl+Alt+E to Windows.
Click-Item 'two.txt'
Send-Keys '{F2}'
Wait-Naming
Send-Keys '^%e'
Send-Keys '^a'
Send-Keys 'altgr.txt{ENTER}'
Check 'AltGr+E while renaming is not Ctrl+E' {
    (Find-Item 'altgr.txt') -and (Test-Path "$folder\altgr.txt") -and -not (Test-Path "$folder\two.txt")
}
Undo-Last
Check 'undo that rename' { (Find-Item 'two.txt') -and (Test-Path "$folder\two.txt") }

Set-Content "$folder\outside.txt" 'made by another program'
Check 'a file made elsewhere appears' { Find-Item 'outside.txt' }

Click-Item 'two.txt'
Send-Keys '{DELETE}'
if (-not (Wait-For { -not (Test-Path "$folder\two.txt") } 3)) {
    Save-Screen '2-delete-question'
    Send-Keys '{ENTER}'
}
Check 'delete' { -not (Find-Item 'two.txt') -and -not (Test-Path "$folder\two.txt") }
Undo-Last
Check 'undo a delete' { (Find-Item 'two.txt') -and (Test-Path "$folder\two.txt") }

Click-Item 'Alpha'
# The menu key.
[Native]::keybd_event(0x5D, 0, 0, [UIntPtr]::Zero)
[Native]::keybd_event(0x5D, 0, 2, [UIntPtr]::Zero)
Check 'the menu key opens the right-click menu' { Find-MenuItem 'Show more options' }
Save-Screen '3-right-click-menu'
Send-Keys '{ESC}'

Send-Keys '^+2'
Check 'photos have thumbnails' { Test-Thumbnail }
Save-Screen '4-large-icons'
Send-Keys '^+6'

# New, from the toolbar, the keyboard and the right-click menu.
Click-Button 'New'
Save-Screen '6-new-menu'
Click-Menu 'Folder'
Check 'New makes a folder' { Test-Path "$folder\New folder" }
Wait-Naming
Send-Keys 'Made{ENTER}'
Check 'New lets it be named' { (Find-Item 'Made') -and (Test-Path "$folder\Made") -and -not (Test-Path "$folder\New folder") }
Undo-Last
Wait-For { Find-Item 'New folder' } | Out-Null
Undo-Last
Check 'undo New' { -not (Find-Item 'New folder') -and -not (Test-Path "$folder\Made") -and -not (Test-Path "$folder\New folder") }
Send-Keys '^+n'
Check 'Ctrl+Shift+N makes a folder' { Test-Path "$folder\New folder" }
Wait-Naming
Send-Keys 'Yankee{ENTER}'
$x, $y = [Native]::EmptySpace($app.MainWindowHandle)
Click-At $x $y -Right
Click-Menu 'New'
Click-Menu 'Text Document'
Check 'New makes a text document' { Test-Path "$folder\New Text Document.txt" }
Wait-Naming
Send-Keys 'written{ENTER}'
Check 'the document keeps its extension' { Test-Path "$folder\written.txt" }

# Open with. A .log file's submenu is made by the app, a .txt file's by Windows.
foreach ($name in 'one.txt', 'events.log') {
    Click-Item $name -Right
    Click-Menu 'Open with'
    Check "Open with for $name" { (Find-MenuItem 'Choose another app') -and (Find-MenuItem 'Notepad') }
    Write-Host "      $([Native]::MenuItems().Name -join ', ')"
    Save-Screen "7-open-with-$name"
    Click-Menu 'Notepad'
    Check "Open with opens $name in Notepad" {
        Get-Process notepad -ErrorAction SilentlyContinue | Where-Object MainWindowTitle -like "*$name*"
    }
    Get-Process notepad -ErrorAction SilentlyContinue |
        Where-Object MainWindowTitle -like "*$name*" | Stop-Process
    Focus-App
}
Click-Item 'tool.exe' -Right
Check 'programs have no Open with' {
    (Find-MenuItem 'Properties') -and -not ([Native]::MenuItems() | Where-Object Name -like 'Open with*')
}
Send-Keys '{ESC}'

# Run as administrator. This computer's user is one already, and Windows doesn't ask it.
Set-Content "$folder\script.bat" '@echo ran> "%~dp0ran.log"'
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut("$folder\to-script.lnk")
$shortcut.TargetPath = "$folder\script.bat"
$shortcut.Save()
# A shortcut's extension is never shown.
Check 'the script and its shortcut are listed' { (Find-Item 'script.bat') -and (Find-Item 'to-script') }
foreach ($name in 'one.txt', 'Alpha') {
    Click-Item $name -Right
    Check "$name has no Run as administrator" {
        (Find-MenuItem 'Properties') -and -not (Find-MenuItem 'Run as administrator')
    }
    Send-Keys '{ESC}'
}
Click-Item 'tool.exe' -Right
Check 'a program has Run as administrator' { Find-MenuItem 'Run as administrator' }
Send-Keys '{ESC}'
foreach ($name in 'script.bat', 'to-script') {
    Click-Item $name -Right
    Save-Screen "7-run-as-administrator-$name"
    Click-Menu 'Run as administrator'
    Check "Run as administrator runs $name" { Test-Path "$folder\ran.log" }
    # The script may still have it open.
    Wait-For {
        Remove-Item "$folder\ran.log" -ErrorAction SilentlyContinue
        -not (Test-Path "$folder\ran.log")
    } | Out-Null
    Start-Sleep -Milliseconds 500 # for its window to go
    Focus-App
}
# The steps below count what is in the folder.
Remove-Item "$folder\script.bat", "$folder\to-script.lnk"
Check 'the script and its shortcut are gone' { -not (Find-Item 'script.bat') -and -not (Find-Item 'to-script') }

# The icons and shortcuts of the right-click menus.
foreach ($name in 'one.txt', 'picture.png', 'tool.exe', 'Alpha') {
    Click-Item $name -Right
    Check-MenuIcons $name
    if ($name -eq 'one.txt') {
        Check 'the menu shows the shortcuts' {
            $wanted = @{
                'Open' = 'Enter'; 'Copy as path' = 'Ctrl+Shift+C'; 'Properties' = 'Alt+Enter'
            }
            -not ($wanted.Keys | Where-Object { (Find-MenuItem $_).Shortcut -ne $wanted[$_] })
        }
    }
    Send-Keys '{ESC}'
}
$x, $y = [Native]::EmptySpace($app.MainWindowHandle)
Click-At $x $y -Right
Check-MenuIcons 'empty space'
Send-Keys '{ESC}'

# The buttons at the top of the right-click menu.
[System.Windows.Forms.Clipboard]::Clear()
Click-Item 'Alpha' -Right
Check 'the menu starts with buttons' { ((Get-MenuButtons).Name -join ' ') -eq 'Cut Copy Rename Delete' }
Check 'they are drawn' { Test-MenuButtons }
$last = (Get-MenuButtons)[-1]
Click-At ($last.RowRight - 3) ($last.Top + $last.Height / 2)
Check 'a click beside them leaves the menu open' { Get-MenuButtons }
Send-Keys '{ESC}'
Click-Item 'one.txt' -Right
Click-MenuButton 'Copy'
Check 'the Copy button copies' { [System.Windows.Forms.Clipboard]::GetFileDropList() -contains "$folder\one.txt" }
Click-Item 'Alpha' -Right
Check 'there is a Paste button when there is something to paste' {
    ((Get-MenuButtons).Name -join ' ') -eq 'Cut Copy Paste Rename Delete'
}
$paste = Get-MenuButtons | Where-Object Name -eq 'Paste'
[Native]::SetCursorPos($paste.Left + 28, $paste.Top + 20) | Out-Null
[Native]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero)
Wait-Quiet 250
Save-Screen '15-button-pointed-at'
Click-MenuButton 'Paste'
Check 'the Paste button pastes' { Test-Path "$folder\Alpha\one.txt" }
Undo-Last
Check 'undo the paste' { -not (Test-Path "$folder\Alpha\one.txt") }
Click-Item 'one.txt' -Right
Click-MenuButton 'Rename'
Wait-Naming
Send-Keys 'by button{ENTER}'
Check 'the Rename button renames' { Test-Path "$folder\by button.txt" }
Undo-Last
Check 'undo the rename' { Find-Item 'one.txt' }
Click-Item 'one.txt' -Right
Send-Keys '{DOWN}{RIGHT}'
Check 'the keyboard moves along the buttons, and screen readers are told' { Find-MenuItem 'Copy' }
Save-Screen '15-button-by-keyboard'
Send-Keys '{DOWN}'
Check 'the row has its own name again after that' { (Get-MenuButtons) -and -not (Find-MenuItem 'Copy') }
Send-Keys '{UP}{RIGHT}'
Send-Keys '{LEFT}{LEFT}{ENTER}'
if (-not (Wait-For { -not (Test-Path "$folder\one.txt") } 3)) { Send-Keys '{ENTER}' }
Check 'the Delete button deletes' { -not (Test-Path "$folder\one.txt") }
Undo-Last
Check 'undo the delete' { Find-Item 'one.txt' }
[System.Windows.Forms.Clipboard]::Clear()
Click-Item 'one.txt' -Right
Send-Keys 'c'
Check 'a letter picks a button' { [System.Windows.Forms.Clipboard]::GetFileDropList() -contains "$folder\one.txt" }
[System.Windows.Forms.Clipboard]::Clear()
# As on most computers, where menus fade in.
$effects = [Native]::Effects($true)
$fade = [Native]::MenuFade($true)
Click-Item 'one.txt' -Right
Start-Sleep -Milliseconds 500
Check 'the buttons are drawn on a menu that fades in' { Test-MenuButtons }
Save-Screen '15-buttons-after-fade'
Check 'there are bars between them' { Test-MenuButtonBars }
Check 'they are in the middle of their row' {
    $above, $below = Get-MenuButtonSpace
    Write-Host "      $above above, $below below"
    [Math]::Abs($above - $below) -le 2
}
$last = (Get-MenuButtons)[-1]
$open = Find-MenuItem 'Open'
$stops = [ordered] @{
    'on a button' = @(($last.Left + 28), ($last.Top + 20))
    'on another item' = @(($open.Left + 40), ($open.Top + 5))
    'back on a button' = @(($last.Left + 28), ($last.Top + 20))
    'off the menu' = @(($last.RowRight + 60), ($last.Top + 20))
}
foreach ($stop in $stops.Keys) {
    [Native]::SetCursorPos($stops[$stop][0], $stops[$stop][1]) | Out-Null
    [Native]::mouse_event(1, 1, 0, 0, [UIntPtr]::Zero)
    Wait-Quiet 250
    Check "the buttons are still drawn with the mouse $stop" { Test-MenuButtons }
}
Save-Screen '15-buttons-mouse-gone'
Send-Keys '{ESC}'
# Low on the screen, a menu opens upwards, and the buttons are at that end, by the mouse.
$area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
$leaf = Split-Path $folder -Leaf
Click-InTree $leaf -Right
$mouse = [System.Windows.Forms.Cursor]::Position
Check 'the menu opens upwards low on the screen, with the buttons at the bottom' {
    $button = @(Get-MenuButtons)[0]
    $button.Top -gt (Find-MenuItem 'Properties').Top -and [Math]::Abs($button.Top + $button.Height + 3 - $mouse.Y) -le 3
}
Write-Host "      mouse at $($mouse.Y) of $($area.Bottom), buttons at $(@(Get-MenuButtons)[0].Top)"
Check 'the buttons at the bottom are drawn' { Test-MenuButtons }
Check 'they are in the middle of their row too' {
    $above, $below = Get-MenuButtonSpace
    Write-Host "      $above above, $below below"
    [Math]::Abs($above - $below) -le 2
}
Save-Screen '15-buttons-at-bottom'
Send-Keys '{UP}{RIGHT}'
Check 'the keyboard moves along them, and screen readers are told' { Find-MenuItem 'Copy' }
Send-Keys '{ENTER}'
Check 'a button at the bottom works' { [System.Windows.Forms.Clipboard]::GetFileDropList() -contains $folder }
Click-InTree $leaf -Right
# Its number tells it from Open in Terminal.
Send-Keys 't1'
Check 'a letter picks one at the bottom' {
    $effect = [System.Windows.Forms.Clipboard]::GetDataObject().GetData('Preferred DropEffect')
    $effect -and $effect.ReadByte() -eq 2
}
Send-Keys '{ESC}'
[System.Windows.Forms.Clipboard]::Clear()
[Native]::MenuFade($fade) | Out-Null
[Native]::Effects($effects) | Out-Null
Send-Keys '%{UP}'
Send-Keys '%{UP}'
Check 'up to This PC' { $app.Refresh(); $app.MainWindowTitle -like 'This PC*' }
Check 'the address bar starts with an icon there' { Get-AddressIcon }
Save-Screen '10-this-pc'
Click-Item ([Native]::Rows($app.MainWindowHandle)[0].Name) -Right
Check-MenuIcons 'a drive'
Send-Keys '{ESC}'
foreach ($place in 'This PC', 'Home', 'Quick access') {
    $x, $y = [Native]::RootRow($app.MainWindowHandle, $(if ($place -eq 'This PC') { $place } else { 'Home' }))
    if ($place -eq 'Quick access') { $y += 64 } # the link under Home and the line
    Click-At $x $y -Right
    Check-MenuIcons $place
    Send-Keys '{ESC}'
}
Send-Keys '%{LEFT}'
Send-Keys '%{LEFT}'
Check 'back in the folder' { Find-Item 'one.txt' }
