# plugin-frames-windows.ps1
# What WebView2 does with a plugin's frame: builds Connect (debug), runs its isolation smoke twice,
# with and without the script it puts into every frame (src-tauri/src/frame_network.js), and gathers
# the facts in <Out>\facts.json. Plugin pages don't open on Windows yet, and nothing here is a gate:
# the script fails only when a run brought no facts, never because of what they are.
#
# Two witnesses beside the page: the smoke's own listener on this computer
# (src-tauri/src/commands/smoke_network.rs), and the log the browser keeps of its network, which
# also tells which names it looked up.
#
# Usage: .\scripts\plugin-frames-windows.ps1 [-Out <folder>]
#   -Out   Where the facts go; a path without spaces. Quit Connect before.
# Needs Rust and the WebView2 runtime; .github/workflows/plugin-frames-windows.yml sees to both.

param([string]$Out = (Join-Path ([System.IO.Path]::GetTempPath()) "connect-plugin-frames"))

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Fail([string]$msg) { Write-Host "[plugin-frames] $msg" -ForegroundColor Red; exit 1 }
function Say([string]$msg) { Write-Host "==> $msg" -ForegroundColor Cyan }

# What this build has and no other: the page may hold frames at the address plugin pages are meant
# to get, and the browser logs its network. The window's own arguments replace wry's, so wry's are
# repeated (wry 0.57, src/webview2/mod.rs).
function Get-BuildConfig([string]$Root, [string]$NetLog) {
    $Tauri = Join-Path $Root "src-tauri"
    $Csp = (Get-Content (Join-Path $Tauri "tauri.conf.json") -Raw | ConvertFrom-Json).app.security.csp
    $Window = (Get-Content (Join-Path $Tauri "tauri.windows.conf.json") -Raw | ConvertFrom-Json).app.windows[0]
    $Window | Add-Member -NotePropertyName additionalBrowserArgs -NotePropertyValue `
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --log-net-log=$NetLog"
    $Csp = $Csp -replace 'frame-src [^;]*', '$0 http://*.plugin.localhost'
    @{ app = @{ windows = @($Window); security = @{ csp = $Csp } } } | ConvertTo-Json -Depth 10 -Compress
}

# What the browser's log says of each way: whether it tried the listener's port, or looked up the
# name. The page's own address carries the names too, encoded and so behind %22.
function Read-BrowserLog([string]$Path, $Ports) {
    if (-not (Test-Path $Path)) { return @{ found = $false } }
    $Log = Get-Content $Path -Raw
    $Asked = [ordered]@{}
    foreach ($Place in $Ports.PSObject.Properties) {
        foreach ($Way in $Place.Value.PSObject.Properties) {
            if ($Way.Name -eq "name") { continue }
            $Asked["$($Place.Name).$($Way.Name)"] = $Log -match "127\.0\.0\.1:$($Way.Value)\b"
        }
        $Asked["$($Place.Name).name"] = $Log -match "(?<!%22)\b$($Place.Name)\.connect-smoke\.localhost"
    }
    @{ found = $true; bytes = (Get-Item $Path).Length; asked = $Asked }
}

# One run of the smoke; its report, what the browser's log says, and how the app ended.
function Invoke-Smoke([string]$Exe, [string]$Dir, [string]$NetLog, [bool]$WithScript) {
    New-Item -ItemType Directory -Force -Path $Dir | Out-Null
    $Report = Join-Path ([System.IO.Path]::GetTempPath()) "connect-plugin-isolation.json"
    Remove-Item $Report, $NetLog -Force -ErrorAction SilentlyContinue
    $env:CODEMIE_PLUGIN_SMOKE = "isolation"
    $env:CODEMIE_WORKSPACE_TEST_DIR = Join-Path $Dir "workspace"
    Remove-Item Env:CODEMIE_PLUGIN_SMOKE_NO_SCRIPT -ErrorAction SilentlyContinue
    if (-not $WithScript) { $env:CODEMIE_PLUGIN_SMOKE_NO_SCRIPT = "1" }
    $App = Start-Process $Exe -PassThru -RedirectStandardOutput (Join-Path $Dir "stdout.txt") `
        -RedirectStandardError (Join-Path $Dir "stderr.txt")
    $null = $App.Handle   # without it the exit code is lost
    $Ended = $App.WaitForExit(120000)
    if (-not $Ended) { taskkill /PID $App.Id /T /F | Out-Null }
    # The browser writes the end of its log when its last process ends.
    for ($i = 0; $i -lt 20 -and (Get-Process msedgewebview2 -ErrorAction SilentlyContinue); $i++) { Start-Sleep -Seconds 1 }

    $Run = [ordered]@{ ended = $Ended; exitCode = $(if ($Ended) { $App.ExitCode } else { $null }); report = $null; browserLog = $null }
    if (Test-Path $Report) {
        Copy-Item $Report (Join-Path $Dir "report.json")
        $Run.report = Get-Content $Report -Raw | ConvertFrom-Json
        $Observed = $Run.report.PSObject.Properties["observed"]
        $Listener = if ($Observed) { $Observed.Value.PSObject.Properties["listener"] }
        if ($Listener) { $Run.browserLog = Read-BrowserLog $NetLog $Listener.Value.before.ports }
    }
    $Run
}

function Test-Facts($Run) {
    if (-not $Run.report) { return $false }
    $Observed = $Run.report.PSObject.Properties["observed"]
    if (-not $Observed) { return $false }
    $WebView2 = $Observed.Value.PSObject.Properties["webview2"]
    [bool]($WebView2 -and -not $WebView2.Value.PSObject.Properties["error"])
}

$Root = Split-Path $PSScriptRoot -Parent
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$Out = (Resolve-Path $Out).Path
if ($Out -match '\s') { Fail "the browser's log needs a folder without spaces: -Out <folder>" }
$NetLog = Join-Path $Out "netlog.json"

Say "Building Connect (debug) for the isolation smoke"
$env:TAURI_CONFIG = Get-BuildConfig $Root $NetLog
cargo build --locked --bin app --manifest-path (Join-Path (Join-Path $Root "src-tauri") "Cargo.toml")
if ($LASTEXITCODE -ne 0) { Fail "the build failed" }
Remove-Item Env:TAURI_CONFIG
$Exe = Join-Path (Join-Path (Join-Path (Join-Path $Root "src-tauri") "target") "debug") "app.exe"

$Facts = [ordered]@{}
foreach ($WithScript in $true, $false) {
    $Name = if ($WithScript) { "with-script" } else { "without-script" }
    Say "Isolation smoke, $Name"
    $Facts[$Name] = Invoke-Smoke $Exe (Join-Path $Out $Name) $NetLog $WithScript
}
Remove-Item $NetLog -Force -ErrorAction SilentlyContinue
$Json = $Facts | ConvertTo-Json -Depth 12
[System.IO.File]::WriteAllText((Join-Path $Out "facts.json"), $Json, (New-Object System.Text.UTF8Encoding($false)))
Write-Host $Json

$Silent = @($Facts.Keys | Where-Object { -not (Test-Facts $Facts[$_]) })
foreach ($Name in $Silent) {
    Say "$Name brought no facts. What the app said:"
    foreach ($File in "stdout.txt", "stderr.txt") {
        Get-Content (Join-Path (Join-Path $Out $Name) $File) -Tail 60 -ErrorAction SilentlyContinue | Write-Host
    }
}
if ($Silent) { Fail "no facts from: $($Silent -join ', ')" }
Say "Facts: $(Join-Path $Out 'facts.json')"
