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
        ($names -join ', ') -like ('Expand, Open in new tab, Open in new window, Format..., Eject, Pin to Quick access, ' +
            'Copy as path, New, Properties, *Open in Terminal*, Show more options')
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
    $isZulu = { $_.Name -eq 'Zulu' }
    # The folder itself is only one if its branch was ever opened.
    $zulus = @([Native]::TreeRows($app.MainWindowHandle) | Where-Object $isZulu).Count
    $shell = New-Object -ComObject Shell.Application
    $shell.NameSpace("$folder\Zulu").Self.InvokeVerb('pintohome')
    Start-Sleep 2 # nothing shows that it was noticed
    Check 'a new link does not end the naming of a drive' { [Native]::Naming($app.MainWindowHandle) }
    Send-Keys 'RENAMED{ENTER}'
    Check 'a drive can be renamed' { (Get-Label) -eq 'RENAMED' }
    Check 'and has its new name in the tree' { Find-InTree 'RENAMED (T:)' }
    Start-Sleep 3 # it is read again after two
    Check 'which stays' { Find-InTree 'RENAMED (T:)' }
    Check 'the link shows afterwards' {
        @([Native]::TreeRows($app.MainWindowHandle) | Where-Object $isZulu).Count -eq $zulus + 1
    }
    $shell.NameSpace('shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}').Items() | Where-Object $isZulu |
        ForEach-Object { $_.InvokeVerb('unpinfromhome') }
    Check 'and goes again' {
        @([Native]::TreeRows($app.MainWindowHandle) | Where-Object $isZulu).Count -eq $zulus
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

    # The columns and views of This PC. A bar is blue or, if the drive is nearly full, red.
    $main = $app.MainWindowHandle
    function Find-BarColors {
        $row = Find-Item 'THIRD (T:)'
        if (-not $row) { return '' }
        # The name is over it, and the rest of a tile or row beside and under it.
        $picture = New-Object System.Drawing.Bitmap ([Math]::Min($row.Width, 900)), $row.Height
        $canvas = [System.Drawing.Graphics]::FromImage($picture)
        $canvas.CopyFromScreen($row.Left, $row.Top, 0, 0, $picture.Size)
        $counts = @{ red = 0; blue = 0; empty = 0 }
        for ($x = 0; $x -lt $picture.Width; $x += 2) {
            for ($y = 0; $y -lt $picture.Height; $y += 2) {
                switch ($picture.GetPixel($x, $y).ToArgb().ToString('X8').Substring(2)) {
                    'C42B1C' { $counts.red++ }
                    '0070CB' { $counts.blue++ }
                    'E6E6E6' { $counts.empty++ }
                }
            }
        }
        $canvas.Dispose()
        $picture.Dispose()
        ($counts.Keys | Where-Object { $counts[$_] -gt 5 } | Sort-Object) -join ' '
    }
    function Get-Drives { @([Native]::Rows($main).Name) }
    Check 'This PC starts with its drives in one group' { [Native]::Groups($main) -eq 1 }
    Check 'as tiles, with a bar that is empty for an empty drive' { (Find-BarColors) -eq 'empty' }
    Save-Screen '21-this-pc-tiles'
    [System.IO.File]::WriteAllBytes('T:\big.bin', (New-Object byte[] 40MB))
    Send-Keys '{F5}'
    Check 'the bar shows how much is used' { (Find-BarColors) -eq 'blue empty' }
    [System.IO.File]::WriteAllBytes('T:\more.bin', (New-Object byte[] 15MB))
    # It looks again when the user comes back from another program.
    Click-InShell 'Start'
    Start-Sleep 1
    Send-Keys '{ESC}'
    Focus-App
    Check 'and is red when the drive is nearly full' { (Find-BarColors) -match 'red' }
    Save-Screen '21-this-pc-nearly-full'
    Send-Keys '^+8'
    Check 'the content view has the bar too' { (Find-BarColors) -match 'red' }
    Save-Screen '21-this-pc-content'
    Send-Keys '^+6'
    $script:said = ''
    Check 'the details view has the size, the free space and no more' {
        $script:said = Get-Status 'THIRD (T:)'
        $script:said -match 'Total Size: 5\d\.\d MB' -and $script:said -match 'Free Space: \d' -and
            $script:said -notmatch 'File System|Percent|modified'
    }
    Write-Host "      $script:said"
    Save-Screen '21-this-pc-details'
    Click-Button 'Sort'
    Check 'Sort has the columns of drives' {
        (Find-MenuItem 'Free Space') -and (Find-MenuItem 'Total Size') -and -not (Find-MenuItem 'Date modified')
    }
    Click-Menu 'Total Size'
    Check 'the smallest drive is last when sorted by size' { (Get-Drives)[-1] -eq 'THIRD (T:)' }
    Click-Button 'Sort'
    Click-Menu 'Ascending'
    Check 'and first the other way round' { (Get-Drives)[0] -eq 'THIRD (T:)' }
    $x, $y = [Native]::Heading($main)
    Click-At $x $y -Right
    Check 'the headings have the columns of drives' {
        (Get-Names) -join ', ' -like ('*Name, Type, Total Size, Free Space, Comments, File System, ' +
            'Network Location, Percent Full, Status*')
    }
    Save-Screen '21-this-pc-columns'
    foreach ($column in 'File System', 'Percent Full', 'Network Location') {
        if ($column -ne 'File System') { Click-At $x $y -Right }
        Click-Menu $column
    }
    Check 'which can be added' {
        $script:said = Get-Status 'THIRD (T:)'
        $script:said -match 'File System: FAT32' -and $script:said -match 'Percent Full: 9\d%'
    }
    Write-Host "      $script:said"
    # The columns are Name, Type, Total Size, Free Space, File System, Network Location and Percent Full.
    $widths = 0..6 | ForEach-Object { [Native]::ColumnWidth($main, $_) }
    0..5 | ForEach-Object { [Native]::SetColumnWidth($main, $_, 85) }
    Check 'Percent Full has a bar' { (Find-BarColors) -match 'red' }
    Save-Screen '21-this-pc-all-columns'
    0..5 | ForEach-Object { [Native]::SetColumnWidth($main, $_, $widths[$_]) }
    Click-Button 'Sort'
    Click-Menu 'Group by'
    Click-Menu 'Percent Full'
    Check 'the drives can be grouped by it' { [Native]::Groups($main) -gt 1 }
    Save-Screen '21-this-pc-grouped'
    # As another program does it, which tells the shell but not the app.
    Add-Type -AssemblyName Microsoft.VisualBasic
    foreach ($file in 'T:\big.bin', 'T:\more.bin') {
        [Microsoft.VisualBasic.FileIO.FileSystem]::DeleteFile($file, 'OnlyErrorDialogs', 'DeletePermanently')
    }
    Check 'space that another program frees shows by itself' { (Get-Status 'THIRD (T:)') -match 'Percent Full: \d%' }
    Send-Keys '%{LEFT}'
    Check 'back from This PC' { Find-Item 'one.txt' }
    Check 'the folder has its own columns and no groups' {
        $script:said = Get-Status 'one.txt'
        $script:said -match 'Date modified' -and $script:said -notmatch 'Free Space' -and
            [Native]::Groups($main) -eq 0
    }
    Send-Keys '%{RIGHT}'
    Check 'and This PC still has what was picked there' {
        (Get-Status 'THIRD (T:)') -match 'Percent Full' -and [Native]::Groups($main) -gt 1
    }
    # Choose Details. The columns that were added are taken away first.
    foreach ($column in 'File System', 'Percent Full', 'Network Location') {
        Click-At $x $y -Right
        Click-Menu $column
    }
    function Get-DriveColumns { '{0:X}' -f (Get-ItemProperty $own).DriveColumns }
    # Each digit is a column's place in the list of them, and the last is the one on the left.
    Check 'columns are saved for This PC' { (Get-DriveColumns) -eq '4321' }
    Click-At $x $y -Right
    Click-Menu 'More...'
    Check 'More on the headings opens Choose Details' { Find-Window 'Choose Details' }
    Check 'it is in the middle of the screen, as in File Explorer' {
        $area = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
        $box = (Find-Window 'Choose Details').Current.BoundingRectangle
        [Math]::Abs($box.Left + $box.Right - $area.Left - $area.Right) -le 3 -and
            [Math]::Abs($box.Top + $box.Bottom - $area.Top - $area.Bottom) -le 3
    }
    Send-Keys '{DOWN 5} %u%u%u%u%u'
    Save-Screen '21-choose-details'
    # Name keeps its tick.
    Send-Keys '{DOWN} {DOWN}%w77{ENTER}'
    Check 'a column can be ticked there and moved to the left' { (Get-DriveColumns) -eq '43216' }
    Check 'and the width of one can be typed' { [Native]::ColumnWidth($main, 1) -eq 77 }
    Check 'the dialog is closed' { -not (Find-Window 'Choose Details') }
    Save-Screen '21-chosen-details'
    Click-At $x $y -Right
    Click-Menu 'More...'
    Wait-For { Find-Window 'Choose Details' } | Out-Null
    Send-Keys '%h{ESC}'
    Check 'Cancel leaves them as they were' {
        -not (Find-Window 'Choose Details') -and (Get-DriveColumns) -eq '43216'
    }
    # As the parts after this one expect it.
    Click-At $x $y -Right
    Click-Menu 'File System'
    Group-By 'Type'
    Send-Keys '^+7'
    Send-Keys '%{LEFT}'
    Check 'back from This PC again' { Find-Item 'one.txt' }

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
