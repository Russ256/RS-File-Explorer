# The details pane, on the right.

# The lines of text in it, or nothing while it is hidden.
function Get-Details {
    $pane = [Native]::DetailsPane($app.MainWindowHandle)
    if ($pane) { $pane.Name -split "`r`n" }
}
function Click-Part($part) { Click-At ($part.Left + $part.Width / 2) ($part.Top + $part.Height / 2) }
function Click-Details { Click-Part ([Native]::DetailsToggle($app.MainWindowHandle)) }
# The color at a place in the pane, from the middle of the grey band that its picture is on.
function Get-DetailsColor([int] $right = 0, [int] $down = 0) {
    $pane = [Native]::DetailsPane($app.MainWindowHandle)
    $dot = New-Object System.Drawing.Bitmap 1, 1
    $canvas = [System.Drawing.Graphics]::FromImage($dot)
    $canvas.CopyFromScreen($pane.Left + $pane.Width / 2 + $right, $pane.Top + 110 + $down, 0, 0, $dot.Size)
    $dot.GetPixel(0, 0)
    $canvas.Dispose()
    $dot.Dispose()
}
# How many rows of pixels the name's letters take up. The name must have an icon before it.
function Get-TitleHeight {
    $pane = [Native]::DetailsPane($app.MainWindowHandle)
    $picture = New-Object System.Drawing.Bitmap 60, 32
    $canvas = [System.Drawing.Graphics]::FromImage($picture)
    $canvas.CopyFromScreen($pane.Left + 56, $pane.Top + 242, 0, 0, $picture.Size)
    $rows = @(0..31 | Where-Object {
        $y = $_
        0..59 | Where-Object { $picture.GetPixel($_, $y).GetBrightness() -lt 0.5 } | Select-Object -First 1 |
            ForEach-Object { $true }
    })
    $canvas.Dispose()
    $picture.Dispose()
    $rows.Count
}
function Test-Band($color) { $color.R -eq 249 -and $color.G -eq 249 -and $color.B -eq 249 }
# All that can be seen of the pane or of one of the buttons, to compare.
function Get-Look($part) {
    $picture = New-Object System.Drawing.Bitmap $part.Width, $part.Height
    $canvas = [System.Drawing.Graphics]::FromImage($picture)
    $canvas.CopyFromScreen($part.Left, $part.Top, 0, 0, $picture.Size)
    $stream = New-Object System.IO.MemoryStream
    $picture.Save($stream, [System.Drawing.Imaging.ImageFormat]::Png)
    [Convert]::ToBase64String($stream.ToArray())
    $canvas.Dispose()
    $picture.Dispose()
}
function Write-Memory($when) {
    $app.Refresh()
    Write-Host "      memory ${when}: $([int] ($app.PrivateMemorySize64 / 1KB)) KB"
}
function Test-OrangeRed($color) { $color.R -gt 200 -and $color.G -lt 120 -and $color.B -lt 60 }

New-Item -ItemType Directory "$folder\Panes\Inside" | Out-Null
Copy-Item "$folder\picture.png" "$folder\Panes\photo.png"
Set-Content "$folder\Panes\words.txt" 'some words'
Set-Content "$folder\Panes\more.txt" 'more words'
Send-Keys '^l'
Send-Keys "$folder\Panes{ENTER}"
Check 'the folder for the details pane is shown' { Find-Item 'photo.png' }

Check 'the details pane is hidden at first' { $null -eq (Get-Details) }
$toggle = [Native]::DetailsToggle($app.MainWindowHandle)
$window = [Native]::HomeHeading($app.MainWindowHandle, $true) # beside the left edge of the list
Check 'its button is at the right of the toolbar' { $toggle.Left -gt $window[0] + 300 }
Save-Screen '31-details-hidden'
$look = Get-Look $toggle
Click-Details
Check 'the button shows it' { Get-Details }
[Native]::SetCursorPos($window[0] + 100, $toggle.Top + 300) | Out-Null # off the button
Check "and doesn't stay highlighted" { (Get-Look ([Native]::DetailsToggle($app.MainWindowHandle))) -eq $look }
Check 'and that is remembered' { (Get-ItemProperty $own).DetailsPane -eq 1 }
Check 'with nothing selected it has the folder' {
    $lines = @(Get-Details)
    $lines[0] -eq 'Panes (4 items)' -and $lines[-1] -like 'Select a single file*' -and
        -not [Native]::DetailsButton($app.MainWindowHandle, 'Properties')
}
Wait-Quiet 300
Save-Screen '31-details-of-folder-shown'
Write-Memory 'before a file is read'

Click-Item 'photo.png'
Check 'a photo has its details' {
    $lines = @(Get-Details)
    $lines[0] -eq 'photo.png' -and $lines -contains "File location: $folder\Panes" -and
        ($lines -like 'Type: *') -and ($lines -like 'Size: *') -and ($lines -like 'Date modified: *')
}
Check 'with what only photos have' { (Get-Details) -contains 'Dimensions: 300 x 200' }
Write-Host "      $((Get-Details) -join ', ')"
Check 'and the photo' { Test-OrangeRed (Get-DetailsColor) }
Check "as wide as the pane, as in Explorer" {
    $edge = [int] ([Native]::DetailsPane($app.MainWindowHandle).Width / 2) - 4
    (Test-OrangeRed (Get-DetailsColor $edge)) -and (Test-OrangeRed (Get-DetailsColor (-$edge)))
}
Save-Screen '31-details-of-photo'
Write-Memory 'after a photo is read'
Wait-Quiet 500
$look = Get-Look ([Native]::DetailsPane($app.MainWindowHandle))
Send-Keys '{F5}'
Wait-Quiet 1000
Save-Screen '31-details-refreshed'
Check 'F5 leaves all of that in the pane' {
    (Get-Look ([Native]::DetailsPane($app.MainWindowHandle))) -eq $look
}
# Reading it mustn't keep it from being changed.
Move-Item "$folder\Panes\photo.png" "$folder\Panes\renamed.png"
Check 'another program can rename the file that is shown' { (Find-Item 'renamed.png') -and -not (Find-Item 'photo.png') }

Click-Item 'words.txt'
Check 'a text file has its details' {
    $lines = @(Get-Details)
    $lines[0] -eq 'words.txt' -and $lines -contains 'Size: 12 bytes' -and -not ($lines -like 'Dimensions*')
}
# 12 in Explorer. In the size of the rest of the text it is 9.
Check "the name is as large as Explorer's" { (Get-TitleHeight) -in 11..13 }
Check 'and can be shared' { [Native]::DetailsButton($app.MainWindowHandle, 'Share') }
Wait-Quiet 300
Save-Screen '31-details-of-text'
Check "its icon is as small as Explorer's" {
    # 62 by 84 pixels there.
    $outside = (Get-DetailsColor 40), (Get-DetailsColor -40), (Get-DetailsColor 0 48), (Get-DetailsColor 0 -48)
    $inside = @(20..34 | Where-Object { -not (Test-Band (Get-DetailsColor $_)) })
    -not ($outside | Where-Object { -not (Test-Band $_) }) -and $inside
}
Write-Memory 'after a text file is read'
Set-Content "$folder\Panes\words.txt" 'some more words'
Check 'they follow a change on the disk' { (Get-Details) -contains 'Size: 17 bytes' }
Click-Part ([Native]::DetailsButton($app.MainWindowHandle, 'Properties'))
Check 'the Properties button opens the properties' { $null -ne [Native]::MessageText('words.txt Properties') }
Save-Screen '31-details-properties'
Send-Keys '{ESC}'
Focus-App
Send-Keys '{F2}'
Wait-Naming
Send-Keys 'text{ENTER}'
Check 'the keyboard is back in the list, and a new name shows' { @(Get-Details)[0] -eq 'text.txt' }

Click-Item 'Inside'
Check 'a folder has details but no Share' {
    $lines = @(Get-Details)
    $lines[0] -eq 'Inside' -and ($lines -like 'Date modified: *') -and -not ($lines -like 'Size: *') -and
        -not [Native]::DetailsButton($app.MainWindowHandle, 'Share') -and
        [Native]::DetailsButton($app.MainWindowHandle, 'Properties')
}
Wait-Quiet 300
Save-Screen '31-details-of-folder'
Send-Keys '^a'
Check 'several items are counted' { @(Get-Details)[0] -eq '4 items selected' }
Wait-Quiet 300
Save-Screen '31-details-of-several'

# The splitter.
$before = [Native]::DetailsPane($app.MainWindowHandle)
$x, $y = ($before.Left - 4), ($before.Top + 200)
[Native]::SetCursorPos($x, $y) | Out-Null
Start-Sleep -Milliseconds 100
[Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
foreach ($step in 1..6) {
    [Native]::SetCursorPos($x - 10 * $step, $y) | Out-Null
    Start-Sleep -Milliseconds 50
}
[Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
Wait-Quiet
Check 'the splitter makes it wider' {
    [Math]::Abs([Native]::DetailsPane($app.MainWindowHandle).Width - $before.Width - 60) -le 4
}
Check 'and that is remembered too' {
    (Get-ItemProperty $own).DetailsPaneWidth -eq [Native]::DetailsPane($app.MainWindowHandle).Width
}
Click-Item 'renamed.png'
Check 'the photo is shown again' { (Get-Details) -contains 'Dimensions: 300 x 200' }
Check 'the photo is as wide as the pane now' {
    Test-OrangeRed (Get-DetailsColor ([int] ([Native]::DetailsPane($app.MainWindowHandle).Width / 2) - 12))
}
Save-Screen '31-details-wider'

# A window that is too low for all of it, and another scaling.
$height = [Native]::SetHeight($app.MainWindowHandle, 400)
Wait-Quiet 300
Save-Screen '31-details-low-window'
$pane = [Native]::DetailsPane($app.MainWindowHandle)
$button = [Native]::DetailsButton($app.MainWindowHandle, 'Properties')
[Native]::SetCursorPos($pane.Left + 60, $pane.Top + 60) | Out-Null
[Native]::mouse_event(0x800, 0, 0, [uint32]::MaxValue - 119, [UIntPtr]::Zero) # the wheel, one notch down
Check 'the wheel scrolls it' { [Native]::DetailsButton($app.MainWindowHandle, 'Properties').Top -lt $button.Top }
Save-Screen '31-details-scrolled'
[Native]::SetHeight($app.MainWindowHandle, $height) | Out-Null
$awareness = [Native]::SetThreadDpiAwarenessContext([IntPtr](-4))
try {
    [Native]::ScaleScreen(1) | Out-Null
    Wait-Quiet 500
    Check 'the photo is there when the screen is scaled' { Test-OrangeRed (Get-DetailsColor) }
    Save-Screen '31-details-scaled'
} finally {
    [Native]::ScaleScreen(0) | Out-Null
    [Native]::SetThreadDpiAwarenessContext($awareness) | Out-Null
}
Wait-Quiet 500

# Programs can add code that reads their files for the pane. What is wrong with it mustn't harm the app.
$bad = Join-Path ([System.IO.Path]::GetTempPath()) 'rsfe-handlers'
$badClasses = @{
    Crasher = '{3D0D5B0F-5C0E-4F53-8E0B-6E5E2B1A7C01}', '.rsfecrash'
    Hanger = '{3D0D5B0F-5C0E-4F53-8E0B-6E5E2B1A7C02}', '.rsfehang'
}
$handlers = 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\PropertySystem\PropertyHandlers'
# The processes that the app has started to read a file.
function Get-Readers {
    Get-CimInstance Win32_Process -Filter "ParentProcessId = $($app.Id)" | Where-Object CommandLine -like '*--details*'
}
try {
    New-Item -ItemType Directory -Force $bad | Out-Null
    Add-Type -Path "$PSScriptRoot\..\extension\BadHandlers.cs" -OutputAssembly "$bad\BadHandlers.dll" -OutputType Library
    foreach ($name in $badClasses.Keys) {
        $id, $type = $badClasses[$name]
        $server = "HKLM\Software\Classes\CLSID\$id\InprocServer32"
        reg.exe add $server /ve /d mscoree.dll /f | Out-Null
        foreach ($value in @{
            ThreadingModel = 'Both'; Class = $name; RuntimeVersion = 'v4.0.30319'
            Assembly = 'BadHandlers, Version=0.0.0.0, Culture=neutral, PublicKeyToken=null'
            CodeBase = ([Uri] "$bad\BadHandlers.dll").AbsoluteUri
        }.GetEnumerator()) { reg.exe add $server /v $value.Key /d $value.Value /f | Out-Null }
        reg.exe add "$handlers\$type" /ve /d $id /f | Out-Null
        Set-Content "$folder\Panes\bad$type" 'something'
    }
    Click-Item 'bad.rsfecrash'
    Check 'code that crashes is asked about a file' { Test-Path "$bad\crashed.txt" }
    Write-Host "      $(Get-Content "$bad\crashed.txt" -ErrorAction SilentlyContinue)"
    Wait-Quiet 500
    Check 'the app goes on, with the details it has itself' {
        -not $app.HasExited -and @(Get-Details)[0] -eq 'bad.rsfecrash' -and ((Get-Details) -like 'Size: *')
    }
    Save-Screen '31-details-crash'
    Click-Item 'bad.rsfehang'
    Check 'code that hangs is asked too' { (Test-Path "$bad\hung.txt") -and @(Get-Readers).Count -eq 1 }
    Write-Host "      $(Get-Content "$bad\hung.txt" -ErrorAction SilentlyContinue), $(@(Get-Readers).Count) running"
    Click-Item 'renamed.png'
    Check 'the next file has all its details' { (Get-Details) -contains 'Dimensions: 300 x 200' }
    Check 'and no process is left behind' { @(Get-Readers).Count -eq 0 }
} finally {
    foreach ($name in $badClasses.Keys) {
        $id, $type = $badClasses[$name]
        reg.exe delete "HKLM\Software\Classes\CLSID\$id" /f | Out-Null
        reg.exe delete "$handlers\$type" /f | Out-Null
    }
    Remove-Item "$folder\Panes\bad.*" -ErrorAction SilentlyContinue
    Remove-Item -Recurse -Force $bad -ErrorAction SilentlyContinue
}

# Places that aren't folders.
Click-InTree 'This PC'
Check 'This PC has a count' { @(Get-Details)[0] -match '^This PC \(\d+ items?\)$' }
Wait-Quiet 300
Save-Screen '31-details-of-this-pc'
$drive = [Native]::Rows($app.MainWindowHandle) | Where-Object Name -like "*$($env:SystemDrive)*" | Select-Object -First 1
Click-Item $drive.Name
Check 'a drive has its size' { ((Get-Details) -like 'Total Size: * GB') -and ((Get-Details) -contains 'File System: NTFS') }
Wait-Quiet 300
Save-Screen '31-details-of-drive'
Click-InTree 'Home'
Check 'and so has Home' { @(Get-Details)[0] -match '^Home \(\d+ items?\)$' }
Click-Part ([Native]::Tiles($app.MainWindowHandle) | Where-Object Name -eq 'Downloads')
Check 'a Quick access folder has its details' { @(Get-Details)[0] -eq 'Downloads' }
Wait-Quiet 300
Save-Screen '31-details-of-link'

# The other ways to hide and show it.
Send-Keys '^l'
Send-Keys "$folder{ENTER}"
Check 'the test folder is shown after the places' { Find-Item 'one.txt' }
Send-Keys '%+p'
Check 'Alt+Shift+P hides the details pane' { $null -eq (Get-Details) -and (Get-ItemProperty $own).DetailsPane -eq 0 }
Click-Button 'View'
Click-Menu 'Show'
Save-Screen '31-details-on-menu'
Click-Menu 'Details pane'
Check 'the View menu shows it' { Get-Details }
Click-Details
Check 'and the button hides it' { $null -eq (Get-Details) }
Remove-Item -Recurse "$folder\Panes"
Click-Item 'one.txt'
