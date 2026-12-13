# stage-speech.ps1
# Stages the speech runtime for the Windows bundle: NeMo-Speech.cpp's prebuilt Vulkan release
# (Apache-2.0, NVIDIA), pinned and checked by SHA-256. Copies nemo_speech_asr_c.dll, every DLL it
# imports from the archive (the Visual C++ runtime's included), and the project's license files
# into assets\windows\speech\. `tauri build --config tauri.speech.windows.json` installs them in
# speech\ next to the exe, where Connect loads them at first use
# (src-tauri/src/recording/speech/nemo.rs). The Vulkan build decodes on the CPU when there is no
# Vulkan device. A build without them runs normally; only transcription is off.
#
# Usage: .\scripts\stage-speech.ps1 [-Force]
#   -Force                  Stage again even if this version is staged.
#   $env:NEMO_SPEECH_ARCHIVE  Use an already-downloaded archive (still checked).
# Idempotent.

param([switch]$Force)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # Invoke-WebRequest is many times slower with its progress bar

$Version = "0.3.1"
$Name    = "nemo-speech-$Version-windows-x86_64-vulkan"
$Url     = "https://github.com/NVIDIA/NeMo-Speech.cpp/releases/download/v$Version/$Name.zip"
$Sha     = "3427c6c73003fbb68faa6ff1c0a71adabf22a1814688da6bde05ed8a144a91ea"
# The CPU-only archive, if the Vulkan one is ever dropped: nemo-speech-0.3.1-windows-x86_64-cpu.zip,
# SHA-256 18b422adc6866fcc0778c6505a5ea0bd5d4e10e4916cde6b8687b63ac25ae3c8.
#
# nemo_speech_asr_c.dll and everything it imports from bin\ (read from the DLLs' import tables).
# The archive's other DLLs (nmt, tts, concrt140, msvcp140_1/_2/_atomic_wait/_codecvt_ids) and
# nemo-speech.exe aren't needed. vulkan-1.dll comes with the graphics driver, not with this archive.
# Keep in step with src-tauri/tauri.speech.windows.json.
$Dlls = @(
    "nemo_speech_asr_c.dll", "nemo_speech_asr.dll", "nemo_speech_speechlm.dll",
    "llama.dll", "llama-common.dll", "ggml.dll", "ggml-base.dll", "ggml-cpu.dll", "ggml-vulkan.dll",
    "msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll", "vcomp140.dll"
)

$Root = Split-Path $PSScriptRoot -Parent
$Out  = Join-Path (Join-Path (Join-Path $Root "assets") "windows") "speech"

function Fail([string]$msg) { Write-Error "[stage-speech] $msg"; exit 1 }
function Say([string]$msg) { Write-Host "==> $msg" -ForegroundColor Cyan }

$VersionFile = Join-Path $Out "VERSION"
if (-not $Force -and (Test-Path $VersionFile) -and ((Get-Content $VersionFile -Raw).Trim() -eq $Version)) {
    Say "NeMo-Speech.cpp $Version already staged in assets\windows\speech"
    exit 0
}

$Work = Join-Path ([System.IO.Path]::GetTempPath()) ("stage-speech-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $Work | Out-Null
try {
    $Archive = $env:NEMO_SPEECH_ARCHIVE
    if (-not $Archive) {
        $Archive = Join-Path $Work "$Name.zip"
        Say "Fetching NeMo-Speech.cpp $Version (Windows x64, Vulkan)..."
        try { Invoke-WebRequest -Uri $Url -OutFile $Archive -UseBasicParsing -MaximumRetryCount 3 }
        catch { Fail "download failed: $Url ($_)" }
    }
    $Got = (Get-FileHash -Algorithm SHA256 $Archive).Hash.ToLowerInvariant()
    if ($Got -ne $Sha) { Fail "checksum mismatch for ${Archive}: $Got, expected $Sha" }

    Expand-Archive -Path $Archive -DestinationPath $Work -Force
    $Bin      = Join-Path (Join-Path $Work $Name) "bin"
    $Licenses = Join-Path (Join-Path (Join-Path (Join-Path $Work $Name) "share") "licenses") "nemo-speech"

    if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
    New-Item -ItemType Directory -Force -Path (Join-Path $Out "licenses") | Out-Null
    foreach ($dll in $Dlls) {
        $src = Join-Path $Bin $dll
        if (-not (Test-Path $src)) { Fail "the archive has no bin\$dll" }
        Copy-Item $src (Join-Path $Out $dll)
    }
    Copy-Item (Join-Path $Licenses "*") (Join-Path $Out "licenses") -Recurse
    [System.IO.File]::WriteAllText($VersionFile, "$Version`n", (New-Object System.Text.UTF8Encoding($false)))
} finally {
    Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue
}

$Mb = [math]::Round(((Get-ChildItem $Out -Recurse -File | Measure-Object -Property Length -Sum).Sum) / 1MB, 1)
Say "Staged NeMo-Speech.cpp ${Version}: $Mb MB in assets\windows\speech"
