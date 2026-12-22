//! Fetching a marketplace with the `git` command line, apart from everything of the user's.
//!
//! git runs with an empty environment except `PATH`, the locale and the system proxy variables
//! (`HTTPS_PROXY`, `HTTP_PROXY`, `ALL_PROXY`, `NO_PROXY`, either case: environment, not git
//! config, and corporate networks need them; ruling R33), a throwaway `HOME` and
//! `XDG_CONFIG_HOME`, and no system or global config (`GIT_CONFIG_NOSYSTEM`,
//! `GIT_CONFIG_GLOBAL=/dev/null`): none of the user's `insteadOf` rewrites, extra headers,
//! credential helpers, proxies-by-config or hooks apply, and no `GIT_*` variable reaches it.
//! On top, every call carries `-c` settings that allow https only (redirects included), verify
//! certificates, run no hooks, store and prompt no credentials, check links out as plain files
//! and never touch submodules. When the user explicitly allows their computer's git sign-in for a
//! marketplace (`GitAuth::UserHelpers`), that clone call adds their URL-matched
//! `credential.helper` entries and their `HOME` while keeping all other hardening in place. A call
//! that runs past its timeout is killed with everything it started (its process group).
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// How long a fetch may take.
pub const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// How git authenticates a marketplace clone.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GitAuth {
    #[default]
    None,
    UserHelpers {
        helpers: Vec<String>,
        use_http_path: Option<bool>,
        home: PathBuf,
    },
}

/// Fetches a marketplace. The real one is `CliGit`; tests use a stand-in so they never reach
/// the network.
pub trait Git: Send + Sync {
    /// Clones `url` at `reference` (a branch or tag; the default branch when `None`) into
    /// `dest`, which doesn't exist yet, and returns the commit it checked out. The error is
    /// git's reason, one line.
    fn clone_at(
        &self,
        url: &str,
        reference: Option<&str>,
        dest: &Path,
        auth: &GitAuth,
    ) -> Result<String, String>;

    /// Reads the user's configured credential helpers for `url` from their own git config.
    fn user_helpers(&self, _url: &str) -> Result<GitAuth, String> {
        Ok(GitAuth::None)
    }
}

/// The `git` command line.
pub struct CliGit {
    pub program: PathBuf,
    pub timeout: Duration,
    /// Where the variables git may have (`PASSED`) are read: Connect's own environment.
    pub read_env: fn(&str) -> Option<OsString>,
}

impl Default for CliGit {
    fn default() -> Self {
        Self {
            program: PathBuf::from("git"),
            timeout: GIT_TIMEOUT,
            read_env: process_env,
        }
    }
}

fn process_env(key: &str) -> Option<OsString> {
    std::env::var_os(key)
}

/// The only variables of Connect's environment git gets: the program search path, the locale
/// and the system proxy.
const PASSED: &[&str] = &[
    "PATH",
    "LANG",
    "LC_ALL",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];
/// What git for Windows needs besides.
const PASSED_ON_WINDOWS: &[&str] = &["SystemRoot", "TEMP", "TMP"];

#[cfg(windows)]
const NULL_DEVICE: &str = "NUL";
#[cfg(not(windows))]
const NULL_DEVICE: &str = "/dev/null";

/// The settings every git call runs with.
fn hardening() -> Vec<OsString> {
    let hooks = format!("core.hooksPath={NULL_DEVICE}");
    [
        hooks.as_str(),
        "protocol.allow=never",
        "protocol.https.allow=always",
        "http.sslVerify=true",
        "credential.helper=",
        "core.askPass=",
        "core.symlinks=false",
        "core.fsmonitor=false",
        "submodule.recurse=false",
    ]
    .iter()
    // A marketplace's own folders under Connect's data folder can pass 260 characters.
    .chain(cfg!(windows).then_some(&"core.longpaths=true"))
    .flat_map(|setting| [OsString::from("-c"), OsString::from(setting)])
    .collect()
}

/// `git clone --depth 1` of one branch or tag, never its submodules.
pub fn clone_args(url: &str, reference: Option<&str>, dest: &Path) -> Vec<OsString> {
    clone_args_with_auth(url, reference, dest, &GitAuth::None)
}

/// `git clone --depth 1` with optional opt-in credential helpers.
pub fn clone_args_with_auth(
    url: &str,
    reference: Option<&str>,
    dest: &Path,
    auth: &GitAuth,
) -> Vec<OsString> {
    let mut args = hardening();
    if let GitAuth::UserHelpers {
        helpers,
        use_http_path,
        ..
    } = auth
    {
        args.extend([
            OsString::from("-c"),
            OsString::from("http.followRedirects=false"),
        ]);
        if let Some(use_path) = use_http_path {
            args.extend([
                OsString::from("-c"),
                OsString::from(format!("credential.useHttpPath={use_path}")),
            ]);
        }
        for helper in helpers {
            if !helper.chars().any(char::is_control) {
                args.extend([
                    OsString::from("-c"),
                    OsString::from(format!("credential.helper={helper}")),
                ]);
            }
        }
    }
    args.extend(["clone", "--depth", "1", "--no-recurse-submodules"].map(OsString::from));
    if let Some(r) = reference {
        args.extend([OsString::from("--branch"), OsString::from(r)]);
    }
    args.extend([OsString::from("--"), OsString::from(url), dest.into()]);
    args
}

/// Matches a `[credential "<pattern>"]` subsection against `target_url` following Git's
/// `urlmatch` rules (scheme, port, optional username, exact or single-label `*.` host, and path
/// prefix at `/` boundaries).
fn credential_url_matches(pattern: &str, target_url: &str) -> bool {
    let Ok(target) = url::Url::parse(target_url) else {
        return false;
    };
    let (normalized, wildcard) = if let Some((scheme, rest)) = pattern.split_once("://*. ") {
        let _ = (scheme, rest);
        return false;
    } else if let Some((scheme, rest)) = pattern.split_once("://*.") {
        if rest.is_empty() || rest.starts_with('.') {
            return false;
        }
        (format!("{scheme}://{rest}"), true)
    } else {
        (pattern.to_string(), false)
    };
    let Ok(pat) = url::Url::parse(&normalized) else {
        return false;
    };
    if pat.scheme() != target.scheme()
        || pat.port_or_known_default() != target.port_or_known_default()
    {
        return false;
    }
    if !pat.username().is_empty() && pat.username() != target.username() {
        return false;
    }
    let (Some(pat_host), Some(target_host)) = (pat.host_str(), target.host_str()) else {
        return false;
    };
    if pat_host.contains('*') {
        return false;
    }
    let pat_host = pat_host.to_ascii_lowercase();
    let target_host = target_host.to_ascii_lowercase();
    let host_ok = if wildcard {
        target_host
            .strip_suffix(&format!(".{pat_host}"))
            .is_some_and(|sub| !sub.is_empty() && !sub.contains('.'))
    } else {
        target_host == pat_host
    };
    if !host_ok {
        return false;
    }
    let pat_path = pat.path().trim_end_matches('/');
    if pat_path.is_empty() {
        return true;
    }
    let target_path = target.path();
    target_path == pat_path
        || target_path
            .strip_prefix(pat_path)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn parse_git_bool(val: &str) -> Option<bool> {
    match val.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "1" => Some(true),
        "false" | "no" | "off" | "0" => Some(false),
        _ => None,
    }
}

/// Evaluates `git config -z --get-regexp '^credential(\..+)?\.(helper|usehttppath)$'` chunks in
/// order, preserving empty `helper =` resets and the effective `credential.useHttpPath` setting.
fn apply_credential_config(
    target_url: &str,
    raw: &[u8],
    helpers: &mut Vec<String>,
    use_http_path: &mut Option<bool>,
) {
    for entry in raw.split(|&b| b == 0) {
        let text = String::from_utf8_lossy(entry);
        // An unvalued boolean (`[credential] useHttpPath`) has no `\n` in `-z` output (`true`).
        let (key, value, bare_true) = match text.split_once('\n') {
            Some((k, v)) => (k.trim(), v, false),
            None if !text.trim().is_empty() => (text.trim(), "", true),
            None => continue,
        };
        let (applies, is_use_path) = if key.eq_ignore_ascii_case("credential.helper") {
            (true, false)
        } else if key.eq_ignore_ascii_case("credential.usehttppath") {
            (true, true)
        } else if key.len() > "credential..helper".len()
            && key[..11].eq_ignore_ascii_case("credential.")
            && key[key.len() - 7..].eq_ignore_ascii_case(".helper")
        {
            let pattern = &key[11..key.len() - 7];
            (credential_url_matches(pattern, target_url), false)
        } else if key.len() > "credential..usehttppath".len()
            && key[..11].eq_ignore_ascii_case("credential.")
            && key[key.len() - 12..].eq_ignore_ascii_case(".usehttppath")
        {
            let pattern = &key[11..key.len() - 12];
            (credential_url_matches(pattern, target_url), true)
        } else {
            (false, false)
        };
        if !applies {
            continue;
        }
        if is_use_path {
            if bare_true {
                *use_http_path = Some(true);
            } else if let Some(b) = parse_git_bool(value) {
                *use_http_path = Some(b);
            }
            continue;
        }
        if bare_true {
            continue;
        }
        let val = value.trim();
        if val.chars().any(char::is_control) {
            continue;
        }
        if val.is_empty() {
            helpers.clear();
        } else {
            helpers.push(val.to_string());
        }
    }
}

impl Git for CliGit {
    fn clone_at(
        &self,
        url: &str,
        reference: Option<&str>,
        dest: &Path,
        auth: &GitAuth,
    ) -> Result<String, String> {
        let parent = dest.parent().ok_or("no folder to clone into")?;
        let home = throwaway_home(parent)?;
        self.run_with_auth(
            &clone_args_with_auth(url, reference, dest, auth),
            parent,
            &home,
            auth,
        )?;
        self.head(dest, &home)
    }

    fn user_helpers(&self, url: &str) -> Result<GitAuth, String> {
        let home = (self.read_env)("HOME")
            .or_else(|| (self.read_env)("USERPROFILE"))
            .map(PathBuf::from)
            .or_else(|| Some(crate::ai::discover::home_dir()))
            .filter(|h| h.is_absolute())
            .ok_or_else(|| "Connect couldn’t find your home folder for git".to_string())?;
        let read_scope = |scope: &str| -> Result<Vec<u8>, String> {
            let mut cmd = Command::new(&self.program);
            cmd.args([
                "config",
                scope,
                "--includes",
                "-z",
                "--get-regexp",
                r"^credential(\..+)?\.(helper|usehttppath)$",
            ])
            .env_clear()
            .env("HOME", &home)
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null());
            if scope == "--global" {
                cmd.env("GIT_CONFIG_NOSYSTEM", "1");
            }
            let windows: &[&str] = if cfg!(windows) {
                PASSED_ON_WINDOWS
            } else {
                &[]
            };
            for key in PASSED.iter().chain(windows) {
                if let Some(value) = (self.read_env)(key) {
                    cmd.env(key, value);
                }
            }
            if let Some(xdg) = (self.read_env)("XDG_CONFIG_HOME") {
                cmd.env("XDG_CONFIG_HOME", xdg);
            }
            if cfg!(windows) {
                cmd.env("USERPROFILE", &home);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let out = cmd.output().map_err(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    "Connect needs git to fetch marketplaces; install it, then try again".into()
                } else {
                    e.to_string()
                }
            })?;
            if out.status.success() {
                Ok(out.stdout)
            } else if out.status.code() == Some(1) {
                Ok(Vec::new())
            } else {
                let err = String::from_utf8_lossy(&out.stderr);
                if scope == "--system"
                    && (err.contains("No such file") || err.contains("unable to read"))
                {
                    return Ok(Vec::new());
                }
                let line = err
                    .lines()
                    .map(str::trim)
                    .rfind(|l| !l.is_empty())
                    .unwrap_or("git config failed");
                Err(line.to_string())
            }
        };
        let mut helpers = Vec::new();
        let mut use_http_path = None;
        apply_credential_config(
            url,
            &read_scope("--system")?,
            &mut helpers,
            &mut use_http_path,
        );
        apply_credential_config(
            url,
            &read_scope("--global")?,
            &mut helpers,
            &mut use_http_path,
        );
        Ok(GitAuth::UserHelpers {
            helpers,
            use_http_path,
            home,
        })
    }
}

/// `<dir>/git-home`: git's `HOME` and `XDG_CONFIG_HOME`, empty.
fn throwaway_home(dir: &Path) -> Result<PathBuf, String> {
    let home = dir.join("git-home");
    std::fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    Ok(home)
}

impl CliGit {
    /// The commit checked out in `repo`.
    fn head(&self, repo: &Path, home: &Path) -> Result<String, String> {
        let mut args = hardening();
        args.extend(["rev-parse", "HEAD"].map(OsString::from));
        let commit = self.run(&args, repo, home)?.trim().to_string();
        let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
        if (commit.len() == 40 || commit.len() == 64) && hex(&commit) {
            Ok(commit.to_ascii_lowercase())
        } else {
            Err("git didn’t say which commit it fetched".into())
        }
    }

    /// git in `cwd`, with only the environment described in the module comment.
    #[cfg(test)]
    fn command(&self, args: &[OsString], cwd: &Path, home: &Path) -> Command {
        self.command_with_auth(args, cwd, home, &GitAuth::None)
    }

    fn command_with_auth(
        &self,
        args: &[OsString],
        cwd: &Path,
        throwaway: &Path,
        auth: &GitAuth,
    ) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(args).current_dir(cwd).env_clear();
        let windows: &[&str] = if cfg!(windows) {
            PASSED_ON_WINDOWS
        } else {
            &[]
        };
        for key in PASSED.iter().chain(windows) {
            if let Some(value) = (self.read_env)(key) {
                cmd.env(key, value);
            }
        }
        match auth {
            GitAuth::None => {
                cmd.env("HOME", throwaway).env("XDG_CONFIG_HOME", throwaway);
            }
            GitAuth::UserHelpers { home, .. } => {
                cmd.env("HOME", home);
                if let Some(xdg) = (self.read_env)("XDG_CONFIG_HOME") {
                    cmd.env("XDG_CONFIG_HOME", xdg);
                }
                if cfg!(windows) {
                    cmd.env("USERPROFILE", home);
                    for key in ["APPDATA", "LOCALAPPDATA"] {
                        if let Some(v) = (self.read_env)(key) {
                            cmd.env(key, v);
                        }
                    }
                }
            }
        }
        cmd.env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", NULL_DEVICE)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LFS_SKIP_SMUDGE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd
    }

    /// Runs git for at most `timeout`; returns its output, or the last line of its complaint.
    fn run(&self, args: &[OsString], cwd: &Path, home: &Path) -> Result<String, String> {
        self.run_with_auth(args, cwd, home, &GitAuth::None)
    }

    fn run_with_auth(
        &self,
        args: &[OsString],
        cwd: &Path,
        throwaway: &Path,
        auth: &GitAuth,
    ) -> Result<String, String> {
        let mut child = self
            .command_with_auth(args, cwd, throwaway, auth)
            .spawn()
            .map_err(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    "Connect needs git to fetch marketplaces; install it, then try again".into()
                } else {
                    e.to_string()
                }
            })?;
        let out = drain(
            child
                .stdout
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let err = drain(
            child
                .stderr
                .take()
                .map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() > self.timeout => {
                    kill_group(&mut child);
                    return Err(format!(
                        "it took longer than {} seconds",
                        self.timeout.as_secs()
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(25)),
                Err(e) => return Err(e.to_string()),
            }
        };
        let stdout = out.join().unwrap_or_default();
        let stderr = err.join().unwrap_or_default();
        if status.success() {
            return Ok(String::from_utf8_lossy(&stdout).into_owned());
        }
        let text = String::from_utf8_lossy(&stderr);
        let reason = text
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or("git failed");
        let reason = reason
            .strip_prefix("fatal: ")
            .or_else(|| reason.strip_prefix("error: "))
            .unwrap_or(reason);
        Err(reason
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect())
    }
}

/// Reads a pipe to its end on its own thread, keeping the first 64 KB.
fn drain(pipe: Option<Box<dyn Read + Send>>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = (&mut pipe).take(64 * 1024).read_to_end(&mut kept);
            let _ = io::copy(&mut pipe, &mut io::sink());
        }
        kept
    })
}

/// Kills git and everything it started (`git-remote-https` and the like), then reaps it.
fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    // SAFETY: killpg takes plain integers; the group is the child's own (`process_group(0)`),
    // and a group that is already gone only yields ESRCH.
    unsafe {
        libc::killpg(child.id() as i32, libc::SIGKILL);
    }
    #[cfg(windows)]
    crate::child::kill_tree(child.id());
    if let Err(e) = child.kill() {
        log::warn!("git: couldn't stop a fetch that ran too long: {e}");
    }
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real_git() -> bool {
        let found = Command::new("git").arg("--version").output();
        if !found.is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: no git on this machine");
            return false;
        }
        true
    }

    #[test]
    fn git_runs_hardened_and_refuses_other_transports() {
        let dest = Path::new("/data/plugins/tmp/u/clone");
        let args: Vec<String> = clone_args("https://github.com/acme/plugins", Some("v1"), dest)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let hooks = format!("core.hooksPath={NULL_DEVICE}");
        assert_eq!(
            args,
            [
                "-c",
                hooks.as_str(),
                "-c",
                "protocol.allow=never",
                "-c",
                "protocol.https.allow=always",
                "-c",
                "http.sslVerify=true",
                "-c",
                "credential.helper=",
                "-c",
                "core.askPass=",
                "-c",
                "core.symlinks=false",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "submodule.recurse=false",
                #[cfg(windows)]
                "-c",
                #[cfg(windows)]
                "core.longpaths=true",
                "clone",
                "--depth",
                "1",
                "--no-recurse-submodules",
                "--branch",
                "v1",
                "--",
                "https://github.com/acme/plugins",
                "/data/plugins/tmp/u/clone",
            ]
        );
        // The real git: file, http and ssh are refused before any connection is made (nothing
        // listens at 127.0.0.1:9).
        if !real_git() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let bare = dir.path().join("repo.git");
        let init = Command::new("git")
            .args(["init", "-q", "--bare"])
            .arg(&bare)
            .status()
            .unwrap();
        assert!(init.success());
        let git = CliGit {
            program: "git".into(),
            timeout: Duration::from_secs(20),
            ..CliGit::default()
        };
        for (url, transport) in [
            (format!("file://{}", bare.display()), "file"),
            ("http://127.0.0.1:9/acme/plugins".to_string(), "http"),
            ("ssh://127.0.0.1:9/acme/plugins".to_string(), "ssh"),
        ] {
            let dest = dir.path().join(format!("c-{transport}"));
            let why = git.clone_at(&url, None, &dest, &GitAuth::None).unwrap_err();
            assert!(
                why.contains(&format!("transport '{transport}' not allowed")),
                "{url}: {why}"
            );
            assert!(!dest.exists());
        }
        // Every hardening setting is one git accepts: the commit lookup runs with all of them.
        let repo = dir.path().join("work");
        let made = Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
            && Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(["commit", "-q", "--allow-empty", "-m", "x"])
                .current_dir(&repo)
                .status()
                .unwrap()
                .success();
        assert!(made);
        let home = throwaway_home(dir.path()).unwrap();
        assert_eq!(git.head(&repo, &home).unwrap().len(), 40);
        // A folder that isn't a repository has no commit.
        assert!(!git.head(dir.path(), &home).unwrap_err().is_empty());
    }

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn git_gets_a_clean_environment_and_no_user_config() {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("log.txt");
        // A stand-in git that writes down what it was given.
        let fake = script(
            dir.path(),
            "fake-git",
            &format!(
                "{{ printf 'ARGS %s\\n' \"$*\"; env; }} >> '{}'\n\
                 case \"$*\" in *rev-parse*) echo 0123456789abcdef0123456789abcdef01234567 ;; esac\n\
                 case \"$*\" in *' clone '*) for last; do :; done; mkdir -p \"$last\" ;; esac\n",
                log.display()
            ),
        );
        // Something of the user's that must not reach git (a unique name: tests run in parallel).
        std::env::set_var("CONNECT_GIT_LEAK_PROBE", "owner-secret");
        // The system proxy, as Connect's environment would give it (set here, not in the test
        // process, where it would reach other tests' HTTP clients).
        fn with_proxy(key: &str) -> Option<OsString> {
            if key.to_ascii_lowercase().ends_with("_proxy") {
                Some(format!("http://proxy.example:3128/{key}").into())
            } else {
                std::env::var_os(key)
            }
        }
        let git = CliGit {
            program: fake,
            timeout: Duration::from_secs(20),
            read_env: with_proxy,
        };
        let dest = dir.path().join("tmp/clone");
        std::fs::create_dir_all(dir.path().join("tmp")).unwrap();
        let commit = git
            .clone_at(
                "https://github.com/acme/plugins",
                Some("v1"),
                &dest,
                &GitAuth::None,
            )
            .unwrap();
        assert_eq!(commit, "0123456789abcdef0123456789abcdef01234567");
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(!text.contains("owner-secret"), "{text}");
        let home = dir.path().join("tmp/git-home");
        let proxies = [
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "ALL_PROXY",
            "all_proxy",
            "NO_PROXY",
            "no_proxy",
        ];
        let mut seen_proxies = Vec::new();
        let allowed = [
            "PATH",
            "LANG",
            "LC_ALL",
            "HOME",
            "XDG_CONFIG_HOME",
            "GIT_CONFIG_NOSYSTEM",
            "GIT_CONFIG_GLOBAL",
            "GIT_TERMINAL_PROMPT",
            "GIT_LFS_SKIP_SMUDGE",
            // Set by the shell running the stand-in itself.
            "PWD",
            "OLDPWD",
            "SHLVL",
            "_",
        ];
        let mut calls = 0;
        for line in text.lines() {
            if line.starts_with("ARGS ") {
                calls += 1;
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if proxies.contains(&key) {
                assert_eq!(value, format!("http://proxy.example:3128/{key}"));
                seen_proxies.push(key);
                continue;
            }
            assert!(allowed.contains(&key), "{key} reached git");
            match key {
                "HOME" | "XDG_CONFIG_HOME" => assert_eq!(Path::new(value), home),
                "GIT_CONFIG_NOSYSTEM" => assert_eq!(value, "1"),
                "GIT_CONFIG_GLOBAL" => assert_eq!(value, "/dev/null"),
                "GIT_TERMINAL_PROMPT" => assert_eq!(value, "0"),
                _ => {}
            }
        }
        assert_eq!(calls, 2, "clone, then rev-parse");
        // Each proxy variable reached both calls.
        for key in proxies {
            assert_eq!(
                seen_proxies.iter().filter(|k| **k == key).count(),
                2,
                "{key}"
            );
        }
        assert!(text.contains("ARGS -c core.hooksPath=/dev/null"), "{text}");
        assert!(text.contains("http.sslVerify=true"), "{text}");

        // The real git, run the same way, reads no config file at all: only the settings on
        // its command line (so no insteadOf, extraHeader or credential helper of the user's).
        if !real_git() {
            return;
        }
        let git = CliGit {
            program: "git".into(),
            timeout: Duration::from_secs(20),
            ..CliGit::default()
        };
        let mut args = hardening();
        args.extend(["config", "--list", "--show-origin"].map(OsString::from));
        let listed = git.run(&args, dir.path(), &home).unwrap();
        assert!(!listed.trim().is_empty());
        for line in listed.lines() {
            assert!(line.starts_with("command line:"), "{line}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_fetch_that_runs_too_long_is_killed_with_its_children() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("child.pid");
        // A stand-in git that starts a child of its own and waits for it.
        let slow = script(
            dir.path(),
            "slow-git",
            &format!("sleep 30 &\necho $! > '{}'\nwait\n", pidfile.display()),
        );
        let git = CliGit {
            program: slow,
            timeout: Duration::from_secs(2),
            ..CliGit::default()
        };
        let started = Instant::now();
        let why = git
            .clone_at(
                "https://github.com/acme/plugins",
                None,
                &dir.path().join("clone"),
                &GitAuth::None,
            )
            .unwrap_err();
        assert!(why.starts_with("it took longer than"), "{why}");
        assert!(started.elapsed() < Duration::from_secs(10));
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // The grandchild went with the group (it is reaped by init shortly after).
        let deadline = Instant::now() + Duration::from_secs(5);
        // SAFETY: signal 0 only checks whether the process exists.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(Instant::now() < deadline, "the child {pid} still runs");
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    #[test]
    fn clone_args_with_user_helpers_keep_the_hardening() {
        let dest = Path::new("/data/plugins/tmp/u/clone");
        let plain: Vec<String> = clone_args_with_auth(
            "https://github.com/acme/plugins",
            Some("v1"),
            dest,
            &GitAuth::None,
        )
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
        let baseline: Vec<String> = clone_args("https://github.com/acme/plugins", Some("v1"), dest)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(plain, baseline);

        let user_home = PathBuf::from("/Users/taylor");
        let auth = GitAuth::UserHelpers {
            helpers: vec!["osxkeychain".into()],
            use_http_path: None,
            home: user_home.clone(),
        };
        let with_helpers: Vec<String> =
            clone_args_with_auth("https://git.example.com/team/plugins", None, dest, &auth)
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        assert!(with_helpers.contains(&"protocol.allow=never".to_string()));
        assert!(with_helpers.contains(&"protocol.https.allow=always".to_string()));
        assert!(with_helpers.contains(&"http.sslVerify=true".to_string()));
        assert!(with_helpers.contains(&"core.symlinks=false".to_string()));
        assert!(with_helpers.contains(&"submodule.recurse=false".to_string()));
        let clear_pos = with_helpers
            .iter()
            .position(|a| a == "credential.helper=")
            .expect("credential.helper= must appear first");
        let helper_pos = with_helpers
            .iter()
            .position(|a| a == "credential.helper=osxkeychain")
            .expect("credential.helper=osxkeychain must appear");
        assert!(clear_pos < helper_pos, "{with_helpers:?}");

        let git = CliGit::default();
        let throwaway = Path::new("/data/plugins/tmp/u/git-home");
        let cmd_none = git.command(&[], Path::new("/tmp"), throwaway);
        let env_none: std::collections::BTreeMap<_, _> = cmd_none
            .get_envs()
            .filter_map(|(k, v)| {
                v.map(|val| (k.to_string_lossy().into_owned(), val.to_os_string()))
            })
            .collect();
        assert_eq!(env_none.get("HOME"), Some(&OsString::from(throwaway)));
        assert_eq!(
            env_none.get("XDG_CONFIG_HOME"),
            Some(&OsString::from(throwaway))
        );
        assert_eq!(
            env_none.get("GIT_TERMINAL_PROMPT"),
            Some(&OsString::from("0"))
        );
        assert_eq!(
            env_none.get("GIT_CONFIG_GLOBAL"),
            Some(&OsString::from(NULL_DEVICE))
        );

        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let log = dir.path().join("calls.log");
            let fake_home = dir.path().join("real-home");
            std::fs::create_dir_all(&fake_home).unwrap();
            let fake = script(
                dir.path(),
                "fake-git",
                &format!(
                    "printf 'CALL %s | HOME=%s | XDG=%s | GLOBAL=%s | PROMPT=%s\\n' \"$*\" \"$HOME\" \"$XDG_CONFIG_HOME\" \"$GIT_CONFIG_GLOBAL\" \"$GIT_TERMINAL_PROMPT\" >> '{}'\n\
                     case \"$*\" in *rev-parse*) echo 0123456789abcdef0123456789abcdef01234567 ;; esac\n\
                     case \"$*\" in *' clone '*) for last; do :; done; mkdir -p \"$last\" ;; esac\n",
                    log.display()
                ),
            );
            let cli = CliGit {
                program: fake,
                timeout: Duration::from_secs(10),
                ..CliGit::default()
            };
            let clone_dest = dir.path().join("tmp/clone");
            std::fs::create_dir_all(dir.path().join("tmp")).unwrap();
            cli.clone_at(
                "https://git.example.com/team/plugins",
                None,
                &clone_dest,
                &GitAuth::UserHelpers {
                    helpers: vec!["osxkeychain".into()],
                    use_http_path: None,
                    home: fake_home.clone(),
                },
            )
            .unwrap();
            let lines: Vec<String> = std::fs::read_to_string(&log)
                .unwrap()
                .lines()
                .map(str::to_string)
                .collect();
            assert_eq!(lines.len(), 2, "{lines:?}");
            assert!(
                lines[0].contains(&format!("HOME={}", fake_home.display())),
                "clone call must get user HOME: {}",
                lines[0]
            );
            assert!(
                lines[0].contains("GLOBAL=/dev/null") && lines[0].contains("PROMPT=0"),
                "{}",
                lines[0]
            );
            let expected_throwaway = dir.path().join("tmp/git-home");
            assert!(
                lines[1].contains(&format!("HOME={}", expected_throwaway.display())),
                "rev-parse call must keep throwaway HOME: {}",
                lines[1]
            );
        }
    }

    #[test]
    fn authenticated_clone_disables_redirects_and_preserves_multi_helper_chains_and_resets() {
        let dest = Path::new("/data/plugins/tmp/u/clone");
        let auth = GitAuth::UserHelpers {
            helpers: vec!["osxkeychain".into(), "manager".into()],
            use_http_path: Some(true),
            home: PathBuf::from("/Users/taylor"),
        };
        let args: Vec<String> =
            clone_args_with_auth("https://git.example.com/team/plugins", None, dest, &auth)
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
        assert!(
            args.contains(&"http.followRedirects=false".to_string()),
            "{args:?}"
        );
        assert!(
            args.contains(&"credential.useHttpPath=true".to_string()),
            "{args:?}"
        );
        let first = args
            .iter()
            .position(|a| a == "credential.helper=osxkeychain")
            .unwrap();
        let second = args
            .iter()
            .position(|a| a == "credential.helper=manager")
            .unwrap();
        assert!(first < second, "{args:?}");

        // System helper + global multi-helper chain without reset keeps both in order and tracks useHttpPath.
        let mut helpers = Vec::new();
        let mut use_http_path = None;
        apply_credential_config(
            "https://git.example.com/team/plugins",
            b"credential.helper\nosxkeychain\0credential.usehttppath\nfalse\0",
            &mut helpers,
            &mut use_http_path,
        );
        apply_credential_config(
            "https://git.example.com/team/plugins",
            b"credential.https://*.example.com.helper\ncorp-sso\0\
              credential.https://other.example.org.helper\nwrong\0\
              credential.https://other.example.org.usehttppath\ntrue\0\
              credential.https://git.example.com/team.helper\nteam-token\0\
              credential.https://git.example.com/team.usehttppath\nyes\0\
              credential.https://git.example.com/team2.helper\nwrong-path\0",
            &mut helpers,
            &mut use_http_path,
        );
        assert_eq!(helpers, vec!["osxkeychain", "corp-sso", "team-token"]);
        assert_eq!(use_http_path, Some(true));

        // An empty `helper =` entry resets all earlier helpers before appending subsequent ones.
        apply_credential_config(
            "https://git.example.com/team/plugins",
            b"credential.https://git.example.com.helper\n\0\
              credential.https://git.example.com.helper\nfresh-helper\0",
            &mut helpers,
            &mut use_http_path,
        );
        assert_eq!(helpers, vec!["fresh-helper"]);
    }
}
