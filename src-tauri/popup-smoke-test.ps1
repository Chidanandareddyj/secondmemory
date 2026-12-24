# Runs the real Windows capture -> local memory -> WebView2 popup path in isolated
# app and Edge profiles. Requires Edge and Python 3 (for isolated SQLite checks).
# Example: powershell -File src-tauri\popup-smoke-test.ps1 -Scenario close
param(
    [string]$Bin = "$PSScriptRoot\target\release",
    [ValidateSet('close', 'timeout', 'copy')][string]$Scenario = 'close'
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class ForegroundWindow {
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
}
'@

$root = [Windows.Automation.AutomationElement]::RootElement
$profileDir = Join-Path ([IO.Path]::GetTempPath()) ("secondmemory-popup-" + [guid]::NewGuid())
$edgeProfile = Join-Path $profileDir 'edge'
[void][IO.Directory]::CreateDirectory($profileDir)
$previousData = $env:LOCALAPPDATA
$previousWeb = $env:WEBVIEW2_USER_DATA_FOLDER
$app = $null
$edge = $null

function Get-AppWindows([int]$ProcessId) {
    $condition = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::ProcessIdProperty, $ProcessId)
    return @($root.FindAll([Windows.Automation.TreeScope]::Children, $condition))
}

function Wait-AppWindow([int]$ProcessId, [scriptblock]$Predicate, [int]$Seconds = 15) {
    $deadline = [DateTime]::UtcNow.AddSeconds($Seconds)
    while ([DateTime]::UtcNow -lt $deadline) {
        foreach ($window in Get-AppWindows $ProcessId) {
            try {
                if (& $Predicate $window) { return $window }
            } catch { }
        }
        Start-Sleep -Milliseconds 250
    }
    return $null
}

function Invoke-NamedButton($window, [string]$name) {
    $all = $window.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
    foreach ($element in $all) {
        try {
            if ($element.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
                ($element.Current.Name -eq $name -or $element.Current.Name.EndsWith($name))) {
                $pattern = $element.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern)
                $pattern.Invoke()
                return $true
            }
        } catch { }
    }
    return $false
}

function Send-Inbox([hashtable]$payload) {
    $json = $payload | ConvertTo-Json -Compress
    $response = Invoke-WebRequest -UseBasicParsing -Uri 'http://127.0.0.1:17331/' -Method Post `
        -Headers @{ 'X-Second-Memory' = 'native' } -ContentType 'application/json; charset=utf-8' `
        -Body ([Text.Encoding]::UTF8.GetBytes($json))
    return $response.Content | ConvertFrom-Json
}

function Send-Frame([string]$session, [string]$url, [string]$title, [string]$text) {
    return Send-Inbox @{ session = $session; url = $url; title = $title; visible_text = $text }
}

function Stop-IsolatedProcesses {
    if ($script:app -and !$script:app.HasExited) {
        [void]$script:app.CloseMainWindow()
        if (!$script:app.WaitForExit(3000)) { $script:app.Kill() }
    }
    if ($script:edge -and !$script:edge.HasExited) {
        [void]$script:edge.CloseMainWindow()
        if (!$script:edge.WaitForExit(3000)) { $script:edge.Kill() }
    }
    Get-CimInstance Win32_Process -ErrorAction SilentlyContinue |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($script:edgeProfile) } |
        ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
}

try {
    $env:LOCALAPPDATA = $profileDir
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $profileDir 'webview'
    $app = Start-Process -FilePath (Join-Path $Bin 'secondmemory.exe') -PassThru
    $welcome = Wait-AppWindow $app.Id { param($w) 
        if ($w.Current.IsOffscreen) { return $false }
        $all = $w.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
        foreach ($el in $all) {
            if ($el.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
                $el.Current.Name.EndsWith('start capturing')) { return $true }
        }
        return $false
    } 30
    if (!$welcome) { throw 'Onboarding did not render' }
    if (!(Invoke-NamedButton $welcome 'start capturing')) { throw 'Could not invoke consent' }
    Start-Sleep -Seconds 1
    $app.Refresh()
    if ($app.HasExited) { throw "App exited after consent: $($app.ExitCode)" }

    $session = (Send-Inbox @{}).session
    if (!$session) { throw 'Capture session was not issued after consent' }
    $env:LOCALAPPDATA = $previousData
    $env:WEBVIEW2_USER_DATA_FOLDER = $previousWeb

    $edgePath = 'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
    $edgeArgs = @(
        "--user-data-dir=$edgeProfile", '--no-first-run', '--no-default-browser-check',
        '--disable-features=msEdgeSidebarV2', '--new-window', 'about:blank')
    $edge = Start-Process -FilePath $edgePath -ArgumentList $edgeArgs -PassThru
    $edgeDeadline = [DateTime]::UtcNow.AddSeconds(20)
    do {
        Start-Sleep -Milliseconds 300
        $edge.Refresh()
    } while ($edge.MainWindowHandle -eq 0 -and [DateTime]::UtcNow -lt $edgeDeadline)
    if ($edge.MainWindowHandle -eq 0) { throw 'Isolated Edge window did not open' }
    [void][ForegroundWindow]::SetForegroundWindow($edge.MainWindowHandle)
    Start-Sleep -Milliseconds 700

    $detail = "Atlas helps clinics automate patient intake and appointment scheduling. Next step: finish the intake form, verify the retry workflow, and send the updated setup notes to the team before Friday's architecture review."
    [void](Send-Frame $session 'https://notes.example/atlas' 'Project Atlas - README' $detail)
    $db = Join-Path $profileDir 'secondmemory\state.db'
    $evidenceDeadline = [DateTime]::UtcNow.AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 1500
        [void][ForegroundWindow]::SetForegroundWindow($edge.MainWindowHandle)
        [void](Send-Frame $session 'https://notes.example/atlas' 'Project Atlas - README' $detail)
        $evidence = [int](python -c "import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute('select count(*) from local_evidence').fetchone()[0])" $db)
    } while ($evidence -lt 1 -and [DateTime]::UtcNow -lt $evidenceDeadline)
    if ($evidence -lt 1) { throw 'Source episode was not indexed' }
    $popup = $null
    $popupDeadline = [DateTime]::UtcNow.AddSeconds(20)
    while (!$popup -and [DateTime]::UtcNow -lt $popupDeadline) {
        [void][ForegroundWindow]::SetForegroundWindow($edge.MainWindowHandle)
        [void](Send-Frame $session 'https://mail.example/' 'Compose - Gmail' 'New message. Cold outreach to clinics about patient intake and appointment scheduling. Send')
        $popup = Wait-AppWindow $app.Id { param($w)
            $rect = $w.Current.BoundingRectangle
            return [ForegroundWindow]::IsWindowVisible([IntPtr]$w.Current.NativeWindowHandle) -and $rect.Width -ge 500 -and $rect.Width -le 520 -and $rect.Height -ge 270
        } 2
    }
    if (!$popup) { throw "Recommendation popup did not appear for $Scenario" }

    $contentDeadline = [DateTime]::UtcNow.AddSeconds(8)
    do {
        $names = @($popup.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { try { $_.Current.Name } catch { $null } } | Where-Object { $_ })
        $joined = $names -join "`n"
        if ($joined.Contains("before Friday's architecture review.")) { break }
        Start-Sleep -Milliseconds 250
    } while ([DateTime]::UtcNow -lt $contentDeadline)
    if (!$joined.Contains("before Friday's architecture review.")) {
        throw "Popup text is incomplete: $joined"
    }
    $textElements = @($popup.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
        Where-Object { try { $_.Current.Name.Contains('Atlas helps clinics') } catch { $false } })
    $height = if ($textElements.Count) { ($textElements | ForEach-Object { $_.Current.BoundingRectangle.Height } | Measure-Object -Maximum).Maximum } else { 0 }
    if ($height -lt 30) { throw "Recommendation did not wrap to multiple rows; measured text height $height" }
    Write-Output "PASS $Scenario popup shows complete wrapped text (UIA text height $height)"

    if ($Scenario -eq 'close') {
        if (!(Invoke-NamedButton $popup 'Close')) { throw 'Could not invoke popup Close' }
        Start-Sleep -Seconds 3
    } elseif ($Scenario -eq 'copy') {
        if (!(Invoke-NamedButton $popup 'Copy')) { throw 'Could not invoke popup Copy' }
        Start-Sleep -Seconds 3
    } else {
        Start-Sleep -Seconds 14
    }

    $app.Refresh()
    if ($app.HasExited) { throw "App exited after $Scenario interaction: $($app.ExitCode)" }
    if (!$app.Responding) { throw "App stopped responding after $Scenario interaction" }
    $stillVisible = Wait-AppWindow $app.Id { param($w)
        $rect = $w.Current.BoundingRectangle
        return [ForegroundWindow]::IsWindowVisible([IntPtr]$w.Current.NativeWindowHandle) -and $rect.Width -ge 500 -and $rect.Width -le 520 -and $rect.Height -ge 270
    } 1
    if ($stillVisible) { throw "Popup remained visible after $Scenario interaction" }
    Write-Output "PASS $Scenario popup closed and app remained responsive"
} finally {
    $env:LOCALAPPDATA = $previousData
    $env:WEBVIEW2_USER_DATA_FOLDER = $previousWeb
    Stop-IsolatedProcesses
    Start-Sleep -Milliseconds 800
    $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
    if ((Split-Path -Parent (Resolve-Path -LiteralPath $profileDir).Path) -eq $tempRoot -and
        (Split-Path -Leaf $profileDir) -match '^secondmemory-popup-[0-9a-f-]{36}$') {
        for ($attempt = 0; $attempt -lt 10; $attempt++) {
            try { Remove-Item -LiteralPath $profileDir -Recurse -Force; break } catch { Start-Sleep -Milliseconds 500 }
        }
    }
}
