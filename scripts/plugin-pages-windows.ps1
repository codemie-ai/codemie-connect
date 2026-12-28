# plugin-pages-windows.ps1
# A plugin's pages in the real app on Windows: the marketplace smoke with the test plugins of
# ui\test\fixtures\plugins, each view in both themes, with a picture of each to look at. It also
# presses real keys in a plugin's page (F5, Ctrl+P and the like), which must do nothing to Connect.
#
# Usage: .\scripts\plugin-pages-windows.ps1 [-Out <folder>] [-Market <marketplace folder>]
#   -Out     Where report.json and pictures\ go. Quit Connect before.
#   -Market  Another marketplace folder, for the pages of its plugins.
# Needs PowerShell 7 and the debug build of Connect: scripts\plugin-frames-windows.ps1 makes it, as
# does `cargo build --bin app` in src-tauri. Fails when a page didn't load or showed an error, or a
# key was left to the browser. Keys are pressed only while Connect is the window in front; where it
# isn't, or the page heard none, that is said and is no failure.

param(
    [string]$Out = (Join-Path ([System.IO.Path]::GetTempPath()) "connect-plugin-pages"),
    [string]$Market = (Join-Path (Split-Path $PSScriptRoot -Parent) "ui/test/fixtures/plugins")
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Fail([string]$msg) { Write-Host "[plugin-pages] $msg" -ForegroundColor Red; exit 1 }

$Exe = Join-Path (Split-Path $PSScriptRoot -Parent) "src-tauri/target/debug/app.exe"
if (-not (Test-Path $Exe)) { Fail "no debug build: $Exe" }
$Pictures = Join-Path $Out "pictures"
New-Item -ItemType Directory -Force -Path $Pictures | Out-Null
$Report = Join-Path ([System.IO.Path]::GetTempPath()) "connect-plugin-smoke.json"
Remove-Item $Report -Force -ErrorAction SilentlyContinue

$env:CODEMIE_PLUGIN_SMOKE = (Resolve-Path $Market).Path
$env:CODEMIE_PLUGIN_SMOKE_PICTURES = (Resolve-Path $Pictures).Path
Remove-Item Env:CODEMIE_PLUGIN_SMOKE_WITHOUT, Env:CODEMIE_PLUGIN_SMOKE_NET_LOG, Env:CODEMIE_WORKSPACE_TEST_DIR -ErrorAction SilentlyContinue
$App = Start-Process $Exe -PassThru -RedirectStandardOutput (Join-Path $Out "stdout.txt") -RedirectStandardError (Join-Path $Out "stderr.txt")
$null = $App.Handle   # without it the exit code is lost
if (-not $App.WaitForExit(330000)) { taskkill /PID $App.Id /T /F | Out-Null }

if (-not (Test-Path $Report)) {
    Get-Content (Join-Path $Out "stdout.txt"), (Join-Path $Out "stderr.txt") -Tail 60 -ErrorAction SilentlyContinue | Write-Host
    Fail "the window never reported"
}
Copy-Item $Report (Join-Path $Out "report.json")
$Smoke = Get-Content $Report -Raw | ConvertFrom-Json -AsHashtable
$Taken = @(Get-ChildItem $Pictures -Filter *.png)
Write-Host "Pictures: $($Taken.Count) in $Pictures"
$Manners = if ($Smoke.Contains("manners")) { $Smoke.manners } else { @{ pressed = $false; heard = @() } }
Write-Host "Keys pressed: $($Manners.pressed). The page heard: $(if ($Manners.heard) { $Manners.heard -join ', ' } else { 'nothing' })"
if (-not $Smoke.framedBeforeLoad) { Write-Host "No page was made before its plugin had loaded, so that case wasn't tried" }
foreach ($Why in $Smoke.failed) { Write-Host "- $Why" -ForegroundColor Red }
if (-not $Smoke.pass) { Fail "a plugin's page isn't as it must be; everything is in $(Join-Path $Out 'report.json')" }
if (-not $Taken) { Fail "there are no pictures" }
Write-Host "All pages loaded without an error." -ForegroundColor Green
