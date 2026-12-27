# What File Explorer has on the menus of its navigation pane, and what the app has.
Add-Cloud
Set-Setting 'NavPaneExpandToCurrentFolder' 1
Start-Process explorer.exe $folder
$root = [System.Windows.Automation.AutomationElement]::RootElement
$all = [System.Windows.Automation.Condition]::TrueCondition
function Get-Explorer {
    $class = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ClassNameProperty), 'CabinetWClass'
    $root.FindFirst('Children', $class)
}
Wait-For { Get-Explorer } | Out-Null
Start-Sleep 5
$explorer = Get-Explorer
[Native]::SetForegroundWindow([IntPtr] $explorer.Current.NativeWindowHandle) | Out-Null
$isRow = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty), ([System.Windows.Automation.ControlType]::TreeItem)
function Get-Rows { $explorer.FindAll('Descendants', $isRow) }
function Find-Row([string] $like) { Get-Rows | Where-Object { $_.Current.Name -like $like } | Select-Object -First 1 }
Write-Host "      rows: $((Get-Rows | ForEach-Object { $_.Current.Name }) -join ' | ')"
Save-Screen 'probe-explorer'
$cloudRow = Find-Row 'Pretend Cloud*'
if ($cloudRow) {
    try { $cloudRow.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand() } catch { Write-Host "$_" }
    Start-Sleep 2
}
Add-Type -Namespace Probe -Name Keys -MemberDefinition '[DllImport("user32.dll")] public static extern void keybd_event(byte key, byte scan, uint flags, System.UIntPtr extra);'
function Show-Row([string] $like, [string] $name, [switch] $Shift) {
    $row = Find-Row $like
    if (-not $row) { Write-Host "      no row $like"; return $false }
    try { $row.GetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern).ScrollIntoView() } catch { }
    Start-Sleep -Milliseconds 700
    $box = $row.Current.BoundingRectangle
    if ($Shift) { [Probe.Keys]::keybd_event(0x10, 0, 0, [UIntPtr]::Zero) }
    Click-At ([int]($box.Left + [Math]::Min(80, $box.Width / 2))) ([int]($box.Top + 12)) -Right
    Start-Sleep 3
    if ($Shift) { [Probe.Keys]::keybd_event(0x10, 0, 2, [UIntPtr]::Zero) }
    return $true
}
$rows = [ordered]@{ cloud = 'Pretend Cloud*'; incloud = 'Papers*'; folder = 'Alpha*'; link = 'Documents*'; thispc = 'This PC*'; drive = '*(C:)*'; home = 'Home*' }
foreach ($name in $rows.Keys) {
    if (Show-Row $rows[$name] $name) {
        Save-Screen "probe-first-$name"
        $items = $root.FindAll('Descendants', (New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty), ([System.Windows.Automation.ControlType]::MenuItem)))
        Write-Host "      EXPLORER FIRST ${name}: $(($items | ForEach-Object { $_.Current.Name }) -join ', ')"
        # The same as Show more options.
        Send-Keys '+{F10}'
        Start-Sleep 3
        Write-Host "      EXPLORER MORE ${name}: $(([Native]::MenuItems().Name) -join ', ')"
        Save-Screen "probe-more-$name"
        Send-Keys '{ESC}'
        Send-Keys '{ESC}'
        Start-Sleep 1
    }
}
Stop-Process -Name explorer -ErrorAction SilentlyContinue
Start-Sleep 5
Focus-App
Send-Keys '^l'
Send-Keys "$cloud{ENTER}"
Click-InTree 'Pretend Cloud'
Send-Keys '{RIGHT}'
foreach ($name in 'Pretend Cloud', 'Papers', 'Alpha', 'Documents') {
    Click-InTree $name -Right
    Wait-For { [Native]::MenuItems() } | Out-Null
    Write-Host "      APP FIRST ${name}: $(([Native]::MenuItems().Name) -join ', ')"
    Click-Menu 'Show more options'
    Wait-For { Find-MenuItem 'Properties' } | Out-Null
    Start-Sleep 1
    Write-Host "      APP MORE ${name}: $(([Native]::MenuItems().Name) -join ', ')"
    Send-Keys '{ESC}'
    Focus-App
}
Remove-Cloud
