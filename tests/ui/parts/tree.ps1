# New folders in the navigation pane, whose branches show them at once.

# The names of the folders in a branch of the navigation pane.
function Get-Branch([string] $name) { @([Native]::Branch($app.MainWindowHandle, $name)) }
function Test-Branch([string] $name, [string[]] $inside) { "$(Get-Branch $name)" -eq "$inside" }

# Goes to a folder that is in the navigation pane, and opens its branch.
function Open-Branch([string] $path) {
    Click-InTree (Split-Path $path -Leaf)
    Send-Keys '{RIGHT}'
}

New-Item -ItemType Directory "$folder\Branch\First\Deep", "$folder\Branch\Second" | Out-Null
$leaf = Split-Path $folder -Leaf
Open-Branch $folder
Check 'an open branch shows a folder that another program makes' { Find-InTree 'Branch' }
Open-Branch "$folder\Branch"
Check 'a branch opens' { Test-Branch 'Branch' 'First', 'Second' }

# In the folder being shown.
Send-Keys '^+n'
Check 'a new folder is in the navigation pane while it is named' { Test-Branch 'Branch' 'First', 'New folder', 'Second' }
Wait-Naming
Save-Screen '30-new-folder-in-tree'
Send-Keys 'Named{ENTER}'
Check 'and gets its name there' { Test-Branch 'Branch' 'First', 'Named', 'Second' }

# In a branch that lost all its folders while it was open.
Open-Branch "$folder\Branch\First"
Check 'a branch in it opens' { Test-Branch 'First' 'Deep' }
Remove-Item "$folder\Branch\First\Deep"
Check 'a branch loses its last folder' { (Get-Branch 'First').Count -eq 0 }
Send-Keys '^+n'
Wait-Naming
Send-Keys 'Anew{ENTER}'
Save-Screen '30-new-folder-in-emptied'
Check 'an emptied branch shows a new folder' { Test-Branch 'First' 'Anew' }

# In a folder whose branch was never opened.
Click-InTree 'Second'
Send-Keys '^+n'
Wait-Naming
Send-Keys 'Inside{ENTER}'

# For about three seconds after a rename, Windows doesn't tell what other programs do, and it can
# lose it. The app looks for itself, so it is sooner.
New-Item -ItemType Directory "$folder\Branch\After" | Out-Null
Set-Content "$folder\Branch\Second\after.txt" 'x'
$soon = [System.Diagnostics.Stopwatch]::StartNew()
Check 'a folder made just after a rename is in the navigation pane' { (Get-Branch 'Branch') -contains 'After' }
Check 'and a file in the list' { Find-Item 'after.txt' }
Check 'without waiting for Windows' { $soon.ElapsedMilliseconds -lt 2500 }
Remove-Item "$folder\Branch\Second\after.txt"
Check 'a new folder leaves a closed branch closed' { -not [Native]::IsOpen($app.MainWindowHandle, 'Second') }

# In open branches other than that of the folder being shown.
New-Item -ItemType Directory "$folder\Branch\Beside" | Out-Null
Check 'a folder made beside the one shown is in the navigation pane' { (Get-Branch 'Branch') -contains 'Beside' }
Remove-Item "$folder\Branch\Beside"
Check 'and goes when it is deleted' { (Get-Branch 'Branch') -notcontains 'Beside' }
# In File Explorer, which tells the other programs.
$shell = New-Object -ComObject Shell.Application
function Get-Explorer { $shell.Windows() | Where-Object { "$($_.Document.Folder.Self.Path)" -eq $folder } | Select-Object -First 1 }
Start-Process explorer.exe $folder
if (-not (Wait-For { Get-Explorer } 15)) { throw "File Explorer doesn't open" }
$explorer = Get-Explorer
Wait-For { [Native]::SetForegroundWindow([IntPtr] $explorer.HWND) | Out-Null; [Native]::GetForegroundWindow() -eq [IntPtr] $explorer.HWND } | Out-Null
Start-Sleep 1
[System.Windows.Forms.SendKeys]::SendWait('^+n')
Check 'File Explorer makes a folder' { Test-Path "$folder\New folder" }
Check 'a folder made further up in File Explorer is in the navigation pane' { (Get-Branch $leaf) -contains 'New folder' }
Save-Screen '30-made-in-explorer'
Start-Sleep 1
[System.Windows.Forms.SendKeys]::SendWait('Far{ENTER}')
Check 'File Explorer names it' { Test-Path "$folder\Far" }
Check 'and so is the name it gets there' { (Get-Branch $leaf) -contains 'Far' -and (Get-Branch $leaf) -notcontains 'New folder' }
$explorer.Quit()
Focus-App
$shell.NameSpace($folder).ParseName('Far').Name = 'Farther'
$places = @([Native]::TreeRows($app.MainWindowHandle) | Where-Object Name -eq $leaf).Count
Write-Host "      the test folder is in the navigation pane $places times"
Check 'and its new name' { (Get-Branch $leaf) -contains 'Farther' -and (Get-Branch $leaf) -notcontains 'Far' }
Check 'the folder shown stays the same' { $app.Refresh(); $app.MainWindowTitle -like '*Second*' }
# As a command prompt makes them, which tells nobody.
$other = Start-Process notepad.exe -PassThru
Wait-For { $other.Refresh(); $other.MainWindowHandle -ne 0 -and [Native]::GetForegroundWindow() -eq $other.MainWindowHandle } | Out-Null
New-Item -ItemType Directory "$folder\Quiet" | Out-Null
Focus-App
Check 'one made without telling is there when the app is used again' { (Get-Branch $leaf) -contains 'Quiet' }
$other | Stop-Process

# Branches that were read mustn't keep other programs from renaming what they are in.
Click-InTree $leaf
Wait-Quiet
try { [System.IO.Directory]::Move("$folder\Branch", "$folder\Trunk") } catch { Write-Host "      $_" }
Check 'another program can rename a folder with open branches in it' { (Test-Path "$folder\Trunk") -and (Find-InTree 'Trunk') }

# Leave things as they were.
Get-ChildItem $folder -Directory | Where-Object Name -in 'Trunk', 'Branch', 'Farther', 'Quiet', 'Far', 'New folder' | Remove-Item -Recurse
Check 'the branches go' { -not (Find-InTree 'Trunk') -and -not (Find-InTree 'Farther') }
Send-Keys '{LEFT}'
Click-Item 'one.txt'

# Dropped between the links, a folder gets one, as in Explorer.
Click-InTree $leaf
$folderLink = {
    $names = @([Native]::TreeRows($app.MainWindowHandle).Name)
    $place = [array]::IndexOf($names, 'Alpha')
    $place -ge 0 -and $place -lt [array]::IndexOf($names, 'This PC')
}
# The edge under a link, once it is in sight.
$under = {
    [Native]::ShowRow($app.MainWindowHandle, 'Downloads')
    Wait-Quiet
    Find-InTree 'Downloads'
}
$row = & $under
Drag-ItemTo 'one.txt' ($row.Left + 40) ($row.Top + $row.Height - 2) '30-dragging-file-between-links'
Check 'a file dropped between the links stays where it is' { (Test-Path "$folder\one.txt") -and (Find-Item 'one.txt') }
$row = & $under
Drag-ItemTo 'Alpha' ($row.Left + 40) ($row.Top + $row.Height - 2) '30-dragging-between-links'
Check 'a folder dropped between the links is pinned' $folderLink
Check 'and stays where it is' { Test-Path "$folder\Alpha" }
Click-Item 'Alpha' -Right
Click-Menu 'Unpin from Quick access'
Check 'and can be unpinned' { -not (& $folderLink) }
