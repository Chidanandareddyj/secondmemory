param([string]$Bin = "$PSScriptRoot\target\debug")
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

function Get-OpenRouterUi([Windows.Automation.AutomationElement]$root) {
    $all = $root.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition)
    $load = $null
    $combo = $null
    $key = $null
    $matches = New-Object System.Collections.Generic.List[string]
    foreach ($el in $all) {
        try {
            $name = $el.Current.Name
            if (!$name) { continue }
            $type = $el.Current.ControlType.ProgrammaticName -replace '^ControlType\.', ''
            if ($type -eq 'Button' -and $name -like '*Load OpenRouter models*') {
                $load = $el
                $matches.Add("[$type] $name")
            } elseif ($type -eq 'ComboBox' -and $name -like '*OpenRouter*') {
                $combo = $el
                $matches.Add("[$type] $name")
            } elseif ($name -like '*OpenRouter (optional)*' -or
                      (($type -eq 'Edit' -or $type -eq 'Text') -and $name -like '*OpenRouter*' -and
                       $name -notlike '*model*' -and $name -notlike '*Filter*')) {
                $key = $el
                $matches.Add("[$type] $name")
            }
        } catch { }
    }
    return [pscustomobject]@{ Load = $load; Combo = $combo; Key = $key; Matches = $matches }
}
$profileDir = Join-Path ([IO.Path]::GetTempPath()) ("secondmemory-smoke-" + [guid]::NewGuid())
[void][IO.Directory]::CreateDirectory($profileDir)
$previousData = $env:LOCALAPPDATA
$previousWeb = $env:WEBVIEW2_USER_DATA_FOLDER
$widget = $null
$bridge = $null
try {
    $env:LOCALAPPDATA = $profileDir
    $env:WEBVIEW2_USER_DATA_FOLDER = Join-Path $profileDir "webview"
    $widget = Start-Process -FilePath "$Bin\secondmemory.exe" -PassThru
    $deadline = [DateTime]::UtcNow.AddSeconds(60)
    $loaded = $false
    while ([DateTime]::UtcNow -lt $deadline) {
        Start-Sleep -Milliseconds 500
        $widget.Refresh()
        if ($widget.HasExited) { throw "Widget exited with code $($widget.ExitCode)" }
        $handle = $widget.MainWindowHandle
        if (!$handle) { continue }
        try {
            $window = [Windows.Automation.AutomationElement]::FromHandle($handle)
        } catch {
            # The window can be recreated while startup is still settling.
            continue
        }
        $consent = $window.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
            Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
                $_.Current.Name.EndsWith('start capturing') } |
            Select-Object -First 1
        if ($consent) {
            $loaded = $true
            break
        }
    }
    if (!$loaded -or !$widget.Responding) { throw "Onboarding did not render" }
    $addKeys = $window.FindAll([Windows.Automation.TreeScope]::Descendants, [Windows.Automation.Condition]::TrueCondition) |
        Where-Object { $_.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and
            $_.Current.Name -eq 'Add API keys (optional)' } |
        Select-Object -First 1
    if (!$addKeys) { throw 'Onboarding is missing the API key disclosure' }
    $addKeys.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    Start-Sleep -Milliseconds 500
    $openRouterDeadline = [DateTime]::UtcNow.AddSeconds(15)
    $openRouterUi = Get-OpenRouterUi $window
    while ([DateTime]::UtcNow -lt $openRouterDeadline -and !$openRouterUi.Key) {
        # WebView2 may omit off-screen controls from the UIA tree until the page scrolls.
        try {
            $scrollable = $window.FindFirst(
                [Windows.Automation.TreeScope]::Descendants,
                [Windows.Automation.PropertyCondition]::new(
                    [Windows.Automation.AutomationElement]::IsScrollPatternAvailableProperty, $true))
            if ($scrollable) {
                $scrollPattern = $scrollable.GetCurrentPattern([Windows.Automation.ScrollPattern]::Pattern)
                if ($scrollPattern.Current.VerticallyScrollable) {
                    $next = [Math]::Min(100, $scrollPattern.Current.VerticalScrollPercent + 20)
                    $scrollPattern.SetScrollPercent(-1, $next)
                }
            }
        } catch { }
        Start-Sleep -Milliseconds 400
        $openRouterUi = Get-OpenRouterUi $window
    }
    $missing = @()
    if (!$openRouterUi.Key) { $missing += 'OpenRouter API key field' }
    if ($missing.Count -gt 0) {
        throw "Onboarding missing OpenRouter UI: $($missing -join ', '). Found: $($openRouterUi.Matches -join '; ')"
    }
    Write-Output ("Onboarding shows OpenRouter UI: " + (($openRouterUi.Matches | Select-Object -Unique) -join '; '))
    if (!(Test-Path "$profileDir\secondmemory\state.db")) { throw "Missing isolated state" }
    Write-Output "Widget responded and rendered onboarding"
    $listener = Get-NetTCPConnection -LocalPort 17331 -State Listen -OwningProcess $widget.Id
    if (!$listener) { throw "Widget did not start the browser inbox" }
    $bridge = [Diagnostics.Process]::new()
    $bridge.StartInfo.FileName = "$Bin\secondmemory-native-host.exe"
    $bridge.StartInfo.UseShellExecute = $false
    $bridge.StartInfo.CreateNoWindow = $true
    $bridge.StartInfo.RedirectStandardInput = $true
    $bridge.StartInfo.RedirectStandardOutput = $true
    [void]$bridge.Start()
    $writer = [IO.BinaryWriter]::new($bridge.StandardInput.BaseStream)
    $writer.Write([int]2)
    $writer.Write([byte[]](123,125))
    $writer.Close()
    if (!$bridge.WaitForExit(10000)) { throw "Native host timed out" }
    $reader = [IO.BinaryReader]::new($bridge.StandardOutput.BaseStream)
    $body = [Text.Encoding]::UTF8.GetString($reader.ReadBytes($reader.ReadInt32()))
    if ($body -ne '{"session":null}') { throw "Unexpected native reply before consent" }
    Write-Output "Browser host returned no capture session before consent"
} finally {
    $env:LOCALAPPDATA = $previousData
    $env:WEBVIEW2_USER_DATA_FOLDER = $previousWeb
    if ($bridge -and !$bridge.HasExited) { $bridge.Kill() }
    if ($widget -and !$widget.HasExited) {
        [void]$widget.CloseMainWindow()
        if (!$widget.WaitForExit(5000)) { $widget.Kill() }
    }
    Start-Sleep -Milliseconds 800
    $tempRoot = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
    if ((Split-Path -Parent (Resolve-Path -LiteralPath $profileDir).Path) -eq $tempRoot -and
        (Split-Path -Leaf $profileDir) -match '^secondmemory-smoke-[0-9a-f-]{36}$') {
        # WebView2 releases its lock asynchronously after the widget exits.
        for ($attempt = 0; $attempt -lt 15; $attempt++) {
            try {
                Remove-Item -LiteralPath $profileDir -Recurse -Force
                break
            } catch {
                if ($attempt -eq 14) { Write-Warning "Temporary profile still locked at $profileDir" }
                Start-Sleep -Seconds 1
            }
        }
    }
}
