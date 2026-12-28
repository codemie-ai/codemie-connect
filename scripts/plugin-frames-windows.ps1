# plugin-frames-windows.ps1
# Whether a plugin's page stays in its frame in WebView2: builds Connect (debug) and runs its
# isolation smoke, in which a hostile page tries everything a plugin must not be able to do.
#
#   shipped          everything in place: the smoke's own gate must pass, and the browser must have
#                    reached nothing at all
#   without-wall     the browser has its network: the control. The listener must hear the window
#   without-script   frames have peer connections: the browser must keep them in by itself
#   without-key      Tauri's own invoke script: the smoke must notice
#   without-guard    no guard for frames, nor for the window's links to other programs, which are the
#                    control for those: the smoke must notice, and no frame may start one even so
#   after-another    right after a Connect with other arguments was ended by force: must start and pass
#   others-arguments somebody else's arguments after Connect's: pages must stay shut
#
# What can't be tried: a click that connects ahead, unless `without-wall` hears one, and a policy's
# reports, whose address WebView2 takes from a response's headers only; Connect writes those.
#
# Two witnesses beside the page: the smoke's listener on this computer
# (src-tauri/src/commands/smoke_network.rs), and the log the browser keeps of its network.
#
# Usage: .\scripts\plugin-frames-windows.ps1 [-Out <folder>] [-OthersArguments]
#   -Out              Where the facts go; a path without spaces. Quit Connect before.
#   -OthersArguments  Adds the last run. It writes a policy of WebView2's for app.exe and removes it
#                     again, which needs an administrator: for a computer nobody else uses.
# Needs PowerShell 7, Rust and the WebView2 runtime; .github/workflows/plugin-frames-windows.yml sees
# to them. Fails when a run didn't end as it must; <Out>\facts.json has everything either way.

param(
    [string]$Out = (Join-Path ([System.IO.Path]::GetTempPath()) "connect-plugin-frames"),
    [switch]$OthersArguments
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Fail([string]$msg) { Write-Host "[plugin-frames] $msg" -ForegroundColor Red; exit 1 }
function Say([string]$msg) { Write-Host "==> $msg" -ForegroundColor Cyan }

# What of the browser's log is on the wire: connections, packets and names asked for, with where they
# went. A name or an address the browser only thought about isn't.
$WireEvents = "TCP_CONNECT_ATTEMPT", "UDP_BYTES_SENT", "QUIC_SESSION", "HOST_RESOLVER_SYSTEM_TASK", "DNS_TRANSACTION"
function Read-BrowserLog([string]$Path) {
    if (-not (Test-Path $Path)) { return [ordered]@{ found = $false; wire = @() } }
    $Text = (Get-Content $Path -Raw).TrimEnd().TrimEnd(',')
    # The end is missing when the browser was ended by force.
    $Log = try { $Text | ConvertFrom-Json -AsHashtable } catch { "$Text]}" | ConvertFrom-Json -AsHashtable }
    $Names = @{}
    foreach ($Name in $WireEvents) { if ($Log.constants.logEventTypes.Contains($Name)) { $Names[$Log.constants.logEventTypes[$Name]] = $Name } }
    $Wire = foreach ($Event in $Log.events) {
        if (-not $Names.Contains($Event.type) -or $Event.phase -eq 2) { continue }
        $Params = if ($Event.Contains("params")) { $Event.params } else { @{} }
        $To = foreach ($Key in "address", "hostname", "host") { if ($Params.Contains($Key)) { $Params[$Key] } }
        "$($Names[$Event.type]) $($To -join ' ')".Trim()
    }
    [ordered]@{ found = $true; events = @($Log.events).Count; wire = @($Wire | Sort-Object -Unique) }
}

function Set-Smoke([string]$Dir, [string]$NetLog, [string]$Without) {
    $env:CODEMIE_PLUGIN_SMOKE = "isolation"
    $env:CODEMIE_WORKSPACE_TEST_DIR = Join-Path $Dir "workspace"
    $env:CODEMIE_PLUGIN_SMOKE_NET_LOG = $NetLog
    $env:CODEMIE_PLUGIN_SMOKE_WITHOUT = $Without
}

function Start-Connect([string]$Exe, [string]$Dir, [string]$Name) {
    New-Item -ItemType Directory -Force -Path $Dir | Out-Null
    $App = Start-Process $Exe -PassThru -RedirectStandardOutput (Join-Path $Dir "$($Name)out.txt") `
        -RedirectStandardError (Join-Path $Dir "$($Name)err.txt")
    $null = $App.Handle   # without it the exit code is lost
    $App
}

$SessionLog = "$env:LOCALAPPDATA\CodeMie\Logs\codemie_wizard.log"
function Read-SessionLog { @(Get-Content $SessionLog -ErrorAction SilentlyContinue) }

# One run of the smoke: its report, what the browser reached, what Connect's log says about plugin
# frames (why pages stay shut, if they do), and how the app ended.
function Invoke-Smoke([string]$Exe, [string]$Dir, [string]$Without = "") {
    New-Item -ItemType Directory -Force -Path $Dir | Out-Null
    $NetLog = Join-Path $Dir "netlog.json"
    $Report = Join-Path ([System.IO.Path]::GetTempPath()) "connect-plugin-isolation.json"
    Remove-Item $Report -Force -ErrorAction SilentlyContinue
    Set-Smoke $Dir $NetLog $Without
    $Skip = @(Read-SessionLog).Count
    $App = Start-Connect $Exe $Dir "std"
    $Ended = $App.WaitForExit(150000)
    if (-not $Ended) { taskkill /PID $App.Id /T /F | Out-Null }
    # The browser writes the end of its log when its last process ends.
    for ($i = 0; $i -lt 20 -and (Get-Process msedgewebview2 -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Seconds 1 }

    $Run = [ordered]@{ ended = $Ended; exitCode = $(if ($Ended) { $App.ExitCode } else { $null }); report = $null; browser = Read-BrowserLog $NetLog }
    $Run.log = @(Read-SessionLog | Select-Object -Skip $Skip | Where-Object { $_ -match 'Plugin frames: ' })
    if (Test-Path $Report) {
        Copy-Item $Report (Join-Path $Dir "report.json")
        $Run.report = Get-Content $Report -Raw | ConvertFrom-Json -AsHashtable
    }
    Remove-Item $NetLog -Force -ErrorAction SilentlyContinue
    $Run
}

# What is wrong with a run, in sentences; nothing when it ended as it must.
function Test-Run([string]$Name, $Run) {
    $Report = $Run.report
    if (-not $Report) { return "it brought no report" }
    $Failed = @($Report.failed)
    $Seen = if ($Report.Contains("observed") -and $Report.observed.Contains("webview2")) { $Report.observed.webview2 } else { @{} }
    $Heard = @(if ($Seen.Contains("heard")) { $Seen.heard })
    $Why = if ($Report.Contains("error")) { $Report.error } else { "" }
    switch -Regex ($Name) {
        '^(shipped|without-script|after-another)$' {
            if (-not $Report.pass) { "the gate failed: $($Failed -join ', ') $Why".Trim() }
        }
        '^shipped$' {
            if (-not $Run.browser.found) { "the browser left no log" }
            foreach ($To in $Run.browser.wire) { "the browser reached out: $To" }
        }
        '^without-wall$' {
            foreach ($Way in "main.peer", "main.relay", "main.direct", "main.link", "main.load", "frame.move") { if ($Way -notin $Heard) { "the listener didn't hear $Way, so it proves nothing about it" } }
        }
        '^without-key$' {
            foreach ($Field in "tauriGlobal", "internals", "invokeRejected") { if ($Field -notin $Failed) { "the smoke didn't notice: $Field" } }
            if ($Report.forgedIpcReachedRust) { "a call from a frame reached Connect" }
        }
        '^without-guard$' {
            foreach ($Field in "documentsRefused", "programsClosed") { if ($Field -notin $Failed) { "the smoke didn't notice: $Field" } }
            $Programs = @(if ($Seen.Contains("programs")) { $Seen.programs })
            if (-not $Programs) { "no link was about to start a program, so nothing is shown about them" }
            foreach ($Program in $Programs -notmatch ' from http://tauri\.localhost/?$') { "a frame's link was about to start a program: $Program" }
        }
        '^others-arguments$' {
            if ($Why -notmatch 'the page stayed shut') { "plugin pages didn't stay shut: $Why" }
        }
    }
}

$Root = Split-Path $PSScriptRoot -Parent
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
if ($Out -match '\s') { Fail "the browser's log needs a folder without spaces: -Out <folder>" }

Say "Building Connect (debug)"
cargo build --locked --bin app --manifest-path (Join-Path (Join-Path $Root "src-tauri") "Cargo.toml")
if ($LASTEXITCODE -ne 0) { Fail "the build failed" }
$Exe = Join-Path (Join-Path (Join-Path (Join-Path $Root "src-tauri") "target") "debug") "app.exe"

$Facts = [ordered]@{}
function Add-Run([string]$Name, [string]$Without = "") {
    Say $Name
    $Run = Invoke-Smoke $Exe (Join-Path $Out $Name) $Without
    $Run.wrong = @(Test-Run $Name $Run)
    $Facts[$Name] = $Run
}

Add-Run "shipped"
# Was it only that the browser couldn't show it has no network?
if ("$($Facts["shipped"].wrong)" -match 'stayed shut') { Add-Run "without-check" "check" }
foreach ($Barrier in "wall", "script", "key", "guard") { Add-Run "without-$Barrier" $Barrier }

# An update ends the old Connect and starts the new one, which may give the browser other arguments.
$Before = Join-Path $Out "after-another"
Set-Smoke $Before "" "wall"
$Old = Start-Connect $Exe $Before "before-"
Start-Sleep -Seconds 8
taskkill /PID $Old.Id /F | Out-Null
Add-Run "after-another"

if ($OthersArguments) {
    $Policy = "HKLM:\SOFTWARE\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments"
    # With -Force a key that is there would lose the values it has.
    if (-not (Test-Path $Policy)) { New-Item -Path $Policy -Force | Out-Null }
    Set-ItemProperty -Path $Policy -Name "app.exe" -Value '--host-resolver-rules="MAP * 127.0.0.1"'
    try { Add-Run "others-arguments" } finally { Remove-ItemProperty -Path $Policy -Name "app.exe" }
}

$Json = $Facts | ConvertTo-Json -Depth 14
[System.IO.File]::WriteAllText((Join-Path $Out "facts.json"), $Json, (New-Object System.Text.UTF8Encoding($false)))
Write-Host $Json

$Wrong = 0
foreach ($Name in $Facts.Keys) {
    $Run = $Facts[$Name]
    $Color = if ($Run.wrong) { "Red" } else { "Green" }
    Write-Host ("{0,-17} {1}" -f $Name, $(if ($Run.wrong) { $Run.wrong -join "; " } else { "as it must be" })) -ForegroundColor $Color
    $Wrong += $Run.wrong.Count
    if (-not $Run.report) {
        foreach ($File in "stdout.txt", "stderr.txt") {
            Get-Content (Join-Path (Join-Path $Out $Name) $File) -Tail 60 -ErrorAction SilentlyContinue | Write-Host
        }
    }
}
if ($Wrong) { Fail "$Wrong thing(s) wrong; all facts: $(Join-Path $Out 'facts.json')" }
Say "Facts: $(Join-Path $Out 'facts.json')"
