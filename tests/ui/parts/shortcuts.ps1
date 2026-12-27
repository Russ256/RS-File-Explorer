# Create shortcut, Paste shortcut, and dragging to make shortcuts.
# Where a shortcut leads.
function Get-Target([string] $path) {
    if (Test-Path $path) { (New-Object -ComObject WScript.Shell).CreateShortcut($path).TargetPath }
}
$link = "$folder\one.txt - Shortcut.lnk"

Click-Item 'one.txt' -Right
Click-Menu 'Show more options'
Click-Menu 'Create shortcut'
Check 'Create shortcut makes one beside the file' {
    (Find-Item 'one.txt - Shortcut') -and (Get-Target $link) -eq "$folder\one.txt"
}
Check 'which starts in the folder of the file' {
    (New-Object -ComObject WScript.Shell).CreateShortcut($link).WorkingDirectory -eq $folder
}
[System.Windows.Forms.Clipboard]::Clear()
Send-Keys '^x'
Check 'and the file stays selected, so it can be cut' {
    (Test-Cut) -and "$([System.Windows.Forms.Clipboard]::GetFileDropList())" -eq "$folder\one.txt"
}
Send-Keys '{ESC}'
Click-Item 'one.txt' -Right
Click-Menu 'Show more options'
Click-Menu 'Create shortcut'
$second = "$folder\one.txt - Shortcut (2).lnk"
Check 'a second one gets another name' { (Find-Item 'one.txt - Shortcut (2)') -and (Test-Path $link) }
Click-Item 'one.txt - Shortcut' -Right
Click-Menu 'Show more options'
Click-Menu 'Create shortcut'
$third = "$folder\one.txt - Shortcut (3).lnk"
Check 'a shortcut to a shortcut leads to the file' { (Get-Target $third) -eq "$folder\one.txt" }
Undo-Last
Check 'it can be undone' { -not (Find-Item 'one.txt - Shortcut (3)') -and -not (Test-Path $third) }
Undo-Last
Check 'as can the second' { -not (Test-Path $second) }
Send-Keys '^y'
Check 'and redone' { (Find-Item 'one.txt - Shortcut (2)') -and (Get-Target $second) -eq "$folder\one.txt" }
Undo-Last
Check 'and undone again' { -not (Test-Path $second) }
Undo-Last
Check 'and the first' { -not (Find-Item 'one.txt - Shortcut') -and -not (Test-Path $link) }

# Where none can be made, Windows offers the desktop.
$locked = "$folder\Locked"
New-Item -ItemType Directory $locked | Out-Null
Set-Content "$locked\in.txt" 'x'
$desktopLink = Join-Path ([Environment]::GetFolderPath('Desktop')) 'in.txt - Shortcut.lnk'
icacls.exe $locked /deny "${env:USERNAME}:(WD)" | Out-Null
try {
    Click-Item 'Locked'
    Send-Keys '{ENTER}'
    Check 'the folder that is locked opens' { Find-Item 'in.txt' }
    Click-Item 'in.txt' -Right
    Click-Menu 'Show more options'
    Click-Menu 'Create shortcut'
    Check 'the desktop is offered where no shortcut can be made' {
        "$([Native]::MessageText('Shortcut'))" -like '*on the desktop instead?'
    }
    Save-Screen '24-shortcut-question'
    Send-Keys '{ENTER}'
    Check 'and Yes puts it there' { (Get-Target $desktopLink) -eq "$locked\in.txt" }
    Undo-Last
    Check 'which can be undone' { -not (Test-Path $desktopLink) }
    Send-Keys '%{LEFT}'
    Check 'back in the folder' { Find-Item 'one.txt' }
} finally {
    icacls.exe $locked /remove:d $env:USERNAME | Out-Null
    Remove-Item $desktopLink -ErrorAction SilentlyContinue
    Remove-Item -Recurse $locked
}
Check 'the locked folder is gone' { -not (Find-Item 'Locked') }

# Paste shortcut.
$x, $y = [Native]::EmptySpace($app.MainWindowHandle)
Click-Item 'one.txt'
Send-Keys '^x'
Check 'the file is cut' { Test-Cut }
Click-At $x $y -Right
Click-Menu 'Show more options'
Click-Menu 'Paste shortcut'
Start-Sleep 1
Check 'Paste shortcut does nothing with what was cut' { -not (Test-Path $link) }
Send-Keys '{ESC}{ESC}'
Click-Item 'one.txt'
Send-Keys '^c'
Click-At $x $y -Right
Click-Menu 'Show more options'
Check 'all the options of empty space start with Paste and Paste shortcut' {
    ((Get-Names)[0..1] -join ', ') -eq 'Paste, Paste shortcut'
}
Save-Screen '24-paste-shortcut'
Click-Menu 'Paste shortcut'
Check 'Paste shortcut makes a shortcut to what was copied' {
    (Find-Item 'one.txt - Shortcut') -and (Get-Target $link) -eq "$folder\one.txt"
}
Undo-Last
Check 'and that can be undone' { -not (Test-Path $link) }

# Dragging.
$inAlpha = "$folder\Alpha\one.txt - Shortcut.lnk"
foreach ($held in @{ Name = 'Alt'; Keys = 0x12 }, @{ Name = 'Ctrl+Shift'; Keys = 0x11, 0x10 }) {
    Drag-Item 'one.txt' 'Alpha' "24-dragging-with-$($held.Name)" -keys $held.Keys
    Check "dragging with $($held.Name) makes a shortcut" {
        (Get-Target $inAlpha) -eq "$folder\one.txt" -and (Test-Path "$folder\one.txt")
    }
    Undo-Last
    Check "and undoing takes it away ($($held.Name))" { -not (Test-Path $inAlpha) }
}
Drag-Item 'one.txt' 'Alpha' '24-dragging-right' -Right
Check 'dragging with the right button asks what to do' {
    ((Get-Names) -join ', ') -eq 'Copy here, Move here, Create shortcuts here, Cancel'
}
Save-Screen '24-right-drag-menu'
Click-Menu 'Cancel'
Check 'Cancel does nothing' { (Test-Path "$folder\one.txt") -and -not (Get-ChildItem "$folder\Alpha\one*") }
Drag-Item 'one.txt' 'Alpha' '24-dragging-right' -Right
Click-Menu 'Create shortcuts here'
Check 'Create shortcuts here makes one' { (Get-Target $inAlpha) -eq "$folder\one.txt" }
Undo-Last
Check 'which can be undone too' { -not (Test-Path $inAlpha) }
Drag-Item 'one.txt' 'Alpha' '24-dragging-right' -Right
Click-Menu 'Copy here'
Check 'Copy here copies' { (Test-Path "$folder\Alpha\one.txt") -and (Test-Path "$folder\one.txt") }
Undo-Last
Check 'the copy is gone' { -not (Test-Path "$folder\Alpha\one.txt") }
Drag-Item 'one.txt' 'Alpha' '24-dragging-right' -Right
Click-Menu 'Move here'
Check 'Move here moves' { (Test-Path "$folder\Alpha\one.txt") -and -not (Test-Path "$folder\one.txt") }
Undo-Last
Check 'and the file comes back' { (Find-Item 'one.txt') -and -not (Test-Path "$folder\Alpha\one.txt") }
$x, $y = [Native]::EmptySpace($app.MainWindowHandle)
Drag-ItemTo 'one.txt' $x $y '24-dragging-right-beside' -Right
Click-Menu 'Create shortcuts here'
Check 'a shortcut can be dropped beside the file' { (Get-Target $link) -eq "$folder\one.txt" }
Undo-Last
Check 'and undone' { -not (Find-Item 'one.txt - Shortcut') -and -not (Test-Path $link) }
# With files on it, there would be a Paste button on the menus of the other parts.
[System.Windows.Forms.Clipboard]::Clear()
