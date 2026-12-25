//! What a plugin hears of the account: who it is, its projects, and what the server has turned on.
use super::*;

/// The most projects an account's answer lists.
const PROJECTS: usize = 2000;

impl Codemie {
    /// `account.get`. A server that can't be reached now leaves what it said last.
    pub(super) async fn account(&self) -> Result<Value, Fail> {
        // Again when another account signs in meanwhile.
        for _ in 0..3 {
            let Ok(session) = self.session() else {
                return Ok(signed_out());
            };
            let (user, config) = tokio::join!(
                self.json(Call::new(Method::GET, &["v1", "user"])),
                self.json(Call::new(Method::GET, &["v1", "config"])),
            );
            let mut held = self.held();
            if held.generation != session.generation {
                continue;
            }
            // `/v1/config` answers anybody, so only `/v1/user` tells whether the session holds.
            match &user {
                Ok(user) => {
                    held.expired = false;
                    // Only for those who see everybody, and only with its user management on.
                    let roles = ["is_admin", "is_maintainer", "is_auditor"];
                    let everybody = roles.iter().any(|role| user[role] == json!(true));
                    held.searches = config.as_ref().ok().map(|config| {
                        everybody && turned_on(config, "features:userManagement").is_some()
                    });
                }
                Err(f) if f.code == "expired" => held.expired = true,
                Err(_) => {}
            }
            let answer = user.and_then(|user| signed_in(&session.account, &user, &config?));
            return match answer {
                Ok(answer) => {
                    held.known = Some(answer.clone());
                    Ok(answer)
                }
                Err(f) => match held.known.clone() {
                    Some(mut known) => {
                        if held.expired {
                            known["state"] = json!("expired");
                        }
                        Ok(known)
                    }
                    None if held.expired => Ok(by_name("expired", &session.account)),
                    None => Err(f),
                },
            };
        }
        Err(Fail::of("busy"))
    }

    /// Whether the server searches people for the account; no while it doesn't say.
    pub(super) async fn searches_people(&self) -> bool {
        let known = self.held().searches;
        if known.is_none() {
            // Why it fails, the call this is for says too.
            let _ = self.account().await;
        }
        known.or(self.held().searches) == Some(true)
    }
}

/// What `/v1/config` says about the part `id` of the server; `None`: it is off.
pub(super) fn turned_on<'a>(config: &'a Value, id: &str) -> Option<&'a Value> {
    // Only what is on is listed, as a rule. Anything but a clear yes is a no.
    items(config).find(|c| c["id"] == id && c["settings"]["enabled"] == json!(true))
}

/// What the server can have turned on: the service's name for it and the server's.
const FEATURES: [(&str, &str); 10] = [
    ("approvals", "features:tool_permissions"),
    ("webSearch", "features:webSearch"),
    ("codeInterpreter", "features:dynamicCodeInterpreter"),
    ("favorites", "features:favorites"),
    ("insights", "features:analyticsInsights"),
    ("cliInsights", "features:analyticsCLIInsights"),
    ("attribution", "features:cliAnalytics"),
    ("people", "features:userEnrichmentEnabled"),
    ("routing", "features:routingAnalytics"),
    ("headroom", "features:headroom"),
];

fn signed_in(account: &Account, user: &Value, config: &Value) -> Result<Value, Fail> {
    if !config.is_array() {
        return Err(Fail::of("server"));
    }
    let features: Map<String, Value> = FEATURES
        .iter()
        .map(|(name, id)| (name.to_string(), json!(turned_on(config, id).is_some())))
        .collect();
    let yes = |v: &Value| v == &json!(true);
    let projects: Vec<Value> = items(&user["projects"])
        .filter_map(|p| {
            Some(json!({
                "name": text(&p["name"])?,
                "title": text(&p["display_name"]),
                "admin": yes(&p["is_project_admin"]),
            }))
        })
        .take(PROJECTS)
        .collect();
    let role = if yes(&user["is_admin"]) || yes(&user["is_maintainer"]) {
        "admin"
    } else if yes(&user["is_auditor"]) {
        "auditor"
    } else if projects.iter().any(|p| yes(&p["admin"])) {
        "project_admin"
    } else {
        "member"
    };
    Ok(json!({
        "state": "in", "origin": account.origin,
        "name": text(&user["name"]), "username": text(&user["username"]).as_deref().unwrap_or(account.user.id()),
        "role": role, "projects": projects, "features": features,
    }))
}

/// An account the server said no more about than its name.
pub(super) fn by_name(state: &str, account: &Account) -> Value {
    json!({
        "state": state, "origin": account.origin,
        "name": account.user.name, "username": account.user.username.as_deref().unwrap_or(account.user.id()),
        "role": null, "projects": [], "features": {},
    })
}

pub(super) fn signed_out() -> Value {
    json!({
        "state": "out", "origin": null, "name": null, "username": null, "role": null,
        "projects": [], "features": {},
    })
}
