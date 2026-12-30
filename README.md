<div align="center">

<img src="assets/codemie-logo.svg" alt="CodeMie" width="96" />

# CodeMie Connect

**Set up CodeMie, your AI coding tools and Claude Desktop on macOS or Windows in a few clicks. No terminal required.**

[![Latest release](https://img.shields.io/github/v/release/codemie-ai/codemie-connect?style=flat-square&label=release&color=2ea44f)](https://github.com/codemie-ai/codemie-connect/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/codemie-ai/codemie-connect/ci.yaml?branch=main&style=flat-square&label=CI)](https://github.com/codemie-ai/codemie-connect/actions/workflows/ci.yaml)
[![Platform](https://img.shields.io/badge/platform-macOS%2010.15%2B%20%7C%20Windows-000000?style=flat-square&logo=apple&logoColor=white)](#requirements)
[![Built with Tauri](https://img.shields.io/badge/built%20with-Tauri%20v2-24C8DB?style=flat-square&logo=tauri&logoColor=white)](https://tauri.app)
[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg?style=flat-square)](LICENSE)
[![Signed and notarized](https://img.shields.io/badge/Apple-signed%20%26%20notarized-555555?style=flat-square&logo=apple&logoColor=white)](#download)

<img src="docs/media/demo.gif" alt="CodeMie Connect walkthrough" width="760" />

</div>

## Workspace milestone branch

This branch adds **Today, Calendar, Inbox, Workspaces and Settings** with CodeMie light/dark/system appearance. Local notes, commitments, focus, layouts and schedules work without CodeMie or Claude. Existing installation, profiles, AI tools, Desktop proxy, health, logs and CLI usage are under Settings and prepare their runtime only when requested.

In **Settings → Microsoft 365**, choose read capabilities, sign in with the shared CodeMie public application, explicitly bind a workspace and select its calendars, Outlook or Teams chats. Microsoft authentication is separate from platform sign-in. Keep write permissions off for read-only use. Event creation and replies require a separate native review and confirmation; ambiguous dispatches require checking the provider.

Connect stores workspace state separately in its application-data `workspace` directory, and its own Microsoft session cache in a private file on macOS (folder `0700`, file `0600`), following Echo’s approach. The Microsoft integration never imports Echo/CLI caches or reads Keychain. Windows uses a DPAPI-protected file. Closing the window keeps jobs running only when background mode is enabled; explicit Quit stops them. OS notification display depends on system settings. Privacy export includes user-owned local content only.

Optional source-reading AI uses durable, pinned-profile jobs and currently supports an isolated Claude API-key profile when the installed CLI can enforce tool-free execution. OAuth/CodeMie profiles fail closed for this operation; manual drafts and all core views remain usable. Echo plugin execution is outside this milestone.

Qualification status and outstanding platform/live gates are tracked in [the milestone validation report](prototypes/milestone-1/IMPLEMENTATION-VALIDATION.md). Build this branch with Rust **1.90+**. Existing release downloads below refer to published releases, not this branch.

## What is it

CodeMie Connect is a small native desktop app for macOS and Windows that gets you from a fresh machine to a working
[CodeMie](https://github.com/codemie-ai/codemie-code) setup. It installs and configures the
CodeMie CLI, signs you in, installs AI coding tools such as Claude Code, points Claude Desktop
at the CodeMie gateway, and checks that everything is healthy.

- **Nothing to install first.** The app downloads what it needs (Node.js and the CodeMie CLI) on first launch, into its own folder.
- **Sign in with your CodeMie account**, or bring your own key, or use a local model through Ollama.
- **Small.** About 4 MB, a Tauri app on the system WebKit instead of a bundled browser.
- **Transparent.** A "what CodeMie ran" panel lists every command the app executed for you.

## Download

<p>
  <a href="https://github.com/codemie-ai/codemie-connect/releases/latest">
    <img src="assets/download-macos.svg" alt="Download for macOS" width="244" height="56" />
  </a>
  <a href="https://github.com/codemie-ai/codemie-connect/releases/latest">
    <img src="assets/download-windows.svg" alt="Download for Windows" width="244" height="56" />
  </a>
</p>

The buttons open the latest release. Pick the asset for your system:

- **macOS:** `CodeMie-Connect-<version>-aarch64.dmg` (Apple Silicon). Signed, notarized by Apple, with a `.sha256` checksum next to it.
- **Windows:** `CodeMie-Connect-<version>-x64-setup.exe` (64-bit). Code-signed by EPAM Systems Inc., with a `.sha256` checksum next to it. It installs per user and needs no administrator rights.

To verify a download, compare its SHA-256 with the `.sha256` file: `shasum -a 256 -c <file>.sha256` on macOS, `(Get-FileHash <file>).Hash` on Windows.

The app checks for updates itself. The release page has the notes.

## Install

**macOS**

1. Open the downloaded `.dmg`.
2. Drag **CodeMie Connect** to **Applications**.
3. Launch it from Applications or Spotlight.

**Windows**

1. Run the downloaded `-setup.exe`.
2. Launch **CodeMie Connect** from the Start menu.

On the first launch the app prepares its runtime (a one-time download of a few tens of MB). If the
machine already has a CodeMie CLI, this step is skipped.

## Basic usage

The sidebar has four places plus an analytics shortcut.

| Screen | What it is for |
|---|---|
| **Home** | A checklist on first run, then status cards: sign-in, installed tools, connections, health. |
| **Tools** | Install, update and remove AI coding tools (Claude Code and others). Tools run from your terminal; this screen only sets them up. |
| **Connections** | **Connect Claude Desktop** to the CodeMie gateway, or **Restart** the connection if Claude Desktop lost it, or **Disconnect** it (asks to confirm, removes the CodeMie connection from Claude Desktop; the proxy keeps running, and **Connect** reconnects; quit and reopen Claude Desktop to apply either change). CLI equivalents: `codemie proxy connect --claude-desktop` and `codemie proxy disconnect --claude-desktop`. |
| **Health** | Runs `codemie doctor` and checks your account, grouped and in plain language. |
| **CLI usage analytics** | Builds an HTML report of your local AI CLI usage and opens it in the browser. |

### First run in four steps

1. **Set up [CodeMie Code](https://github.com/codemie-ai/codemie-code).** Choose how CodeMie reaches a model: sign in with your CodeMie account (opens your browser), or use your own key, or a local model with Ollama. Pick your CodeMie project when asked.
2. **Install a tool.** Open **Tools** and install Claude Code (or any other listed tool).
3. **Connect Claude Desktop** (optional). Open **Connections** and press **Connect**.
4. **Verify.** Open **Health** and run **Check everything again**. Everything should be green.

Afterwards, use your tool from a terminal as usual, for example `claude`.

## Meeting recording

Connect can record your Teams calls and turn them into a transcript, with the voices told apart, on this computer. It records your microphone and Teams' audio as two tracks, and writes the transcript to the meeting's folder beside the Teams transcript, so the meeting's notes and tasks can use either or both.

- **Off until you install the Meeting Recorder plugin.** Without it Connect shows no recording controls and runs nothing.
- **On-device.** Speech recognition runs in Connect. The audio never leaves your computer and is never stored in the meetings folder; it is deleted after transcription unless you keep it.
- **Nothing records by itself.** You choose Record, Join & record, or "Always" for a calendar meeting.
- **Setup** asks for the microphone and system audio permissions and downloads the speech models (about 860 MB) once.
- Needs macOS 14.2 or newer (Apple Silicon), or Windows 10/11 (64-bit; Windows: preview until checked on a real machine). Older macOS runs the rest of Connect.

## Requirements

- macOS 10.15 or newer (Apple Silicon for the current release), or Windows 10/11 (64-bit)
- Plugin pages need macOS 13.3 or newer, or Windows with Microsoft Edge WebView2 122 or newer (it updates itself)
- Internet access on the first launch
- A CodeMie account, or an API key for your own provider

## Development

```bash
# tests
npm test                          # frontend unit tests (node:test)
cargo test --manifest-path src-tauri/Cargo.toml

# run the app with hot reload
cd src-tauri && cargo tauri dev
```

Prerequisites: stable [Rust](https://rustup.rs), the Tauri CLI (`cargo install tauri-cli --version "^2" --locked`) and Node.js.

How it is built: the install logic lives in the frontend as plain ES modules (`ui/`), and the
Rust backend (`src-tauri/`) only exposes system operations (running commands, PTY, downloads,
PATH handling) as Tauri commands. See [AGENTS.md](AGENTS.md) and `.ai-run/guides/` for the
architecture and conventions.

## Releasing

Bump the version in `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml`, merge to `main`, then push a
matching tag:

```bash
git tag v2.1.1 && git push origin v2.1.1
```

The release workflow builds, signs and notarizes the DMG and publishes it with a checksum.
It needs these secrets in the `release` environment: `APPLE_CERTIFICATE` and
`APPLE_CERTIFICATE_PASSWORD` for signing, and an App Store Connect Team API key for notarization:
`APPLE_API_KEY_ID`, `APPLE_API_ISSUER` and `APPLE_API_KEY_P8` (the `.p8` file, base64-encoded).

### Windows installer (manual)

Windows signing cannot run in CI yet, so a maintainer adds the installer by hand. The workflow
generates `manifest.json` from the assets on the release, so the installer must be attached
**before** the release is published. Do it in this order:

1. **Build** the NSIS installer on a Windows machine with `.\build-installer.ps1` (see
   [docs/windows-build.md](docs/windows-build.md)) and **sign** it with the EPAM code-signing
   certificate. The script names it `CodeMie-Connect-<version>-x64-setup.exe`, a name
   `scripts/generate-release-manifest.mjs` recognizes; keep it.
2. **Verify** the signature (`Get-AuthenticodeSignature <exe>` must report `Valid`, signer
   `EPAM Systems Inc.`) and write the checksum next to it, in the same format as the DMG's:
   `shasum -a 256 <exe> > <exe>.sha256` (Git Bash), or `(Get-FileHash <exe>).Hash.ToLower() + "  <exe>"` in PowerShell.
3. **Upload to the draft release**, after the macOS job has created it and before it is published:
   `gh release upload v<version> <exe> <exe>.sha256 --clobber --repo codemie-ai/codemie-connect`.
   If the workflow already published the release, upload anyway and do step 5.
4. **Publish** the draft (the workflow's last job does this, or `gh release edit v<version> --draft=false`).
5. **Late upload only:** regenerate and replace the manifest:
   `node scripts/generate-release-manifest.mjs v<version> manifest.json && gh release upload v<version> manifest.json --clobber`.
6. **Check** `https://github.com/codemie-ai/codemie-connect/releases/latest/download/manifest.json`
   has a `windows-x86_64` entry, download its URL, and confirm the SHA-256 matches the `.sha256` file.
   On a clean Windows machine, check the installer's Digital Signatures tab (publisher
   `EPAM Systems Inc.`) and note what SmartScreen shows on first run; a valid signature does not
   guarantee a SmartScreen pass.

## License

Licensed under the [Apache License 2.0](LICENSE), the same as [CodeMie Code](https://github.com/codemie-ai/codemie-code).

---

<div align="center">
EPAM AI/Run CodeMie
</div>
