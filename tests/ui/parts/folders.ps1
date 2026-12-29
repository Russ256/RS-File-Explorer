# Each folder has its own view, columns, sorting and grouping, which are File Explorer's too.
$looks = "$folder\Looks"
foreach ($name in 'One', 'Two') {
    New-Item -ItemType Directory "$looks\$name" | Out-Null
    Set-Content "$looks\$name\small.txt" 's'
    Set-Content "$looks\$name\big.txt" ('b' * 5000)
    Set-Content "$looks\$name\middle.dat" ('m' * 2000)
}
function Go-To([string] $path) {
    Send-Keys '^l'
    Send-Keys "$path{ENTER}"
    Wait-Quiet 250
}
function Get-Order { @([Native]::Rows($app.MainWindowHandle) | Sort-Object Top, Left | ForEach-Object Name) -join ' ' }
function Get-View { [Native]::View($app.MainWindowHandle) }
$byName = 'big.txt middle.dat small.txt'
$bySize = 'big.txt middle.dat small.txt'
$byDate = 'Date created'

# Opens a folder in File Explorer, does something there and closes it. Gives how it was shown at first.
$shellWindows = New-Object -ComObject Shell.Application
function Use-Explorer([string] $path, [scriptblock] $do) {
    explorer.exe $path
    $found = Wait-For -seconds 20 {
        $script:explorer = @($shellWindows.Windows() | Where-Object { $_.LocationURL })[0]
        $script:explorer -and $script:explorer.Document -and $script:explorer.Document.Folder.Items().Count
    }
    if (-not $found) { throw "File Explorer didn't open $path" }
    Start-Sleep 1
    $document = $script:explorer.Document
    $shown = [pscustomobject]@{
        Mode = $document.CurrentViewMode; Icons = $document.IconSize
        Sort = "$($document.SortColumns)"; Group = "$($document.GroupBy)"
    }
    if ($do) { & $do $document; Start-Sleep 1 }
    $script:explorer.Quit()
    # It saves how the folder is shown as it closes.
    Wait-For { @($shellWindows.Windows()).Count -eq 0 } | Out-Null
    Start-Sleep 1
    Focus-App
    Write-Host "      Explorer: $shown"
    $shown
}

Go-To "$looks\One"
Check 'a new folder is shown with details' { (Find-Item 'small.txt') -and (Get-View) -eq 1 }
Send-Keys '^+2'
Check 'its view can be changed' { (Get-View) -eq 0 }
Go-To "$looks\Two"
Check 'another folder keeps its own' { (Find-Item 'small.txt') -and (Get-View) -eq 1 }
Click-Button 'Sort'
Click-Menu 'More'
Click-Menu 'Size'
Check 'it can be sorted by size' { (Get-Order) -eq $bySize }
Click-Button 'Sort'
Click-Menu 'Ascending'
Check 'the smallest first' { (Get-Order) -eq 'small.txt middle.dat big.txt' }
[Native]::SetColumnWidth($app.MainWindowHandle, 0, 333)
$heading = [Native]::Heading($app.MainWindowHandle)
Click-At $heading[0] $heading[1] -Right
Click-Menu $byDate
Check 'and have another column' { (Get-Status 'small.txt') -match $byDate }
Save-Screen '30-folder-two'
Go-To "$looks\One"
Check 'the first folder still has its icons' { (Find-Item 'small.txt') -and (Get-View) -eq 0 }
Save-Screen '30-folder-one'
Send-Keys '^+6'
Check 'and columns, widths and sorting of its own' {
    (Get-View) -eq 1 -and [Native]::ColumnWidth($app.MainWindowHandle, 0) -ne 333 -and
        (Get-Status 'small.txt') -notmatch $byDate -and (Get-Order) -eq $byName
}
Send-Keys '^+2'
Go-To "$looks\Two"
Check 'the second folder has its sorting, width and column again' {
    (Get-Order) -eq 'small.txt middle.dat big.txt' -and
        [Native]::ColumnWidth($app.MainWindowHandle, 0) -eq 333 -and (Get-Status 'small.txt') -match $byDate
}
Group-By 'Type'
Check 'it can be grouped' { [Native]::Groups($app.MainWindowHandle) -eq 2 }

# In a new window, which is a process of its own.
$second = Start-Process $Exe -ArgumentList "$looks\One" -PassThru
$null = $second.Handle
Check 'a new window shows a folder as it was' {
    $second.Refresh()
    $second.MainWindowHandle -ne 0 -and [Native]::View($second.MainWindowHandle) -eq 0
}
$second.Kill()
Focus-App

# What is changed while search results are shown isn't for the folder.
Go-To "$looks\One"
Send-Keys '^f'
Send-Keys 'small{ENTER}'
Wait-Search
Send-Keys '^+6'
Check 'search results can have another view' { (Get-View) -eq 1 }
Click-Button 'Close search'
Check 'and the folder has its own again after it' { (Find-Item 'big.txt') -and (Get-View) -eq 0 }

# File Explorer hasn't been in these folders before.
$shown = Use-Explorer "$looks\One"
Check 'File Explorer shows a folder as the app did' { $shown.Mode -eq 1 -and $shown.Icons -eq 96 }
$shown = Use-Explorer "$looks\Two" {
    param($document)
    $document.CurrentViewMode = 3
    $document.SortColumns = 'prop:-System.ItemNameDisplay;'
}
Check 'with its sorting and groups' {
    $shown.Mode -eq 4 -and $shown.Sort -like 'prop:System.Size;*' -and $shown.Group -eq 'System.ItemTypeText'
}
Go-To "$looks\Two"
# The list view is made of small icons while there are groups.
Check 'the app shows a folder as File Explorer did' {
    (Find-Item 'small.txt') -and (Get-View) -in 2, 3
}
Save-Screen '30-folder-two-from-explorer'
Send-Keys '^+6'
Check 'with its sorting, and the columns are still there' {
    (Get-View) -eq 1 -and (Get-Order) -eq 'middle.dat small.txt big.txt' -and
        [Native]::ColumnWidth($app.MainWindowHandle, 0) -eq 333 -and (Get-Status 'small.txt') -match $byDate
}
# Now that it has been there.
Go-To "$looks\One"
Send-Keys '^+7'
Wait-Quiet
$shown = Use-Explorer "$looks\One"
Check 'File Explorer follows a later change too' { $shown.Mode -eq 6 }

# Windows remembers Downloads twice: for when it is opened by its path, and from the navigation pane.
$downloads = "$env:USERPROFILE\Downloads"
Set-Content "$downloads\rsfe.txt" 'd'
Go-To $downloads
Check 'Downloads opens' { Find-Item 'rsfe.txt' }
Send-Keys '^+8'
Wait-Quiet
$shown = Use-Explorer $downloads
Check 'Downloads is the same in both' { $shown.Mode -eq 8 }
$shown = Use-Explorer 'shell:Downloads' { param($document) $document.CurrentViewMode = 3 }
Check 'also as the navigation pane opens it' { $shown.Mode -eq 8 }
Go-To $folder
Go-To $downloads
Check 'and the app shows it as it was left there' { (Find-Item 'rsfe.txt') -and (Get-View) -in 2, 3 }
Send-Keys '^+6'
New-Item -ItemType Directory "$downloads\rsfe" -Force | Out-Null
Set-Content "$downloads\rsfe\in.txt" 'i'
Go-To "$downloads\rsfe"
Send-Keys '^+7'
Wait-Quiet
$shown = Use-Explorer 'shell:Downloads\rsfe'
Check 'so does a folder in Downloads' { $shown.Mode -eq 6 }
Go-To $folder
Remove-Item -Recurse "$downloads\rsfe", "$downloads\rsfe.txt"

# Settings that aren't shared.
$share = 'Share these settings with File Explorer'
Go-To "$looks\One"
Pick-Options @($share)
Check 'separate settings start as they were' { (Find-Item 'small.txt') -and (Get-View) -eq 0 }
Send-Keys '^+6'
Wait-Quiet
$shown = Use-Explorer "$looks\One"
Check 'and then leave File Explorer as it is' { $shown.Mode -eq 6 }
Go-To "$looks\Two"
Go-To "$looks\One"
Check 'while the app remembers its own' { (Find-Item 'small.txt') -and (Get-View) -eq 1 }
Pick-Options @($share)
Check 'sharing them again shows the folder as File Explorer does' { (Get-View) -eq 0 }

# One look for all folders, as an option.
$remember = "Remember each folder's view settings"
Pick-Options @($remember) '30-remember-option'
Send-Keys '^+5'
Check 'the view can be changed for all folders' { (Get-View) -eq 3 }
Go-To "$looks\Two"
Check 'and is then the same in the next one' { (Find-Item 'small.txt') -and (Get-View) -eq 3 }
Send-Keys '^+6'
Pick-Options @($remember)
Go-To "$looks\One"
Check 'each folder has its own again' { (Find-Item 'small.txt') -and (Get-View) -eq 0 }

# A folder that can't be read for a while.
Set-Content "$looks\One\later.txt" 'l'
Go-To $looks
$row = Find-Item 'One'
Click-Middle ($row.Left + 30) ($row.Top + $row.Height / 2)
icacls "$looks\One" /deny "${env:USERNAME}:(RD)" | Out-Null
Click-Item 'One'
Send-Keys '{ENTER}'
Check 'a folder that cannot be opened says why' {
    [Native]::MessageText('RS File Explorer') -like "*$looks\One is not accessible*Access is denied*"
}
Save-Screen '30-folder-refused'
Send-Keys '{ENTER}'
Check 'and is not gone to' {
    -not [Native]::MessageText('RS File Explorer') -and (Find-Item 'One') -and (Find-Item 'Two')
}
# The tab that was opened for it before has nowhere else to stay.
Send-Keys '^{TAB}'
Check 'in a tab of its own it is empty' { -not (Find-Item 'small.txt') -and -not (Find-Item 'Two') }
Send-Keys '^+5'
Wait-Quiet
icacls "$looks\One" /remove:d $env:USERNAME | Out-Null
Send-Keys '{F5}'
Check 'and has its own view once it can be' { (Find-Item 'later.txt') -and (Get-View) -eq 0 }
Send-Keys '^w'
Check 'its tab is closed' { Find-Item 'Two' }

# Apply to Folders and Reset Folders, on the View tab. These folders are of the same type, and the one
# that holds them isn't.
foreach ($name in 'Three', 'Four', 'Five') {
    New-Item -ItemType Directory "$looks\$name" | Out-Null
    Set-Content "$looks\$name\small.txt" 's'
    Set-Content "$looks\$name\big.txt" ('b' * 5000)
}
$applyButton = 'App&ly to Folders'
$resetButton = '&Reset Folders'
function Use-FolderViews([string] $button, [string] $answer = 'y', [string] $shot) {
    Open-Options 'View'
    if ($shot) { Save-Screen "$shot-tab" }
    Click-OptionButton $button
    Check "$($button -replace '&') asks first" { [Native]::MessageText('Folder Views') -like 'Do you want*' }
    if ($shot) { Save-Screen "$shot-question" }
    Send-Keys $answer
    Check 'the question closes' { $null -eq [Native]::MessageText('Folder Views') }
    Wait-Quiet
}
Go-To $looks
Send-Keys '^+5'
Check 'the folder of another type has a list' { (Find-Item 'Three') -and (Get-View) -eq 3 }
Go-To "$looks\One"
Send-Keys '^+2'
Click-Button 'Sort'
Click-Menu 'Descending'
Wait-Quiet
Use-FolderViews $applyButton 'n'
Click-Options @('Show status bar', 'Show status bar')
Send-Keys '{ENTER}'
Check 'Enter in the list is for OK, not for the button used before' {
    $null -eq [Native]::OptionButton('OK') -and $null -eq [Native]::MessageText('Folder Views')
}
Go-To "$looks\Three"
Check 'No to Apply to Folders changes nothing' { (Find-Item 'small.txt') -and (Get-View) -eq 1 }
Send-Keys '^+7'
Go-To "$looks\One"
Use-FolderViews $applyButton 'y' '30-apply'
Send-Keys '{ESC}'
Check 'Apply to Folders keeps the view of the folder itself' { (Find-Item 'small.txt') -and (Get-View) -eq 0 }
foreach ($name in 'Two', 'Three', 'Four') {
    Go-To "$looks\$name"
    Check "and gives it to $name" {
        (Get-View) -eq 0 -and (Get-Order) -like 'small.txt*big.txt'
    }
}
Save-Screen '30-applied'
Go-To $looks
Check 'but not to a folder of another type' { (Find-Item 'Three') -and (Get-View) -eq 3 }
foreach ($name in 'Two', 'Five') {
    $shown = Use-Explorer "$looks\$name"
    Check "File Explorer shows $name like that too" {
        $shown.Mode -eq 1 -and $shown.Icons -eq 96 -and $shown.Sort -like 'prop:-System.ItemNameDisplay;*'
    }
}
Go-To "$looks\Two"
Use-FolderViews $resetButton 'y' '30-reset'
Check 'Reset Folders shows details again at once' { (Get-View) -eq 1 }
Send-Keys '{ESC}'
Check 'sorted by name' { (Get-Order) -eq $byName }
Go-To "$looks\Three"
Check 'also in the other folders' { (Find-Item 'small.txt') -and (Get-View) -eq 1 }
Go-To $looks
Check 'but not in the one of another type' { (Find-Item 'Three') -and (Get-View) -eq 3 }
$shown = Use-Explorer "$looks\One"
Check 'and in File Explorer' { $shown.Mode -eq 4 -and $shown.Sort -like 'prop:System.ItemNameDisplay;*' }

# What File Explorer's own Apply to Folders writes: large icons, by size, for folders of documents.
$defaults = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Streams\Defaults'
$documents = '{7D49D726-3C21-4F05-99AA-FDC2C9474656}'
$applied = @'
1C000000000000000000000000000000000000000000000000000000F1F1F1F114000000000000000000000000000000D002
0000CC0200003153505305D5CDD59C2E1B10939708002B2CF9AE830000002200000000470072006F0075007000420079004B
00650079003A0046004D005400490044000000080000004E0000007B00420037003200350046003100330030002D00340037
00450046002D0031003000310041002D0041003500460031002D003000320036003000380043003900450045004200410043
007D0000000000330000002200000000470072006F00750070004200790044006900720065006300740069006F006E000000
13000000010000005B0000000A0000000053006F00720074000000420000001E000000700072006F00700034003200390034
00390036003700320039003500000000001C0000000100000030F125B7EF471A10A5F102608C9EEBAC0C000000FFFFFFFF25
0000001400000000470072006F0075007000560069006500770000000B000000FFFF00001B0000000A000000004D006F0064
00650000001300000001000000230000001200000000490063006F006E00530069007A00650000001300000060000000BD00
0000100000000043006F006C0049006E0066006F000000420000001E000000700072006F0070003400320039003400390036
0037003200390035000000000078000000FDDFDFFD100000000000000000000000040000001800000030F125B7EF471A10A5
F102608C9EEBAC0A0000001001000030F125B7EF471A10A5F102608C9EEBAC0E0000009000000030F125B7EF471A10A5F102
608C9EEBAC040000007800000030F125B7EF471A10A5F102608C9EEBAC0C000000500000002F0000001E0000000047007200
6F0075007000420079004B00650079003A00500049004400000013000000040000001F0000000E00000000460046006C0061
0067007300000013000000110020413100000020000000004C006F0067006900630061006C0056006900650077004D006F00
64006500000013000000030000000000000000000000
'@ -replace '\s'
$bytes = [byte[]] @(for ($i = 0; $i -lt $applied.Length; $i += 2) { [Convert]::ToByte($applied.Substring($i, 2), 16) })
New-Item $defaults -Force | Out-Null
Set-ItemProperty $defaults $documents $bytes
Go-To "$looks\Four"
Check "File Explorer's Apply to Folders counts here too" { (Find-Item 'small.txt') -and (Get-View) -eq 0 }
Use-FolderViews $resetButton
Send-Keys '{ESC}'
Check 'and Reset Folders undoes it' {
    (Get-View) -eq 1 -and $null -eq (Get-ItemProperty $defaults).$documents
}

# With separate settings, File Explorer keeps its own.
Go-To "$looks\One"
Pick-Options @($share)
Send-Keys '^+2'
Use-FolderViews $applyButton
Send-Keys '{ESC}'
Go-To "$looks\Two"
Check 'Apply to Folders works with separate settings' { (Find-Item 'small.txt') -and (Get-View) -eq 0 }
$shown = Use-Explorer "$looks\Two"
Check 'and then leaves File Explorer as it is' { $shown.Mode -eq 4 }
Send-Keys '^+7'
Go-To "$looks\One"
Use-FolderViews $resetButton
Send-Keys '{ESC}'
Go-To "$looks\Two"
Check 'so does Reset Folders' { (Find-Item 'small.txt') -and (Get-View) -eq 1 }
Pick-Options @($share)

Go-To "$env:SystemDrive\"
Send-Keys '%{UP}'
Check 'This PC is shown' { $app.Refresh(); $app.MainWindowTitle -like 'This PC*' }
Open-Options 'View'
Check 'there is nothing to apply from This PC' {
    [Native]::OptionButton($applyButton)[2] -eq 0 -and [Native]::OptionButton($resetButton)[2] -eq 0
}
Send-Keys '{ESC}'

Go-To $folder
Check 'the test folder is shown after the folder views' { Find-Item 'one.txt' }
Remove-Item -Recurse $looks
