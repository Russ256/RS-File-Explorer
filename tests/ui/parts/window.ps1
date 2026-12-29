# Where a new window opens, and how large. Each is a program of its own beside the first window.
$valueBefore = (Get-ItemProperty $own -ErrorAction SilentlyContinue).WindowPlace
$opened = @()
function Open-Window {
    $window = Start-Process $Exe -ArgumentList "$folder\Alpha" -PassThru
    $script:opened += $window
    if (-not (Wait-For { $window.Refresh(); $window.MainWindowHandle -ne 0 })) { throw 'No window opened' }
    $window
}
function Close-Window($window) {
    $window.CloseMainWindow() | Out-Null
    if (-not $window.WaitForExit(5000)) { throw "The window didn't close" }
}
function Get-Place($window) {
    $place = [Native]::Window($window.MainWindowHandle)
    "$($place.Left),$($place.Top) $($place.Width)x$($place.Height)"
}
try {
    if ($valueBefore) { Remove-ItemProperty $own WindowPlace }
    $window = Open-Window
    [Native]::PutWindow($window.MainWindowHandle, 90, 40, 700, 480)
    Check 'a window is moved and made smaller' { (Get-Place $window) -eq '90,40 700x480' }
    Close-Window $window
    $window = Open-Window
    Check 'the next one opens there, as large' { (Get-Place $window) -eq '90,40 700x480' }
    Write-Host "      $(Get-Place $window)"
    Save-Screen '36-same-place'

    $second = Open-Window
    Check 'one that opens while that is there is beside it' { (Get-Place $second) -eq '116,66 700x480' }
    Write-Host "      $(Get-Place $second)"
    Close-Window $second
    Close-Window $window

    $window = Open-Window
    Check 'the last one that closed counts' { (Get-Place $window) -eq '90,40 700x480' }
    [Native]::ShowWindow($window.MainWindowHandle, 3) | Out-Null # SW_MAXIMIZE
    Check 'it is maximized' { [Native]::IsMaximized($window.MainWindowHandle) }
    $large = Get-Place $window
    Close-Window $window
    $window = Open-Window
    Check 'the next one opens maximized' {
        [Native]::IsMaximized($window.MainWindowHandle) -and (Get-Place $window) -eq $large
    }
    Start-Sleep -Milliseconds 500
    Save-Screen '36-maximized'
    [Native]::ShowWindow($window.MainWindowHandle, 9) | Out-Null # SW_RESTORE
    Check 'and goes back to the size before that' { (Get-Place $window) -eq '90,40 700x480' }
    Write-Host "      $(Get-Place $window)"

    [Native]::ShowWindow($window.MainWindowHandle, 6) | Out-Null # SW_MINIMIZE
    Close-Window $window
    $window = Open-Window
    Check 'one that was closed while minimized opens where it was before' { (Get-Place $window) -eq '90,40 700x480' }
    Write-Host "      $(Get-Place $window)"
    Close-Window $window

    # As if it was last on a monitor that isn't there any more.
    $numbers = 9000, 5000, 700, 480, 96, 0
    Set-ItemProperty $own WindowPlace ([byte[]]($numbers | ForEach-Object { [BitConverter]::GetBytes([int]$_) })) -Type Binary
    $window = Open-Window
    Check 'one that would be off the screen is moved onto it' {
        $place = [Native]::Window($window.MainWindowHandle)
        $screen = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
        $place.Width -eq 700 -and $place.Height -eq 480 -and $place.Left -gt 0 -and $place.Top -gt 0 -and
            $place.Left + $place.Width -le $screen.Right + 8 -and $place.Top + $place.Height -le $screen.Bottom + 8
    }
    Write-Host "      $(Get-Place $window)"
    Close-Window $window
} finally {
    $opened | Where-Object { -not $_.HasExited } | ForEach-Object { $_.Kill() }
    if ($valueBefore) {
        Set-ItemProperty $own WindowPlace $valueBefore -Type Binary
    } else {
        Remove-ItemProperty $own WindowPlace -ErrorAction SilentlyContinue
    }
}
Focus-App
