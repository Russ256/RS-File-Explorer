# The settings shared with File Explorer. First changed elsewhere, as Explorer would.
Set-Content "$folder\hidden.txt" 'h'
(Get-Item "$folder\hidden.txt").Attributes = 'Hidden'
Set-Content "$folder\protected.txt" 'p'
(Get-Item "$folder\protected.txt" -Force).Attributes = 'Hidden, System'
foreach ($name in 'plain.unknowntype', 'library.dll', 'page.html', 'pack.zip', '.gitignore', 'README') {
    Set-Content "$folder\$name" 'x'
}
$shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut("$folder\link.lnk")
$shortcut.TargetPath = "$folder\one.txt"
$shortcut.Save()
Set-Content "$folder\squeezed.txt" ('squeezed ' * 5000)
compact.exe /c "$folder\squeezed.txt" | Out-Null
Check 'the new files are listed too' { (Find-Item 'squeezed.txt') -and (Find-Item 'README') }
Check 'hidden files are not' { -not (Find-Item 'hidden.txt') -and -not (Find-Item 'protected.txt') }
Set-Setting 'Hidden' 1
Check 'showing hidden files in Explorer shows them here' {
    (Find-Item 'hidden.txt') -and -not (Find-Item 'protected.txt')
}
Set-Setting 'ShowSuperHidden' 1
Check 'and protected ones' { Find-Item 'protected.txt' }
Set-Setting 'Hidden' 2
Check 'which need both settings' { -not (Find-Item 'hidden.txt') -and -not (Find-Item 'protected.txt') }
foreach ($hide in 0, 1) {
    Set-Setting 'HideFileExt' $hide
    # Asked from a new process, as Windows remembers the setting in each.
    $wanted = powershell -NoProfile -Command "(New-Object -ComObject Shell.Application).NameSpace('$folder').Items() | ForEach-Object { `$_.Name }"
    Check "the names are those Windows gives with HideFileExt $hide" {
        -not (Compare-Object @($wanted) @([Native]::Rows($app.MainWindowHandle).Name))
    }
    Write-Host "      Windows: $(@($wanted | Sort-Object) -join ', ')"
    Write-Host "      app:     $(@([Native]::Rows($app.MainWindowHandle).Name | Sort-Object) -join ', ')"
}
Save-Screen '17-extensions-hidden'
Click-Item 'one'
Send-Keys '{F2}'
Wait-Naming
Send-Keys 'uno{ENTER}'
Check 'a rename keeps the hidden extension' {
    (Test-Path "$folder\uno.txt") -and -not (Test-Path "$folder\uno") -and (Find-Item 'uno')
}
Undo-Last
Check 'undo that rename too' { (Test-Path "$folder\one.txt") -and (Find-Item 'one') }
Set-Setting 'ShowStatusBar' 0
Check 'the status bar can be hidden' { -not [Native]::HasStatusBar($app.MainWindowHandle) }
Set-Setting 'FullPath' 1 'CabinetState'
Check 'the title can have the full path' {
    $app.Refresh()
    $app.MainWindowTitle -eq "$folder - RS File Explorer"
}
Set-Setting 'UseCompactMode' 1
Start-Sleep -Milliseconds 500
Save-Screen '17-compact-no-status-bar'

# Then changed here, with File Explorer open at the same folder.
Start-Process explorer.exe $folder
# Only read inside Check, which tries again if Explorer changes its window meanwhile: that is an error.
Check 'File Explorer opens' { ($script:shown = @(Get-ExplorerNames)) -contains 'one' }
Write-Host "      $($script:shown -join ', ')"
Focus-App
Pick-Options -shot '17-options' @(
    'Hide extensions for known file types', 'Show hidden files, folders, and drives',
    'Show status bar', 'Decrease space between items (compact view)',
    'Show encrypted or compressed NTFS files in color', 'Always show icons, never thumbnails')
Check 'Options changes the settings Explorer has' {
    (Get-Setting 'HideFileExt') -eq 0 -and (Get-Setting 'Hidden') -eq 1 -and
        (Get-Setting 'ShowStatusBar') -eq 1 -and (Get-Setting 'UseCompactMode') -eq 0 -and
        (Get-Setting 'ShowEncryptCompressedColor') -eq 1 -and (Get-Setting 'IconsOnly') -eq 1
}
Check 'and leaves the others as they are' {
    (Get-Setting 'ShowSuperHidden') -eq 1 -and (Get-Setting 'FullPath' 'CabinetState') -eq 1 -and
        $null -eq (Get-Setting 'HideDrivesWithNoMedia')
}
Check 'the app follows them' {
    (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') -and [Native]::HasStatusBar($app.MainWindowHandle)
}
Save-Screen '17-shared-settings'
Check 'and so does the open File Explorer window' {
    $script:shown = @(Get-ExplorerNames)
    $script:shown -contains 'one.txt' -and $script:shown -contains 'hidden.txt'
}
Write-Host "      $($script:shown -join ', ')"
$shell = New-Object -ComObject Shell.Application
$shell.Windows() | ForEach-Object { $_.Left = 0; $_.Top = 0; $_.Width = 900; $_.Height = 700 }
Start-Sleep 1
[Native]::SetForegroundWindow([IntPtr]@($shell.Windows())[0].HWND) | Out-Null
Start-Sleep 1
Save-Screen '17-explorer-with-them'
$shell.Windows() | ForEach-Object { $_.Quit() }
Focus-App
Send-Keys '^+2'
Wait-Quiet 250
Check 'photos have icons when thumbnails are turned off' { (Find-Item 'picture.png') -and -not (Test-Thumbnail) }
Save-Screen '17-icons-only'
Set-Setting 'IconsOnly' 0
Check 'and thumbnails again when they are turned on' { Test-Thumbnail }
Save-Screen '17-thumbnails-again'
Send-Keys '^+7'
Wait-Quiet 250
Save-Screen '17-colors-in-tiles'
Send-Keys '^+6'
# An option of the app's own.
Pick-Options @('Show the Quick access panel')
Check 'the app keeps its own options to itself' { (Get-ItemProperty $own).QuickAccess -eq 0 }
Pick-Options @('Show the Quick access panel')
Check 'and they can be turned on again' { (Get-ItemProperty $own).QuickAccess -eq 1 }

# Apply, which leaves the dialog open.
Open-Options 'View'
Check 'Apply is greyed at first' { [Native]::OptionButton('&Apply')[2] -eq 0 }
Click-Options 'Show status bar'
Check 'a change makes it available' { [Native]::OptionButton('&Apply')[2] -eq 1 }
Click-Options 'Show status bar'
Check 'and undoing the change greys it again' { [Native]::OptionButton('&Apply')[2] -eq 0 }
Click-Options 'Show status bar'
Click-OptionButton '&Apply'
Check 'Apply applies the change with the dialog open' {
    -not [Native]::HasStatusBar($app.MainWindowHandle) -and (Get-Setting 'ShowStatusBar') -eq 0 -and
        [Native]::OptionButton('&Apply')[2] -eq 0
}
Save-Screen '17-applied'
Click-Options 'Hide extensions for known file types'
Send-Keys '{ESC}'
Check 'Cancel leaves what was applied, and drops the rest' {
    $null -eq [Native]::OptionButton('&Apply') -and (Get-Setting 'ShowStatusBar') -eq 0 -and
        (Get-Setting 'HideFileExt') -eq 0 -and (Find-Item 'one.txt')
}

# Keeping the settings separate from File Explorer's.
$share = 'Share these settings with File Explorer'
Set-Setting 'ShowStatusBar' 1
Check 'the settings are shared at first' { [Native]::HasStatusBar($app.MainWindowHandle) }
Pick-Options @($share, 'Show status bar') '17-separate'
Check 'separate settings change only the app' {
    (Get-ItemProperty $own).ShareWithExplorer -eq 0 -and (Get-ItemProperty $own).ShowStatusBar -eq 0 -and
        (Get-Setting 'ShowStatusBar') -eq 1 -and -not [Native]::HasStatusBar($app.MainWindowHandle)
}
Check 'and the others start as they were' { (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') }
Set-Setting 'HideFileExt' 1
Set-Setting 'Hidden' 2
Set-Setting 'IconsOnly' 1
Start-Sleep -Milliseconds 1500
Check 'a change in Explorer leaves the app alone' { (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') }
Send-Keys '^+2'
Send-Keys '{F5}'
Check 'the app has thumbnails though Explorer has icons only' { Test-Thumbnail }
Save-Screen '17-separate-thumbnails'
Pick-Options @('Always show icons, never thumbnails')
Wait-Quiet 250
Check 'the app can have icons only too' { (Find-Item 'picture.png') -and -not (Test-Thumbnail) }
Pick-Options @('Always show icons, never thumbnails')
Check 'and thumbnails again, without changing Explorer' {
    (Test-Thumbnail) -and (Get-Setting 'IconsOnly') -eq 1
}
Send-Keys '^+6'
Open-Options 'View'
Click-Options $share
Wait-Quiet 250
Save-Screen '17-shared-again'
Send-Keys '{ENTER}'
Check 'sharing again uses what Explorer has' {
    (Find-Item 'one') -and -not (Find-Item 'hidden.txt') -and -not (Find-Item 'hidden') -and
        [Native]::HasStatusBar($app.MainWindowHandle)
}
Check 'and changes nothing there' {
    (Get-Setting 'HideFileExt') -eq 1 -and (Get-Setting 'Hidden') -eq 2 -and
        (Get-Setting 'IconsOnly') -eq 1 -and (Get-Setting 'ShowStatusBar') -eq 1
}
Pick-Options @($share)
Check "the app's own settings come back" {
    (Find-Item 'one.txt') -and (Find-Item 'hidden.txt') -and -not [Native]::HasStatusBar($app.MainWindowHandle)
}
Pick-Options @($share, 'Hide extensions for known file types')
Check 'a setting changed along with sharing changes in Explorer' {
    (Get-Setting 'HideFileExt') -eq 0 -and (Get-Setting 'Hidden') -eq 2 -and (Find-Item 'one.txt')
}
Set-Setting 'Hidden' 1
Set-Setting 'IconsOnly' 0
Check 'and Explorer changes the app again' { Find-Item 'hidden.txt' }

# The sizes of pictures when the screen is scaled. Explorer's extra large ones stay the same.
New-Item -ItemType Directory "$folder\Scaled" | Out-Null
Copy-Item "$folder\picture.png" "$folder\Scaled"
Send-Keys '^l'
Send-Keys "$folder\Scaled{ENTER}"
Check 'a folder with only a picture opens' { (Find-Item 'picture.png') -and -not (Find-Item 'one.txt') }
$awareness = [Native]::SetThreadDpiAwarenessContext([IntPtr](-4))
try {
    Send-Keys '^+1'
    Check 'extra large icons are 256 pixels' { ($script:wide = Get-PictureWidth) -eq 256 }
    Write-Host "      $script:wide"
    Check 'the toolbars show their icons' { Test-ButtonIcons 1 }
    Write-Host "      $script:icons"
    [Native]::ChangeTheme($app.MainWindowHandle)
    Check 'the toolbars keep their icons when the theme changes' { Test-ButtonIcons 1 }
    Write-Host "      $script:icons"
    Check 'the screen can be scaled to 125%' { [Native]::ScaleScreen(1) }
    Send-Keys '^+2'
    Check 'large icons grow with the scaling' { ($script:wide = Get-PictureWidth) -eq 120 }
    Write-Host "      $script:wide"
    Send-Keys '^+1'
    Check 'extra large icons stay as big as in File Explorer' { ($script:wide = Get-PictureWidth) -eq 256 }
    Write-Host "      $script:wide"
    Save-Screen '17-extra-large-scaled'
    Check 'the toolbars show their icons when the screen is scaled' { Test-ButtonIcons 1.25 }
    Write-Host "      $script:icons"
    Click-Button 'See more'
    Check 'a greyed-out item has a grey icon when the screen is scaled' { Test-GreyIcon 'Select none' }
    Write-Host "      $script:grey"
    Save-Screen '18-grey-icons-scaled'
    $item = Find-MenuItem 'Select none'
    [Native]::SetCursorPos($item.Left + $item.Width / 2, $item.Top + $item.Height / 2) | Out-Null
    Wait-Quiet
    Save-Screen '18-grey-icon-pointed-at'
    Send-Keys '{ESC}'
    [Native]::ScaleScreen(0) | Out-Null
    Check 'the toolbars show their icons without the scaling again' { Test-ButtonIcons 1 }
    Write-Host "      $script:icons"
} finally {
    [Native]::ScaleScreen(0) | Out-Null
    [Native]::SetThreadDpiAwarenessContext($awareness) | Out-Null
}
Send-Keys '^+2'
Check 'large icons are smaller again without the scaling' { (Get-PictureWidth) -eq 96 }
Send-Keys '^+6'
Send-Keys '%{UP}'
Check 'the test folder is shown again' { Find-Item 'one.txt' }
Remove-Item -Recurse "$folder\Scaled"
