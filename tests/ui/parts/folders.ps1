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
function Get-Order { @([Native]::Rows($app.MainWindowHandle) | Sort-Object Top | ForEach-Object Name) -join ' ' }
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
icacls "$looks\One" /deny "${env:USERNAME}:(RD)" | Out-Null
Go-To "$looks\One"
Check 'a folder that cannot be read is empty' { -not (Find-Item 'small.txt') -and -not (Find-Item 'Two') }
Send-Keys '^+5'
Wait-Quiet
icacls "$looks\One" /remove:d $env:USERNAME | Out-Null
Send-Keys '{F5}'
Check 'and has its own view once it can be' { (Find-Item 'later.txt') -and (Get-View) -eq 0 }

Go-To $folder
Check 'the test folder is shown after the folder views' { Find-Item 'one.txt' }
Remove-Item -Recurse $looks
