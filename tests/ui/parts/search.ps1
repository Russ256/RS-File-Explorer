# Search. Windows Search is off on this computer, so this goes through the files.
Set-Content "$folder\Alpha\Inner\deep report.txt" 'deep'
Send-Keys '^f'
Send-Keys 'report{ENTER}'
Check 'search finds a file in a subfolder' { (Find-Item 'deep report.txt') -and -not (Find-Item 'one.txt') }
Check 'the title says what was searched for' {
    $app.Refresh()
    $app.MainWindowTitle -like 'report - Search Results in rsfe-test-*'
}
Wait-Quiet 250
Save-Screen '10-search-results'
Click-SearchButton
Check 'the cross closes a search that has finished' {
    $app.Refresh()
    $app.MainWindowTitle -like 'rsfe-test-*' -and (Find-Item 'one.txt')
}
Send-Keys '%{LEFT}'
Check 'Back opens it again' { (Find-Item 'deep report.txt') -and -not (Find-Item 'one.txt') }
Set-Content "$folder\top report.txt" 'top'
Click-Button 'Search options'
Save-Screen '10-search-options'
Click-Menu 'Current folder'
Check 'Current folder leaves out the subfolders' {
    (Find-Item 'top report.txt') -and -not (Find-Item 'deep report.txt')
}
Wait-Search
Check 'and still does when it has finished' {
    (Find-Item 'top report.txt') -and -not (Find-Item 'deep report.txt')
}
Save-Screen '10-search-current-folder'
Check 'its temporary file is gone' { -not (Test-Path "$env:TEMP\rs-file-explorer-*.search-ms") }
Click-Button 'Close search'
Send-Keys '^f'
Send-Keys 'report{ENTER}'
Check 'the next search is of the current folder too' {
    (Find-Item 'top report.txt') -and -not (Find-Item 'deep report.txt')
}
Remove-Item "$folder\top report.txt"
Click-Button 'Search options'
Click-Menu 'All subfolders'
Check 'All subfolders searches them again' {
    (Find-Item 'deep report.txt') -and -not (Find-Item 'top report.txt')
}
Click-Item 'deep report.txt'
Send-Keys '{F2}'
Wait-Naming
Send-Keys '^a'
Send-Keys 'renamed.txt{ENTER}'
Check 'rename a search result' { (Test-Path "$folder\Alpha\Inner\renamed.txt") -and (Find-Item 'renamed.txt') }
Undo-Last
Check 'undo that' { (Test-Path "$folder\Alpha\Inner\deep report.txt") -and (Find-Item 'deep report.txt') }
Click-Item 'deep report.txt'
Send-Keys '{DELETE}'
if (-not (Wait-For { -not (Test-Path "$folder\Alpha\Inner\deep report.txt") } 3)) { Send-Keys '{ENTER}' }
Check 'delete a search result' {
    -not (Test-Path "$folder\Alpha\Inner\deep report.txt") -and -not (Find-Item 'deep report.txt')
}
Undo-Last
Check 'undo a delete there' { Test-Path "$folder\Alpha\Inner\deep report.txt" }
Check 'undo puts it back in the results' { Find-Item 'deep report.txt' }
Click-Item 'deep report.txt' -Right
Save-Screen '11-search-result-menu'
Click-Menu 'Open file location'
Check 'Open file location goes to its folder' {
    $app.Refresh()
    $app.MainWindowTitle -like 'Inner - *' -and (Find-Item 'deep report.txt')
}
Send-Keys '%{LEFT}'
Check 'Back returns to the results' {
    $app.Refresh()
    $app.MainWindowTitle -like 'report - Search Results*' -and (Find-Item 'deep report.txt')
}
Send-Keys '^+8'
Wait-Quiet 250
Save-Screen '12-search-results-in-content-view'
Send-Keys '^+6'
Send-Keys '^f'
Send-Keys 'zzznone{ENTER}'
Check 'a search can find nothing' { -not [Native]::Rows($app.MainWindowHandle) }
Wait-Search
Save-Screen '13-nothing-found'
Send-Keys '%{LEFT}'
Check 'Back returns to the search before it' {
    $app.Refresh()
    $app.MainWindowTitle -like 'report - Search Results*' -and (Find-Item 'deep report.txt')
}
Set-Content "$folder\late report.txt" 'late'
Send-Keys '{F5}'
Check 'F5 searches again' { Find-Item 'late report.txt' }
Remove-Item "$folder\late report.txt"
Check 'a result that another app deletes goes from the list' {
    (Find-Item 'deep report.txt') -and -not (Find-Item 'late report.txt')
}
Click-Button 'Close search'
Check 'Close search goes back to the folder' {
    $app.Refresh()
    $app.MainWindowTitle -like 'rsfe-test-*' -and (Find-Item 'one.txt')
}
Save-Screen '13-search-closed'

# Results that are in different folders, dragged together.
New-Item -ItemType Directory "$folder\drag to" | Out-Null
Set-Content "$folder\drag 1.txt" '1'
Set-Content "$folder\Alpha\Inner\drag 2.txt" '2'
Send-Keys '^f'
Send-Keys '"drag"{ENTER}'
Check 'a search with quotes' { (Find-Item 'drag to') -and (Find-Item 'drag 1.txt') -and (Find-Item 'drag 2.txt') }
Wait-Search
Click-Item 'drag 1.txt'
Send-Keys '+{DOWN}'
Drag-Item 'drag 1.txt' 'drag to' '13-dragging-results'
Check 'dragging results moves them from their own folders' {
    (Test-Path "$folder\drag to\drag 1.txt") -and (Test-Path "$folder\drag to\drag 2.txt") -and
        -not (Test-Path "$folder\drag 1.txt") -and -not (Test-Path "$folder\Alpha\Inner\drag 2.txt")
}
Click-Button 'Close search'
Remove-Item -Recurse "$folder\drag to"

# The filters of Search options go into the text.
Send-Keys '^f'
Send-Keys '*.*{ENTER}'
Check 'a search for everything' { (Find-Item 'picture.png') -and (Find-Item 'one.txt') }
Click-Button 'Search options'
Click-Menu 'Kind'
Check-MenuSpacing 'Search options, Kind'
Save-Screen '13-search-kinds'
Click-Menu 'Picture'
Check 'Kind shows pictures only' { (Find-Item 'picture.png') -and -not (Find-Item 'one.txt') }
Click-Button 'Search options'
Click-Menu 'Size'
Click-Menu 'Tiny (0 - 16 KB)'
Check 'Size is added to it' {
    $app.Refresh()
    $app.MainWindowTitle -like '*kind:=picture size:tiny - *' -and
        (Find-Item 'picture.png') -and -not (Find-Item 'one.txt')
}
Click-Button 'Search options'
Click-Menu 'Date modified'
Click-Menu 'Last year'
Check 'and Date modified' { -not [Native]::Rows($app.MainWindowHandle) }
Click-Button 'Search options'
Click-Menu 'Date modified'
Save-Screen '13-search-dates'
Click-Menu 'Today'
Check 'another date takes its place' {
    $app.Refresh()
    $app.MainWindowTitle -like '*size:tiny datemodified:today - *' -and (Find-Item 'picture.png')
}
Save-Screen '13-search-filtered'
Click-Button 'Close search'
Send-Keys '^f'
Send-Keys '*t*{ENTER}'
Check 'the next search has the same filters' {
    $app.Refresh()
    $app.MainWindowTitle -like '*datemodified:today kind:=picture size:tiny - *' -and
        (Find-Item 'picture.png') -and -not (Find-Item 'one.txt')
}
Click-Button 'Search options'
Click-Menu 'Size'
Save-Screen '13-search-sizes'
Click-Menu 'Any size'
Check 'Any size takes that filter away' {
    $app.Refresh()
    $app.MainWindowTitle -like '*datemodified:today kind:=picture - *'
}
Send-Keys '^f'
Send-Keys '*t*{ENTER}'
Check 'deleting the filters from the text does too' { (Find-Item 'one.txt') }
Click-Button 'Close search'
Send-Keys '^f'
Send-Keys '*o*{ENTER}'
Check 'and they stay away' {
    $app.Refresh()
    $app.MainWindowTitle -like '`*o`* - Search Results*' -and (Find-Item 'one.txt')
}
Click-Button 'Close search'
Check 'back from the filters' { Find-Item 'one.txt' }

# File contents and System files are Windows' own settings.
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\Search'
Set-Content "$folder\inside.txt" 'zebraword'
Send-Keys '^f'
Send-Keys 'zebraword{ENTER}'
Wait-Search
Check 'a search is not of what is in the files' { -not (Find-Item 'inside.txt') }
Click-Button 'Search options'
Click-Menu 'File contents'
Check 'File contents searches that too' { Find-Item 'inside.txt' }
Check 'and is the setting Explorer has' {
    (Get-ItemProperty "$key\PrimaryProperties\UnindexedLocations").SearchOnly -eq 0
}
Click-Button 'Search options'
Save-Screen '13-search-contents'
Click-Menu 'File contents'
Check 'it can be turned off again' { -not (Find-Item 'inside.txt') }
Click-Button 'Search options'
Click-Menu 'System files'
Check 'System files is on until it is turned off' {
    (Get-ItemProperty "$key\Preferences").SystemFolders -eq 0
}
Click-Button 'Search options'
Click-Menu 'System files'
Check 'and can be turned on again' {
    (Get-ItemProperty "$key\Preferences").SystemFolders -eq 1
}
Click-Button 'Search options'
Click-Menu 'Change indexed locations'
Check 'Change indexed locations opens Indexing Options' {
    $null -ne [Native]::MessageText('Indexing Options')
}
Start-Sleep 1
Save-Screen '13-search-indexing'
Send-Keys '{ESC}'
Check 'Indexing Options closes' { $null -eq [Native]::MessageText('Indexing Options') }
Click-Button 'Close search'

# The Search tab of Folder Options, whose settings are Windows' own too.
$boxes = @{
    Index = "&Don't use the index when searching in file folders for system files (searches might take longer)"
    System = 'Include s&ystem directories'
    Archives = 'Include &compressed files (ZIP, CAB...)'
    Contents = 'Always &search file names and contents (this might take several minutes)'
}
function Get-Boxes { "$('Index', 'System', 'Archives', 'Contents' | ForEach-Object { [Native]::OptionButton($boxes[$_])[3] })" }
New-Item -ItemType Directory "$folder\packing\In zebraword" | Out-Null
Set-Content "$folder\packing\In zebraword\zebraword packed.txt" 'packed'
Set-Content "$folder\packing\zebraword run.bat" '@echo ran'
# Not with Compress-Archive, which puts \ in the names here. Windows can't delete such files.
& "$env:SystemRoot\System32\tar.exe" -a -c -f "$folder\pack.zip" -C "$folder\packing" 'In zebraword' 'zebraword run.bat'
Remove-Item -Recurse "$folder\packing"
Set-Content "$folder\pack.zip" -Stream 'Zone.Identifier' "[ZoneTransfer]`r`nZoneId=3"
Set-Content "$folder\zebraword plain.txt" 'plain'
Send-Keys '^f'
Send-Keys 'zebraword{ENTER}'
Check 'a search is not of what is in ZIP files' {
    (Find-Item 'zebraword plain.txt') -and -not (Find-Item 'zebraword packed.txt')
}
Open-Options 'Search'
Check 'the Search tab starts with what Windows has' { (Get-Boxes) -eq '0 1 0 0' }
Save-Screen '13-options-search'
Click-OptionButton $boxes.Archives
Send-Keys '{ENTER}'
Check 'ticking compressed files searches again, in them too' {
    (Find-Item 'zebraword packed.txt') -and (Find-Item 'In zebraword') -and (Find-Item 'zebraword plain.txt')
}
Check 'only that setting was written' {
    (Get-Setting 'ArchivedFiles' 'Search\Preferences') -eq 1 -and
        $null -eq (Get-Setting 'WholeFileSystem' 'Search\Preferences')
}
Wait-Quiet 250
Save-Screen '13-search-in-zip'
Click-Item 'zebraword run.bat' -Right
Check 'a script in a ZIP file has no Run as administrator' {
    (Find-MenuItem 'Open') -and -not (Find-MenuItem 'Run as administrator')
}
Send-Keys '{ESC}'
Click-Item 'zebraword packed.txt' -Right
Check 'what is in a ZIP file can be opened' { Find-MenuItem 'Open' }
Check 'but not deleted, renamed or cut' {
    -not (Get-MenuButtons)
}
Save-Screen '13-search-in-zip-menu'
Click-Menu 'Show more options'
Check 'Show more options opens for what is in a ZIP file' {
    (Find-MenuItem 'Properties') -and -not (Find-MenuItem 'Show more options')
}
Save-Screen '13-search-in-zip-more-options'
[System.Windows.Forms.Clipboard]::Clear()
Click-Menu 'Copy'
Check 'and Copy there, which the app leaves to Windows, copies the file' {
    [System.Windows.Forms.Clipboard]::ContainsData('Shell IDList Array')
}
Start-Sleep 12
Check 'which can still be pasted after a while' {
    [System.Windows.Forms.Clipboard]::ContainsData('FileContents')
}
[System.Windows.Forms.Clipboard]::Clear()
Click-Item 'zebraword packed.txt' -Right
Click-Menu 'Properties'
Start-Sleep 1
Save-Screen '13-search-in-zip-properties'
Send-Keys '{ESC}'
Focus-App
Click-Item 'zebraword packed.txt'
Send-Keys '{ENTER}'
$opened = { Get-Process | Where-Object { $_.Id -ne $app.Id -and $_.MainWindowTitle -like '*zebraword packed*' } }
Check 'Enter opens it with its app' $opened
Start-Sleep 1
Save-Screen '13-search-in-zip-opened'
& $opened | Stop-Process
$unpacked = @(Get-ChildItem -Recurse -File "$env:TEMP\RS File Explorer")
Check 'it was unpacked for that, marked as from the internet like the ZIP file' {
    $unpacked.Count -eq 1 -and $unpacked[0].IsReadOnly -and (Get-Content $unpacked[0].FullName) -eq 'packed' -and
        (Get-Content $unpacked[0].FullName -Stream 'Zone.Identifier') -contains 'ZoneId=3'
}
Remove-Item -Recurse -Force "$env:TEMP\RS File Explorer"
Focus-App
Click-Item 'In zebraword'
Send-Keys '{ENTER}'
$shown = { (New-Object -ComObject Shell.Application).Windows() | Where-Object LocationName -eq 'In zebraword' }
Check 'Explorer shows a folder in a ZIP file' $shown
Start-Sleep 1
Save-Screen '13-search-in-zip-folder'
& $shown | ForEach-Object { $_.Quit() }
Wait-For { -not (& $shown) } | Out-Null
Focus-App
Click-Item 'zebraword packed.txt' -Right
Click-Menu 'Open file location'
Check 'Open file location goes to the ZIP file' {
    $app.Refresh()
    $app.MainWindowTitle -like 'rsfe-test-*' -and (Find-Item 'pack.zip')
}
Send-Keys '%{LEFT}'
Check 'Back searches again' { Find-Item 'zebraword packed.txt' }
# What the app leaves to Windows on the menu with all the options.
Click-Item 'zebraword packed.txt' -Right
Click-Menu 'Show more options'
Click-Menu 'Cut'
Check 'Cut there cuts a file in a ZIP file' {
    [System.Windows.Forms.Clipboard]::ContainsData('FileContents') -and (Test-Cut)
}
[System.Windows.Forms.Clipboard]::Clear()
Add-Type -AssemblyName System.IO.Compression.FileSystem
$inZip = {
    $zip = [System.IO.Compression.ZipFile]::OpenRead("$folder\pack.zip")
    try { $zip.Entries.Name -contains 'zebraword packed.txt' } finally { $zip.Dispose() }
}
Check 'the file is in the ZIP file' $inZip
Click-Item 'zebraword packed.txt' -Right
Click-Menu 'Show more options'
Click-Menu 'Delete'
# Looking in the ZIP file meanwhile would keep Windows from changing it.
$length = (Get-Item "$folder\pack.zip").Length
$smaller = { (Get-Item "$folder\pack.zip").Length -lt $length }
Confirm-Delete $smaller '13-delete-in-zip-question'
Wait-For $smaller | Out-Null
Check 'and Delete there deletes it' { -not (& $inZip) }
Focus-App
Check 'the processes that did that have ended' { Wait-For { @(Get-Process $appName).Count -eq 1 } 25 }
Open-Options 'Search'
Check 'the Search tab remembers it' { (Get-Boxes) -eq '0 1 1 0' }
Click-OptionButton $boxes.Archives
Click-OptionButton $boxes.Contents
Click-OptionButton $boxes.System
Click-OptionButton $boxes.Index
Send-Keys '{ENTER}'
Check 'ticking names and contents looks inside files' {
    (Find-Item 'inside.txt') -and -not (Find-Item 'zebraword packed.txt')
}
Check 'all four are the settings Explorer has' {
    (Get-Setting 'WholeFileSystem' 'Search\Preferences') -eq 1 -and
        (Get-Setting 'SystemFolders' 'Search\Preferences') -eq 0 -and
        (Get-Setting 'ArchivedFiles' 'Search\Preferences') -eq 0 -and
        (Get-Setting 'SearchOnly' 'Search\PrimaryProperties\UnindexedLocations') -eq 0
}
Open-Options 'Search'
Check 'and are ticked so' { (Get-Boxes) -eq '1 0 0 1' }
foreach ($box in 'Contents', 'System', 'Index') { Click-OptionButton $boxes[$box] }
Send-Keys '{ENTER}'
Check 'without them only names are searched' {
    (Find-Item 'zebraword plain.txt') -and -not (Find-Item 'inside.txt')
}
Click-Button 'Close search'
Remove-Item "$folder\inside.txt", "$folder\pack.zip", "$folder\zebraword plain.txt"

# A long search is a process of its own, which stops when the search is left.
Send-Keys '^l'
Send-Keys "$env:SystemRoot{ENTER}"
Send-Keys '^f'
Send-Keys 'zzznone{ENTER}'
Check 'a long search goes on by itself' { @(Get-Process $appName).Count -eq 2 }
Save-Screen '14-searching'
Click-SearchButton
Check 'the cross stops it' { @(Get-Process $appName).Count -eq 1 }
Check 'and stays on the search' {
    $app.Refresh()
    $app.MainWindowTitle -like 'zzznone - Search Results*'
}
Save-Screen '14-search-stopped'
Click-SearchButton
Check 'a second click closes it' { Find-Item 'System32' }
Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'back in the folder' { Find-Item 'one.txt' }
