# The right-click menus of drives. A small disk is made for it in a file, as it is formatted,
# renamed and ejected.
$disk = Join-Path ([System.IO.Path]::GetTempPath()) 'rsfe-disk.vhd'
function Invoke-DiskPart([string[]] $lines) {
    $script = "$disk.txt"
    Set-Content $script $lines -Encoding Ascii
    $said = diskpart.exe /s $script
    if ($LASTEXITCODE -ne 0) { Write-Host "      $($said -join ' ')" }
    Remove-Item $script
}
function Get-Label { [System.IO.DriveInfo]::new('T').VolumeLabel }
function Get-Names { @([Native]::MenuItems().Name | Where-Object { $_ -and $_[0] -ne [char] 0xA0 }) }
function Find-Window([string] $like) {
    $all = [System.Windows.Automation.Condition]::TrueCondition
    [System.Windows.Automation.AutomationElement]::RootElement.FindAll('Children', $all) |
        ForEach-Object { $_; $_.FindAll('Children', $all) } |
        Where-Object { $_.Current.Name -like $like } | Select-Object -First 1
}
try {
    Invoke-DiskPart "create vdisk file=`"$disk`" maximum=64 type=fixed", "select vdisk file=`"$disk`"", `
        'attach vdisk', 'create partition primary', 'format fs=fat32 label=RSFETEST quick', 'assign letter=T'
    New-Item -ItemType Directory 'T:\Inside' | Out-Null
    Set-Content 'T:\Inside\file.txt' 'on the drive'
    Check 'a new drive is in the tree' { Find-InTree 'RSFETEST (T:)' }

    # The first menu, in the tree.
    Click-InTree 'RSFETEST (T:)' -Right
    $time = [Diagnostics.Stopwatch]::StartNew()
    Wait-For { Get-Names } | Out-Null
    Write-Host "      the first menu of the drive after $($time.ElapsedMilliseconds) ms: $((Get-Names) -join ', ')"
    Check 'a drive has Format and Eject on its menu, in Explorer''s order' {
        $names = Get-Names | Where-Object { $_ -notlike '*BitLocker*' }
        ($names -join ', ') -like ('Expand, Open in new window, Format..., Eject, Pin to Quick access, ' +
            'New, Copy as path, Properties, *Open in Terminal*, Show more options')
    }
    Check 'and buttons to copy and rename it, but not to cut or delete it' {
        $buttons = @((Get-MenuButtons).Name)
        $buttons -contains 'Copy' -and $buttons -contains 'Rename' -and
            $buttons -notcontains 'Cut' -and $buttons -notcontains 'Delete'
    }
    Check-MenuIcons 'a drive in the tree'
    Click-Menu 'Expand'
    Check 'Expand opens its branch' {
        [Native]::IsOpen($app.MainWindowHandle, 'RSFETEST (T:)') -and (Find-InTree 'Inside')
    }
    Check 'and does not go there' { $app.Refresh(); $app.MainWindowTitle -notlike '*T:*' }
    Click-InTree 'RSFETEST (T:)' -Right
    Click-Menu 'Collapse'
    Check 'Collapse closes it' { -not [Native]::IsOpen($app.MainWindowHandle, 'RSFETEST (T:)') }

    # All the options.
    Click-InTree 'RSFETEST (T:)' -Right
    Click-Menu 'Show more options'
    Check 'all the options have those of the empty space too' {
        $names = Get-Names
        $script:shown = $names -join ', '
        $names[0] -eq 'Expand' -and $names -contains 'Open in Terminal' -and $names -contains 'Eject' -and
            $names -notcontains 'Create shortcut' -and
            ($names[-4..-1] -join ', ') -eq 'Copy, Rename, New, Properties'
    }
    Write-Host "      $script:shown"
    Check 'and none of them twice' {
        $twice = Get-Names | Group-Object | Where-Object { $_.Count -gt 1 }
        -not $twice
    }
    Save-Screen '21-drive-more-options'
    Click-Menu 'New'
    Check 'New there opens' { Find-MenuItem 'Folder' }
    Click-Menu 'Folder'
    Wait-Naming
    Send-Keys 'From more{ENTER}'
    Check 'New there makes a folder on the drive, and it can be named' {
        (Test-Path 'T:\From more') -and (Find-Item 'From more')
    }
    Send-Keys '%{LEFT}'
    Check 'back in the folder' { Find-Item 'one.txt' }

    # New on the first menu.
    Click-InTree 'RSFETEST (T:)' -Right
    Click-Menu 'New'
    Click-Menu 'Folder'
    Wait-Naming
    Send-Keys 'From menu{ENTER}'
    Check 'so does New on the first menu' { (Test-Path 'T:\From menu') -and (Find-Item 'From menu') }
    Send-Keys '%{LEFT}'
    Check 'back in the folder again' { Find-Item 'one.txt' }

    # Copy, and paste in the folder being shown.
    Click-InTree 'RSFETEST (T:)' -Right
    Click-MenuButton 'Copy'
    $x, $y = [Native]::EmptySpace($app.MainWindowHandle)
    Click-At $x $y
    Send-Keys '^v'
    Check 'a drive is copied into a folder with its name' {
        (Get-Content "$folder\RSFETEST (T)\Inside\file.txt" -ErrorAction SilentlyContinue) -eq 'on the drive'
    }
    Save-Screen '21-drive-copied'
    Undo-Last
    Check 'which can be undone' { -not (Test-Path "$folder\RSFETEST (T)") }
    [System.Windows.Forms.Clipboard]::Clear()

    # Rename.
    Click-InTree 'RSFETEST (T:)' -Right
    Click-MenuButton 'Rename'
    Wait-Naming
    Save-Screen '21-drive-renaming'
    # A new link adds a row to the tree, which mustn't end the naming.
    $shell = New-Object -ComObject Shell.Application
    $shell.NameSpace("$folder\Zulu").Self.InvokeVerb('pintohome')
    Start-Sleep 2 # nothing shows that it was noticed
    Check 'a new link does not end the naming of a drive' { [Native]::Naming($app.MainWindowHandle) }
    Send-Keys 'RENAMED{ENTER}'
    Check 'a drive can be renamed' { (Get-Label) -eq 'RENAMED' }
    Check 'and has its new name in the tree' { Find-InTree 'RENAMED (T:)' }
    Start-Sleep 3 # it is read again after two
    Check 'which stays' { Find-InTree 'RENAMED (T:)' }
    $isZulu = { $_.Name -eq 'Zulu' }
    Check 'the link shows afterwards' {
        @([Native]::TreeRows($app.MainWindowHandle) | Where-Object $isZulu).Count -eq 2
    }
    $shell.NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items() | Where-Object $isZulu |
        ForEach-Object { $_.InvokeVerb('unpinfromhome') }
    Check 'and goes again' {
        @([Native]::TreeRows($app.MainWindowHandle) | Where-Object $isZulu).Count -eq 1
    }
    Click-InTree 'RENAMED (T:)' -Right
    Click-Menu 'Show more options'
    Click-Menu 'Rename'
    Wait-Naming
    Send-Keys 'AGAIN{ENTER}'
    Check 'also from all the options' { (Get-Label) -eq 'AGAIN' -and (Find-InTree 'AGAIN (T:)') }
    $x, $y = [Native]::RootRow($app.MainWindowHandle, 'This PC')
    Click-At $x $y
    Click-Item 'AGAIN (T:)' -Right
    Check 'a drive in the list is opened, not expanded' {
        $names = Get-Names
        $names[0] -eq 'Open' -and $names -contains 'Eject' -and $names -notcontains 'New'
    }
    Save-Screen '21-drive-in-list'
    Send-Keys '{ESC}{F2}'
    Wait-Naming
    Send-Keys 'THIRD{ENTER}'
    Check 'and F2 renames it there' { (Get-Label) -eq 'THIRD' -and (Find-Item 'THIRD (T:)') }
    Send-Keys '%{LEFT}'
    Check 'back from This PC' { Find-Item 'one.txt' }

    # Format and Eject, which Windows does.
    foreach ($from in 'the first menu', 'all the options') {
        Click-InTree 'THIRD (T:)' -Right
        if ($from -eq 'all the options') { Click-Menu 'Show more options' }
        Click-Menu 'Format...'
        Check "Format opens Windows' window for the drive from $from" {
            $script:dialog = Find-Window 'Format*(T:)*'
            $script:dialog
        }
        Check "in front of the app, from $from" {
            [Native]::GetForegroundWindow() -eq [IntPtr] $script:dialog.Current.NativeWindowHandle
        }
        Save-Screen "21-drive-format-from-$($from -replace ' ', '-')"
        $script:dialog.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
        Check "which closes again, from $from" { -not (Find-Window 'Format*(T:)*') }
        Focus-App
    }
    Click-InTree 'THIRD (T:)'
    Check 'the drive is opened' { Find-Item 'Inside' }
    Click-InTree 'THIRD (T:)' -Right
    Click-Menu 'Eject'
    Check 'Eject takes the drive away' { -not (Test-Path 'T:\') -and -not (Find-InTree 'THIRD (T:)') }
    Check 'and This PC is shown instead, without it' {
        $app.Refresh()
        $app.MainWindowTitle -like 'This PC*' -and -not (Find-Item 'THIRD (T:)')
    }
    Focus-App
    Send-Keys '^l'
    Send-Keys "$folder{ENTER}"
    Check 'back in the folder after the drives' { Find-Item 'one.txt' }
} finally {
    if (Test-Path 'T:\') { Invoke-DiskPart "select vdisk file=`"$disk`"", 'detach vdisk' }
    Remove-Item $disk -ErrorAction SilentlyContinue
}
