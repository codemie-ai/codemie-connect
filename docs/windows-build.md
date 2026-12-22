# Building CodeMie Connect on Windows

The Windows installer is built **on a Windows machine**: it can't be cross-compiled from macOS.
CI builds an unsigned one for every pull request (`.github/workflows/ci.yaml`, job
`Lint & Tests (Windows)`); the signed release installer is made by hand (README, "Windows installer").

## Prerequisites

1. **Visual Studio Build Tools** with the "Desktop development with C++" workload:
   <https://visualstudio.microsoft.com/visual-cpp-build-tools/>. Git also ships a `link.exe` (a
   POSIX tool); if you see `linker 'link.exe' not found` or odd linker errors, the Build Tools are
   missing.
2. **Rust** with the MSVC toolchain (`x86_64-pc-windows-msvc`, the default): <https://rustup.rs>.
3. **Node.js** LTS: <https://nodejs.org/>.
4. **PowerShell 7** (`winget install Microsoft.PowerShell`): `build-installer.ps1` doesn't run in
   Windows PowerShell 5.1.

The Tauri CLI needs no install: the script runs the version CI pins with `npx`.

## Build

```powershell
.\build-installer.ps1
```

It writes `assets\windows\bin\runtime-key` (from `runtime.json`; `cargo` can't build without it),
downloads the pinned speech runtime and checks its SHA-256, builds the installer, and checks what is
in it. The installer is:

```
src-tauri\target\release\bundle\nsis\CodeMie-Connect-<version>-x64-setup.exe
```

Node.js and the CodeMie CLI are not in it: Connect downloads them on the first launch.

A new checkout that only needs `cargo build` or `cargo test` can write the key alone:

```powershell
$c = Get-Content runtime.json -Raw | ConvertFrom-Json
[IO.File]::WriteAllText("$PWD\assets\windows\bin\runtime-key", "$($c.cliVersion)-node$($c.nodeVersion)")
```

## Checks

```powershell
npm test
cd src-tauri
cargo fmt --check
cargo clippy -- -D warnings
cargo test
```

## What the installer does

- It installs per user in `%LOCALAPPDATA%\CodeMie Connect`, without administrator rights.
- Windows 11 and an up-to-date Windows 10 have the WebView2 runtime. Where it is missing the
  installer runs Microsoft's own setup for it, which is inside the installer and downloads the
  runtime. That needs internet: without it nothing is installed.
- Your data is in `%APPDATA%\com.epam.codemie.installer\workspace`, the downloaded CLI runtime in
  `%LOCALAPPDATA%\CodeMie\runtime` and the logs in `%LOCALAPPDATA%\CodeMie\Logs`.
- Uninstalling removes the app, the CLI runtime and the app's own entry in the user PATH. Your data
  stays unless you tick the box to delete it. The logs, a data folder you moved elsewhere and the
  coding agents in `%USERPROFILE%\.codemie\agents`, with their PATH entry, always stay.
- An update from inside Connect keeps everything. Running a newer installer by hand first uninstalls
  the old version, if you leave its first choice selected: the CLI runtime is downloaded again, and
  "Launch at login" has to be turned off and on once in Settings.

## Different from macOS

- What a plugin draws itself (pages, widgets, its Settings section) doesn't open yet, because
  WebView2 can't isolate it the way macOS does. The plugin's background part works: routines, scripts
  and services.
- HTML mail is shown as text.
- A plugin's `.sh` scripts need Git for Windows, its Python scripts Python 3.
- Meeting recording needs Windows build 19041 or newer and is a preview.
