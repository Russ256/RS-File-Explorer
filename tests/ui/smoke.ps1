# Runs the app in a folder of its own, uses it as a person would, and checks
# the disk and the window after each step. Needs a desktop and Windows PowerShell,
# and takes over the mouse and keyboard while it runs.
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Shots,
    # Also writes the pictures to the log, for a reader that can't download them.
    [switch] $LogShots
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing, Accessibility
Add-Type -ReferencedAssemblies Accessibility -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
using Accessibility;

public static class Native {
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string kind, string title);
    [DllImport("oleacc.dll")]
    static extern int AccessibleObjectFromWindow(IntPtr window, uint part, ref Guid kind,
        [MarshalAs(UnmanagedType.Interface)] out IAccessible found);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageW(IntPtr window, uint message, IntPtr size, StringBuilder text);

    // The text of a message box, or null if none with this title is open.
    public static string MessageText(string title) {
        IntPtr box = FindWindowExW(IntPtr.Zero, IntPtr.Zero, "#32770", title);
        if (box == IntPtr.Zero) return null;
        StringBuilder all = new StringBuilder();
        IntPtr label = IntPtr.Zero;
        while ((label = FindWindowExW(box, label, "Static", null)) != IntPtr.Zero) {
            StringBuilder text = new StringBuilder(500);
            SendMessageW(label, 0x000D /* WM_GETTEXT */, (IntPtr)text.Capacity, text);
            all.Append(text);
        }
        return all.ToString();
    }

    // The middle of the start of a row in the list, or null if it isn't there.
    public static int[] FindRow(IntPtr window, string name) {
        return FindIn(FindWindowExW(window, IntPtr.Zero, "SysListView32", null), name);
    }

    // The middle of a toolbar button, or null if it isn't there.
    public static int[] FindButton(IntPtr window, string name) {
        IntPtr bar = IntPtr.Zero;
        while ((bar = FindWindowExW(window, bar, "ToolbarWindow32", null)) != IntPtr.Zero) {
            int[] place = FindIn(bar, name);
            if (place != null) return place;
        }
        return null;
    }

    static int[] FindIn(IntPtr control, string name) {
        Guid kind = typeof(IAccessible).GUID;
        IAccessible rows;
        if (AccessibleObjectFromWindow(control, 0xFFFFFFFC, ref kind, out rows) != 0) return null;
        for (int row = 1; row <= rows.accChildCount; row++) {
            string found;
            try { found = rows.get_accName(row); } catch (Exception) { continue; }
            if (found != name) continue;
            int left, top, width, height;
            rows.accLocation(out left, out top, out width, out height, row);
            return new int[] { left + Math.Min(40, width / 2), top + height / 2 };
        }
        return null;
    }
}
'@

$script:passed = 0
$script:failed = 0
$script:report = @()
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

# Adds a row to the table on the run's summary page.
function Add-Result([string] $result, [string] $what) {
    $script:report += "| $result | $($what -replace '\s+', ' ' -replace '\|', '\|') |"
}

function Check([string] $what, [scriptblock] $condition) {
    if (Wait-For $condition) {
        Write-Host "PASS  $what"
        $script:passed++
        Add-Result ':white_check_mark: Passed' $what
    } else {
        Write-Host "FAIL  $what"
        $script:failed++
        Add-Result ':x: Failed' $what
        Save-Screen ('fail-' + ($what -replace '\W+', '-'))
    }
}

function Find-Item([string] $name) {
    [Native]::FindRow($app.MainWindowHandle, $name)
}

function Click-At([int] $x, [int] $y) {
    [Native]::SetCursorPos($x, $y) | Out-Null
    [Native]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero)
    [Native]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero)
    Start-Sleep -Milliseconds 700
}

function Click-Item([string] $name) {
    if (-not (Wait-For { Find-Item $name })) {
        Save-Screen 'missing-row'
        throw "$name is not in the list"
    }
    $x, $y = Find-Item $name
    Click-At $x $y
}

# Clicks See more, whose text is the icon font's three dots.
function Click-SeeMore {
    $place = [Native]::FindButton($app.MainWindowHandle, [string][char]0xE712)
    if (-not $place) {
        Save-Screen 'missing-see-more'
        throw 'See more is not on the toolbar'
    }
    Click-At $place[0] $place[1]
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

$app = $null
try {
    $app = Start-Process $Exe -ArgumentList $folder -PassThru
    Check 'the window opens' { $app.Refresh(); $app.MainWindowHandle -ne 0 }
    [Native]::SetForegroundWindow($app.MainWindowHandle) | Out-Null
    Check 'the folder is listed' { (Find-Item 'one.txt') -and (Find-Item 'Alpha') }
    Start-Sleep 2
    Save-Screen '1-start'

    Click-SeeMore
    Save-Screen 'about-menu'
    Send-Keys 'b'
    $version = (Get-Item $Exe).VersionInfo.ProductVersion
    Check 'About shows the version' {
        "$([Native]::MessageText('About RS File Explorer'))".EndsWith("Version $version")
    }
    Save-Screen 'about'
    Send-Keys '{ENTER}'
    Check 'About closes' { $null -eq [Native]::MessageText('About RS File Explorer') }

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

    # Alpha is still selected, and another click on its name would rename it.
    Send-Keys '{ENTER}'
    Check 'open a folder' { Find-Item 'Inner' }
    Save-Screen '5-inner-folder'

    $app.Refresh()
    Check 'still running' { -not $app.HasExited }
} catch {
    $script:failed++
    Add-Result ':x: Stopped' "$_ (the tests after this didn't run)"
    throw
} finally {
    # The table on the run's summary page.
    if ($env:GITHUB_STEP_SUMMARY) {
        $table = @('## App tests on Windows', '',
            "$script:passed passed, $script:failed failed", '',
            '| Result | Test |', '| --- | --- |') + $script:report
        [System.IO.File]::AppendAllText($env:GITHUB_STEP_SUMMARY, ($table -join "`n") + "`n")
    }
    if ($app) {
        if (-not $app.HasExited) { $app.Kill() }
        $app.WaitForExit(5000) | Out-Null
    }
    Remove-Item -Recurse -Force $folder -ErrorAction SilentlyContinue
}

Write-Host "$script:failed failed"
exit [int]($script:failed -gt 0)
