//! Decides whether a reply's recipients are inside the user's organisation. Pure and fail-closed:
//! anything unknown counts as external. Fed from the catalogs by the gather.
// Task 12 consumes these items; until then nothing outside the tests does.
#![allow(dead_code)]

use crate::workspace::org::Org;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Internal,
    External,
    /// The organisation of the connection is not loaded (yet).
    OrgUnknown,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Recipients {
    Mail {
        /// Every To/Cc domain.
        domains: Vec<String>,
        /// The user's own mail domain.
        own_domain: Option<String>,
    },
    Chat {
        /// The stored `memberVerdict`; null or absent when unknown.
        verdict: Option<Value>,
    },
    Channel {
        team_tenant: Option<String>,
        membership_type: Option<String>,
        member_of_only: bool,
    },
}

/// Whether every recipient is inside `org`. `None` org means the organisation read is still
/// pending: never internal.
pub(crate) fn is_internal(org: Option<&Org>, r: &Recipients) -> Verdict {
    let Some(org) = org else {
        return Verdict::OrgUnknown;
    };
    // A personal account has no organisation to be inside of.
    let internal = !org.consumer
        && match r {
            Recipients::Mail {
                domains,
                own_domain,
            } => mail_internal(org, domains, own_domain.as_deref()),
            Recipients::Chat { verdict } => verdict.as_ref().is_some_and(|v| chat_internal(org, v)),
            Recipients::Channel {
                team_tenant,
                membership_type,
                member_of_only,
            } => {
                !member_of_only
                    && team_tenant
                        .as_deref()
                        .is_some_and(|t| same(t, &org.tenant_id))
                    && membership_type
                        .as_deref()
                        .is_some_and(|m| !m.eq_ignore_ascii_case("shared"))
            }
        };
    if internal {
        Verdict::Internal
    } else {
        Verdict::External
    }
}

fn same(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Every domain is a verified one; with none verified, the user's own domain stands in (the
/// caller has already ruled out a consumer account).
fn mail_internal(org: &Org, domains: &[String], own: Option<&str>) -> bool {
    if domains.is_empty() {
        return false;
    }
    if org.verified_domains.is_empty() {
        let Some(own) = own.filter(|o| !o.trim().is_empty()) else {
            return false;
        };
        return domains.iter().all(|d| same(d, own));
    }
    domains
        .iter()
        .all(|d| org.verified_domains.iter().any(|v| same(v, d)))
}

/// The stored summary of the chat's members: a read made after the change (`v` 1), at least one
/// member judged, every tenant ours, none without a tenant, and Graph's count (when given) met.
fn chat_internal(org: &Org, v: &Value) -> bool {
    if v["v"].as_u64() != Some(1) || v["missingTenant"].as_bool() != Some(false) {
        return false;
    }
    let Some(judged) = v["judged"].as_u64().filter(|j| *j > 0) else {
        return false;
    };
    if !v["graphCount"].is_null() && v["graphCount"].as_u64() != Some(judged) {
        return false;
    }
    v["tenants"].as_array().is_some_and(|t| {
        !t.is_empty()
            && t.iter()
                .all(|x| x.as_str().is_some_and(|x| same(x, &org.tenant_id)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const T: &str = "tenant-a";

    fn org(domains: &[&str], consumer: bool) -> Org {
        Org {
            tenant_id: T.into(),
            verified_domains: domains.iter().map(|d| d.to_string()).collect(),
            consumer,
        }
    }
    fn mail(domains: &[&str], own: Option<&str>) -> Recipients {
        Recipients::Mail {
            domains: domains.iter().map(|d| d.to_string()).collect(),
            own_domain: own.map(String::from),
        }
    }
    fn chat(v: Value) -> Recipients {
        Recipients::Chat { verdict: Some(v) }
    }
    fn verdict(tenants: &[&str], missing: bool, judged: u64, count: Value, v: u64) -> Value {
        json!({"tenants": tenants, "missingTenant": missing, "judged": judged,
               "graphCount": count, "at": 1, "v": v})
    }
    fn channel(tenant: Option<&str>, kind: Option<&str>, member_of_only: bool) -> Recipients {
        Recipients::Channel {
            team_tenant: tenant.map(String::from),
            membership_type: kind.map(String::from),
            member_of_only,
        }
    }

    #[test]
    fn is_internal_table() {
        use Verdict::*;
        let work = org(&["corp.com", "corp.onmicrosoft.com"], false);
        let bare = org(&[], false);
        let consumer = org(&[], true);
        let cases: Vec<(&str, Option<Org>, Recipients, Verdict)> = vec![
            ("org pending", None, mail(&["corp.com"], None), OrgUnknown),
            (
                "org pending chat",
                None,
                chat(verdict(&[T], false, 2, json!(2), 1)),
                OrgUnknown,
            ),
            (
                "mail verified",
                Some(work.clone()),
                mail(&["corp.com", "CORP.onmicrosoft.com"], None),
                Internal,
            ),
            (
                "mail unknown domain",
                Some(work.clone()),
                mail(&["corp.com", "other.com"], None),
                External,
            ),
            (
                "mail no domains",
                Some(work.clone()),
                mail(&[], None),
                External,
            ),
            (
                "mail verified beats own",
                Some(work.clone()),
                mail(&["own.com"], Some("own.com")),
                External,
            ),
            (
                "mail own domain fallback",
                Some(bare.clone()),
                mail(&["own.com"], Some("OWN.com")),
                Internal,
            ),
            (
                "mail own domain other",
                Some(bare.clone()),
                mail(&["own.com", "x.com"], Some("own.com")),
                External,
            ),
            (
                "mail fallback without own",
                Some(bare),
                mail(&["own.com"], None),
                External,
            ),
            (
                "consumer own domain",
                Some(consumer.clone()),
                mail(&["gmail.com"], Some("gmail.com")),
                External,
            ),
            (
                "consumer chat",
                Some(consumer),
                chat(verdict(&[T], false, 2, json!(2), 1)),
                External,
            ),
            (
                "chat all ours",
                Some(work.clone()),
                chat(verdict(&[T], false, 2, json!(2), 1)),
                Internal,
            ),
            (
                "chat count unknown",
                Some(work.clone()),
                chat(verdict(&[T], false, 2, Value::Null, 1)),
                Internal,
            ),
            (
                "chat foreign tenant",
                Some(work.clone()),
                chat(verdict(&[T, "other"], false, 2, json!(2), 1)),
                External,
            ),
            (
                "chat missing tenant",
                Some(work.clone()),
                chat(verdict(&[T], true, 2, json!(2), 1)),
                External,
            ),
            (
                "chat no tenants",
                Some(work.clone()),
                chat(verdict(&[], false, 2, json!(2), 1)),
                External,
            ),
            (
                "chat count mismatch",
                Some(work.clone()),
                chat(verdict(&[T], false, 2, json!(5), 1)),
                External,
            ),
            (
                "chat empty list",
                Some(work.clone()),
                chat(verdict(&[], false, 0, Value::Null, 1)),
                External,
            ),
            (
                "chat pre-change summary",
                Some(work.clone()),
                chat(verdict(&[T], false, 2, json!(2), 0)),
                External,
            ),
            (
                "chat future version",
                Some(work.clone()),
                chat(verdict(&[T], false, 2, json!(2), 2)),
                External,
            ),
            (
                "chat verdict null",
                Some(work.clone()),
                Recipients::Chat {
                    verdict: Some(Value::Null),
                },
                External,
            ),
            (
                "chat verdict absent",
                Some(work.clone()),
                Recipients::Chat { verdict: None },
                External,
            ),
            (
                "chat malformed",
                Some(work.clone()),
                chat(json!({"v": 1})),
                External,
            ),
            (
                "channel ours",
                Some(work.clone()),
                channel(Some(T), Some("standard"), false),
                Internal,
            ),
            (
                "channel private",
                Some(work.clone()),
                channel(Some(T), Some("private"), false),
                Internal,
            ),
            (
                "channel shared",
                Some(work.clone()),
                channel(Some(T), Some("shared"), false),
                External,
            ),
            (
                "channel foreign team",
                Some(work.clone()),
                channel(Some("other"), Some("standard"), false),
                External,
            ),
            (
                "channel no tenant",
                Some(work.clone()),
                channel(None, Some("standard"), false),
                External,
            ),
            (
                "channel memberOf only",
                Some(work.clone()),
                channel(Some(T), Some("standard"), true),
                External,
            ),
            (
                "channel no type",
                Some(work),
                channel(Some(T), None, false),
                External,
            ),
        ];
        for (name, org, r, want) in cases {
            assert_eq!(is_internal(org.as_ref(), &r), want, "{name}");
        }
    }

    #[test]
    fn account_switch_never_judges_with_previous_org() {
        // The caller passes the active connection's org (or None); a verdict stamped with
        // another tenant is external against it.
        let b = Org {
            tenant_id: "tenant-b".into(),
            verified_domains: vec![],
            consumer: false,
        };
        let r = chat(verdict(&[T], false, 2, json!(2), 1));
        assert_eq!(is_internal(Some(&b), &r), Verdict::External);
        assert_eq!(is_internal(None, &r), Verdict::OrgUnknown);
    }
}
