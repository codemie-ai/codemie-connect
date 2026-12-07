//! Builds the isolated headless `claude` command of DESIGN 6.2. Pure: nothing here
//! starts a process.
use super::profiles::{AiProfile, ProfileKind};
use crate::commands::runner::NO_UPDATE_CHECK;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Variables removed for every run, so the run does not think it is inside Claude Code.
#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
pub const SESSION_ENV_REMOVE: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
];

/// Removed for the native profile: the run (and detection) must use the subscription,
/// never an API key or gateway left in the environment.
pub const NATIVE_ENV_REMOVE: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
];

#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
const SETTINGS_JSON: &str = r#"{"disableAllHooks":true,"claudeMdExcludes":["**"]}"#;
/// A folder run reads the folder's own CLAUDE.md files, never its hooks.
#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
const FOLDER_SETTINGS_JSON: &str = r#"{"disableAllHooks":true}"#;
/// What Claude may do in a folder run: read and search it and use its skills; edit a copy of it.
#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
const FOLDER_READ_TOOLS: &str = "Read,Grep,Glob,Skill";
#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
const FOLDER_EDIT_TOOLS: &str = "Read,Grep,Glob,Skill,Edit,Write";
#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
const MCP_JSON: &str = r#"{"mcpServers":{}}"#;

#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
#[derive(Debug, Clone)]
pub struct RunSpec {
    pub purpose: String,
    pub profile_id: String,
    pub model: Option<String>,
    pub system: String,
    pub input: Value,
    pub schema: Option<Value>,
    pub timeout: Duration,
    /// Spend ceiling in US dollars, passed as `--max-budget-usd` for CodeMie profiles only.
    pub cap_usd: Option<f64>,
    pub staging_root: PathBuf,
    /// A run in a folder (a plugin's vault) instead of a fresh staging folder.
    pub folder: Option<FolderRun>,
    /// Pictures that go with the input, each after its label. With any, the input goes to
    /// Claude as one stream-json user message instead of plain text.
    pub images: Vec<RunImage>,
}

/// A picture Claude looks at: the label the input uses for it ("[picture 2]"), its media type
/// (PNG, JPEG, GIF or WebP) and its bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct RunImage {
    pub label: String,
    pub media_type: String,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for RunImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "RunImage({}, {}, {} bytes)",
            self.label,
            self.media_type,
            self.data.len()
        )
    }
}

/// What the run writes to Claude's stdin: the input as JSON text, or with pictures one
/// stream-json user message: the input, then each picture's label and the picture.
pub fn stdin_payload(spec: &RunSpec) -> String {
    use base64::Engine as _;
    if spec.images.is_empty() {
        return spec.input.to_string();
    }
    let mut content = vec![serde_json::json!({"type": "text", "text": spec.input.to_string()})];
    for image in &spec.images {
        content.push(serde_json::json!({"type": "text", "text": image.label}));
        content.push(serde_json::json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": image.media_type,
                "data": base64::engine::general_purpose::STANDARD.encode(&image.data),
            },
        }));
    }
    let message = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": content},
    });
    format!("{message}\n")
}

/// A run in a folder: Claude reads and searches it and uses its skills, and with `edit` changes
/// it (a copy of the user's folder, never the folder itself). `extra_dirs` are read-only reference
/// folders, so an edit run is given none. Hooks stay off; no web, terminal or
/// MCP server. Only the folder's own (project) settings load, never the person's `~/.claude`
/// ones: a run fed with other people's messages gets no `permissions.allow` or
/// `additionalDirectories` from there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRun {
    pub dir: PathBuf,
    pub edit: bool,
    pub extra_dirs: Vec<PathBuf>,
}

#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env_remove: Vec<String>,
    pub env_set: Vec<(String, String)>,
    pub cwd: PathBuf,
}

/// The command for one run. For a CodeMie profile the wrapper options come first and
/// the wrapper supplies `ANTHROPIC_*` itself, so those are left alone.
#[cfg_attr(not(unix), allow(dead_code))] // only the Unix runner builds commands until Windows runs Claude
pub fn build_command(spec: &RunSpec, profile: &AiProfile, bin: &Path, cwd: &Path) -> CommandPlan {
    let mut args: Vec<String> = Vec::new();
    let model = spec.model.as_ref().filter(|m| !m.is_empty());
    let env_remove: &[&str] = match &profile.kind {
        ProfileKind::CodeMie { name } => {
            args.extend(["--profile".to_string(), name.clone()]);
            if let Some(m) = model {
                args.extend(["--model".to_string(), m.clone()]);
            }
            SESSION_ENV_REMOVE
        }
        ProfileKind::Native => NATIVE_ENV_REMOVE,
    };
    args.extend(["--safe-mode".to_string(), "--print".to_string()]);
    if let (ProfileKind::Native, Some(m)) = (&profile.kind, model) {
        args.extend(["--model".to_string(), m.clone()]);
    }
    match &spec.folder {
        None => {
            for a in [
                "--tools",
                "",
                "--disable-slash-commands",
                "--strict-mcp-config",
                "--mcp-config",
                MCP_JSON,
                "--no-session-persistence",
                "--setting-sources",
                "",
                "--settings",
                SETTINGS_JSON,
            ] {
                args.push(a.to_string());
            }
        }
        Some(f) => {
            let (tools, mode) = if f.edit {
                (FOLDER_EDIT_TOOLS, "acceptEdits")
            } else {
                (FOLDER_READ_TOOLS, "dontAsk")
            };
            for a in [
                "--tools",
                tools,
                "--permission-mode",
                mode,
                "--strict-mcp-config",
                "--mcp-config",
                MCP_JSON,
                "--no-session-persistence",
                "--setting-sources",
                "project",
                "--settings",
                FOLDER_SETTINGS_JSON,
            ] {
                args.push(a.to_string());
            }
            // Reference folders are the real ones, not copies: an edit run (`acceptEdits`)
            // would be allowed to change them, so it gets none.
            if !f.edit {
                for dir in &f.extra_dirs {
                    if !dir.as_os_str().is_empty() {
                        args.push("--add-dir".to_string());
                        args.push(dir.display().to_string());
                    }
                }
            }
        }
    }
    if !spec.images.is_empty() {
        args.extend(["--input-format", "stream-json"].map(String::from));
    }
    args.extend(["--output-format", "stream-json", "--verbose"].map(String::from));
    // A CodeMie profile bills per call, so a run can carry a spend ceiling. A subscription
    // run has no per-call bill and never takes one.
    if let (ProfileKind::CodeMie { .. }, Some(cap)) = (&profile.kind, spec.cap_usd) {
        args.extend(["--max-budget-usd".to_string(), cap.to_string()]);
    }
    if let Some(schema) = &spec.schema {
        args.extend(["--json-schema".to_string(), schema.to_string()]);
    }
    args.extend(["--system-prompt".to_string(), spec.system.clone()]);
    CommandPlan {
        program: bin.to_path_buf(),
        args,
        env_remove: env_remove.iter().map(|s| s.to_string()).collect(),
        env_set: vec![
            ("CLAUDE_CODE_DISABLE_AUTO_MEMORY".into(), "1".into()),
            (NO_UPDATE_CHECK.0.into(), NO_UPDATE_CHECK.1.into()),
        ],
        cwd: spec
            .folder
            .as_ref()
            .map_or_else(|| cwd.to_path_buf(), |f| f.dir.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::profiles::{ProfileState, NATIVE_ID};
    use serde_json::json;

    pub(crate) fn spec(model: Option<&str>, schema: Option<Value>) -> RunSpec {
        RunSpec {
            purpose: "mail_draft".into(),
            profile_id: NATIVE_ID.into(),
            model: model.map(str::to_string),
            system: "SYS".into(),
            input: json!({"a": 1}),
            schema,
            timeout: Duration::from_secs(60),
            cap_usd: None,
            staging_root: PathBuf::from("/tmp/stage"),
            folder: None,
            images: Vec::new(),
        }
    }

    fn profile(kind: ProfileKind) -> AiProfile {
        AiProfile {
            id: "x".into(),
            kind,
            label: "x".into(),
            state: ProfileState::Ready,
            version: None,
            account: None,
            models: vec![],
            default_model: None,
            message: None,
        }
    }

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    const TAIL: &[&str] = &[
        "--tools",
        "",
        "--disable-slash-commands",
        "--strict-mcp-config",
        "--mcp-config",
        r#"{"mcpServers":{}}"#,
        "--no-session-persistence",
        "--setting-sources",
        "",
        "--settings",
        r#"{"disableAllHooks":true,"claudeMdExcludes":["**"]}"#,
        "--output-format",
        "stream-json",
        "--verbose",
    ];

    #[test]
    fn build_command_native_isolated_matches_design() {
        let p = profile(ProfileKind::Native);
        let plan = build_command(
            &spec(Some("haiku"), Some(json!({"type": "object"}))),
            &p,
            Path::new("/bin/claude"),
            Path::new("/stage/1"),
        );
        let mut want = v(&["--safe-mode", "--print", "--model", "haiku"]);
        want.extend(v(TAIL));
        want.extend(v(&["--json-schema", r#"{"type":"object"}"#]));
        want.extend(v(&["--system-prompt", "SYS"]));
        assert_eq!(plan.args, want);
        assert_eq!(plan.program, Path::new("/bin/claude"));
        assert_eq!(plan.cwd, Path::new("/stage/1"));
        assert_eq!(
            plan.env_set,
            vec![
                (
                    "CLAUDE_CODE_DISABLE_AUTO_MEMORY".to_string(),
                    "1".to_string()
                ),
                (
                    "CODEMIE_UPDATE_CHECK_INTERVAL".to_string(),
                    "999999999999".to_string()
                )
            ]
        );
        assert!(plan.env_remove.contains(&"ANTHROPIC_API_KEY".to_string()));

        // Neither model nor schema: both flags disappear, nothing else moves.
        let plan = build_command(
            &spec(None, None),
            &p,
            Path::new("/bin/claude"),
            Path::new("/s"),
        );
        let mut want = v(&["--safe-mode", "--print"]);
        want.extend(v(TAIL));
        want.extend(v(&["--system-prompt", "SYS"]));
        assert_eq!(plan.args, want);
    }

    #[test]
    fn folder_runs_read_and_edit_in_the_folder_with_its_skills() {
        let p = profile(ProfileKind::Native);
        let mut read = spec(None, None);
        read.folder = Some(FolderRun {
            dir: PathBuf::from("/Users/taylor/Vault"),
            edit: false,
            extra_dirs: Vec::new(),
        });
        let plan = build_command(&read, &p, Path::new("/bin/claude"), Path::new("/stage/1"));
        assert_eq!(plan.cwd, Path::new("/Users/taylor/Vault"));
        let after = |flag: &str| {
            let at = plan
                .args
                .iter()
                .position(|a| a == flag)
                .unwrap_or_else(|| panic!("{flag}"));
            plan.args[at + 1].clone()
        };
        assert_eq!(after("--tools"), "Read,Grep,Glob,Skill");
        assert_eq!(after("--permission-mode"), "dontAsk");
        // The person's own ~/.claude settings (allowed tools, extra folders) never load.
        assert_eq!(after("--setting-sources"), "project");
        assert_eq!(after("--settings"), r#"{"disableAllHooks":true}"#);
        assert_eq!(after("--mcp-config"), r#"{"mcpServers":{}}"#);
        for flag in ["--strict-mcp-config", "--no-session-persistence", "--print"] {
            assert!(plan.args.iter().any(|a| a == flag), "{flag}");
        }
        // The vault's own skills load: slash commands aren't turned off.
        assert!(!plan.args.iter().any(|a| a == "--disable-slash-commands"));
        let mut edit = read.clone();
        edit.folder.as_mut().unwrap().edit = true;
        let plan = build_command(&edit, &p, Path::new("/bin/claude"), Path::new("/s"));
        let at = plan.args.iter().position(|a| a == "--tools").unwrap();
        assert_eq!(plan.args[at + 1], "Read,Grep,Glob,Skill,Edit,Write");
        let at = plan
            .args
            .iter()
            .position(|a| a == "--permission-mode")
            .unwrap();
        assert_eq!(plan.args[at + 1], "acceptEdits");
    }

    #[test]
    fn folder_run_passes_extra_read_only_reference_dirs() {
        let mut s = spec(None, None);
        s.folder = Some(FolderRun {
            dir: PathBuf::from("/tmp/vault"),
            edit: false,
            extra_dirs: vec![PathBuf::from("/tmp/codemie-wiki")],
        });
        let plan = build_command(
            &s,
            &profile(ProfileKind::Native),
            Path::new("/bin/claude"),
            Path::new("/tmp/stage"),
        );
        assert!(plan
            .args
            .windows(2)
            .any(|w| w == ["--add-dir", "/tmp/codemie-wiki"]));
        assert_eq!(plan.cwd, PathBuf::from("/tmp/vault"));
        // An edit run changes a copy of its folder only: the real reference folders are left out.
        s.folder.as_mut().unwrap().edit = true;
        let plan = build_command(
            &s,
            &profile(ProfileKind::Native),
            Path::new("/bin/claude"),
            Path::new("/tmp/stage"),
        );
        assert!(
            !plan.args.iter().any(|a| a == "--add-dir"),
            "{:?}",
            plan.args
        );
        assert!(!plan.args.iter().any(|a| a == "/tmp/codemie-wiki"));
    }

    #[test]
    fn build_command_codemie_puts_wrapper_options_first() {
        let p = profile(ProfileKind::CodeMie {
            name: "prod".into(),
        });
        let plan = build_command(
            &spec(Some("m1"), None),
            &p,
            Path::new("/bin/codemie-claude"),
            Path::new("/s"),
        );
        let mut want = v(&[
            "--profile",
            "prod",
            "--model",
            "m1",
            "--safe-mode",
            "--print",
        ]);
        want.extend(v(TAIL));
        want.extend(v(&["--system-prompt", "SYS"]));
        assert_eq!(plan.args, want);
        assert!(!plan.env_remove.iter().any(|e| e.starts_with("ANTHROPIC_")));
        let plan = build_command(&spec(None, None), &p, Path::new("/b"), Path::new("/s"));
        assert_eq!(
            &plan.args[..4],
            &v(&["--profile", "prod", "--safe-mode", "--print"])[..]
        );
    }

    #[test]
    fn cap_usd_passes_max_budget_for_codemie_only() {
        let codemie = profile(ProfileKind::CodeMie {
            name: "prod".into(),
        });
        let mut capped = spec(None, Some(json!({"type": "object"})));
        capped.cap_usd = Some(0.5);
        let plan = build_command(&capped, &codemie, Path::new("/b"), Path::new("/s"));
        let mut want = v(&["--profile", "prod", "--safe-mode", "--print"]);
        want.extend(v(TAIL));
        want.extend(v(&["--max-budget-usd", "0.5"]));
        want.extend(v(&["--json-schema", r#"{"type":"object"}"#]));
        want.extend(v(&["--system-prompt", "SYS"]));
        assert_eq!(plan.args, want);
        // A whole number of dollars is written plainly.
        capped.cap_usd = Some(2.0);
        let plan = build_command(&capped, &codemie, Path::new("/b"), Path::new("/s"));
        assert!(plan.args.windows(2).any(|w| w == ["--max-budget-usd", "2"]));
        // A subscription run never takes a budget, and no cap means no flag.
        let plan = build_command(
            &capped,
            &profile(ProfileKind::Native),
            Path::new("/b"),
            Path::new("/s"),
        );
        assert!(!plan.args.iter().any(|a| a == "--max-budget-usd"));
        let plan = build_command(
            &spec(None, None),
            &codemie,
            Path::new("/b"),
            Path::new("/s"),
        );
        assert!(!plan.args.iter().any(|a| a == "--max-budget-usd"));
    }

    #[test]
    fn env_remove_lists_are_exact() {
        assert_eq!(
            SESSION_ENV_REMOVE,
            [
                "CLAUDECODE",
                "CLAUDE_CODE_SESSION_ID",
                "CLAUDE_CODE_ENTRYPOINT"
            ]
        );
        assert_eq!(
            NATIVE_ENV_REMOVE,
            [
                "CLAUDECODE",
                "CLAUDE_CODE_SESSION_ID",
                "CLAUDE_CODE_ENTRYPOINT",
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_AUTH_TOKEN",
                "ANTHROPIC_BASE_URL"
            ]
        );
        let p = build_command(
            &spec(None, None),
            &profile(ProfileKind::Native),
            Path::new("/b"),
            Path::new("/s"),
        );
        assert_eq!(p.env_remove, NATIVE_ENV_REMOVE);
        let p = build_command(
            &spec(None, None),
            &profile(ProfileKind::CodeMie { name: "n".into() }),
            Path::new("/b"),
            Path::new("/s"),
        );
        assert_eq!(p.env_remove, SESSION_ENV_REMOVE);
    }

    #[test]
    fn a_run_with_pictures_streams_one_user_message() {
        let mut s = spec(None, None);
        assert_eq!(stdin_payload(&s), r#"{"a":1}"#);
        assert!(!build_command(
            &s,
            &profile(ProfileKind::Native),
            Path::new("/b"),
            Path::new("/s")
        )
        .args
        .iter()
        .any(|a| a == "--input-format"));

        s.images = vec![RunImage {
            label: "[picture 1]".into(),
            media_type: "image/png".into(),
            data: vec![1, 2, 3],
        }];
        let plan = build_command(
            &s,
            &profile(ProfileKind::Native),
            Path::new("/b"),
            Path::new("/s"),
        );
        let at = plan
            .args
            .iter()
            .position(|a| a == "--input-format")
            .unwrap();
        assert_eq!(plan.args[at + 1], "stream-json");
        let payload = stdin_payload(&s);
        assert!(payload.ends_with('\n'));
        let message: Value = serde_json::from_str(payload.trim_end()).unwrap();
        assert_eq!(message["type"], "user");
        assert_eq!(message["message"]["role"], "user");
        assert_eq!(
            message["message"]["content"],
            json!([
                {"type": "text", "text": r#"{"a":1}"#},
                {"type": "text", "text": "[picture 1]"},
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AQID"}},
            ])
        );
        assert_eq!(
            format!("{:?}", s.images[0]),
            "RunImage([picture 1], image/png, 3 bytes)"
        );
    }
}
