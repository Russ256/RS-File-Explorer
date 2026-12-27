# Pasting and dropping files where the names are taken: Windows asks whether to replace or skip them.
$there = "$folder\Taken"
New-Item -ItemType Directory $there | Out-Null

# The windows in which Windows asks, or shows the progress of a copy.
function Get-CopyWindows {
    $kind = New-Object System.Windows.Automation.PropertyCondition (
        [System.Windows.Automation.AutomationElement]::ProcessIdProperty), $app.Id
    $all = [System.Windows.Automation.AutomationElement]::RootElement.FindAll('Children', $kind)
    # A window with an owner is under that one.
    $main = [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
    @($all) + @($main.FindAll('Children', [System.Windows.Automation.Condition]::TrueCondition)) |
        Where-Object { $_.Current.ClassName -in 'OperationStatusWindow', '#32770' }
}
function Get-CopyParts {
    Get-CopyWindows | ForEach-Object {
        $_.FindAll('Descendants', [System.Windows.Automation.Condition]::TrueCondition)
    }
}
function Find-Choice([string] $pattern) {
    Get-CopyParts | Where-Object { $_.Current.Name -match $pattern -and -not $_.Current.BoundingRectangle.IsEmpty } |
        Select-Object -First 1
}
function Write-CopyParts {
    Get-CopyParts | ForEach-Object {
        Write-Host "      $($_.Current.ControlType.ProgrammaticName) $($_.Current.ClassName): $($_.Current.Name)"
    }
}
# Picks one of the answers, once the question is there.
function Click-Choice([string] $pattern, [string] $shot) {
    $found = Wait-For { Find-Choice $pattern }
    if ($shot) { Save-Screen $shot }
    if (-not $found) {
        Write-CopyParts
        Save-Screen 'missing-choice'
        throw "Windows doesn't offer $pattern"
    }
    $box = (Find-Choice $pattern).Current.BoundingRectangle
    Click-At ($box.Left + [Math]::Min(40, $box.Width / 2)) ($box.Top + $box.Height / 2)
}
$replace, $skip, $compare = '^Replace the file', '^Skip th', '^(Compare info|Let me decide)'
function Wait-Answered([string] $what) {
    Check "the question is gone after $what" { -not (Get-CopyWindows) }
    Focus-App
}
# Puts a file in the folder and another with its name in the one inside.
function New-Pair([string] $name) {
    Set-Content "$folder\$name" 'new'
    Set-Content "$there\$name" 'old'
}
function Get-Old([string] $name) { Get-Content "$there\$name" -ErrorAction SilentlyContinue }
function Paste-There {
    Click-Item 'Taken' -Right
    Click-MenuButton 'Paste'
}

# Dropping.
New-Pair 'dropped.txt'
Click-Item 'dropped.txt'
Drag-Item 'dropped.txt' 'Taken'
Click-Choice $skip '22-replace-or-skip'
Wait-Answered 'skipping'
Check 'skipping a dropped file changes nothing' {
    (Get-Old 'dropped.txt') -eq 'old' -and (Get-Content "$folder\dropped.txt") -eq 'new' -and
        @(Get-ChildItem $there).Count -eq 1
}
Drag-Item 'dropped.txt' 'Taken'
Check 'it asks again' { Find-Choice $replace }
Send-Keys '{ESC}'
Wait-Answered 'cancelling'
Check 'cancelling changes nothing' {
    (Get-Old 'dropped.txt') -eq 'old' -and (Get-Content "$folder\dropped.txt") -eq 'new' -and
        @(Get-ChildItem $there).Count -eq 1
}
Drag-Item 'dropped.txt' 'Taken'
Click-Choice $replace
Wait-Answered 'replacing'
Check 'Replace puts the dropped file there' {
    (Get-Old 'dropped.txt') -eq 'new' -and -not (Test-Path "$folder\dropped.txt") -and
        @(Get-ChildItem $there).Count -eq 1
}
Check 'and it goes from the list' { -not (Find-Item 'dropped.txt') }
Undo-Last
Check 'undo moves it back' {
    (Get-Content "$folder\dropped.txt" -ErrorAction SilentlyContinue) -eq 'new' -and (Find-Item 'dropped.txt') -and
        -not (Test-Path "$there\dropped.txt")
}
Remove-Item "$folder\dropped.txt"

# Pasting, with something else done before it.
New-Pair 'pasted.txt'
Click-Item 'pasted.txt'
Send-Keys '^c'
Send-Keys '^v'
Check 'a copy in the same folder gets a new name without a question' {
    (Test-Path "$folder\pasted - Copy.txt") -and -not (Get-CopyWindows)
}
Paste-There
Click-Choice $skip
Wait-Answered 'skipping a paste'
Check 'skipping a pasted file leaves the old one' { (Get-Old 'pasted.txt') -eq 'old' }
Undo-Last
Check 'undo then undoes what was done before, not the skipped file' {
    -not (Test-Path "$folder\pasted - Copy.txt") -and (Get-Old 'pasted.txt') -eq 'old'
}
Click-Item 'pasted.txt'
Send-Keys '^c'
Paste-There
Click-Choice $replace
Wait-Answered 'replacing with a paste'
Check 'Replace puts the pasted file there' { (Get-Old 'pasted.txt') -eq 'new' }
Send-Keys '^z'
Start-Sleep 1 # nothing shows that nothing was done
Check 'undo leaves a file that replaced another' {
    (Get-Old 'pasted.txt') -eq 'new' -and (Test-Path "$folder\pasted.txt")
}

# Keeping both.
Set-Content "$there\pasted.txt" 'old'
Click-Item 'pasted.txt'
Send-Keys '^c'
Paste-There
Click-Choice $compare
Check 'the files can be compared' { Get-CopyParts | Where-Object { $_.Current.ControlType.ProgrammaticName -like '*CheckBox' } }
Write-CopyParts
Save-Screen '22-compare'
foreach ($side in '^Files from', '^Files already in') { Click-Choice $side }
Save-Screen '22-keep-both'
Click-Choice '^Continue$'
Wait-Answered 'keeping both'
Check 'both files can be kept' {
    (Get-Old 'pasted.txt') -eq 'old' -and (Get-Old 'pasted (2).txt') -eq 'new'
}
Undo-Last
Check 'undo takes away only the new one' {
    (Get-Old 'pasted.txt') -eq 'old' -and -not (Test-Path "$there\pasted (2).txt")
}
Remove-Item "$folder\pasted.txt"

# A cut file that is skipped can be pasted elsewhere.
New-Pair 'cut.txt'
Click-Item 'cut.txt'
Send-Keys '^x'
Paste-There
Click-Choice $skip
Wait-Answered 'skipping a cut file'
Check 'a cut file that is skipped stays cut' { (Test-Cut) -and (Test-Path "$folder\cut.txt") -and (Get-Old 'cut.txt') -eq 'old' }
Remove-Item "$there\cut.txt"
Paste-There
Check 'and can still be pasted' { (Get-Old 'cut.txt') -eq 'new' -and -not (Test-Path "$folder\cut.txt") }

# A folder is added to one with its name.
New-Item -ItemType Directory "$folder\Both", "$there\Both" | Out-Null
Set-Content "$folder\Both\new.txt" 'new'
Set-Content "$there\Both\old.txt" 'old'
Click-Item 'Both'
Send-Keys '^c'
Paste-There
if (-not (Wait-For { Test-Path "$there\Both\new.txt" } 3)) {
    Save-Screen '22-merge-question'
    Write-CopyParts
    Click-Choice '^(Yes|Replace)'
}
Wait-Answered 'adding to a folder'
Check 'a folder is added to one with its name' {
    (Get-Content "$there\Both\new.txt") -eq 'new' -and (Get-Content "$there\Both\old.txt") -eq 'old'
}
Send-Keys '^z'
Start-Sleep 1
Check 'undo leaves the folder that was there' { (Get-Content "$there\Both\old.txt") -eq 'old' }

# Dropping on a mapped network drive, in the navigation pane.
New-Item -ItemType Directory "$there\Share" | Out-Null
$share = "\\localhost\$("$there\Share" -replace ':', '$')"
net.exe use R: $share /persistent:no | Out-Host
try {
    $drive = { [Native]::TreeRows($app.MainWindowHandle).Name | Where-Object { $_ -like '*(R:)' } | Select-Object -First 1 }
    Check 'the mapped drive is in the tree' { & $drive }
    Set-Content "$folder\mapped.txt" 'new'
    Set-Content 'R:\mapped.txt' 'old'
    Check 'the file to drop is listed' { Find-Item 'mapped.txt' }
    foreach ($choice in $skip, $replace) {
        Drag-Item 'mapped.txt' (& $drive) -InTree
        Click-Choice $choice '22-mapped-drive'
        Wait-Answered "$(if ($choice -eq $skip) { 'skipping' } else { 'replacing' }) on a mapped drive"
        $wanted = if ($choice -eq $skip) { 'old' } else { 'new' }
        Check "the mapped drive then has the $wanted file, and only that" {
            (Get-Content 'R:\mapped.txt') -eq $wanted -and @(Get-ChildItem 'R:\').Count -eq 1 -and
                (Test-Path "$folder\mapped.txt")
        }
    }
} finally {
    net.exe use R: /delete /y | Out-Host
}
Check 'the mapped drive goes from the tree' { -not (& $drive) }
Remove-Item "$folder\mapped.txt"

# The new names have the extension even if it isn't shown.
Set-Content "$folder\hidden end.txt" 'x'
Check 'the file is listed' { Find-Item 'hidden end.txt' }
Set-Setting 'HideFileExt' 1
Check 'its extension is hidden' { Find-Item 'hidden end' }
Click-Item 'hidden end'
Send-Keys '^c'
Send-Keys '^v'
Check 'a copy has the right name with extensions hidden' { Test-Path "$folder\hidden end - Copy.txt" }
Set-Setting 'HideFileExt' 0
Check 'extensions are shown again' { Find-Item 'hidden end - Copy.txt' }

[System.Windows.Forms.Clipboard]::Clear()
Remove-Item -Recurse $there, "$folder\Both", "$folder\hidden end*"
Check 'the folder is as it was' { (Find-Item 'one.txt') -and -not (Find-Item 'Taken') -and -not (Find-Item 'Both') }
