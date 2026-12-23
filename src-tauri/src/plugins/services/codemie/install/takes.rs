//! What a new skill takes the place of: agents know a command or a skill by its name alone.
//!
//! Only what stands on this disk is told. Which names an agent has of its own changes with each of
//! its versions.
use super::disk::is_folder;
use super::package::MAIN;
use super::*;

/// The other things with this name, in Connect's words; `None` when there is nothing.
pub(super) fn takes(shelf: &Shelf, target: &Target, project: Option<&Path>) -> Option<String> {
    let Target { name, agent, scope } = target;
    let (claude, copilot) = (*agent != Agent::Copilot, *agent != Agent::Claude);
    let project = project.filter(|_| *scope == Scope::Project);
    let mut all = Vec::new();
    // Claude Code: a skill goes before a command.
    if claude {
        let yours = shelf.home.join(".claude").join("commands");
        if has_command(&yours, name) {
            all.push(format!("your command /{name}"));
        }
        // Whoever changes the project can make a link of its folders.
        let theirs = project.map(|at| at.join(".claude"));
        let theirs = theirs
            .filter(|at| is_folder(at))
            .map(|at| at.join("commands"));
        if theirs.is_some_and(|at| is_folder(&at) && has_command(&at, name)) {
            all.push(format!("the project's command /{name}"));
        }
    }
    // And one of the user before one of a project. Connect knows the projects on its list.
    if claude && *scope == Scope::User {
        let theirs = shelf.items.iter().filter(|r| {
            let is_theirs = r.scope == Scope::Project && r.agent != Agent::Copilot;
            is_theirs && r.name == *name && !r.there(&shelf.home).is_empty()
        });
        let folders = theirs.filter_map(|r| r.project.as_deref()?.file_name());
        let words = |folder: &std::ffi::OsStr| {
            format!(
                "the skill {name} of the project {}",
                folder.to_string_lossy()
            )
        };
        all.extend(folders.map(words));
    }
    // Copilot looks into the project first.
    if copilot && project.is_some() {
        let yours = shelf.home.join(".copilot").join("skills").join(name);
        if yours.join(MAIN).is_file() {
            all.push(format!("your skill ~/.copilot/skills/{name}"));
        }
    }
    Some(all.join(" and ")).filter(|all| !all.is_empty())
}

/// Whether a command `name` is in this folder, or in a folder in it: those only tell where it is
/// from.
fn has_command(folder: &Path, name: &str) -> bool {
    /// The most of them that are looked at.
    const MOST: usize = 1000;
    let file = format!("{name}.md");
    let inside = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let inside = inside.take(MOST).map(|e| e.path());
    folder.join(&file).is_file()
        || inside
            .filter(|at| is_folder(at))
            .any(|at| at.join(&file).is_file())
}
