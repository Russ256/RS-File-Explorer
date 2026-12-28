# Share, on the row of buttons and on Show more options. On the test machine Windows' window for it
# only works for Explorer: for any other program, even one that shares some text as Microsoft's
# documentation says, it opens with "Try that again". So what is in it can't be tested.
function Find-ShareWindow {
    $desktop = [System.Windows.Automation.AutomationElement]::RootElement
    $all = [System.Windows.Automation.Condition]::TrueCondition
    $named = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ClassNameProperty, 'Windows.UI.Core.CoreWindow')
    $desktop.FindAll('Children', $all) | Where-Object { $_.Current.ClassName -eq 'ApplicationFrameWindow' } |
        ForEach-Object { $_.FindFirst('Descendants', $named) } | Where-Object { $_.Current.Name -eq 'Share' } |
        Select-Object -First 1
}
# Closes it with its own button, as Escape doesn't.
function Close-ShareWindow {
    $close = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::NameProperty, 'Close')
    # The button comes a moment after the window.
    Wait-For { $script:button = (Find-ShareWindow).FindFirst('Descendants', $close); $script:button } | Out-Null
    $script:button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    Check 'it can be closed' { -not (Find-ShareWindow) }
    Focus-App
}

Click-Item 'one.txt' -Right
Check 'a file has a Share button, between Rename and Delete' { ((Get-MenuButtons).Name -join ' ') -like 'Cut Copy *Rename Share Delete' }
Check 'its buttons are drawn' { Test-MenuButtons }
Save-Screen '19-share-button'
Click-MenuButton 'Share'
Check "Share opens Windows' window" { Find-ShareWindow }
Save-Screen '19-share-window'
Close-ShareWindow

Click-Item 'Alpha' -Right
Check 'a folder has no Share button' { (Get-MenuButtons) -and (Get-MenuButtons).Name -notcontains 'Share' }
Send-Keys '{ESC}'
Click-Item 'notes.txt'
Send-Keys '+{DOWN}'
Click-Item 'one.txt' -Right
Check 'two files have one' { (Get-MenuButtons).Name -contains 'Share' }
Send-Keys '{ESC}'
Send-Keys '^a'
Click-Item 'one.txt' -Right
Check 'but not files along with folders' { (Get-MenuButtons) -and (Get-MenuButtons).Name -notcontains 'Share' }
Send-Keys '{ESC}'

# From the keyboard. The row then has the name of the button that the keyboard is on.
[System.Windows.Forms.Clipboard]::Clear()
Click-Item 'one.txt'
Send-Keys '+{F10}'
Check 'the button has its letter over it' {
    $row = Find-MenuItem 'Cut'
    # It is the fourth, without Paste.
    $row -and [Native]::BadgeAt($row.Left + 3.5 * 56, $row.Top - 8)
}
Save-Screen '19-share-letter'
Send-Keys 's'
Check 'which picks it' { Find-ShareWindow }
Close-ShareWindow

Click-Item 'one.txt' -Right
Click-Menu 'Show more options'
Check 'Show more options has Share too' { (Find-MenuItem 'Share') -and -not (Get-MenuButtons) }
Save-Screen '19-more-options'
Click-Menu 'Share'
Check 'which opens the same window' { Find-ShareWindow }
Close-ShareWindow
