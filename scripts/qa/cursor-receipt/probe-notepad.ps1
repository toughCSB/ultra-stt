param([int]$ProcessId=0, [Parameter(Mandatory=$true)][string]$Title, [switch]$SetCaret, [switch]$Discover)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -Namespace CursorReceipt -Name Win32 -MemberDefinition @'
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern System.IntPtr GetForegroundWindow();
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet=System.Runtime.InteropServices.CharSet.Unicode)] public static extern System.IntPtr FindWindow(string className, string windowName);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(System.IntPtr window, out uint processId);
'@
try {
    if ($Title -cnotmatch '^UltraSTT-QA-[0-9a-f]{12}\.txt$') { throw 'title_not_owned' }
    # FindWindow compares each candidate in the OS; it never returns other window titles.
    $candidates = @($Title, "$Title - Notepad", "$Title - 메모장", "*$Title - Notepad", "*$Title - 메모장", "Unsaved-$Title - Notepad", "Unsaved-$Title - 메모장", "Unsaved-*$Title - Notepad", "Unsaved-*$Title - 메모장")
    $matches = @($candidates | ForEach-Object { [CursorReceipt.Win32]::FindWindow($null, $_) } | Where-Object { $_ -ne [IntPtr]::Zero } | Sort-Object -Unique)
    if ($matches.Count -ne 1) { throw 'owned_window_not_unique' }
    $hwnd = [IntPtr]$matches[0]
    [uint32]$actualProcessId = 0
    [void][CursorReceipt.Win32]::GetWindowThreadProcessId($hwnd, [ref]$actualProcessId)
    if ($actualProcessId -eq 0) { throw 'window_pid_unavailable' }
    $process = [System.Diagnostics.Process]::GetProcessById([int]$actualProcessId)
    if ($process.ProcessName -ne 'Notepad') { throw 'wrong_process' }
    if ($Discover) {
        @{ owned=$true; pid=[int]$actualProcessId; hwnd=$hwnd.ToInt64() } | ConvertTo-Json -Compress
        exit 0
    }
    if ($ProcessId -ne [int]$actualProcessId) { throw 'wrong_process' }
    $window = [System.Windows.Automation.AutomationElement]::FromHandle($hwnd)
    if ($null -eq $window -or $window.Current.ProcessId -ne $ProcessId) { throw 'window_uia_unavailable' }
    if ($window.Current.NativeWindowHandle -eq 0 -or [CursorReceipt.Win32]::GetForegroundWindow().ToInt64() -ne $window.Current.NativeWindowHandle) { throw 'focus_changed' }
    if ($window.Current.IsOffscreen) { throw 'window_not_visible' }
    $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
    if ($null -eq $focused -or $focused.Current.ProcessId -ne $ProcessId) { throw 'focus_changed' }
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $node = $focused
    $inside = $false
    for ($i=0; $i -lt 30 -and $null -ne $node; $i++) {
        if ($node -eq $window) { $inside = $true; break }
        $node = $walker.GetParent($node)
    }
    if (-not $inside) { throw 'focused_element_outside_owned_window' }
    $role = $focused.Current.ControlType
    if ($role -ne [System.Windows.Automation.ControlType]::Edit -and $role -ne [System.Windows.Automation.ControlType]::Document) { throw 'focused_element_not_editor' }
    $pattern = $null
    if ($SetCaret) {
        $textPattern = $null
        if (-not $focused.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$textPattern)) { throw 'caret_pattern_unavailable' }
        $range = ([System.Windows.Automation.TextPattern]$textPattern).DocumentRange.FindText('|', $false, $false)
        if ($null -eq $range) { throw 'caret_anchor_unavailable' }
        $range.MoveEndpointByRange([System.Windows.Automation.Text.TextPatternRangeEndpoint]::Start, $range, [System.Windows.Automation.Text.TextPatternRangeEndpoint]::End)
        $range.Select()
    }
    if ($focused.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern)) {
        $value = ([System.Windows.Automation.ValuePattern]$pattern).Current.Value
    } elseif ($focused.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$pattern)) {
        $value = ([System.Windows.Automation.TextPattern]$pattern).DocumentRange.GetText(-1)
    } else { throw 'editor_value_unavailable' }
    @{ owned=$true; focused=$true; visible=$true; value=$value } | ConvertTo-Json -Compress
} catch {
    # No window names, editor contents, or process metadata leave this process on failure.
    @{ owned=$false; focused=$false; visible=$false; reason='notepad_probe_refused' } | ConvertTo-Json -Compress
    exit 2
}
