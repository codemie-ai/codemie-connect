//! Known people (spec `2026-12-15-workflow-editor-ai` task 3): everyone the signed-in account
//! has written to or met, for the AI builder's person-grounding (`automation_describe`) and the
//! mention picker. Reuses `plugins/services/echo_read.rs`'s approach of reading a record's
//! `from`/`fromAddress` and `organizer`/`attendees` fields, without touching its code or its
//! observable output (see `echo_read::people`, around line 184).
use crate::workspace::{
    graph,
    models::*,
    repository::{record_selected, source_available, source_permitted},
    Core,
};
use std::collections::HashMap;

const PERSONAL: &str = "personal";
/// People the editor is sent (`automation_describe`'s `people`); grounding sees them all.
pub(super) const MAX_KNOWN_PEOPLE: usize = 200;

/// One person the account has mail or calendar history with. `outbound`: the user wrote to or
/// met them, as opposed to someone who has only ever written in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPerson {
    pub name: String,
    pub address: String,
    pub outbound: bool,
}

impl Core {
    /// Every person of the personal workspace's selected, permitted and available messages and
    /// events: a sent message's `to`/`cc`, an inbound message's `from`, and an event's
    /// `organizer`/`attendees` (always outbound: the user met them). Deduped by lower-cased
    /// address — entries with no address are skipped, since the builder matches by address —
    /// keeping the first non-empty name seen; outbound is true once any occurrence of that
    /// address is a sent message's recipient, an organizer or an attendee. The signed-in
    /// account's own addresses (`graph::my_addresses`) are left out. No connection bound to the
    /// workspace, or one whose row is gone, gives an empty list, never an error. Ordered
    /// outbound first, then by name (case-insensitive) and then address; uncapped, so grounding
    /// sees everyone (the editor gets the first [`MAX_KNOWN_PEOPLE`]).
    pub fn known_people(&self) -> Result<Vec<KnownPerson>> {
        let Some((c, messages, events)) = self.known_records()? else {
            return Ok(Vec::new());
        };
        Ok(collect_known_people(
            &messages,
            &events,
            &graph::my_addresses(&c),
        ))
    }

    /// Teams senders seen in the personal workspace's cached chat and channel messages, for the
    /// Track step's our-side picker: deduped by sender id, from the same records
    /// [`Self::known_people`] reads (no new permission, no directory lookup).
    pub fn teams_people(&self) -> Result<Vec<TeamsPerson>> {
        let Some((_, messages, _)) = self.known_records()? else {
            return Ok(Vec::new());
        };
        Ok(collect_teams_people(&messages))
    }

    /// [`Self::known_people`] and [`Self::teams_people`] from one read.
    pub(super) fn known_and_teams_people(&self) -> Result<(Vec<KnownPerson>, Vec<TeamsPerson>)> {
        let Some((c, messages, events)) = self.known_records()? else {
            return Ok(Default::default());
        };
        let mail = collect_known_people(&messages, &events, &graph::my_addresses(&c));
        Ok((mail, collect_teams_people(&messages)))
    }

    /// The connection with the personal workspace's selected, permitted, available messages
    /// and events; `None` when no connection is bound or its row needs a login.
    fn known_records(&self) -> Result<Option<KnownRecords>> {
        let r = self.repo()?;
        let w = r.workspace(PERSONAL)?;
        let Some(cid) = w.connection_id.clone() else {
            return Ok(None);
        };
        let c = match r.connection(&cid) {
            Ok(c) => c,
            Err(e) if e.code == "needs_login" => return Ok(None),
            Err(e) => return Err(e),
        };
        let keep = |rec: &Record| -> bool {
            rec.data["deleted"] != true
                && record_selected(rec, &w)
                && source_permitted(rec, &c)
                && source_available(rec)
        };
        let messages: Vec<Record> = r
            .provider_records(&c.id, "message")?
            .into_iter()
            .filter(keep)
            .collect();
        let events: Vec<Record> = r
            .provider_records(&c.id, "event")?
            .into_iter()
            .filter(keep)
            .collect();
        Ok(Some((c, messages, events)))
    }
}

/// The connection with its permitted messages and events.
type KnownRecords = (Connection, Vec<Record>, Vec<Record>);

/// One Teams sender the account has seen, matched later by `user_id` only.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct TeamsPerson {
    pub name: String,
    #[serde(rename = "userId")]
    pub user_id: String,
}

/// Teams chat and channel senders (not me), deduped by id keeping the first non-empty name,
/// ordered by name (case-insensitive) then id. A sender with no name shows its id.
pub(super) fn collect_teams_people<'a>(
    messages: impl IntoIterator<Item = &'a Record>,
) -> Vec<TeamsPerson> {
    let mut by_id: HashMap<String, Option<String>> = HashMap::new();
    for m in messages {
        if m.data["channel"] != "chat" || m.data["isMine"] == true {
            continue;
        }
        let Some(id) = m.data["fromId"].as_str().map(str::trim) else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let name = m.data["from"].as_str().unwrap_or("").trim();
        let entry = by_id.entry(id.to_string()).or_insert(None);
        if entry.is_none() && !name.is_empty() {
            *entry = Some(name.to_string());
        }
    }
    let mut people: Vec<TeamsPerson> = by_id
        .into_iter()
        .map(|(user_id, name)| TeamsPerson {
            name: name.unwrap_or_else(|| user_id.clone()),
            user_id,
        })
        .collect();
    people.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.user_id.cmp(&b.user_id))
    });
    people
}

/// Builds the deduped, ordered list from already-filtered message and event records.
fn collect_known_people(
    messages: &[Record],
    events: &[Record],
    own_addresses: &[String],
) -> Vec<KnownPerson> {
    let mut by_address: HashMap<String, (Option<String>, bool)> = HashMap::new();
    let mut add = |name: &str, address: &str, outbound: bool| {
        let address = address.trim().to_lowercase();
        if address.is_empty() || own_addresses.contains(&address) {
            return;
        }
        let name = name.trim();
        let entry = by_address.entry(address).or_insert((None, false));
        entry.1 = entry.1 || outbound;
        if entry.0.is_none() && !name.is_empty() {
            entry.0 = Some(name.to_string());
        }
    };

    for m in messages {
        if m.data["isMine"] == true {
            for item in m.data["to"]
                .as_array()
                .into_iter()
                .flatten()
                .chain(m.data["cc"].as_array().into_iter().flatten())
            {
                add(
                    item["emailAddress"]["name"].as_str().unwrap_or(""),
                    item["emailAddress"]["address"].as_str().unwrap_or(""),
                    true,
                );
            }
        } else {
            add(
                m.data["from"].as_str().unwrap_or(""),
                m.data["fromAddress"].as_str().unwrap_or(""),
                false,
            );
        }
    }
    for e in events {
        add(
            e.data["organizer"]["name"].as_str().unwrap_or(""),
            e.data["organizer"]["address"].as_str().unwrap_or(""),
            true,
        );
        for a in e.data["attendees"].as_array().into_iter().flatten() {
            add(
                a["name"].as_str().unwrap_or(""),
                a["address"].as_str().unwrap_or(""),
                true,
            );
        }
    }

    let mut people: Vec<KnownPerson> = by_address
        .into_iter()
        .map(|(address, (name, outbound))| KnownPerson {
            name: name.unwrap_or_else(|| address.clone()),
            address,
            outbound,
        })
        .collect();
    people.sort_by(|a, b| {
        b.outbound
            .cmp(&a.outbound)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.address.cmp(&b.address))
    });
    people
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::ai::tests::ready;
    use crate::workspace::test_core;
    use serde_json::{json, Value};
    use std::sync::Arc;

    const ACCT: &str = "acct";

    /// A connected account (`me@example.test`) with mail and calendar permitted, bound to
    /// `personal` with `mail: true`, only `cal-1` of its calendars, and `channel-1` selected
    /// among its channels (selected, but the connection never enables `channels`: it is
    /// unpermitted, not unselected).
    fn seed(core: &Core) {
        let mut r = core.repo().unwrap();
        r.save_connection(&Connection {
            id: ACCT.into(),
            account_key: ACCT.into(),
            display_name: "Me Myself".into(),
            email: "me@example.test".into(),
            user_id: "me-1".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Calendars.Read".into()],
            enabled: vec!["mail".into(), "calendar".into()],
            status: "connected".into(),
            ..Default::default()
        })
        .unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some(ACCT.into());
        w.sources = json!({"mail": true, "calendars": ["cal-1"], "channels": ["channel-1"]});
        r.save_workspace(&w).unwrap();
    }

    fn put(core: &Core, record: Record) {
        core.repo().unwrap().put_record(&record).unwrap();
    }

    fn mail(id: &str, source: &str, data: Value) -> Record {
        Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some(ACCT.into()),
            workspace_id: None,
            source: source.into(),
            revision: "v1".into(),
            updated_at: 100,
            data,
        }
    }

    fn event(id: &str, source: &str, data: Value) -> Record {
        Record {
            id: id.into(),
            kind: "event".into(),
            connection_id: Some(ACCT.into()),
            workspace_id: None,
            source: source.into(),
            revision: "v1".into(),
            updated_at: 100,
            data,
        }
    }

    #[test]
    fn known_people_skip_deleted_unselected_and_unpermitted_records() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        seed(&core);

        // Inbound mail: `from`/`fromAddress`, not mine -> outbound false.
        put(
            &core,
            mail(
                "m-in",
                "mail:inbox",
                json!({"isMine": false, "from": "Alice", "fromAddress": "alice@example.test"}),
            ),
        );
        // Sent mail: `to`/`cc` recipients -> outbound true.
        put(
            &core,
            mail(
                "m-out",
                "mail:inbox",
                json!({
                    "isMine": true,
                    "to": [{"emailAddress": {"name": "Bob", "address": "bob@example.test"}}],
                    "cc": [{"emailAddress": {"name": "Carol", "address": "carol@example.test"}}],
                }),
            ),
        );
        // Deleted: excluded even though otherwise selected and permitted.
        put(
            &core,
            mail(
                "m-deleted",
                "mail:inbox",
                json!({"isMine": false, "from": "Zed", "fromAddress": "zed@example.test", "deleted": true}),
            ),
        );
        // Unpermitted: selected (channel-1 is in sources.channels) but the connection never
        // enabled "channels".
        put(
            &core,
            mail(
                "m-unpermitted",
                "channel:channel-1",
                json!({"isMine": false, "from": "Henry", "fromAddress": "henry@example.test"}),
            ),
        );
        // Event: organizer and attendees -> outbound true; the own address among the attendees
        // is excluded.
        put(
            &core,
            event(
                "e-ok",
                "calendar:cal-1",
                json!({
                    "organizer": {"name": "Dave", "address": "dave@example.test"},
                    "attendees": [
                        {"name": "Eve", "address": "eve@example.test"},
                        {"name": "Me Myself", "address": "me@example.test"},
                    ],
                }),
            ),
        );
        // Unselected: cal-2 is not among the workspace's selected calendars.
        put(
            &core,
            event(
                "e-unselected",
                "calendar:cal-2",
                json!({"organizer": {"name": "Frank", "address": "frank@example.test"}}),
            ),
        );
        // Unavailable: selected and permitted, but marked unavailable.
        put(
            &core,
            event(
                "e-unavailable",
                "calendar:cal-1",
                json!({
                    "unavailable": true,
                    "organizer": {"name": "Gina", "address": "gina@example.test"},
                }),
            ),
        );

        let people = core.known_people().unwrap();
        assert_eq!(
            people,
            vec![
                KnownPerson {
                    name: "Bob".into(),
                    address: "bob@example.test".into(),
                    outbound: true
                },
                KnownPerson {
                    name: "Carol".into(),
                    address: "carol@example.test".into(),
                    outbound: true
                },
                KnownPerson {
                    name: "Dave".into(),
                    address: "dave@example.test".into(),
                    outbound: true
                },
                KnownPerson {
                    name: "Eve".into(),
                    address: "eve@example.test".into(),
                    outbound: true
                },
                KnownPerson {
                    name: "Alice".into(),
                    address: "alice@example.test".into(),
                    outbound: false
                },
            ]
        );
    }

    #[test]
    fn a_connection_id_without_its_row_gives_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        let mut r = core.repo().unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some("gone".into());
        r.save_workspace(&w).unwrap();
        drop(r);
        assert_eq!(core.known_people().unwrap(), Vec::new());
    }

    #[test]
    fn known_people_keeps_everyone_outbound_first_then_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        seed(&core);

        let attendees: Vec<Value> = (0..205)
            .map(|i| {
                json!({"name": format!("Person{i:03}"), "address": format!("p{i:03}@example.test")})
            })
            .collect();
        put(
            &core,
            event("e-many", "calendar:cal-1", json!({"attendees": attendees})),
        );

        let people = core.known_people().unwrap();
        assert_eq!(
            people.len(),
            205,
            "grounding sees everyone; only the editor's list is capped"
        );
        assert!(people.iter().all(|p| p.outbound));
        assert_eq!(people[0].name, "Person000");
        assert_eq!(people[204].name, "Person204");
    }

    #[test]
    fn no_connection_gives_an_empty_list() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        assert_eq!(core.known_people().unwrap(), Vec::new());
    }
}
