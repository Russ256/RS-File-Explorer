# Runs the app in a folder of its own, uses it as a person would, and checks
# the disk and the window after each step. Needs a desktop and Windows PowerShell.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Shots,
    # Also writes the pictures to the log, for a reader that can't download them.
    [switch] $LogShots
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type -Namespace Native -Name Input -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
'@

$script:failed = 0
New-Item -ItemType Directory -Force $Shots | Out-Null
$Shots = (Resolve-Path $Shots).Path
$Exe = (Resolve-Path $Exe).Path

function Save-Screen([string] $name) {
    $area = [System.Windows.Forms.SystemInformation]::VirtualScreen
    $picture = New-Object System.Drawing.Bitmap $area.Width, $area.Height
    $canvas = [System.Drawing.Graphics]::FromImage($picture)
    $canvas.CopyFromScreen($area.Location, [System.Drawing.Point]::Empty, $area.Size)
    $file = Join-Path $Shots "$name.png"
    $picture.Save($file)
    if ($LogShots) {
        Write-Host "SHOT $name $([Convert]::ToBase64String([System.IO.File]::ReadAllBytes($file)))"
    }
    $canvas.Dispose()
    $picture.Dispose()
}

# Waits up to $seconds for the condition to hold.
function Wait-For([scriptblock] $condition, [int] $seconds = 8) {
    $end = (Get-Date).AddSeconds($seconds)
    do {
        if (& $condition) { return $true }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $end)
    return $false
}

function Check([string] $what, [scriptblock] $condition) {
    if (Wait-For $condition) {
        Write-Host "PASS  $what"
    } else {
        Write-Host "FAIL  $what"
        $script:failed++
        Save-Screen ('fail-' + ($what -replace '\W+', '-'))
    }
}

# The rows are list items in some views and data items in others.
function Find-Item([string] $name) {
    $is = [System.Windows.Automation.AutomationElement]
    $type = [System.Windows.Automation.ControlType]
    $row = New-Object System.Windows.Automation.OrCondition @(
        (New-Object System.Windows.Automation.PropertyCondition $is::ControlTypeProperty, $type::ListItem),
        (New-Object System.Windows.Automation.PropertyCondition $is::ControlTypeProperty, $type::DataItem))
    $named = New-Object System.Windows.Automation.PropertyCondition $is::NameProperty, $name
    $both = New-Object System.Windows.Automation.AndCondition @($row, $named)
    $script:window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $both)
}

function Write-Tree {
    $all = $script:window.FindAll([System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.Condition]::TrueCondition)
    foreach ($one in $all) {
        Write-Host "TREE  $($one.Current.ControlType.ProgrammaticName) [$($one.Current.ClassName)] $($one.Current.Name)"
    }
}

function Click-Item([string] $name) {
    if (-not (Wait-For { Find-Item $name })) {
        Write-Tree
        throw "$name is not in the list"
    }
    $box = (Find-Item $name).Current.BoundingRectangle
    [Native.Input]::SetCursorPos([int]($box.Left + 40), [int]($box.Top + $box.Height / 2)) | Out-Null
    [Native.Input]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [Native.Input]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 700
}

function Send-Keys([string] $keys) {
    [System.Windows.Forms.SendKeys]::SendWait($keys)
    Start-Sleep -Milliseconds 700
}

$os = Get-CimInstance Win32_OperatingSystem
$screen = [System.Windows.Forms.SystemInformation]::VirtualScreen
Write-Host "$($os.Caption) $($os.Version), screen $($screen.Width)x$($screen.Height)"

$folder = Join-Path $env:SystemDrive "\rsfe-test-$PID"
New-Item -ItemType Directory "$folder\Alpha\Inner" | Out-Null
Set-Content "$folder\one.txt" 'one'
Set-Content "$folder\two.txt" 'two'
$picture = New-Object System.Drawing.Bitmap 300, 200
[System.Drawing.Graphics]::FromImage($picture).Clear([System.Drawing.Color]::OrangeRed)
$picture.Save("$folder\picture.png")
$picture.Dispose()

$app = Start-Process $Exe -ArgumentList $folder -PassThru
try {
    Check 'the window opens' { $app.Refresh(); $app.MainWindowHandle -ne 0 }
    $script:window = [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
    [Native.Input]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Check 'the folder is listed' { (Find-Item 'one.txt') -and (Find-Item 'Alpha') }
    Start-Sleep 2
    Save-Screen '1-start'

    Click-Item 'one.txt'
    Send-Keys '^c'
    Send-Keys '^v'
    Check 'copy and paste' { Test-Path "$folder\one - Copy.txt" }

    Click-Item 'two.txt'
    Send-Keys '{F2}'
    Send-Keys '^a'
    Send-Keys 'three.txt{ENTER}'
    Check 'rename' { (Test-Path "$folder\three.txt") -and -not (Test-Path "$folder\two.txt") }
    Send-Keys '^z'
    Check 'undo a rename' { Test-Path "$folder\two.txt" }

    Set-Content "$folder\outside.txt" 'made by another program'
    Check 'a file made elsewhere appears' { Find-Item 'outside.txt' }

    Click-Item 'two.txt'
    Send-Keys '{DELETE}'
    if (-not (Wait-For { -not (Test-Path "$folder\two.txt") } 3)) {
        Save-Screen '2-delete-question'
        Send-Keys '{ENTER}'
    }
    Check 'delete' { -not (Test-Path "$folder\two.txt") }
    Send-Keys '^z'
    Check 'undo a delete' { Test-Path "$folder\two.txt" }

    Click-Item 'Alpha'
    Send-Keys '+{F10}'
    Save-Screen '3-right-click-menu'
    Send-Keys '{ESC}'

    Send-Keys '^+2'
    Start-Sleep 3
    Save-Screen '4-large-icons'
    Send-Keys '^+6'

    Click-Item 'Alpha'
    Send-Keys '{ENTER}'
    Check 'open a folder' { Find-Item 'Inner' }
    Save-Screen '5-inner-folder'

    $app.Refresh()
    Check 'still running' { -not $app.HasExited }
} finally {
    if (-not $app.HasExited) { $app.Kill() }
    $app.WaitForExit(5000) | Out-Null
    Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
}

Write-Host "$script:failed failed"
exit [int]($script:failed -gt 0)
