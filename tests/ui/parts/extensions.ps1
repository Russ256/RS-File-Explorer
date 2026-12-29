# The items of other programs on the right-click menu, and Show more options. An app package is
# installed for the first, and commands are put in the registry for the second.
$package = Join-Path ([System.IO.Path]::GetTempPath()) 'rsfe-extension'
$ran = "$package\ran.txt"
$classes = 'HKCU\Software\Classes'
$oldCommands = "$classes\*\shell\RsfeTest", "$classes\Directory\Background\shell\RsfeTest"
$holdCommand = "$classes\*\shell\RsfeHold"
$holder = '{5B0E6C1B-6F0D-4B0A-9C55-0D6B3C1D7E21}'
$holderClass = "HKLM\Software\Classes\CLSID\$holder"
$developer = 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock'
function Get-Picked { Get-Content -Raw "$package\picked.txt" -ErrorAction SilentlyContinue }
function Get-Ran { "$(Get-Content -Raw $ran -ErrorAction SilentlyContinue)".Trim() }
# The menu with all the options is of another process, and has none of the app's own items.
function Wait-OldMenu {
    Check 'Show more options opens' { (Find-MenuItem 'Old test command') -and -not (Get-MenuButtons) }
    Write-Host "      $([Native]::MenuItems().Name -join ', ')"
}
function Test-Closed { -not [Native]::MenuItems() }
# The ids of the processes the app has started for such menus that are still running.
function Get-StartedIds {
    Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id)" |
        Where-Object CommandLine -like '*--more-options*' | ForEach-Object ProcessId
}
function Get-Started { @(Get-StartedIds).Count }
try {
    # The package's own folder only has the manifest.
    New-Item -ItemType Directory -Force "$package\manifest" | Out-Null
    Copy-Item "$PSScriptRoot\..\extension\AppxManifest.xml" "$package\manifest"
    $logo = New-Object System.Drawing.Bitmap 150, 150
    $canvas = [System.Drawing.Graphics]::FromImage($logo)
    $canvas.Clear([System.Drawing.Color]::SeaGreen)
    $canvas.Dispose()
    $logo.Save("$package\logo.png")
    Add-Type -Path "$PSScriptRoot\..\extension\Extension.cs" -ReferencedAssemblies System.Windows.Forms `
        -OutputAssembly "$package\Extension.exe" -OutputType WindowsApplication
    # Lets a package be installed that isn't signed.
    reg.exe add $developer /v AllowDevelopmentWithoutDevLicense /t REG_DWORD /d 1 /f | Out-Null
    Copy-Item "$package\logo.png" "$package\manifest"
    Add-AppxPackage -Register "$package\manifest\AppxManifest.xml" -ExternalLocation $package
    foreach ($key in $oldCommands) {
        $what = if ($key -like '*Background*') { '%V' } else { '%1' }
        reg.exe add $key /ve /d 'Old test command' /f | Out-Null
        reg.exe add "$key\command" /ve /d "cmd.exe /c echo $what> `"$ran`"" /f | Out-Null
    }
    # One that never lets go of its process.
    Add-Type -Path "$PSScriptRoot\..\extension\Holder.cs" -OutputAssembly "$package\Holder.dll" -OutputType Library
    reg.exe add $holdCommand /ve /d 'Hold test command' /f | Out-Null
    reg.exe add "$holdCommand\command" /v DelegateExecute /d $holder /f | Out-Null
    $server = "$holderClass\InprocServer32"
    reg.exe add $server /ve /d mscoree.dll /f | Out-Null
    foreach ($value in @{
        ThreadingModel = 'Both'; Class = 'Holder'; RuntimeVersion = 'v4.0.30319'
        Assembly = 'Holder, Version=0.0.0.0, Culture=neutral, PublicKeyToken=null'
        CodeBase = ([Uri] "$package\Holder.dll").AbsoluteUri
    }.GetEnumerator()) { reg.exe add $server /v $value.Key /d $value.Value /f | Out-Null }

    # On the menu itself.
    Click-Item 'one.txt' -Right
    Check 'the command of an app is on the menu' { Find-MenuItem 'Test command' }
    Check 'the older kind is not' { -not (Find-MenuItem 'Old test command') }
    Check 'Show more options is last, but for the buttons' {
        $names = @([Native]::MenuItems().Name | Where-Object { $_ -and $_[0] -ne [char] 0xA0 })
        $names[-1] -eq 'Show more options'
    }
    Check 'which has no shortcut beside it, unlike Properties' {
        $texts = [Native]::MenuTexts()
        ($texts -contains 'Sho&w more options') -and ($texts -contains "P&roperties`tAlt+Enter")
    }
    Check-MenuSpacing 'a file with an extension'
    Click-Menu 'Test command'
    Check 'the command is run for the file' { (Get-Picked) -eq "Test command: $folder\one.txt" }
    Click-Item 'picture.png' -Right
    Check 'a command that hides itself for a file is not there' {
        (Find-MenuItem 'Show more options') -and -not (Find-MenuItem 'Test command')
    }
    Send-Keys '{ESC}'
    Click-Item 'events.log' -Right
    Click-Menu 'Test Extension'
    Check 'and leaves the others on their submenu, also if there is one' {
        (Find-MenuItem 'Test command') -and -not (Find-MenuItem 'Test submenu')
    }
    Send-Keys '{ESC}{ESC}'
    Click-Item 'Alpha' -Right
    Check "the order is Explorer's, with the programs by their names" {
        # The buttons are one item, whose name starts with a no-break space.
        $names = @([Native]::MenuItems().Name | Where-Object { $_ -and $_ -notmatch '^(\u00A0|Undo)' })
        ($names -join ', ') -eq ('Open, Open in new tab, Open in new window, Pin to Quick access, Compress to..., Copy as path, ' +
            'Properties, Open in Terminal, Test Extension, Show more options')
    }
    Write-Host "      $([Native]::MenuItems().Name -join ', ')"
    Save-Screen '17-menu-order'
    Check 'Open in Terminal has the icon of the program, not an outline' {
        $item = Find-MenuItem 'Open in Terminal'
        $picture = New-Object System.Drawing.Bitmap 16, 16
        $canvas = [System.Drawing.Graphics]::FromImage($picture)
        $canvas.CopyFromScreen($item.Left + 8, $item.Top + $item.Height / 2 - 8, 0, 0, $picture.Size)
        $dark = 0
        foreach ($at in 0..255) {
            if ($picture.GetPixel($at % 16, [Math]::Floor($at / 16)).GetBrightness() -lt 0.6) { $dark++ }
        }
        $script:darkPart = $dark
        $dark -gt 110
    }
    Write-Host "      $($script:darkPart) of 256 dots are dark"
    Click-Menu 'Test Extension'
    Check 'several commands are on a submenu with the name of the app' { Find-MenuItem 'Test submenu' }
    Click-Menu 'Test submenu'
    Check 'which can have submenus' { Find-MenuItem 'Second' }
    Save-Screen '17-extension-submenus'
    Click-Menu 'Second'
    Check 'a command on a submenu is run for the folder' { (Get-Picked) -eq "Second: $folder\Alpha" }
    $x, $y = [Native]::EmptySpace($app.MainWindowHandle)
    Click-At $x $y -Right
    Click-Menu 'Test command'
    Check 'a command is run for the folder being shown' { (Get-Picked) -eq "Test command: $folder" }

    # Show more options. It is got ready as soon as the app's own menu opens, as that takes long.
    Check 'no process for it is left from the menus before' { (Get-Started) -eq 0 }
    Click-Item 'one.txt' -Right
    Check 'opening the menu starts getting all the options ready' { (Get-Started) -eq 1 }
    Send-Keys '{ESC}'
    Check 'which stops if they are not asked for' { (Get-Started) -eq 0 }
    Click-Item 'one.txt' -Right
    Check 'it starts again with the next menu' { (Get-Started) -eq 1 }
    $ready = Get-StartedIds
    # Nothing shows when it is done.
    Start-Sleep -Seconds 3
    # Click-Menu would wait for the app after the click, which takes longer than the menu.
    $item = Find-MenuItem 'Show more options'
    [Native]::SetCursorPos($item.Left + $item.Width / 2, $item.Top + $item.Height / 2) | Out-Null
    Start-Sleep -Milliseconds 300
    $time = [System.Diagnostics.Stopwatch]::StartNew()
    [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    while (-not (Find-MenuItem 'Old test command') -and $time.ElapsedMilliseconds -lt 8000) {
        Start-Sleep -Milliseconds 10
    }
    $time.Stop()
    Write-Host "      opened $($time.ElapsedMilliseconds) ms after the click"
    Check 'it then opens in under half a second' { $time.ElapsedMilliseconds -lt 500 }
    Wait-Quiet
    Check 'the menu that was got ready is the one that opens' { (Get-StartedIds) -eq $ready }
    Wait-OldMenu
    Save-Screen '17-more-options-file'
    Click-Menu 'Old test command'
    Check 'an older command is run for the file' { (Get-Ran) -eq "$folder\one.txt" }
    # The end of this part checks that its process ends all the same.
    Click-Item 'one.txt' -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    Click-Menu 'Hold test command'
    Check 'a command that never lets go of its process is run' {
        (Get-Content -Raw "$package\held.txt" -ErrorAction SilentlyContinue) -eq 'held'
    }
    Check 'the app is in front again' { [Native]::GetForegroundWindow() -eq $app.MainWindowHandle }
    Click-Item 'one.txt' -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    # Windows gives the app the key if it doesn't let the menu's process be in front.
    [Native]::PostKey($app.MainWindowHandle, 0x1B)
    Check 'Escape closes the menu also if the app gets the key' { -not (Get-Names) }
    Check 'and the app goes on' { Find-Item 'one.txt' }
    Click-Item 'one.txt' -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    Click-Menu 'Rename'
    Wait-Naming
    Send-Keys 'renamed{ENTER}'
    Check 'Rename there names it in the app' { (Find-Item 'renamed.txt') -and (Test-Path "$folder\renamed.txt") }
    Undo-Last
    Check 'and can be undone' { Find-Item 'one.txt' }
    Click-Item 'Alpha' -Right
    Check 'the letters are not shown after a right-click' {
        (Find-MenuItem 'Show more options') -and -not [Native]::HasBadges()
    }
    Send-Keys '{ESC}'
    # Whether an item, or a button, has a badge with its letter where Explorer has it.
    function Test-Badge([string] $name) {
        $button = Get-MenuButtons | Where-Object Name -eq $name
        if ($button) { return [Native]::BadgeAt($button.Left + $button.Width / 2, $button.Top - 8) }
        $item = Find-MenuItem $name
        [Native]::BadgeAt($item.Left + $item.Width + 5, $item.Top + $item.Height / 2)
    }
    Send-Keys '+{F10}'
    Check 'Shift+F10 opens the same menu, not all the options' {
        (Find-MenuItem 'Show more options') -and [Native]::HasBadges()
    }
    Save-Screen '17-shift-f10'
    foreach ($name in 'Open', 'Open in new tab', 'Open in new window', 'Copy as path', 'Properties', 'Open in Terminal', 'Show more options') {
        Check "$name has its letter beside it" { Test-Badge $name }
    }
    Check 'Compress to... has none, as in Explorer' { -not (Test-Badge 'Compress to...') }
    Check 'the keyboard is on Cut, and screen readers are told' { Find-MenuItem 'Cut' }
    Send-Keys '{RIGHT}'
    Check 'the letters go away with the arrow keys' { -not [Native]::HasBadges() }
    Check 'which move along the buttons' { Find-MenuItem 'Copy' }
    Send-Keys '{ESC}'
    [System.Windows.Forms.Clipboard]::Clear()
    Send-Keys '+{F10}'
    Send-Keys 't'
    Check 'a letter that two items have leaves only their numbers' {
        (Test-Badge 'Open in Terminal') -and -not (Test-Badge 'Properties')
    }
    Save-Screen '17-shift-f10-letter'
    Send-Keys '1'
    Check 'and the number picks one' { (Test-Cut) -and -not [Native]::MenuItems() }
    Check 'the letters are gone with the menu' { -not [Native]::HasBadges() }
    Send-Keys '{ESC}'
    [System.Windows.Forms.Clipboard]::Clear()
    Send-Keys '+{F10}'
    Send-Keys 'a'
    Check 'a letter picks an item' { [System.Windows.Forms.Clipboard]::GetText() -like '*\Alpha*' }
    [System.Windows.Forms.Clipboard]::Clear()
    Click-Item 'one.txt'
    Send-Keys '+{F10}'
    Save-Screen '17-shift-f10-file'
    Send-Keys 'h'
    Check 'a letter opens a submenu' { [Native]::MenuItems().Name -contains 'Choose another app' }
    Check 'without the letters of the menu before it' { -not [Native]::HasBadges() }
    Save-Screen '17-shift-f10-submenu'
    Send-Keys '{ESC}'
    Send-Keys '{ESC}'
    Click-At $x $y
    Send-Keys '+{F10}'
    Check 'empty space has the letters too, without buttons' { Test-Badge 'New' }
    Save-Screen '17-shift-f10-background'
    Send-Keys '{ESC}'
    Send-Keys '+{F10}'
    Send-Keys 'w2'
    Wait-OldMenu
    Send-Keys '{ESC}'
    [Native]::keybd_event(0x10, 0, 0, [UIntPtr]::Zero)
    try { Click-Item 'Alpha' -Right } finally { [Native]::keybd_event(0x10, 0, 2, [UIntPtr]::Zero) }
    Check 'Shift with a right-click on an item that is not selected opens all its options' {
        (Find-MenuItem 'Open') -and (Find-MenuItem 'Delete') -and -not (Get-MenuButtons)
    }
    Check 'with those of app packages' {
        (Find-MenuItem 'Test command') -and (Find-MenuItem 'Test submenu') -and (Find-MenuItem 'Open in Terminal')
    }
    Check 'and Open in new window, after Open' {
        $names = @([Native]::MenuItems().Name)
        $names[[array]::IndexOf($names, 'Open') + 1] -eq 'Open in new window'
    }
    $class = 'Registry::HKEY_CLASSES_ROOT\CLSID\{09A47860-11B0-4DA5-AFA5-26D86198A780}'
    if (Test-Path "$class\InprocServer32") {
        Check 'and Scan with Microsoft Defender' { Find-MenuItem 'Scan with Microsoft Defender...' }
    }
    Save-Screen '17-more-options-folder'
    # While that is open, a right-click on something else is for that. The menu covers all of it but
    # its icon.
    $row = Find-Item 'one.txt'
    Click-At ($row.Left + 12) ($row.Top + $row.Height / 2) -Right
    Check 'a right-click on another item closes it and opens the menu of that one' {
        (Find-MenuItem 'Open with') -and (Find-MenuItem 'Show more options')
    }
    Send-Keys '{ESC}'
    Click-Item 'Alpha' -Right
    Click-Menu 'Show more options'
    Wait-For { (Find-MenuItem 'Open') -and -not (Find-MenuItem 'Show more options') } | Out-Null
    Click-Menu 'Open'
    Check 'Open there opens a folder in the window' { $app.Refresh(); $app.MainWindowTitle -like 'Alpha - *' }
    Send-Keys '%{LEFT}'
    Check 'back in the folder' { Find-Item 'one.txt' }
    # On the page of a computer, as on that of Network.
    Send-Keys '^l'
    Send-Keys '\\localhost{ENTER}'
    Check 'a computer opens for its menu' { [Native]::Title($app.MainWindowHandle) -like 'localhost -*' }
    Click-At $x $y -Right
    Check 'the empty space there has the commands of apps' { Find-MenuItem 'Test command' }
    Save-Screen '17-computer-background'
    Send-Keys '{ESC}'
    Send-Keys '%{LEFT}'
    Check 'back in the folder again' { Find-Item 'one.txt' }
    Click-At $x $y -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    Save-Screen '17-more-options-background'
    Click-Menu 'Old test command'
    Check 'an older command is run for the folder being shown' { (Get-Ran) -eq $folder }
    Click-At $x $y -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    Click-Menu 'New'
    Click-Menu 'Folder'
    Wait-Naming
    Send-Keys 'Made there{ENTER}'
    Check 'New there lets it be named' { (Find-Item 'Made there') -and (Test-Path "$folder\Made there") }
    Undo-Last
    Wait-For { Find-Item 'New folder' } | Out-Null
    Undo-Last
    Check 'and New can be undone' { -not (Find-Item 'New folder') -and -not (Test-Path "$folder\New folder") }
    Click-Item 'one.txt' -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    Send-Keys '{ESC}'
    Check 'Escape closes it' { Test-Closed }
    Click-Item 'one.txt' -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    # Above the menu, which covers the items under one.txt.
    Click-Item 'Alpha'
    Check 'a click elsewhere closes it' { Test-Closed }
    Click-Item 'two.txt' -Right
    Click-Menu 'Show more options'
    Wait-OldMenu
    Click-Menu 'Properties'
    Check 'Properties there opens' {
        $root = [System.Windows.Automation.AutomationElement]::RootElement
        $named = New-Object System.Windows.Automation.PropertyCondition(
            [System.Windows.Automation.AutomationElement]::NameProperty, 'two.txt Properties')
        $script:dialog = $root.FindFirst('Children', $named)
        if (-not $script:dialog) { $script:dialog = $root.FindFirst('Descendants', $named) }
        $script:dialog
    }
    Save-Screen '17-more-options-properties'
    Send-Keys '{ESC}'
    Focus-App
    Click-Item 'one.txt'
    Check 'and the app can be used after it' { Find-Item 'one.txt' }

    # A Quick access link, whose folder the app itself doesn't cut, copy or delete.
    $linked = "$folder\Linked"
    New-Item -ItemType Directory $linked | Out-Null
    Click-Item 'Linked' -Right
    Click-Menu 'Pin to Quick access'
    Check 'the folder has a link' {
        $names = @([Native]::TreeRows($app.MainWindowHandle).Name)
        $place = [array]::IndexOf($names, 'Linked')
        $place -ge 0 -and $place -lt [array]::IndexOf($names, 'This PC')
    }
    Click-InTree 'Linked' -Right
    Check 'a link can be copied and packed, and has New' {
        $names = Get-Names
        $names -contains 'Compress to...' -and $names -contains 'New' -and
            (@((Get-MenuButtons).Name) -join ', ') -eq 'Copy'
    }
    Click-Menu 'New'
    Click-Menu 'Folder'
    Wait-Naming
    Send-Keys 'In link{ENTER}'
    Check 'New there makes a folder in the folder of the link' {
        (Test-Path "$linked\In link") -and (Find-Item 'In link')
    }
    Send-Keys '%{LEFT}'
    Check 'back from the link' { Find-Item 'one.txt' }
    # Not named $what, which Check has one of too.
    foreach ($command in 'Copy', 'Cut') {
        [System.Windows.Forms.Clipboard]::Clear()
        Click-InTree 'Linked' -Right
        Click-Menu 'Show more options'
        Click-Menu $command
        Check "$command there is of the folder of a link" {
            [System.Windows.Forms.Clipboard]::GetFileDropList() -contains $linked -and
                (Test-Cut) -eq ($command -eq 'Cut')
        }
    }
    [System.Windows.Forms.Clipboard]::Clear()
    Click-InTree 'Linked' -Right
    Click-Menu 'Show more options'
    Click-Menu 'Delete'
    Confirm-Delete { -not (Test-Path $linked) } '17-delete-link-question'
    Check 'Delete there deletes the folder of a link' { -not (Test-Path $linked) }
    Focus-App
    # The link can only be taken away while there is a folder.
    New-Item -ItemType Directory -Force $linked | Out-Null
    Click-Item 'Linked' -Right
    if (Find-MenuItem 'Unpin from Quick access') { Click-Menu 'Unpin from Quick access' } else { Send-Keys '{ESC}' }
    Remove-Item $linked
    Check 'the folder with a link is gone' { -not (Find-Item 'Linked') }

    # The one that is held on to stays for a minute.
    if (-not (Wait-For { (Get-Started) -eq 0 } 75)) { Write-Host "      $(Get-Started) left" }
    Check 'the processes that showed the menus have ended' { (Get-Started) -eq 0 }
} finally {
    Get-AppxPackage RsfeTestExtension | Remove-AppxPackage
    Get-Process Extension -ErrorAction SilentlyContinue | Stop-Process -Force
    foreach ($key in $oldCommands + $holdCommand + $holderClass) { reg.exe delete $key /f | Out-Null }
    reg.exe delete $developer /v AllowDevelopmentWithoutDevLicense /f | Out-Null
    Remove-Item -Recurse -Force $package -ErrorAction SilentlyContinue
}
