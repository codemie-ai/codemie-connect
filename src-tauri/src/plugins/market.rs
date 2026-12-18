//! Marketplaces (DESIGN 7.1): where plugins come from. A marketplace is a folder or a git
//! repository with `marketplace.json` (or Echo's `echo-marketplace.json`) at its root:
//! `{name, featured: [id], plugins: [{id, source: "./plugins/<id>", categories}]}`.
//!
//! Sources the user can add:
//! - a local folder (its full path), read where it is;
//! - an `https://` git address (`#ref` picks a branch or tag) or GitHub's `owner/repo[@ref]`,
//!   cloned with `git clone --depth 1` (`git`) into `<data root>/plugins/markets/<name>-<hash8>/`;
//! - the built-in `onetest` (`onetest-ai/echo-plugins`) and `codemie`
//!   (`codemie-ai/codemie-connect-plugins`), listed from the start and fetched only when the user
//!   asks.
//!
//! Connect reaches the network only when the user adds or refreshes a git marketplace, with one
//! exception: at start, `migrate_codemie` moves a built-in `codemie` still on the old
//! `codemie-connect-marketplace` address to the new one, fetching it (at `CODEMIE_MIGRATION_TAG`)
//! only when plugins were installed from it. Every
//! other address (http, ssh, git, file) is refused, here and again by git's own protocol
//! allowlist. A clone keeps only its checked-out files (its `.git` folder is deleted once the
//! commit is read) and must stay within 5000 files and 64 MB.
use super::git::{Git, GitAuth};
use super::registry::{io_error, now, Locked, Market, PluginPaths, Registry, Source, CODEMIE_NAME};
use super::tree::{check_market_tree, delete_path, open_plain};
use crate::workspace::models::{Result, WorkspaceError};
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

/// The catalog file at a marketplace's root.
pub const CATALOG_FILE: &str = "marketplace.json";
/// The name Echo's marketplaces (and older Connect ones) use, read when there is no
/// `marketplace.json`.
pub const ECHO_CATALOG_FILE: &str = "echo-marketplace.json";

/// A marketplace's catalog: its `marketplace.json`, or `echo-marketplace.json` when it has none.
pub fn catalog_path(root: &Path) -> PathBuf {
    let own = root.join(CATALOG_FILE);
    if own.symlink_metadata().is_ok() {
        own
    } else {
        root.join(ECHO_CATALOG_FILE)
    }
}
const MAX_CATALOG_BYTES: u64 = 256 * 1024;
const MAX_CATALOG_PLUGINS: usize = 200;

fn invalid(message: impl Into<String>) -> WorkspaceError {
    WorkspaceError::new("invalid", message)
}

// ------------------------------------------------------------------ sources

const SOURCE_HELP: &str =
    "Enter a marketplace as an https:// address, owner/repo on GitHub, or a folder’s full path.";
const HTTPS_ONLY: &str =
    "Connect fetches marketplaces over https:// only. Use the repository’s https:// address.";

/// Reads what the user typed as a marketplace source.
pub fn parse_source(text: &str) -> Result<Source> {
    let t = text.trim();
    if t.is_empty() || t.chars().any(char::is_control) {
        return Err(invalid(SOURCE_HELP));
    }
    if t == super::registry::BUILT_IN_NAME {
        return Ok(Source::built_in());
    }
    if t == super::registry::CODEMIE_NAME {
        return Ok(Source::codemie());
    }
    if Path::new(t).is_absolute() {
        return Ok(Source::Local {
            path: PathBuf::from(t),
        });
    }
    if let Some((scheme, _)) = t.split_once("://") {
        if !scheme.eq_ignore_ascii_case("https") {
            return Err(invalid(HTTPS_ONLY));
        }
        return parse_https(t);
    }
    // scp-like ssh (`git@github.com:owner/repo.git`).
    if t.contains('@') && t.split('@').nth(1).is_some_and(|rest| rest.contains(':')) {
        return Err(invalid(HTTPS_ONLY));
    }
    let (repo, reference) = match t.split_once('@') {
        Some((repo, r)) => (repo, Some(r)),
        None => (t, None),
    };
    if let Some((owner, name)) = repo.split_once('/') {
        if is_owner(owner) && is_repo(name) {
            return Ok(Source::Git {
                url: format!("https://github.com/{owner}/{name}"),
                reference: checked_ref(reference)?,
                git_signin: false,
            });
        }
    }
    if t.starts_with('~') || t.starts_with('.') {
        return Err(invalid("Give the folder’s full path, starting with /."));
    }
    Err(invalid(SOURCE_HELP))
}

fn parse_https(t: &str) -> Result<Source> {
    let url = url::Url::parse(t).map_err(|_| invalid(SOURCE_HELP))?;
    if url.scheme() != "https" {
        return Err(invalid(HTTPS_ONLY));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "Leave sign-in details out of the address: Connect fetches public repositories only.",
        ));
    }
    if url.host_str().is_none() || url.query().is_some() || url.path().trim_matches('/').is_empty()
    {
        return Err(invalid(SOURCE_HELP));
    }
    let reference = checked_ref(url.fragment())?;
    let mut bare = url.clone();
    bare.set_fragment(None);
    Ok(Source::Git {
        url: bare.as_str().trim_end_matches('/').to_string(),
        reference,
        git_signin: false,
    })
}

/// A GitHub owner: letters, digits and dashes, not first.
fn is_owner(s: &str) -> bool {
    (1..=39).contains(&s.len())
        && !s.starts_with('-')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn is_repo(s: &str) -> bool {
    (1..=100).contains(&s.len())
        && s != "."
        && s != ".."
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A plain branch or tag name (`git clone --branch` takes nothing else): never an option
/// (`-x`), a path out (`..`) or anything a shell or git would read specially.
fn checked_ref(reference: Option<&str>) -> Result<Option<String>> {
    let Some(r) = reference else {
        return Ok(None);
    };
    let ok = (1..=100).contains(&r.len())
        && !r.starts_with(['-', '/', '.'])
        && !r.ends_with(['/', '.'])
        && !r.contains("..")
        && !r.ends_with(".lock")
        && r.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/'));
    if ok {
        Ok(Some(r.to_string()))
    } else {
        Err(invalid(format!(
            "“{}” isn’t a plain branch or tag name.",
            r.escape_debug()
        )))
    }
}

// ------------------------------------------------------------------ catalog

#[derive(Debug, Clone, Deserialize)]
pub struct Catalog {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub featured: Vec<String>,
    #[serde(default)]
    pub plugins: Vec<CatalogEntry>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CatalogEntry {
    pub id: String,
    /// The plugin's folder, relative to the marketplace's root.
    pub source: Value,
    #[serde(default)]
    pub categories: Vec<Value>,
}

impl CatalogEntry {
    /// Its categories that are plain words; anything else is left out.
    pub fn categories(&self) -> Vec<String> {
        self.categories
            .iter()
            .filter_map(Value::as_str)
            .filter(|c| {
                (1..=24).contains(&c.len())
                    && c.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .take(8)
            .map(str::to_string)
            .collect()
    }
}

/// Reads `<root>/marketplace.json` (or `echo-marketplace.json`, `catalog_path`): a plain file
/// (not a link), at most 256 KB.
pub fn read_catalog(root: &Path) -> Result<Catalog> {
    let path = catalog_path(root);
    let missing = || invalid(format!("That marketplace has no {CATALOG_FILE}."));
    let mut file = open_plain(&path).map_err(|_| missing())?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(MAX_CATALOG_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| missing())?;
    if bytes.len() as u64 > MAX_CATALOG_BYTES {
        return Err(invalid(format!(
            "Its {CATALOG_FILE} is larger than 256 KB."
        )));
    }
    let catalog: Catalog = serde_json::from_slice(&bytes)
        .map_err(|e| invalid(format!("Its {CATALOG_FILE} isn’t valid: {e}.")))?;
    if catalog.plugins.len() > MAX_CATALOG_PLUGINS {
        return Err(invalid(format!(
            "Its {CATALOG_FILE} lists more than {MAX_CATALOG_PLUGINS} plugins."
        )));
    }
    Ok(catalog)
}

/// The folder a catalog entry names: a relative path inside the marketplace (no `..`, nothing
/// absolute) that stays inside it once every link is resolved.
pub fn entry_dir(root: &Path, source: &Value) -> std::result::Result<PathBuf, String> {
    let outside = || "its folder isn’t inside the marketplace".to_string();
    let rel = source.as_str().ok_or_else(outside)?;
    let rel = rel.strip_prefix("./").unwrap_or(rel).trim_end_matches('/');
    let p = Path::new(rel);
    if rel.is_empty()
        || rel.chars().any(|c| c.is_control() || c == '\\')
        || p.is_absolute()
        || !p.components().all(|c| matches!(c, Component::Normal(_)))
    {
        return Err(outside());
    }
    let base = dunce::canonicalize(root).map_err(|_| outside())?;
    let dir = dunce::canonicalize(base.join(p)).map_err(|_| outside())?;
    if dir.starts_with(&base) && dir != base && dir.is_dir() {
        Ok(dir)
    } else {
        Err(outside())
    }
}

/// Whether a marketplace's catalog can be read now: a git one has been fetched, a folder is there.
pub fn is_ready(paths: &PluginPaths, market: &Market) -> bool {
    catalog_path(&market.dir(paths)).is_file()
}

/// A marketplace's catalog, or why it can't be read yet.
pub fn catalog_of(paths: &PluginPaths, market: &Market) -> Result<Catalog> {
    if !is_ready(paths, market) {
        return Err(match market.source {
            Source::Git { .. } => WorkspaceError::new(
                "not_fetched",
                format!("Refresh the “{}” marketplace first.", market.name),
            ),
            Source::Local { ref path } => WorkspaceError::new(
                "not_found",
                format!(
                    "The folder of the “{}” marketplace isn’t there any more ({}).",
                    market.name,
                    path.display()
                ),
            ),
        });
    }
    read_catalog(&market.dir(paths))
}

/// The catalog entry for plugin `id` in `market`, and its folder.
pub fn plugin_dir(
    paths: &PluginPaths,
    market: &Market,
    id: &str,
) -> Result<(CatalogEntry, PathBuf)> {
    let catalog = catalog_of(paths, market)?;
    let entry = catalog
        .plugins
        .into_iter()
        .find(|e| e.id == id)
        .ok_or_else(|| {
            WorkspaceError::new(
                "not_found",
                format!("The “{}” marketplace has no plugin “{id}”.", market.name),
            )
        })?;
    let dir = entry_dir(&market.dir(paths), &entry.source)
        .map_err(|why| super::install::refused(id, why))?;
    Ok((entry, dir))
}

// ------------------------------------------------------------------ markets

/// A marketplace name from text: lowercase, a-z 0-9 and `-`.
pub(crate) fn slug_of(raw: &str) -> Option<String> {
    let mut slug = String::new();
    for c in raw.trim().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-').to_string();
    super::valid_id(&slug).then_some(slug)
}

/// A marketplace name from its catalog: lowercase, a-z 0-9 and `-`.
fn name_from(catalog: &Catalog) -> Result<String> {
    slug_of(&catalog.name).ok_or_else(|| {
        invalid(format!(
            "Its {CATALOG_FILE} gives it no name Connect can use (a-z, 0-9, -)."
        ))
    })
}

/// `wanted`, or `wanted-2` … `wanted-9` when that name is taken.
fn unique_name(reg: &Registry, wanted: &str) -> Result<String> {
    std::iter::once(wanted.to_string())
        .chain((2..=9).map(|n| format!("{wanted}-{n}")))
        .find(|n| super::valid_id(n) && reg.market(n).is_none())
        .ok_or_else(|| {
            WorkspaceError::new(
                "exists",
                format!("A marketplace named “{wanted}” is already added."),
            )
        })
}

fn already_added(reg: &Registry, source: &Source) -> Result<()> {
    match reg.markets.iter().find(|m| m.source.same_place(source)) {
        Some(m) => Err(WorkspaceError::new(
            "exists",
            format!("That marketplace is already added, as “{}”.", m.name),
        )),
        None => Ok(()),
    }
}

fn is_auth_failure(why: &str) -> bool {
    why.contains("could not read Username") || why.contains("Authentication failed")
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| url.to_string())
}

/// A git marketplace fetched into `tmp/`: its checked-out files only, within the limits.
struct Fetched {
    _tmp: super::registry::TmpDir,
    dir: PathBuf,
    commit: String,
    catalog: Catalog,
}

fn fetch(paths: &PluginPaths, git: &dyn Git, source: &Source) -> Result<Fetched> {
    let Source::Git {
        url,
        reference,
        git_signin,
    } = source
    else {
        return Err(invalid("Only a git marketplace is fetched."));
    };
    let failed = |why: String| {
        if !*git_signin && is_auth_failure(&why) {
            return WorkspaceError::new(
                "signin_needed",
                format!(
                    "{} asks for a sign-in. Connect can use this computer's git sign-in for it.",
                    host_of(url)
                ),
            );
        }
        WorkspaceError::new(
            "fetch_failed",
            format!("Connect couldn’t fetch {}: {why}.", source.text()),
        )
    };
    let auth = if *git_signin {
        git.user_helpers(url).map_err(failed)?
    } else {
        GitAuth::None
    };
    let tmp = paths.fresh_tmp()?;
    let dir = tmp.join("clone");
    let commit = git
        .clone_at(url, reference.as_deref(), &dir, &auth)
        .map_err(failed)?;
    // The commit is read; the history isn't needed and would only take room.
    delete_path(&dir.join(".git")).map_err(|e| io_error("tidy the fetched marketplace", &e))?;
    check_market_tree(&dir)
        .map_err(|e| invalid(format!("That marketplace can’t be used: {e}.")))?;
    let catalog = read_catalog(&dir)?;
    Ok(Fetched {
        _tmp: tmp,
        dir,
        commit,
        catalog,
    })
}

/// Deletes what a marketplace change left aside; a failure only leaves files behind.
fn discard(path: &Path) {
    if let Err(e) = delete_path(path) {
        log::warn!("plugins: {} stays behind: {e}", path.display());
    }
}

/// Adds a marketplace: reads a folder's catalog where it is, or clones a git one.
pub fn add(paths: &PluginPaths, git: &dyn Git, text: &str) -> Result<Market> {
    add_with(paths, git, text, false)
}

/// Adds a marketplace, optionally using the user's own git sign-in for a git address.
pub fn add_with(
    paths: &PluginPaths,
    git: &dyn Git,
    text: &str,
    git_signin: bool,
) -> Result<Market> {
    let source = match parse_source(text)? {
        Source::Local { path } => {
            let path = dunce::canonicalize(&path)
                .ok()
                .filter(|p| p.is_dir())
                .ok_or_else(|| invalid(format!("There is no folder {}.", path.display())))?;
            Source::Local { path }
        }
        Source::Git { url, reference, .. } => Source::Git {
            url,
            reference,
            git_signin,
        },
    };
    already_added(&Registry::load(paths)?, &source)?;
    let (catalog, fetched) = match &source {
        Source::Local { path } => (read_catalog(path)?, None),
        Source::Git { .. } => {
            let f = fetch(paths, git, &source)?;
            (f.catalog.clone(), Some(f))
        }
    };
    let wanted = name_from(&catalog)?;
    let declared = Some(catalog.name.trim().to_string()).filter(|s| !s.is_empty());
    let mut locked = Locked::take(paths)?;
    already_added(&locked.reg, &source)?;
    let market = Market {
        name: unique_name(&locked.reg, &wanted)?,
        declared,
        source,
        built_in: false,
        commit: fetched.as_ref().map(|f| f.commit.clone()),
        fetched_at: Some(now()),
    };
    // A clone folder left by an earlier attempt is moved aside and deleted.
    let stale = match &fetched {
        Some(f) => place_clone(paths, &market, &f.dir)?,
        None => None,
    };
    locked.reg.markets.push(market.clone());
    locked.save()?;
    drop(locked);
    if let Some(stale) = stale {
        discard(&stale);
    }
    Ok(market)
}

/// Moves a checked clone to the marketplace's folder; a previous clone there is returned (moved
/// aside under `tmp/`) so the caller can delete it once the registry points at the new one.
fn place_clone(paths: &PluginPaths, market: &Market, clone: &Path) -> Result<Option<PathBuf>> {
    let target = market.dir(paths);
    std::fs::create_dir_all(paths.markets())
        .map_err(|e| io_error("prepare the marketplaces folder", &e))?;
    let old = if std::fs::symlink_metadata(&target).is_ok() {
        let aside = paths.tmp().join(uuid::Uuid::new_v4().to_string());
        std::fs::rename(&target, &aside)
            .map_err(|e| io_error("replace the marketplace’s files", &e))?;
        Some(aside)
    } else {
        None
    };
    if let Err(e) = std::fs::rename(clone, &target) {
        if let Some(aside) = &old {
            if let Err(back) = std::fs::rename(aside, &target) {
                log::warn!(
                    "plugins: the previous files of {} stay in {}: {back}",
                    market.name,
                    aside.display()
                );
            }
        }
        return Err(io_error("store the marketplace’s files", &e));
    }
    Ok(old)
}

/// Fetches a git marketplace again into a fresh clone, then swaps it in. A folder is only read
/// again.
pub fn refresh(paths: &PluginPaths, git: &dyn Git, name: &str) -> Result<Market> {
    refresh_with(paths, git, name, false)
}

/// Refreshes a marketplace, optionally enabling git sign-in after a successful authenticated
/// fetch of the registered repository.
pub fn refresh_with(
    paths: &PluginPaths,
    git: &dyn Git,
    name: &str,
    use_git_signin: bool,
) -> Result<Market> {
    let market = Registry::load(paths)?
        .market(name)
        .cloned()
        .ok_or_else(|| no_market(name))?;
    let fetch_source = match &market.source {
        Source::Git {
            url,
            reference,
            git_signin,
        } if use_git_signin && !*git_signin => Source::Git {
            url: url.clone(),
            reference: reference.clone(),
            git_signin: true,
        },
        other => other.clone(),
    };
    let (catalog, fetched) = match &fetch_source {
        Source::Local { path } => (read_catalog(path)?, None),
        Source::Git { .. } => {
            let f = fetch(paths, git, &fetch_source)?;
            (f.catalog.clone(), Some(f))
        }
    };
    let declared = Some(catalog.name.trim().to_string()).filter(|s| !s.is_empty());
    let mut locked = Locked::take(paths)?;
    let current = locked
        .reg
        .markets
        .iter_mut()
        .find(|m| m.name == name && m.source == market.source)
        .ok_or_else(|| no_market(name))?;
    if use_git_signin {
        if let Source::Git { git_signin, .. } = &mut current.source {
            *git_signin = true;
        }
    }
    let old = record_fetch(paths, current, fetched.as_ref(), declared)?;
    let updated = current.clone();
    locked.save()?;
    drop(locked);
    if let Some(old) = old {
        discard(&old);
    }
    Ok(updated)
}

/// Records a read or a fetch on the locked marketplace `current`: places the fetched clone (the
/// previous one is returned, moved aside), its commit, its declared name and the time.
fn record_fetch(
    paths: &PluginPaths,
    current: &mut Market,
    fetched: Option<&Fetched>,
    declared: Option<String>,
) -> Result<Option<PathBuf>> {
    let old = match fetched {
        Some(f) => place_clone(paths, current, &f.dir)?,
        None => None,
    };
    if let Some(f) = fetched {
        current.commit = Some(f.commit.clone());
    }
    if current.declared.is_none() {
        let legacy_ns = current.name.to_lowercase();
        let legacy_shared = paths.root.join("shared").join(format!("{legacy_ns}.json"));
        let next_slug = declared.as_deref().and_then(slug_of);
        let next_shared_exists = next_slug
            .as_deref()
            .is_some_and(|s| paths.root.join("shared").join(format!("{s}.json")).exists());
        if legacy_shared.exists()
            && next_slug.as_deref() != Some(legacy_ns.as_str())
            && !next_shared_exists
        {
            current.declared = Some(current.name.clone());
        } else {
            current.declared = declared;
        }
    }
    current.fetched_at = Some(now());
    Ok(old)
}

/// Connect's own marketplace's address before it moved to `codemie-connect-plugins`.
pub const OLD_CODEMIE_URL: &str = "https://github.com/codemie-ai/codemie-connect-marketplace";
/// The tag of `codemie-connect-plugins` the move fetches: the release that publishes Todoist
/// 1.2.0. `git clone --branch` takes a branch or a tag, never a commit, so it must be a tag, and
/// it must exist in that repository before a Connect carrying this one is released.
pub const CODEMIE_MIGRATION_TAG: &str = "todoist-1.2.0";

/// The built-in `codemie` still on the old address (no ref; sign-in doesn't matter).
fn is_old_codemie(m: &Market) -> bool {
    let old = Source::Git {
        url: OLD_CODEMIE_URL.into(),
        reference: None,
        git_signin: false,
    };
    m.name == CODEMIE_NAME && m.built_in && m.source.same_place(&old)
}

/// Moves the built-in `codemie` off the old address onto `Source::codemie()`, the one exception
/// to "fetched only when the user asks": when plugins were installed from it, the new address is
/// fetched at `CODEMIE_MIGRATION_TAG` first, and those plugins are attributed to it. `None` when
/// there is nothing to move; otherwise the ids attributed to the new address (maybe none).
pub fn migrate_codemie(paths: &PluginPaths, git: &dyn Git) -> Result<Option<Vec<String>>> {
    let reg = Registry::load(paths)?;
    let Some(old) = reg.markets.iter().find(|m| is_old_codemie(m)) else {
        return Ok(None);
    };
    let old_text = old.source.text();
    let carried = |p: &super::registry::Installed| p.market == CODEMIE_NAME && p.source == old_text;
    let fetched = if reg.installed.values().any(carried) {
        let Source::Git { url, .. } = Source::codemie() else {
            unreachable!("Connect's own marketplace is a git one")
        };
        let pinned = Source::Git {
            url,
            reference: Some(CODEMIE_MIGRATION_TAG.into()),
            git_signin: false,
        };
        Some(fetch(paths, git, &pinned)?)
    } else {
        None
    };
    let mut locked = Locked::take(paths)?;
    // Changed while it was fetched: the fetch is dropped, its tmp folder with it.
    let Some(current) = locked.reg.markets.iter_mut().find(|m| is_old_codemie(m)) else {
        return Ok(None);
    };
    let old_dir = current.dir(paths);
    current.source = Source::codemie();
    let aside = match &fetched {
        Some(f) => {
            let declared = Some(f.catalog.name.trim().to_string()).filter(|s| !s.is_empty());
            record_fetch(paths, current, Some(f), declared)?
        }
        None => {
            current.commit = None;
            current.fetched_at = None;
            current.declared = None;
            None
        }
    };
    let new_text = current.source.text();
    let new_dir = current.dir(paths);
    let mut ids = Vec::new();
    for (id, p) in locked.reg.installed.iter_mut() {
        if carried(p) {
            p.source = new_text.clone();
            ids.push(id.clone());
        }
    }
    if let Err(e) = locked.save() {
        if fetched.is_some() {
            discard(&new_dir);
        }
        return Err(e);
    }
    drop(locked);
    for left in aside.into_iter().chain(Some(old_dir)) {
        if std::fs::symlink_metadata(&left).is_ok() {
            discard(&left);
        }
    }
    Ok(Some(ids))
}

/// Removes a marketplace the user added, and its clone. Its installed plugins stay installed;
/// a folder marketplace's own folder is never touched.
pub fn remove(paths: &PluginPaths, name: &str) -> Result<()> {
    let mut locked = Locked::take(paths)?;
    let at = locked
        .reg
        .markets
        .iter()
        .position(|m| m.name == name)
        .ok_or_else(|| no_market(name))?;
    if locked.reg.markets[at].built_in {
        return Err(invalid("The built-in marketplace can’t be removed."));
    }
    let market = locked.reg.markets.remove(at);
    locked.save()?;
    if let Source::Git { .. } = market.source {
        discard(&market.dir(paths));
    }
    Ok(())
}

pub fn no_market(name: &str) -> WorkspaceError {
    WorkspaceError::new(
        "not_found",
        format!("There is no marketplace “{}”.", name.escape_debug()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::testkit::{self, FakeGit};

    #[test]
    fn marketplace_json_wins_over_echo_marketplace_json() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(ECHO_CATALOG_FILE),
            r#"{"name":"from-echo"}"#,
        )
        .unwrap();
        assert_eq!(read_catalog(dir.path()).unwrap().name, "from-echo");
        std::fs::write(dir.path().join(CATALOG_FILE), r#"{"name":"own"}"#).unwrap();
        assert_eq!(read_catalog(dir.path()).unwrap().name, "own");
    }

    #[test]
    fn market_add_expands_owner_repo_and_rejects_http_and_ssh() {
        let gh = |url: &str, r: Option<&str>| Source::Git {
            url: url.into(),
            reference: r.map(str::to_string),
            git_signin: false,
        };
        // A folder's full path on this platform.
        const LOCAL: &str = if cfg!(windows) {
            r"C:\Users\taylor\plugins"
        } else {
            "/Users/taylor/plugins"
        };
        for (text, want) in [
            (
                "acme-corp/connect-plugins",
                gh("https://github.com/acme-corp/connect-plugins", None),
            ),
            (
                " acme/plugins@v1.2 ",
                gh("https://github.com/acme/plugins", Some("v1.2")),
            ),
            (
                "acme/plugins.git@release/2026",
                gh("https://github.com/acme/plugins.git", Some("release/2026")),
            ),
            (
                "https://gitlab.example.com/team/plugins.git",
                gh("https://gitlab.example.com/team/plugins.git", None),
            ),
            (
                "https://gitlab.example.com/team/plugins/#stable",
                gh("https://gitlab.example.com/team/plugins", Some("stable")),
            ),
            ("onetest", Source::built_in()),
            ("codemie", Source::codemie()),
            (LOCAL, Source::Local { path: LOCAL.into() }),
        ] {
            assert_eq!(parse_source(text).unwrap(), want, "{text}");
        }
        assert_eq!(
            Source::built_in(),
            gh("https://github.com/onetest-ai/echo-plugins", None)
        );
        assert_eq!(
            Source::codemie(),
            gh(
                "https://github.com/codemie-ai/codemie-connect-plugins",
                None
            )
        );
        for bad in [
            "http://github.com/acme/plugins",
            "HTTP://github.com/acme/plugins",
            "ssh://git@github.com/acme/plugins.git",
            "git@github.com:acme/plugins.git",
            "git://github.com/acme/plugins",
            "file:///tmp/plugins",
            "https://user:secret@github.com/acme/plugins",
            "https://token@github.com/acme/plugins",
            "https://github.com/acme/plugins?x=1",
            "https://github.com/",
            "acme/plugins@-u",
            "acme/plugins@../x",
            "acme/plugins@a b",
            "-acme/plugins",
            "acme/../plugins",
            "acme/plugins/extra",
            "plugins",
            "./plugins",
            "~/plugins",
            "",
            "acme/plu\ngins",
        ] {
            let e = parse_source(bad).unwrap_err();
            assert_eq!(e.code, "invalid", "{bad}");
        }
        assert!(parse_source("ssh://x/y")
            .unwrap_err()
            .message
            .contains("https://"));
        assert_eq!(
            parse_source("acme/plugins@-u").unwrap_err().message,
            "“-u” isn’t a plain branch or tag name."
        );

        // Adding one: the shorthand reaches git as the https address, at the ref.
        let env = testkit::env();
        let upstream = env.dir.path().join("upstream");
        testkit::write_catalog(&upstream, "Acme", &[("hello", "./plugins/hello")]);
        testkit::write_plugin(
            &upstream.join("plugins/hello"),
            testkit::manifest("hello", "1.0.0"),
        );
        std::fs::create_dir_all(upstream.join(".git/objects")).unwrap();
        std::fs::write(upstream.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let git = FakeGit::new(&upstream, "a1b2c3");
        let m = add(&env.paths, &git, "acme-corp/connect-plugins@stable").unwrap();
        assert_eq!(
            git.calls(),
            [(
                "https://github.com/acme-corp/connect-plugins".to_string(),
                Some("stable".to_string())
            )]
        );
        assert_eq!(m.name, "acme");
        assert_eq!(m.commit.as_deref(), Some("a1b2c3"));
        assert!(m.fetched_at.is_some());
        let clone = env.paths.markets().join(m.clone_name());
        assert!(m.clone_name().starts_with("acme-") && m.clone_name().len() == 13);
        assert!(clone.join(CATALOG_FILE).is_file());
        assert!(clone.join("plugins/hello/plugin.json").is_file());
        // Only the checked-out files are kept.
        assert!(!clone.join(".git").exists());
        assert_eq!(m.dir(&env.paths), clone);
        // Nothing is left in tmp.
        assert_eq!(testkit::count(&env.paths.tmp()), 0);
        let reg = Registry::load(&env.paths).unwrap();
        assert_eq!(
            reg.markets
                .iter()
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["onetest", "codemie", "acme"]
        );

        // The same source again, and the built-in one, are already there; refused sources never
        // reach git.
        for again in [
            "acme-corp/connect-plugins@stable",
            "onetest",
            "onetest-ai/echo-plugins",
            "codemie",
            "codemie-ai/codemie-connect-plugins",
        ] {
            assert_eq!(
                add(&env.paths, &git, again).unwrap_err().code,
                "exists",
                "{again}"
            );
        }
        for bad in [
            "http://example.com/plugins",
            "ssh://git@github.com/acme/plugins",
            "git@github.com:acme/plugins.git",
            "file:///tmp/plugins",
        ] {
            assert_eq!(
                add(&env.paths, &git, bad).unwrap_err().code,
                "invalid",
                "{bad}"
            );
        }
        assert_eq!(git.calls().len(), 1);

        // Another source whose catalog has the same name gets the next free name.
        let m2 = add(&env.paths, &git, "acme-corp/other").unwrap();
        assert_eq!(m2.name, "acme-2");

        // Refresh fetches into a fresh clone and swaps it in.
        std::fs::write(upstream.join("plugins/hello/new.txt"), "new").unwrap();
        git.set_commit("d4e5f6");
        let r = refresh(&env.paths, &git, "acme").unwrap();
        assert_eq!(r.commit.as_deref(), Some("d4e5f6"));
        assert!(clone.join("plugins/hello/new.txt").is_file());
        assert_eq!(testkit::count(&env.paths.tmp()), 0);

        // A fetch that fails says why, and leaves nothing behind.
        git.fail_with("repository not found");
        let e = add(&env.paths, &git, "acme/missing").unwrap_err();
        assert_eq!(e.code, "fetch_failed");
        assert_eq!(
            e.message,
            "Connect couldn’t fetch https://github.com/acme/missing: repository not found."
        );
        assert_eq!(testkit::count(&env.paths.tmp()), 0);

        // Removing deletes the clone; the built-in one stays.
        remove(&env.paths, "acme").unwrap();
        assert!(!clone.exists());
        assert_eq!(remove(&env.paths, "onetest").unwrap_err().code, "invalid");
        assert_eq!(remove(&env.paths, "codemie").unwrap_err().code, "invalid");
        assert_eq!(remove(&env.paths, "acme").unwrap_err().code, "not_found");

        // A folder: its full path, with a catalog; removing it never touches the folder.
        let local = add(&env.paths, &git, upstream.to_str().unwrap()).unwrap();
        assert_eq!(local.name, "acme");
        assert!(matches!(local.source, Source::Local { .. }));
        assert_eq!(local.commit, None);
        remove(&env.paths, "acme").unwrap();
        assert!(upstream.join(CATALOG_FILE).is_file());
        let empty = env.dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(
            add(&env.paths, &git, empty.to_str().unwrap())
                .unwrap_err()
                .message,
            "That marketplace has no marketplace.json."
        );
        assert_eq!(
            add(&env.paths, &git, "/no/such/folder").unwrap_err().code,
            "invalid"
        );
    }

    #[test]
    fn a_fetched_marketplace_larger_than_64_mb_is_refused() {
        let env = testkit::env();
        let upstream = env.dir.path().join("upstream");
        testkit::write_catalog(&upstream, "Huge", &[]);
        let blob = std::fs::File::create(upstream.join("blob.bin")).unwrap();
        blob.set_len(64 * 1024 * 1024 + 1).unwrap();
        let git = FakeGit::new(&upstream, "a1b2c3");
        let e = add(&env.paths, &git, "acme/huge").unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            (
                "invalid",
                "That marketplace can’t be used: it is larger than 64 MB."
            )
        );
        assert_eq!(testkit::count(&env.paths.tmp()), 0);
        assert_eq!(testkit::count(&env.paths.markets()), 0);
        assert_eq!(Registry::load(&env.paths).unwrap().markets.len(), 2);
    }

    #[test]
    fn catalog_entries_stay_inside_the_marketplace() {
        let env = testkit::env();
        let root = env.dir.path().join("m");
        testkit::write_catalog(&root, "m", &[]);
        std::fs::create_dir_all(root.join("plugins/a")).unwrap();
        std::fs::create_dir_all(env.dir.path().join("outside")).unwrap();
        let ok = entry_dir(&root, &Value::from("./plugins/a")).unwrap();
        assert_eq!(ok, dunce::canonicalize(root.join("plugins/a")).unwrap());
        assert!(entry_dir(&root, &Value::from("plugins/a/")).is_ok());
        #[cfg(unix)]
        std::os::unix::fs::symlink(env.dir.path().join("outside"), root.join("plugins/out"))
            .unwrap();
        for bad in [
            Value::from("../outside"),
            Value::from("./plugins/../../outside"),
            Value::from("/etc"),
            Value::from(env.dir.path().join("outside").to_str().unwrap()),
            Value::from("."),
            Value::from(""),
            Value::from("plugins/missing"),
            Value::from("plugins/out"),
            Value::from("plugins\\a"),
            serde_json::json!({"path": "plugins/a"}),
        ] {
            assert!(entry_dir(&root, &bad).is_err(), "{bad}");
        }
        // The catalog file itself is a plain file of bounded size.
        std::fs::write(root.join(CATALOG_FILE), vec![b' '; 300 * 1024]).unwrap();
        assert!(read_catalog(&root).unwrap_err().message.contains("256 KB"));
        #[cfg(unix)]
        {
            std::fs::remove_file(root.join(CATALOG_FILE)).unwrap();
            let elsewhere = env.dir.path().join("elsewhere");
            testkit::write_catalog(&elsewhere, "m", &[]);
            std::os::unix::fs::symlink(elsewhere.join(CATALOG_FILE), root.join(CATALOG_FILE))
                .unwrap();
            assert!(read_catalog(&root).is_err());
        }
    }

    #[test]
    fn market_add_says_signin_needed_on_auth_failure() {
        let env = testkit::env();
        let upstream = env.dir.path().join("upstream");
        testkit::write_catalog(&upstream, "Private", &[]);
        let git = FakeGit::new(&upstream, "a1b2c3");
        git.fail_with(
            "could not read Username for 'https://git.example.com': terminal prompts disabled",
        );
        let e = add(&env.paths, &git, "https://git.example.com/team/plugins.git").unwrap_err();
        assert_eq!(e.code, "signin_needed");
        assert_eq!(
            e.message,
            "git.example.com asks for a sign-in. Connect can use this computer's git sign-in for it."
        );

        git.fail_with("Authentication failed for 'https://git.example.com/team/plugins.git/'");
        let e2 = add(&env.paths, &git, "https://git.example.com/team/plugins.git").unwrap_err();
        assert_eq!(e2.code, "signin_needed");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let fake_bin = env.dir.path().join("fake-git-128");
            std::fs::write(
                &fake_bin,
                "#!/bin/sh\necho \"fatal: could not read Username for 'https://git.example.com': terminal prompts disabled\" >&2\nexit 128\n",
            )
            .unwrap();
            std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
            let cli = crate::plugins::git::CliGit {
                program: fake_bin,
                timeout: std::time::Duration::from_secs(5),
                ..Default::default()
            };
            let e3 = add(&env.paths, &cli, "https://git.example.com/team/plugins.git").unwrap_err();
            assert_eq!(e3.code, "signin_needed");
            assert_eq!(
                e3.message,
                "git.example.com asks for a sign-in. Connect can use this computer's git sign-in for it."
            );
        }
    }

    #[test]
    fn market_refresh_uses_the_choice_it_was_added_with() {
        let env = testkit::env();
        let upstream = env.dir.path().join("upstream");
        testkit::write_catalog(&upstream, "Acme", &[("hello", "./plugins/hello")]);
        testkit::write_plugin(
            &upstream.join("plugins/hello"),
            testkit::manifest("hello", "1.0.0"),
        );
        let git = FakeGit::new(&upstream, "111111");
        git.require_auth(Some(
            "could not read Username for 'https://git.example.com': terminal prompts disabled",
        ));

        let err = add(&env.paths, &git, "https://git.example.com/team/private").unwrap_err();
        assert_eq!(err.code, "signin_needed");

        let private = add_with(
            &env.paths,
            &git,
            "https://git.example.com/team/private",
            true,
        )
        .unwrap();
        assert_eq!(
            private.source,
            Source::Git {
                url: "https://git.example.com/team/private".into(),
                reference: None,
                git_signin: true,
            }
        );

        git.require_auth(None);
        let public = add(&env.paths, &git, "https://github.com/acme/public").unwrap();
        assert_eq!(
            public.source,
            Source::Git {
                url: "https://github.com/acme/public".into(),
                reference: None,
                git_signin: false,
            }
        );

        git.set_commit("222222");
        refresh(&env.paths, &git, &private.name).unwrap();
        refresh(&env.paths, &git, &public.name).unwrap();

        let calls = git.auth_calls();
        let last_two = &calls[calls.len() - 2..];
        assert!(
            matches!(last_two[0].2, GitAuth::UserHelpers { .. }),
            "private refresh must use user helpers: {:?}",
            last_two[0]
        );
        assert_eq!(
            last_two[1].2,
            GitAuth::None,
            "public refresh must keep GitAuth::None"
        );

        // T-23: if the public repository later turns private, ordinary refresh returns signin_needed,
        // and refresh_with(..., true) enables git_signin after succeeding.
        git.require_auth(Some(
            "fatal: could not read Username for 'https://github.com': terminal prompts disabled",
        ));
        let need = refresh(&env.paths, &git, &public.name).unwrap_err();
        assert_eq!(need.code, "signin_needed");
        let upgraded = refresh_with(&env.paths, &git, &public.name, true).unwrap();
        assert_eq!(
            upgraded.source,
            Source::Git {
                url: "https://github.com/acme/public".into(),
                reference: None,
                git_signin: true,
            }
        );

        // T-2: rebranding the catalog's `name` on refresh keeps the marketplace's pinned declared
        // namespace so existing installed plugins keep their shared-value namespace.
        let local_dir = env.dir.path().join("rebrand-market");
        std::fs::create_dir_all(&local_dir).unwrap();
        std::fs::write(
            local_dir.join("echo-marketplace.json"),
            r#"{"name":"orig-ns","plugins":[]}"#,
        )
        .unwrap();
        let added = add(&env.paths, &git, local_dir.to_str().unwrap()).unwrap();
        assert_eq!(added.declared.as_deref(), Some("orig-ns"));
        std::fs::write(
            local_dir.join("echo-marketplace.json"),
            r#"{"name":"rebranded-ns","plugins":[]}"#,
        )
        .unwrap();
        let refreshed = refresh(&env.paths, &git, &added.name).unwrap();
        assert_eq!(refreshed.declared.as_deref(), Some("orig-ns"));
    }

    // ------------------------------------------------------------- codemie move

    use crate::plugins::registry::CODEMIE_NAME;
    use testkit::NoGit;

    fn todoist(version: &str) -> Value {
        let mut m = testkit::manifest("todoist", version);
        m["uses"] = serde_json::json!({"network": {"hosts": ["api.todoist.com"]}});
        m
    }

    fn codemie(paths: &PluginPaths) -> Market {
        Registry::load(paths)
            .unwrap()
            .market(CODEMIE_NAME)
            .cloned()
            .unwrap()
    }

    /// An older Connect's data: `codemie` on the old address, fetched, with `installed` installed
    /// from it at 1.1.0; and git serving the new address at 1.2.0.
    struct Moved {
        env: testkit::Env,
        new: FakeGit,
    }

    fn moved(installed: &[&str], git_signin: bool) -> Moved {
        let env = testkit::env();
        let root = env.dir.path().to_path_buf();
        let old = testkit::upstream(&root.join("old"), "codemie", &[todoist("1.1.0")], "old111");
        let new = testkit::upstream(&root.join("new"), "codemie", &[todoist("1.2.0")], "new222");
        testkit::old_codemie(&env.paths, git_signin);
        refresh(&env.paths, &old, CODEMIE_NAME).unwrap();
        for id in installed {
            testkit::install_from(&env.paths, CODEMIE_NAME, id);
        }
        Moved { env, new }
    }

    #[test]
    fn migrate_codemie_repoints_fetches_pinned_tag_and_reattributes() {
        let m = moved(&["todoist"], false);
        let paths = &m.env.paths;
        let old_dir = codemie(paths).dir(paths);
        assert!(old_dir.join(CATALOG_FILE).is_file());

        assert_eq!(
            migrate_codemie(paths, &m.new).unwrap(),
            Some(vec!["todoist".to_string()])
        );
        let market = codemie(paths);
        assert_eq!(market.source, Source::codemie());
        assert!(market.built_in);
        assert_eq!(market.commit.as_deref(), Some("new222"));
        assert!(market.fetched_at.is_some());
        assert_eq!(
            m.new.calls(),
            [(
                "https://github.com/codemie-ai/codemie-connect-plugins".to_string(),
                Some(CODEMIE_MIGRATION_TAG.to_string())
            )]
        );
        let reg = Registry::load(paths).unwrap();
        assert_eq!(reg.installed["todoist"].source, Source::codemie().text());
        assert_eq!(reg.installed["todoist"].market, CODEMIE_NAME);
        assert_eq!(reg.installed["todoist"].version, "1.1.0");
        assert!(!old_dir.exists());
        assert!(market.dir(paths).join(CATALOG_FILE).is_file());
        assert_eq!(testkit::count(&paths.tmp()), 0);
    }

    #[test]
    fn migrate_codemie_without_plugins_repoints_without_fetch() {
        let m = moved(&[], false);
        let paths = &m.env.paths;
        assert!(codemie(paths).declared.is_some());

        assert_eq!(migrate_codemie(paths, &m.new).unwrap(), Some(vec![]));
        assert!(m.new.calls().is_empty());
        let market = codemie(paths);
        assert_eq!(market.source, Source::codemie());
        assert_eq!(
            (market.commit, market.fetched_at, market.declared),
            (None, None, None)
        );
        assert_eq!(migrate_codemie(paths, &m.new).unwrap(), None);
        assert!(m.new.calls().is_empty());
    }

    #[test]
    fn migrate_codemie_leaves_user_added_or_other_place_alone() {
        let git = |url: &str, r: Option<&str>| Source::Git {
            url: url.into(),
            reference: r.map(str::to_string),
            git_signin: false,
        };
        for (built_in, source) in [
            (false, git(OLD_CODEMIE_URL, None)),
            (true, git(OLD_CODEMIE_URL, Some("main"))),
            (
                true,
                git("https://github.com/acme/codemie-connect-marketplace", None),
            ),
        ] {
            let env = testkit::env();
            Registry::update(&env.paths, |r| {
                let c = r
                    .markets
                    .iter_mut()
                    .find(|m| m.name == CODEMIE_NAME)
                    .unwrap();
                c.built_in = built_in;
                c.source = source.clone();
                Ok(())
            })
            .unwrap();
            let before = std::fs::read(env.paths.registry()).unwrap();
            assert_eq!(
                migrate_codemie(&env.paths, &NoGit).unwrap(),
                None,
                "{source:?}"
            );
            assert_eq!(std::fs::read(env.paths.registry()).unwrap(), before);
        }
    }

    #[test]
    fn migrate_codemie_ignores_signin_and_saves_it_off() {
        let m = moved(&["todoist"], true);
        let paths = &m.env.paths;
        assert_eq!(
            migrate_codemie(paths, &m.new).unwrap(),
            Some(vec!["todoist".to_string()])
        );
        assert_eq!(codemie(paths).source, Source::codemie());
        let auths: Vec<GitAuth> = m.new.auth_calls().into_iter().map(|c| c.2).collect();
        assert_eq!(auths, [GitAuth::None]);
    }

    #[test]
    fn migrate_codemie_fetch_failure_changes_nothing() {
        let m = moved(&["todoist"], false);
        let paths = &m.env.paths;
        let old_dir = codemie(paths).dir(paths);
        let before = std::fs::read(paths.registry()).unwrap();
        m.new.fail_with("offline");

        assert_eq!(
            migrate_codemie(paths, &m.new).unwrap_err().code,
            "fetch_failed"
        );
        assert_eq!(std::fs::read(paths.registry()).unwrap(), before);
        assert!(old_dir.join(CATALOG_FILE).is_file());
        assert_eq!(testkit::count(&paths.tmp()), 0);
    }

    #[test]
    fn migrate_codemie_skips_plugin_from_other_source_text() {
        let m = moved(&["todoist"], false);
        let paths = &m.env.paths;
        let other = format!("{OLD_CODEMIE_URL}#v1");
        Registry::update(paths, |r| {
            r.installed.get_mut("todoist").unwrap().source = other.clone();
            Ok(())
        })
        .unwrap();

        assert_eq!(migrate_codemie(paths, &m.new).unwrap(), Some(vec![]));
        assert!(m.new.calls().is_empty());
        let reg = Registry::load(paths).unwrap();
        assert_eq!(reg.installed["todoist"].source, other);
    }

    /// Git that, while it fetches, lets the user's own change reach the registry.
    struct Meddling<'a> {
        inner: &'a FakeGit,
        paths: PluginPaths,
    }

    impl Git for Meddling<'_> {
        fn clone_at(
            &self,
            url: &str,
            reference: Option<&str>,
            dest: &Path,
            auth: &GitAuth,
        ) -> std::result::Result<String, String> {
            let out = self.inner.clone_at(url, reference, dest, auth);
            Registry::update(&self.paths, |r| {
                let c = r
                    .markets
                    .iter_mut()
                    .find(|m| m.name == CODEMIE_NAME)
                    .unwrap();
                c.built_in = false;
                Ok(())
            })
            .unwrap();
            out
        }
    }

    #[test]
    fn migrate_codemie_discards_the_fetch_when_the_entry_changed_meanwhile() {
        let m = moved(&["todoist"], false);
        let paths = &m.env.paths;
        let meddling = Meddling {
            inner: &m.new,
            paths: paths.clone(),
        };

        assert_eq!(migrate_codemie(paths, &meddling).unwrap(), None);
        let market = codemie(paths);
        assert!(!market.built_in);
        assert_eq!(market.source.text(), OLD_CODEMIE_URL);
        let would_be = Market {
            source: Source::codemie(),
            ..market
        };
        assert!(!would_be.dir(paths).exists());
        assert_eq!(testkit::count(&paths.tmp()), 0);
        let reg = Registry::load(paths).unwrap();
        assert_eq!(reg.installed["todoist"].source, OLD_CODEMIE_URL);
    }
}
