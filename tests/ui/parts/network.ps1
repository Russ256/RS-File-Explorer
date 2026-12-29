# Network: the bar that says it is turned off, and the computers and shared folders in it. The only
# computer that can be found here is this one.
$sharedName = "rsfe$PID"
# Another window's processes, by what they are for.
function Get-Left([int] $id) {
    @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $id" | Where-Object Name -eq "$($app.ProcessName).exe")
}
# The computers that Windows says are pinned.
function Get-PinnedComputers {
    $items = (New-Object -ComObject Shell.Application).Namespace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items()
    @($items | ForEach-Object Path | Where-Object { $_ -match '^\\\\[^\\]+$' })
}
# Whether a computer is among the links above This PC.
function Test-ComputerLink([string] $name) {
    $names = @([Native]::TreeRows($app.MainWindowHandle).Name)
    $place = [array]::FindIndex($names, [Predicate[object]] { param($n) $n -like "$name*" })
    $place -ge 0 -and $place -lt [array]::IndexOf($names, 'This PC')
}
$sharedPrinter = "printer$PID"
$computer = $env:COMPUTERNAME
$mapped = "$sharedName (\\$computer) (Y:)"
$firewall = New-Object -ComObject HNetCfg.FwPolicy2
# Network discovery, and file and printer sharing.
$rules = '@FirewallAPI.dll,-32752', '@FirewallAPI.dll,-28502'
$profiles = 1, 2, 4
$rulesBefore = foreach ($rule in $rules) {
    foreach ($kind in $profiles) { , @($kind, $rule, $firewall.IsRuleGroupEnabled($kind, $rule)) }
}
$discovery = 'fdphost', 'fdrespub', 'ssdpsrv', 'upnphost'
$servicesBefore = Get-CimInstance Win32_Service | Where-Object Name -in $discovery

function Get-Notice { [Native]::Notice($app.MainWindowHandle) | Where-Object Name -ne 'Close' | Select-Object -First 1 }
function Click-Notice([string] $name) {
    $part = [Native]::Notice($app.MainWindowHandle) | Where-Object Name -like $name | Select-Object -First 1
    if (-not $part) { throw "There is no $name on the bar" }
    Click-At ($part.Left + $part.Width / 2) ($part.Top + $part.Height / 2)
}
function Test-Title([string] $like) { [Native]::Title($app.MainWindowHandle) -like $like }

# Opens the properties of what is selected from See more.
function Test-MoreProperties([string] $name) {
    Click-Button 'See more'
    Click-Menu 'Properties'
    Check "See more opens the properties of $name" {
        $front = [Native]::GetForegroundWindow()
        $front -ne $app.MainWindowHandle -and [Native]::Title($front) -like "$name*Properties"
    }
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    Focus-App
    Check 'and the keys are for the list again after that' { [Native]::Keyboard($app.MainWindowHandle) -like 'focus: SysListView32*' }
}

# Windows sometimes misses that the computer is there, until it says so again.
function Wait-Computer {
    foreach ($attempt in 1..4) {
        if (Wait-For { Find-Item $computer } 30) { break }
        Restart-Service fdrespub -Force
    }
}

# Drags something from Network to a folder and to the desktop, which both get a shortcut.
function Test-DragLinks([string] $name, [string] $link, [switch] $CanCopy) {
    $onDesktop = Join-Path ([Environment]::GetFolderPath('Desktop')) $link
    Drag-Item $name (Split-Path $folder -Leaf) "34-dragging-$($name -replace '\W+', '-')" -InTree
    Check "$name dropped on a folder makes a shortcut" { Test-Path -LiteralPath "$folder\$link" }
    Undo-Last
    Check 'which can be undone' { -not (Test-Path -LiteralPath "$folder\$link") }
    if (-not $CanCopy) {
        Drag-Item $name (Split-Path $folder -Leaf) '34-dragging-with-ctrl' -InTree -keys 0x11
        Check "but $name can't be copied" { -not (Test-Path -LiteralPath "$folder\$link") }
    }
    # Some test machines start with a message of Windows about the paging file, which can't be
    # minimized, and then the window doesn't come back.
    [Native]::CloseBox('System Properties')
    Wait-For { -not [Native]::MessageText('System Properties') } 3 | Out-Null
    # The desktop, under the window.
    (New-Object -ComObject Shell.Application).MinimizeAll()
    # Windows minimizes it some time after it was told, now and then after seconds.
    $script:restored = $null
    Wait-For {
        if ([Native]::Restore($app.MainWindowHandle)) { $script:restored = [System.Diagnostics.Stopwatch]::StartNew() }
        $script:restored -and $script:restored.ElapsedMilliseconds -gt 500
    } 20 | Out-Null
    Focus-App
    $height = [Native]::SetHeight($app.MainWindowHandle, 420)
    Wait-Quiet
    Drag-ItemTo $name 860 640 '34-dragging-to-desktop'
    Check "$name dropped on the desktop makes a shortcut there" { Test-Path -LiteralPath $onDesktop }
    Remove-Item -LiteralPath $onDesktop -ErrorAction SilentlyContinue
    [Native]::SetHeight($app.MainWindowHandle, $height) | Out-Null
    Focus-App
}

# The buttons of Windows' question about public networks.
function Find-Answer([string] $name) {
    $front = [Native]::GetForegroundWindow()
    if ($front -ne 0 -and $front -ne $app.MainWindowHandle) {
        $box = [System.Windows.Automation.AutomationElement]::FromHandle($front)
        $box.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition) |
            Where-Object { $_.Current.Name -like $name -and $_.Current.BoundingRectangle.Width -gt 0 } |
            Select-Object -First 1
    }
}

# Whether the menu that is open is Windows' own, which has no icons for these items.
function Test-OldMenu {
    $with, $without = [Native]::MenuIcons()
    $with -eq 0 -and $without -gt 0
}

Add-Type -Path "$PSScriptRoot\..\PretendDevices.cs"
$ownAddress = (Get-NetIPConfiguration | Where-Object IPv4DefaultGateway | Select-Object -First 1).IPv4Address.IPAddress
$pretend = [PretendDevices]::new($ownAddress)
$pretend.Add('Pretend router', 'InternetGatewayDevice:1', 'NetworkInfrastructure.Router')
$pretend.Add('Pretend player', 'MediaServer:1', 'MediaDevices')

try {
    # The part before may have left it on.
    Set-Setting 'FullPath' 0 'CabinetState'
    foreach ($rule in $rules) { foreach ($kind in $profiles) { $firewall.EnableRuleGroup($kind, $rule, $false) } }
    net share "$sharedName=$folder" /grant:"$(whoami),full" /remark:'Made by the test' | Out-Null

    # With it turned off.
    Check 'Network is in the navigation pane' { Find-InTree 'Network' }
    Check 'the bar is only there in Network' { -not (Get-Notice) }
    Click-InTree 'Network'
    Check 'Network opens' { Test-Title 'Network -*' }
    $networkIcon = Get-AddressIcon
    Check 'a bar says that network discovery is turned off' {
        (Get-Notice).Name -like 'Network discovery and file sharing are turned off.*Click to change*'
    }
    Save-Screen '32-network-off'
    Check 'nothing is found' { "$([Native]::Status($app.MainWindowHandle))" -match '^\s*0 items' }
    Click-InTree 'Network' -Right
    # It is open if a computer was gone to before.
    Check 'Network can be expanded even so' { (Get-Names)[0] -in 'Expand', 'Collapse' }
    Send-Keys '{ESC}'
    Click-Notice 'Close'
    Check 'the cross closes the bar' { -not (Get-Notice) }
    Click-InTree 'This PC'
    Check 'This PC has no bar' { (Test-Title 'This PC -*') -and -not (Get-Notice) }
    $computerIcon = Get-AddressIcon
    Click-InTree 'Network'
    Check 'the bar is back the next time' { Get-Notice }
    Click-Notice '*Click to change*'
    Check 'a click on it opens a menu' {
        "$(Get-Names)" -eq 'Turn on network discovery and file sharing Open Network and Sharing Center'
    }
    Save-Screen '32-network-bar-menu'
    Click-Menu 'Turn on network discovery and file sharing'
    if (-not (Wait-For { (Find-Answer 'Yes*') -or $firewall.IsRuleGroupCurrentlyEnabled($rules[0]) })) {
        Save-Screen 'no-question'
        throw "It isn't turned on, and nothing is asked"
    }
    # It is only asked on a public network, which this one usually is.
    $answer = Find-Answer 'Yes*'
    if ($answer) {
        Check 'it asks about public networks' { (Find-Answer 'No,*') -and (Find-Answer 'Cancel') }
        Save-Screen '32-network-question'
        $box = $answer.Current.BoundingRectangle
        Click-At ($box.Left + $box.Width / 2) ($box.Top + $box.Height / 2)
    }
    Check 'network discovery and file sharing are turned on' {
        $firewall.IsRuleGroupCurrentlyEnabled($rules[0]) -and $firewall.IsRuleGroupCurrentlyEnabled($rules[1])
    }
    Check 'and the bar goes' { -not (Get-Notice) }

    # What the process that turns them on ends with if Windows refuses: E_ACCESSDENIED.
    [Native]::PostMessageW($app.MainWindowHandle, 0x8019 <# WM_SHARING_CHANGED #>, [IntPtr] 0x80070005L, 0) | Out-Null
    Check 'why they could not be turned on is said' {
        [Native]::MessageText('RS File Explorer') -like "*couldn't be turned on*Access is denied*"
    }
    Save-Screen '32-network-refused'
    Send-Keys '{ENTER}'

    # This computer, which shows itself while these run.
    foreach ($name in $discovery) {
        Set-Service $name -StartupType Manual
        Start-Service $name
    }
    # Network is looked through again every few seconds, without being told to.
    Wait-Computer
    if (Find-Item $computer) {
        Check 'Network shows a computer that appears' { Find-Item $computer }
        Check 'and says what it is' { (Get-Status $computer) -match 'Category: Computer' -or [Native]::Groups($app.MainWindowHandle) -ge 1 }
        # In an open branch that key would go to the computer.
        if (-not (Find-InTree $computer)) {
            Click-InTree 'Network'
            Send-Keys '{RIGHT}'
        }
        Check 'and has it in the navigation pane' { Find-InTree $computer }
        Save-Screen '32-network-on'
        # The process that looks is stopped as if it had crashed.
        $stopped = $false
        $until = (Get-Date).AddSeconds(40)
        while (-not $stopped -and (Get-Date) -lt $until) {
            $looking = Get-Process $app.ProcessName | Where-Object Id -ne $app.Id | Select-Object -First 1
            # It may just have ended by itself.
            try {
                $looking.Handle | Out-Null
                $looking.Kill()
                $stopped = $looking.WaitForExit(5000) -and $looking.ExitCode -ne 0
            } catch { }
        }
        Check 'looking can be cut short' { $stopped }
        # It would be gone a moment later, until the next time that it is looked for.
        $lost = $false
        $until = (Get-Date).AddSeconds(3)
        while (-not $lost -and (Get-Date) -lt $until) { $lost = -not (Find-Item $computer) }
        Check 'and the computer stays' { -not $lost -and (Find-InTree $computer) }
        Send-Keys '^+6'
        Wait-Quiet 250
        Save-Screen '32-network-details'
        Click-Item $computer -Right
        Check "a computer has Windows' own menu at once, as in Explorer" {
            $names = Get-Names
            "$($names[0..1])" -eq 'Open Open in new window' -and $names -contains 'Pin to Quick access' -and
                $names -contains 'Create shortcut' -and $names -notcontains 'Show more options'
        }
        Write-Host "      $((Get-Names) -join ', ')"
        Check 'in the old style' { Test-OldMenu }
        Save-Screen '32-computer-menu'
        Click-Menu 'Pin to Quick access'
        Check 'a computer can be pinned from that' { (Get-PinnedComputers) -contains "\\$computer" }
        Check 'and is in Quick access here too' { Test-ComputerLink $computer }
        Click-Item $computer -Right
        Check 'and its menu then unpins it' {
            (Find-MenuItem 'Unpin from Quick access') -and -not (Find-MenuItem 'Pin to Quick access')
        }
        Save-Screen '32-pinned-computer'
        Click-Menu 'Unpin from Quick access'
        Check 'which takes it away again' { -not (Get-PinnedComputers) -and -not (Test-ComputerLink $computer) }
        Test-DragLinks $computer "$computer - Shortcut.lnk"
        Drag-Item $computer (Split-Path $folder -Leaf) '34-dragging-right' -InTree -Right
        Check 'the right button offers nothing but a shortcut' { "$(Get-Names)" -eq 'Create shortcuts here Cancel' }
        Send-Keys '{ESC}'
        Drag-Item $computer 'Home' '34-dragging-to-home' -InTree
        Check 'a computer dropped on Home is pinned' {
            (Get-PinnedComputers) -contains "\\$computer" -and (Test-ComputerLink $computer)
        }
        Click-Item $computer -Right
        Click-Menu 'Unpin from Quick access'
        Check 'and can be unpinned' { -not (Get-PinnedComputers) }
        Wait-Computer
        Click-InTree $computer -Right
        Check "but the app's in the navigation pane" {
            (Find-MenuItem 'Open in new window') -and (Find-MenuItem 'Show more options') -and
                -not (Get-MenuButtons) -and -not (Find-MenuItem 'Properties')
        }
        Check-MenuIcons 'a computer'
        Send-Keys '{ESC}'
        Click-Item $computer
        Send-Keys '{ENTER}'
    } else {
        Write-Host 'SKIP  a computer in Network: Windows finds none'
        Add-Result ':heavy_minus_sign: Skipped' 'a computer in Network: Windows finds none'
        Send-Keys '^l'
        Send-Keys "\\$computer{ENTER}"
    }

    # What it shares.
    Check 'a computer opens' { Test-Title "$computer -*" }
    Check 'and lists what it shares' { Find-Item $sharedName }
    $x, $y = [Native]::EmptySpace($app.MainWindowHandle)
    Click-At $x $y -Right
    Check 'its empty space has the same menu as that of Network' {
        "$(Get-Names)" -match '^View Sort by Group by (Undo .*)?Show more options$'
    }
    Send-Keys '{ESC}'
    Check 'but not what is hidden' { -not (Find-Item 'C$') }
    Save-Screen '33-computer'
    Click-Item $sharedName -Right
    Check 'a shared folder can be mapped and copied, but not deleted' {
        (Find-MenuItem 'Map network drive...') -and "$((Get-MenuButtons).Name)" -eq 'Copy'
    }
    Check-MenuIcons 'a shared folder'
    Save-Screen '33-share-menu'
    Send-Keys '{ESC}'
    Click-Item $sharedName
    Test-MoreProperties $sharedName
    Test-DragLinks $sharedName "$sharedName ($computer) - Shortcut.lnk" -CanCopy
    Click-Item $sharedName
    Send-Keys '{DELETE}'
    Send-Keys '{F2}'
    Check 'nor renamed' { -not [Native]::Naming($app.MainWindowHandle) -and (Test-Path "$folder\one.txt") }
    Send-Keys '{ENTER}'
    Check 'a shared folder opens' { Find-Item 'one.txt' }
    Check 'and is in the navigation pane' { Find-InTree $sharedName }
    Check 'and the address bar still has the icon of Network' { (Get-AddressIcon) -eq $networkIcon }
    Click-Item 'Alpha'
    Test-MoreProperties 'Alpha'
    Send-Keys '{ENTER}'
    Check "but that of This PC in a folder in that, as in Explorer" {
        (Find-Item 'Inner') -and (Get-AddressIcon) -eq $computerIcon
    }
    Save-Screen '33-inside-share'
    Send-Keys '%{UP}'
    Check 'and Up brings it back' { (Find-Item 'one.txt') -and (Get-AddressIcon) -eq $networkIcon }
    Save-Screen '33-share'
    Send-Keys '^+n'
    Wait-Naming
    Send-Keys 'From afar{ENTER}'
    Check 'a folder can be made in it' { (Test-Path "$folder\From afar") -and (Find-Item 'From afar') }
    # There is no Recycle Bin there, so Windows may ask first.
    Undo-Last
    Wait-For { Find-Item 'New folder' } | Out-Null
    Undo-Last
    Confirm-Delete { -not (Test-Path "$folder\New folder") } '33-undo-in-share'
    Check 'and undone' { -not (Test-Path "$folder\From afar") -and -not (Test-Path "$folder\New folder") }
    Send-Keys '%{UP}'
    Check 'up from a shared folder is its computer' { (Test-Title "$computer -*") -and (Find-Item $sharedName) }
    Send-Keys '%{UP}'
    Check 'and up from that is Network' { Test-Title 'Network -*' }
    Send-Keys '%{LEFT}'
    Check 'Back returns to the computer' { (Test-Title "$computer -*") -and (Find-Item $sharedName) }

    # Typed.
    Send-Keys '^l'
    Send-Keys '\\localhost{ENTER}'
    Check 'a computer can be typed' { (Test-Title 'localhost -*') -and (Find-Item $sharedName) }
    Check 'and is in the navigation pane too' { Find-InTree 'localhost' }
    Click-InTree 'localhost' -Right
    Click-Menu 'Pin to Quick access'
    Check 'a computer can be pinned from the navigation pane' { (Get-PinnedComputers) -contains '\\localhost' }
    Check 'and is among the links' { Test-ComputerLink 'localhost' }
    Click-InTree 'localhost' -Right
    Check 'which offer to unpin it' { Find-MenuItem 'Unpin from Quick access' }
    Save-Screen '33-pinned-computer'
    Click-Menu 'Unpin from Quick access'
    Check 'and that takes it away' { -not (Get-PinnedComputers) -and -not (Test-ComputerLink 'localhost') }
    Send-Keys '^l'
    Send-Keys "\\localhost\$sharedName\Alpha{ENTER}"
    Check 'and a folder in what it shares' { Find-Item 'Inner' }
    Send-Keys '^l'
    Send-Keys '\\nosuch.invalid{ENTER}'
    Check 'one that is not there is said to be out of reach' {
        [Native]::MessageText('RS File Explorer') -like "*can't access '\\nosuch.invalid'*"
    }
    Save-Screen '33-missing-computer'
    Send-Keys '{ENTER}'
    Send-Keys '{ESC}'
    Send-Keys '^l'
    Send-Keys 'Network{ENTER}'
    Check 'Network can be typed' { Test-Title 'Network -*' }

    # The menu of its empty space.
    $x, $y = [Native]::EmptySpace($app.MainWindowHandle)
    Click-At $x $y -Right
    Check 'the empty space of Network has what Explorer has there' {
        "$(Get-Names)" -match '^View Sort by Group by (Undo .*)?Show more options$'
    }
    Check-MenuIcons 'the empty space of Network'
    Check-MenuSpacing 'the empty space of Network'
    Click-Menu 'Sort by'
    Check 'Sort by has the columns of Network' {
        (Find-MenuItem 'Workgroup') -and (Find-MenuItem 'Network location') -and (Find-MenuItem 'Descending')
    }
    Save-Screen '34-network-sort-by'
    Send-Keys '{ESC}'
    Click-Menu 'Group by'
    Click-Menu '(None)'
    Check 'Group by (None) takes the groups of Network away' { [Native]::Groups($app.MainWindowHandle) -lt 1 }
    Click-At $x $y -Right
    Click-Menu 'Group by'
    Click-Menu 'Category'
    Click-At $x $y -Right
    Click-Menu 'View'
    Check 'View has the views' { (Find-MenuItem 'Large icons') -and (Find-MenuItem 'Content') }
    Click-Menu 'Tiles'
    Click-At $x $y -Right
    Click-Menu 'Show more options'
    Check 'and Show more options has the rest' {
        "$(Get-Names)" -match '^View Sort by Group by Refresh Paste( Undo .*)?$'
    }
    Save-Screen '34-network-empty-more'
    Click-Menu 'Refresh'
    Check 'Refresh stays in Network' { Test-Title 'Network -*' }
    Click-At $x $y
    Send-Keys '+{F10}'
    Check 'Shift+F10 opens the first menu there too, with letters' {
        (Find-MenuItem 'Show more options') -and [Native]::HasBadges()
    }
    Save-Screen '34-network-shift-f10'
    Send-Keys 'w'
    Check 'and a letter picks from it' { "$(Get-Names)" -match ' Refresh Paste' }
    Send-Keys '{ESC}'

    # Its menu, and that of This PC.
    Click-InTree 'Network' -Right
    Check 'the menu of Network has the network drives' {
        (Find-MenuItem 'Map network drive...') -and (Find-MenuItem 'Disconnect network drive...') -and
            (Find-MenuItem 'Properties') -and -not (Get-MenuButtons)
    }
    Check-MenuIcons 'Network'
    Check-MenuSpacing 'Network'
    Save-Screen '34-network-menu'
    Click-Menu 'Map network drive...'
    Check 'Windows asks which folder to map' {
        [Native]::GetForegroundWindow() -ne $app.MainWindowHandle -and [Native]::GetForegroundWindow() -ne 0
    }
    Start-Sleep 1
    Save-Screen '34-map-drive'
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    Check 'and the app is in front again after that' { [Native]::GetForegroundWindow() -eq $app.MainWindowHandle }
    Click-InTree 'This PC' -Right
    Check 'and so has that of This PC' { Find-MenuItem 'Map network drive...' }
    Send-Keys '{ESC}'

    # A device, which only Windows knows the commands of.
    $pretend.Start()
    if (Wait-For { Find-Item 'Pretend router' } 60) {
        Wait-For { Find-Item 'Pretend player' } 30 | Out-Null
        # Their icons in the details pane, which don't come from a file. The computer isn't always there.
        Send-Keys '%+p'
        foreach ($name in 'Pretend router', 'Pretend player' | Where-Object { Find-Item $_ }) {
            Click-Item $name
            Check "$name is shown in the details pane" { [Native]::DetailsPane($app.MainWindowHandle).Name -like "$name*" }
            # 48 pixels is Windows' next smaller size.
            Check 'with an icon as large as those of files' { (Get-DetailsIconSize) -in 60..96 }
            Write-Host "      $(Get-DetailsIconSize) pixels"
            Save-Screen "34-details-of-$($name -replace '\W+', '-')"
        }
        Send-Keys '%+p'
        Check 'the details pane is hidden again' { -not [Native]::DetailsPane($app.MainWindowHandle) }
        # Windows takes many seconds for the first one of each, which the app has a process do
        # beforehand. That can't be seen.
        Start-Sleep 20
        Get-Process $app.ProcessName | Where-Object Id -ne $app.Id | ForEach-Object {
            Write-Host "      a process that has got ready: $([int] ($_.PrivateMemorySize64 / 1MB)) MB"
        }
        Click-Item 'Pretend router' -Right
        $time = [Diagnostics.Stopwatch]::StartNew()
        Wait-For { Get-Names } 30 | Out-Null
        $took = $time.ElapsedMilliseconds
        Write-Host "      the menu of a device after $took ms"
        Check 'the menu of a device opens without a long wait' { $took -lt 2000 }
        Check "and is only Windows' own, as in Explorer" {
            "$(Get-Names)" -eq 'View device webpage Create shortcut Properties'
        }
        Check 'in the old style too' { Test-OldMenu }
        Save-Screen '34-device-menu'
        Click-Menu 'View device webpage'
        # The browser can take long the first time.
        Wait-For { $pretend.Visits -gt 0 } 30 | Out-Null
        Check 'and its page can be opened from that' { $pretend.Visits -gt 0 }
        Wait-For { [Native]::GetForegroundWindow() -ne $app.MainWindowHandle } | Out-Null
        Get-Process msedge -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
        Focus-App
        Click-Item 'Pretend router' -Right
        Wait-For { Get-Names } 30 | Out-Null
        Click-Menu 'Properties'
        # Windows asks the device first.
        $front = { [Native]::GetForegroundWindow() }
        Wait-For { (& $front) -ne 0 -and (& $front) -ne $app.MainWindowHandle } 30 | Out-Null
        Check 'its properties open' { [Native]::Title((& $front)) -like 'Pretend router*Properties' }
        Save-Screen '34-device-properties'
        [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
        Focus-App
        Click-Item 'Pretend router'
        Click-Button 'See more'
        Check 'See more has the properties of a device, but no path to copy' {
            (Find-MenuItem 'Properties') -and -not (Find-MenuItem 'Copy path')
        }
        Click-Menu 'Properties'
        $time = [Diagnostics.Stopwatch]::StartNew()
        Check 'the mouse shows that they are on their way' { [Native]::IsStarting($app.MainWindowHandle) }
        Wait-For { (& $front) -ne 0 -and (& $front) -ne $app.MainWindowHandle } 30 | Out-Null
        Write-Host "      the properties after $($time.ElapsedMilliseconds) ms"
        Check 'they open from there too' { [Native]::Title((& $front)) -like 'Pretend router*Properties' }
        Check 'and the mouse is as usual again' { -not [Native]::IsStarting($app.MainWindowHandle) }
        [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
        Focus-App
        Test-DragLinks 'Pretend router' 'Pretend router - Shortcut.lnk'
        Drag-Item 'Pretend router' 'Home' '34-dragging-device-to-home' -InTree
        Check "but a device can't be pinned" { -not [Native]::MessageText('Quick access') }
        # As in Explorer, Windows offers the desktop, as Network can't have one.
        $deviceLink = Join-Path ([Environment]::GetFolderPath('Desktop')) 'Pretend router*.lnk'
        Click-Item 'Pretend router' -Right
        Wait-For { Get-Names } 30 | Out-Null
        Click-Menu 'Create shortcut'
        Wait-For { (& $front) -ne 0 -and (& $front) -ne $app.MainWindowHandle } 30 | Out-Null
        Save-Screen '34-device-shortcut'
        [System.Windows.Forms.SendKeys]::SendWait('{ENTER}')
        Check 'a shortcut to it can be put on the desktop' { Test-Path $deviceLink }
        Remove-Item $deviceLink -ErrorAction SilentlyContinue
        Focus-App
        if (Wait-For { Find-Item 'Pretend player' } 30) {
            Click-Item 'Pretend player' -Right
            Wait-For { Get-Names } 30 | Out-Null
            Check 'a device that plays media has more on its menu' {
                (Get-Names).Count -gt 3 -and (Find-MenuItem 'View device webpage')
            }
            Write-Host "      $((Get-Names) -join ', ')"
            Save-Screen '34-player-menu'
            # While that is open. It covers all of the router but the edge.
            $row = Find-Item 'Pretend router'
            Click-At ($row.Left + 12) ($row.Top + $row.Height / 2) -Right
            $time = [Diagnostics.Stopwatch]::StartNew()
            Check 'a right-click on another device opens the menu of that one' {
                "$(Get-Names)" -eq 'View device webpage Create shortcut Properties'
            }
            $took = $time.ElapsedMilliseconds
            Write-Host "      after $took ms"
            Check 'also without a long wait' { $took -lt 2000 }
            $row = Find-Item 'Pretend player'
            Click-At ($row.Left + 12) ($row.Top + 12) -Right
            Check 'and back again' { Find-MenuItem 'Open Media Player' }
            Save-Screen '34-second-menu'
            Send-Keys '{ESC}'
            Check 'Escape closes it' { -not (Get-Names) }
        }
    } else {
        Write-Host 'SKIP  a device in Network: Windows finds none'
        Add-Result ':heavy_minus_sign: Skipped' 'a device in Network: Windows finds none'
    }

    # A window that is closed while it is still looking and has a menu ready. Its processes end too.
    $other = Start-Process $Exe -ArgumentList $folder -PassThru
    Wait-For { $other.Refresh(); $other.MainWindowHandle -ne 0 } | Out-Null
    $first, $app = $app, $other
    try {
        Focus-App
        Click-Item 'one.txt' -Right
        Check 'another window has a process for its menu' { (Get-Left $other.Id).CommandLine -like '*--more-options*' }
        Send-Keys '{ESC}'
        Send-Keys '^l'
        Send-Keys 'Network{ENTER}'
        Check 'and one that looks for computers' { (Get-Left $other.Id).CommandLine -like '*--network*' }
        if (Find-Item 'Pretend router') { Click-Item 'Pretend router' }
        Write-Host "      $((Get-Left $other.Id).CommandLine -replace '^.*--' -join ', ')"
        $other.CloseMainWindow() | Out-Null
        $other.WaitForExit(5000) | Out-Null
    } finally { $app = $first }
    Check 'closing the window leaves none of them behind' { $other.HasExited -and -not (Get-Left $other.Id) }
    Focus-App

    # A shared printer.
    Add-PrinterDriver -Name 'Generic / Text Only'
    Add-Printer -Name $sharedPrinter -DriverName 'Generic / Text Only' -PortName 'FILE:' -Shared -ShareName $sharedPrinter
    Send-Keys '^l'
    Send-Keys "\\$computer{ENTER}"
    Click-Item $sharedPrinter -Right
    Check 'a shared printer can be connected to' { Find-MenuItem 'Connect...' }
    Save-Screen '34-printer-menu'
    Send-Keys '{ESC}'
    Test-DragLinks $sharedPrinter "$sharedPrinter ($computer) - Shortcut.lnk"

    # A shared folder with a drive letter.
    net use Y: "\\$computer\$sharedName" /persistent:no | Out-Null
    Check 'a network drive that is mapped appears' { Find-InTree $mapped }
    Click-InTree $mapped -Right
    Check 'it can be expanded and disconnected' { (Get-Names)[0] -eq 'Expand' -and (Find-MenuItem 'Disconnect') }
    Check-MenuIcons 'a network drive'
    Save-Screen '35-network-drive-menu'
    Click-Menu 'Expand'
    Check 'Expand opens its branch' { [Native]::IsOpen($app.MainWindowHandle, $mapped) }
    Click-InTree $mapped -Right
    Click-Menu 'Collapse'
    Check 'and Collapse closes it' { -not [Native]::IsOpen($app.MainWindowHandle, $mapped) }
    Click-InTree $mapped -Right
    Click-Menu 'Disconnect'
    Check 'Disconnect takes it away' { -not (Test-Path 'Y:\') -and -not (Find-InTree $mapped) }

    # One whose computer doesn't share it any more, or is off: Windows says the same, and the app stays
    # where it is.
    function Share-Again { net share "$sharedName=$folder" /grant:"$(whoami),full" | Out-Null }
    function Test-Refused([string] $what, [string] $shot) {
        Check "$what says what Windows says in File Explorer" {
            [Native]::MessageText('Restoring Network Connections') -like '*error occurred while reconnecting Y:*'
        }
        if ($shot) { Save-Screen $shot }
        Send-Keys '{ENTER}'
        Check 'only once' { -not [Native]::MessageText('Restoring Network Connections') -and -not [Native]::MessageText('RS File Explorer') }
    }
    $isMapped = { $_.Name -like '*(Y:)' }
    function Get-MappedName { ([Native]::TreeRows($app.MainWindowHandle) | Where-Object $isMapped | Select-Object -First 1).Name }
    net use Y: "\\$computer\$sharedName" /persistent:yes | Out-Null
    Click-InTree $mapped
    Check 'a network drive opens' { (Test-Title '*(Y:)*') -and (Find-Item 'one.txt') }
    Click-Item 'Alpha'
    Send-Keys '{ENTER}'
    Check 'and a folder on it' { (Test-Title 'Alpha -*') -and (Find-Item 'Inner') }
    Click-InTree 'This PC'
    Check 'This PC is shown before the drive is gone' { Test-Title 'This PC -*' }
    net share $sharedName /delete /y | Out-Null
    Click-InTree (Get-MappedName)
    Test-Refused 'a click on a drive that is gone' '36-drive-gone'
    Check 'and This PC is still shown' { (Test-Title 'This PC -*') -and (Find-Item (Get-MappedName)) }
    Save-Screen '36-drive-gone-after'
    Click-Item (Get-MappedName)
    Send-Keys '{ENTER}'
    Test-Refused 'opening it from the list'
    Check 'and This PC is still there' { Test-Title 'This PC -*' }
    Send-Keys '%{LEFT}'
    Test-Refused 'Back'
    Check 'and stays too' { Test-Title 'This PC -*' }

    # The arrow keys go past it.
    $names = @([Native]::TreeRows($app.MainWindowHandle).Name)
    $place = [array]::IndexOf($names, (Get-MappedName))
    Click-InTree $names[$place - 1]
    $before = [Native]::Title($app.MainWindowHandle)
    Send-Keys '{DOWN}'
    Test-Refused 'coming to it with the arrow keys'
    Check 'and what was shown stays' { [Native]::Title($app.MainWindowHandle) -eq $before }
    Send-Keys '{ENTER}'
    Test-Refused 'Enter'
    # Its branch was read before, and what is in that is gone too.
    Send-Keys '{LEFT}'
    Check 'its branch can be closed' { -not [Native]::IsOpen($app.MainWindowHandle, (Get-MappedName)) }
    Send-Keys '{DOWN}'
    Check 'the arrow keys go on to what is after it' { [Native]::Title($app.MainWindowHandle) -ne $before }
    Click-InTree 'This PC'

    # The shared folder itself, by its link.
    Share-Again
    $shell = New-Object -ComObject Shell.Application
    $shell.NameSpace("\\$computer\$sharedName\Zulu").Self.InvokeVerb('pintohome')
    $isZulu = { $_.Path -like "\\*\$sharedName\Zulu" }
    $quick = { @($shell.NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items() | Where-Object $isZulu) }
    Check 'a shared folder is pinned' { @(& $quick).Count -eq 1 -and (Find-InTree 'Zulu') }
    net share $sharedName /delete /y | Out-Null
    Click-InTree 'Zulu'
    Check 'a link to a shared folder that is gone says why' {
        [Native]::MessageText('RS File Explorer') -like "*Windows can't access*$sharedName\Zulu*"
    }
    Save-Screen '36-link-gone'
    Send-Keys '{ENTER}'
    Check 'and stays where it was' { (Test-Title 'This PC -*') -and -not [Native]::MessageText('RS File Explorer') }
    Share-Again
    & $quick | ForEach-Object { $_.InvokeVerb('unpinfromhome') }

    Click-InTree (Get-MappedName)
    Check 'the drive opens again once it is back' { (Test-Title '*(Y:)*') -and (Find-Item 'one.txt') }

    # With the computer off, its icon has a red cross.
    function Get-RedPixels {
        [Native]::ShowRow($app.MainWindowHandle, (Get-MappedName))
        Wait-Quiet
        $row = Find-InTree (Get-MappedName)
        $picture = New-Object System.Drawing.Bitmap 60, ([int] $row.Height)
        $canvas = [System.Drawing.Graphics]::FromImage($picture)
        $canvas.CopyFromScreen($row.Left - 30, $row.Top, 0, 0, $picture.Size)
        $count = 0
        foreach ($x in 0..59) {
            foreach ($y in 0..($picture.Height - 1)) {
                $color = $picture.GetPixel($x, $y)
                if ($color.R -gt 170 -and $color.G -lt 110 -and $color.B -lt 110) { $count++ }
            }
        }
        $canvas.Dispose()
        $picture.Dispose()
        $count
    }
    Check 'a connected drive has no red cross' { (Get-RedPixels) -eq 0 }
    Click-InTree 'This PC'
    Stop-Service LanmanServer -Force
    Click-InTree (Get-MappedName)
    Test-Refused 'a click on the drive of a computer that is off'
    Check 'its icon then has a red cross' { (Get-RedPixels) -gt 5 }
    Save-Screen '36-red-cross'
    Start-Service LanmanServer
    if (-not (Get-SmbShare $sharedName -ErrorAction SilentlyContinue)) { Share-Again }
    Click-InTree (Get-MappedName)
    Check 'the drive opens once the computer is on' { (Test-Title '*(Y:)*') -and (Find-Item 'one.txt') }
    Check 'and the red cross is gone' { (Get-RedPixels) -eq 0 }
    Save-Screen '36-no-red-cross'
    net use Y: /delete /y | Out-Null
    Check 'and goes from the tree in the end' { -not (Get-MappedName) }
} finally {
    $pretend.Stop()
    Start-Service LanmanServer
    # Also if it is remembered but can't be read.
    cmd /c "net use Y: /delete /y >nul 2>&1"
    net share $sharedName /delete /y | Out-Null
    Remove-Printer $sharedPrinter -ErrorAction SilentlyContinue
    foreach ($was in $rulesBefore) { $firewall.EnableRuleGroup($was[0], $was[1], $was[2]) }
    foreach ($was in $servicesBefore) {
        if ($was.State -ne 'Running') { Stop-Service $was.Name -Force -ErrorAction SilentlyContinue }
        Set-Service $was.Name -StartupType ($was.StartMode -replace '^Auto$', 'Automatic') -ErrorAction SilentlyContinue
    }
}
Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'back from Network' { Find-Item 'one.txt' }
