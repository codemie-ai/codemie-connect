# stage-speech.ps1
# Stages the speech runtime for the Windows bundle: NeMo-Speech.cpp's prebuilt releases (Apache-2.0,
# NVIDIA), pinned and checked by SHA-256. The Vulkan build goes to assets\windows\speech\ and the
# CPU-only build to assets\windows\speech\cpu\: nemo_speech_asr_c.dll, every DLL it imports from
# its archive (the Visual C++ runtime's included), and the project's license files.
# `tauri build --config tauri.speech.windows.json` installs them in speech\ and speech\cpu\ next to
# the exe. Connect loads the Vulkan build when the system's Vulkan loader (vulkan-1.dll, from the
# graphics driver) loads, else the CPU build (src-tauri/src/recording/speech/nemo.rs). A build
# without them runs normally; only transcription is off.
#
# Usage: .\scripts\stage-speech.ps1 [-Force]
#   -Force                        Stage again even if this version is staged.
#   $env:NEMO_SPEECH_ARCHIVE      Use an already-downloaded Vulkan archive (still checked).
#   $env:NEMO_SPEECH_CPU_ARCHIVE  Use an already-downloaded CPU archive (still checked).
# The archives are kept in assets\windows\speech-downloads\ (what CI caches). Every stage checks
# each archive's SHA-256 and extracts it again; a kept archive that fails the check is downloaded
# again. Locally an already-staged folder is kept as it is; with $env:CI set (CI and the release)
# it never is, so nothing is built from files that weren't checked in this run. Idempotent.

param([switch]$Force)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # Invoke-WebRequest is many times slower with its progress bar

$Version = "0.3.1"
$Base    = "https://github.com/NVIDIA/NeMo-Speech.cpp/releases/download/v$Version"
# nemo_speech_asr_c.dll and everything it imports from bin\ (read from the DLLs' import tables).
# The archives' other DLLs (nmt, tts, concrt140, msvcp140_1/_2/_atomic_wait/_codecvt_ids) and
# nemo-speech.exe aren't needed. vulkan-1.dll comes with the graphics driver, not with the archive.
# Keep in step with src-tauri/tauri.speech.windows.json.
$CpuDlls = @(
    "nemo_speech_asr_c.dll", "nemo_speech_asr.dll", "nemo_speech_speechlm.dll",
    "llama.dll", "llama-common.dll", "ggml.dll", "ggml-base.dll", "ggml-cpu.dll",
    "msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll", "vcomp140.dll"
)
$Root = Split-Path $PSScriptRoot -Parent
$Out  = Join-Path (Join-Path (Join-Path $Root "assets") "windows") "speech"
$Downloads = Join-Path (Join-Path (Join-Path $Root "assets") "windows") "speech-downloads"
# What VERSION holds: the version and the folder's layout (since the CPU build moved into cpu\), so
# a stage in an older layout is staged again.
$Stamp = "$Version vulkan+cpu"
$Builds = @(
    @{ Name = "nemo-speech-$Version-windows-x86_64-vulkan"; What = "Vulkan"; Env = "NEMO_SPEECH_ARCHIVE"
       Sha = "3427c6c73003fbb68faa6ff1c0a71adabf22a1814688da6bde05ed8a144a91ea"
       Dlls = $CpuDlls + "ggml-vulkan.dll"; Out = $Out; Licenses = $true },
    @{ Name = "nemo-speech-$Version-windows-x86_64-cpu"; What = "CPU"; Env = "NEMO_SPEECH_CPU_ARCHIVE"
       Sha = "18b422adc6866fcc0778c6505a5ea0bd5d4e10e4916cde6b8687b63ac25ae3c8"
       Dlls = $CpuDlls; Out = (Join-Path $Out "cpu"); Licenses = $false }
)

function Fail([string]$msg) { Write-Error "[stage-speech] $msg"; exit 1 }
function Say([string]$msg) { Write-Host "==> $msg" -ForegroundColor Cyan }

function Sha([string]$path) { (Get-FileHash -Algorithm SHA256 $path).Hash.ToLowerInvariant() }

$VersionFile = Join-Path $Out "VERSION"
if (-not $Force -and -not $env:CI -and (Test-Path $VersionFile) -and ((Get-Content $VersionFile -Raw).Trim() -eq $Stamp)) {
    Say "NeMo-Speech.cpp $Version already staged in assets\windows\speech"
    exit 0
}

$Work = Join-Path ([System.IO.Path]::GetTempPath()) ("stage-speech-" + [guid]::NewGuid())
New-Item -ItemType Directory -Force -Path $Work | Out-Null
try {
    if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
    foreach ($b in $Builds) {
        $Archive = [Environment]::GetEnvironmentVariable($b.Env)
        if (-not $Archive) {
            $Archive = Join-Path $Downloads "$($b.Name).zip"
            if ((Test-Path $Archive) -and ((Sha $Archive) -ne $b.Sha)) {
                Say "The kept $($b.What) archive fails its checksum; downloading it again"
                Remove-Item $Archive -Force
            }
            if (-not (Test-Path $Archive)) {
                Say "Fetching NeMo-Speech.cpp $Version (Windows x64, $($b.What))..."
                New-Item -ItemType Directory -Force -Path $Downloads | Out-Null
                $Url  = "$Base/$($b.Name).zip"
                $Part = "$Archive.part"
                try { Invoke-WebRequest -Uri $Url -OutFile $Part -UseBasicParsing -MaximumRetryCount 3 }
                catch { Fail "download failed: $Url ($_)" }
                Move-Item $Part $Archive -Force
            }
        }
        $Got = Sha $Archive
        if ($Got -ne $b.Sha) {
            # A download of ours that fails the check isn't kept (an archive given by the caller is theirs).
            if (-not [Environment]::GetEnvironmentVariable($b.Env)) { Remove-Item $Archive -Force }
            Fail "checksum mismatch for ${Archive}: $Got, expected $($b.Sha)"
        }

        Expand-Archive -Path $Archive -DestinationPath $Work -Force
        $Bin = Join-Path (Join-Path $Work $b.Name) "bin"
        New-Item -ItemType Directory -Force -Path $b.Out | Out-Null
        foreach ($dll in $b.Dlls) {
            $src = Join-Path $Bin $dll
            if (-not (Test-Path $src)) { Fail "the $($b.What) archive has no bin\$dll" }
            Copy-Item $src (Join-Path $b.Out $dll)
        }
        if ($b.Licenses) {
            $Licenses = Join-Path (Join-Path (Join-Path (Join-Path $Work $b.Name) "share") "licenses") "nemo-speech"
            New-Item -ItemType Directory -Force -Path (Join-Path $Out "licenses") | Out-Null
            Copy-Item (Join-Path $Licenses "*") (Join-Path $Out "licenses") -Recurse
        }
    }
    # Written last: a stage cut short is staged again next time.
    [System.IO.File]::WriteAllText($VersionFile, "$Stamp`n", (New-Object System.Text.UTF8Encoding($false)))
} finally {
    Remove-Item $Work -Recurse -Force -ErrorAction SilentlyContinue
}

$Mb = [math]::Round(((Get-ChildItem $Out -Recurse -File | Measure-Object -Property Length -Sum).Sum) / 1MB, 1)
Say "Staged NeMo-Speech.cpp ${Version}: $Mb MB in assets\windows\speech (Vulkan) and speech\cpu (CPU)"
# A stage that ran no native command leaves $LASTEXITCODE unset; build-installer.ps1 reads it.
exit 0
