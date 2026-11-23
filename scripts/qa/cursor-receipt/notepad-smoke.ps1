param(
    [Parameter(Mandatory)][ValidatePattern('^UltraSTT-QA-[0-9a-f]{12}\.txt$')][string]$Title,
    [Parameter(Mandatory)][string]$Receipt,
    [switch]$AllowBackgroundReadback
)
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -Namespace CursorQA -Name Native -MemberDefinition @'
[System.Runtime.InteropServices.StructLayout(System.Runtime.InteropServices.LayoutKind.Sequential)]
public struct GuiInfo {
    public int size, flags;
    public IntPtr active, focus, capture, menuOwner, moveSize, caret;
    public int left,top,right,bottom;
}
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool GetGUIThreadInfo(uint thread, ref GuiInfo info);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
[System.Runtime.InteropServices.DllImport("user32.dll")] public static extern bool IsChild(IntPtr parent, IntPtr child);
[System.Runtime.InteropServices.DllImport("user32.dll", CharSet=System.Runtime.InteropServices.CharSet.Unicode)] public static extern int GetClassName(IntPtr window, System.Text.StringBuilder name, int size);
[System.Runtime.InteropServices.DllImport("user32.dll", EntryPoint="SendMessageTimeoutW", CharSet=System.Runtime.InteropServices.CharSet.Unicode)]
public static extern IntPtr SendText(IntPtr window, uint msg, UIntPtr param, string text, uint flags, uint timeout, out UIntPtr result);
'@
$matchesTitle = '^\*?' + [regex]::Escape($Title) + '(\s*[-–—]\s*(메모장|Notepad))?$'
$owned = @(Get-Process -Name Notepad -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowTitle -match $matchesTitle -and $_.MainWindowHandle -ne 0 })
if ($owned.Count -ne 1) { throw 'No unique fixture window' }
$app = $owned[0]
$hwnd = $app.MainWindowHandle
$baseText = '시작 | 끝'
$insert = ' 삭제하지 마세요. 9가 아닙니다.'
$expected = '시작 |' + $insert + ' 끝'
$priorFocus = [CursorQA.Native]::GetForegroundWindow()
if (!$AllowBackgroundReadback) { [CursorQA.Native]::SetForegroundWindow($hwnd) | Out-Null }
Start-Sleep -Milliseconds 150
function Get-FixtureField {
    $app.Refresh()
    if ($app.MainWindowTitle -notmatch $matchesTitle -or $app.MainWindowHandle -ne $hwnd) { throw 'Owned tab changed' }
    if (!$AllowBackgroundReadback -and [CursorQA.Native]::GetForegroundWindow() -ne $hwnd) { throw 'Owned window lost focus' }
    $ownerId = [uint32]0
    $thread = [CursorQA.Native]::GetWindowThreadProcessId($hwnd, [ref]$ownerId)
    if ($ownerId -ne $app.Id) { throw 'Unexpected window owner' }
    $gui = [CursorQA.Native+GuiInfo]::new()
    $gui.size = [Runtime.InteropServices.Marshal]::SizeOf([type][CursorQA.Native+GuiInfo])
    if (![CursorQA.Native]::GetGUIThreadInfo($thread,[ref]$gui)) { throw 'No GUI thread' }
    if (!([CursorQA.Native]::IsChild($hwnd,$gui.focus)) -and $AllowBackgroundReadback) {
        $root = [Windows.Automation.AutomationElement]::FromHandle($hwnd)
        $documents = $root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Document))
        $active = @($documents | Where-Object { !$_.Current.IsOffscreen -and $_.Current.NativeWindowHandle -ne 0 })
        if ($active.Count -ne 1) {throw 'No unique owned document'}
        $gui.focus = [IntPtr]$active[0].Current.NativeWindowHandle
    }
    if (!([CursorQA.Native]::IsChild($hwnd,$gui.focus))) {throw 'No owned edit control'}
    $class = [Text.StringBuilder]::new(256)
    [void][CursorQA.Native]::GetClassName($gui.focus,$class,256)
    if ($class.ToString() -notmatch '^(Edit|RichEdit.*)$') { throw 'Focused child is not a native editor' }
    $field = [Windows.Automation.AutomationElement]::FromHandle($gui.focus)
    if ($field.Current.ProcessId -ne $app.Id) { throw 'Editor PID changed' }
    [pscustomobject]@{ Element=$field; Handle=$gui.focus }
}
function Read-Editor($field) {
    $pattern = $null
    if ($field.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$pattern)) {return ([Windows.Automation.ValuePattern]$pattern).Current.Value}
    $textPattern = $field.GetCurrentPattern([Windows.Automation.TextPattern]::Pattern)
    return $textPattern.DocumentRange.GetText(-1).TrimEnd([char]13)
}
function Write-Selection($handle,$text) {
    $ignored = [UIntPtr]::Zero
    if ([CursorQA.Native]::SendText($handle,194,[UIntPtr]::Zero,$text,2,500,[ref]$ignored) -eq [IntPtr]::Zero) {throw 'Owned edit control did not respond'}
}
try {
    $target = Get-FixtureField
    if ((Read-Editor $target.Element) -cne $baseText) {throw 'Baseline changed'}
    $range = $target.Element.GetCurrentPattern([Windows.Automation.TextPattern]::Pattern).DocumentRange.FindText('|',$false,$false)
    if (!$range) {throw 'No caret anchor'}
    $range.MoveEndpointByRange([Windows.Automation.Text.TextPatternRangeEndpoint]::Start,$range,[Windows.Automation.Text.TextPatternRangeEndpoint]::End)
    $range.Select()
    $immediate = Get-FixtureField
    if ($immediate.Handle -ne $target.Handle -or (Read-Editor $target.Element) -cne $baseText) {throw 'Editor changed'}
    $clock=[Diagnostics.Stopwatch]::StartNew()
    Write-Selection $target.Handle $insert
    do {
        $immediate=Get-FixtureField
        if ($immediate.Handle -ne $target.Handle) {throw 'Editor changed'}
        $exact=(Read-Editor $immediate.Element) -ceq $expected
        if (!$exact) {Start-Sleep -Milliseconds 20}
    } while(!$exact -and $clock.ElapsedMilliseconds -lt 2000)
    if (!$exact) {throw 'Notepad did not contain the expected string'}
    $elapsed=$clock.Elapsed.TotalMilliseconds
    $status = if ($AllowBackgroundReadback) {'exact_control_readback'} else {'exact_visible'}
    $target=Get-FixtureField
    if ((Read-Editor $target.Element) -ceq $expected) {
        $undoRange=$target.Element.GetCurrentPattern([Windows.Automation.TextPattern]::Pattern).DocumentRange.FindText($insert,$false,$false)
        if ($undoRange) { $undoRange.Select(); if ((Get-FixtureField).Handle -eq $target.Handle) { Write-Selection $target.Handle '' } }
    }
    if ((Read-Editor $target.Element) -cne $baseText) {throw 'Could not restore the synthetic document baseline'}
    @{receiver='notepad';status=$status;sender='targeted EM_REPLACESEL synthetic';productReleaseObserved=$false;inputToObservedMs=$elapsed;case='negative';pid=$app.Id} | ConvertTo-Json | Set-Content -LiteralPath $Receipt -Encoding utf8
    Write-Output 'NOTEPAD_RECEIVER_PASSED'
} finally {
    if (!$AllowBackgroundReadback -and $priorFocus -ne $hwnd -and [CursorQA.Native]::GetForegroundWindow() -eq $hwnd) { [CursorQA.Native]::SetForegroundWindow($priorFocus) | Out-Null }
}
