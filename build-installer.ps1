# build-installer.ps1
# Writes the runtime-key the shim reads, stages the speech runtime, builds the NSIS
# installer via Tauri, and verifies the bundle. Node and the CLI are NOT bundled: the
# app downloads them on first launch (src-tauri/src/commands/runtime.rs).
#
# Usage: .\build-installer.ps1 (PowerShell 7)

#Requires -Version 7

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$Root       = $PSScriptRoot
$Cfg        = Get-Content (Join-Path $Root "runtime.json") -Raw | ConvertFrom-Json
$Key        = "$($Cfg.cliVersion)-node$($Cfg.nodeVersion)"   # must match runtime_key() in runtime.rs
$KeyFile    = Join-Path $Root "assets\windows\bin\runtime-key"
$ReleaseDir = Join-Path $Root "src-tauri\target\release"
# The Tauri CLI CI builds with (.github/workflows/ci.yaml). It isn't a repo dependency, and a bare
# `npx tauri` would fetch the unrelated npm package named `tauri`.
$TauriCli   = "@tauri-apps/cli@2.12.2"

function Fail([string]$msg) { Write-Host ""; Write-Error "[build] $msg"; exit 1 }
function Step([string]$msg) { Write-Host ""; Write-Host "==> $msg" -ForegroundColor Cyan }

# -- 1. Runtime key and speech runtime ---------------------------------------
Step "[1/3] Writing runtime-key $Key and staging the speech runtime"
New-Item -ItemType Directory -Force -Path (Split-Path $KeyFile) | Out-Null
[System.IO.File]::WriteAllText($KeyFile, $Key, (New-Object System.Text.UTF8Encoding($false)))
# Set first: under strict mode reading an unset $LASTEXITCODE throws.
$global:LASTEXITCODE = 0
& (Join-Path $Root "scripts\stage-speech.ps1")
if ($LASTEXITCODE -ne 0) { Fail "scripts\stage-speech.ps1 failed with exit code $LASTEXITCODE" }

# -- 2. Build ----------------------------------------------------------------
# tauri.speech.windows.json installs the speech DLLs in speech\ and speech\cpu\ next to the exe.
Step "[2/3] Building NSIS installer via Tauri"
Push-Location $Root
try {
    npx --yes $TauriCli build --bundles nsis --config src-tauri\tauri.speech.windows.json
    if ($LASTEXITCODE -ne 0) { Fail "tauri build failed with exit code $LASTEXITCODE" }
} finally { Pop-Location }

# -- 3. Post-build assertions ------------------------------------------------
Step "[3/3] Verifying the produced bundle"

$cliBins = (Get-Content (Join-Path $Root "assets\codemie-cli\package-lock.json") -Raw | ConvertFrom-Json -AsHashtable).packages["node_modules/@codemieai/code"].bin.Keys
foreach ($rel in (@($cliBins | ForEach-Object { "bin\$_.cmd" }) + "bin\runtime-key")) {
    if (-not (Test-Path (Join-Path $ReleaseDir $rel))) { Fail "bundle is missing $rel (looked in $ReleaseDir)" }
}
if ((Get-Content (Join-Path $ReleaseDir "bin\runtime-key") -Raw).Trim() -ne $Key) { Fail "bundle runtime-key does not match runtime.json ($Key)" }
$Speech = (Get-Content (Join-Path $Root "src-tauri\tauri.speech.windows.json") -Raw | ConvertFrom-Json -AsHashtable).bundle.resources
foreach ($rel in $Speech.Values) {
    if (-not (Test-Path (Join-Path $ReleaseDir $rel))) { Fail "bundle is missing the speech runtime's $rel (looked in $ReleaseDir)" }
}
# Both builds: Vulkan in speech\, the CPU build Connect loads without a Vulkan loader in speech\cpu\.
foreach ($dir in "speech", "speech\cpu") {
    if (-not (Test-Path (Join-Path $ReleaseDir "$dir\nemo_speech_asr_c.dll"))) { Fail "bundle is missing $dir\nemo_speech_asr_c.dll" }
}
if (Test-Path (Join-Path $ReleaseDir "speech\cpu\ggml-vulkan.dll")) { Fail "the CPU speech build has ggml-vulkan.dll: speech\cpu would need the Vulkan loader too" }
if (-not (Test-Path (Join-Path $ReleaseDir "licenses\nemo-speech\NOTICE"))) { Fail "bundle is missing NeMo-Speech.cpp's NOTICE" }
if (Test-Path (Join-Path $ReleaseDir "node\node.exe")) { Fail "Node is bundled: $ReleaseDir\node (it is downloaded on first launch)" }
if (Test-Path (Join-Path $ReleaseDir "cli")) { Fail "the CLI is bundled: $ReleaseDir\cli (it is downloaded on first launch)" }

$SetupExe = Get-ChildItem (Join-Path $ReleaseDir "bundle\nsis\*-setup.exe") -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $SetupExe) { Fail "no *-setup.exe produced in $ReleaseDir\bundle\nsis" }
# The name a release asset needs: scripts/generate-release-manifest.mjs looks for it.
$SetupExe = Move-Item $SetupExe.FullName (Join-Path $SetupExe.DirectoryName ($SetupExe.Name -replace "[ _]", "-")) -Force -PassThru
if ($SetupExe.Name -notmatch '^CodeMie-Connect-.+-x64-setup\.exe$') { Fail "unexpected installer name $($SetupExe.Name)" }

$installerMb = [math]::Round($SetupExe.Length / 1MB, 1)
if ($SetupExe.Length -gt 40MB) { Fail "installer is $installerMb MB (limit 40 MB) - a runtime tree or WebView2 offline installer was bundled" }

Write-Host ""
Write-Host "==> Done - all assertions passed." -ForegroundColor Green
Write-Host "    Installer: $($SetupExe.FullName) ($installerMb MB)"
