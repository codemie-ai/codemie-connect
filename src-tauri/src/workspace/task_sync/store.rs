//! The sync's bookkeeping rows (kind `task_sync`, workspace `personal`, no account): the queued
//! entries, the sent-record links, the provider's column choices and the sync periods. A view
//! never shows them and writing them never bumps the revision.
use crate::workspace::models::{Record, Result};
use crate::workspace::repository::Repository;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

/// The record kind of every bookkeeping row.
pub(crate) const KIND: &str = "task_sync";
const WORKSPACE: &str = "personal";

/// What an entry changes at the provider.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Fields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
}

/// A change waiting to be sent (`e:<plugin>:<id>`): `op` is update, complete or remove, `state`
/// pending or sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    /// The entry id: the tail of the row id, not in the body.
    #[serde(skip)]
    pub id: String,
    pub plugin: String,
    pub op: String,
    pub task_id: String,
    #[serde(default)]
    pub fields: Fields,
    pub state: String,
    pub at: i64,
}

/// What was sent for a record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Sent {
    pub text: String,
    #[serde(default)]
    pub due: Option<String>,
    pub status: String,
}

/// A local record sent to the provider (`l:<plugin>:<recordId>`): `state` is sent or confirmed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Link {
    pub plugin: String,
    pub record_id: String,
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    pub state: String,
    pub sent: Sent,
}

/// The column (todo, doing or waiting) a provider task sits in here (`c:<plugin>:<providerId>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Column {
    /// The provider's id: the tail of the row id, not in the body.
    #[serde(skip)]
    pub provider_id: String,
    pub plugin: String,
    pub status: String,
}

/// A span the provider list was the task list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Period {
    pub from: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<i64>,
}

/// A plugin's sync periods (`p:<plugin>`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Periods {
    pub plugin: String,
    pub periods: Vec<Period>,
}

fn row(id: String, body: Value) -> Record {
    Record {
        id,
        kind: KIND.into(),
        connection_id: None,
        workspace_id: Some(WORKSPACE.into()),
        source: "local".into(),
        revision: String::new(),
        updated_at: 0,
        data: body,
    }
}

fn body<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or_else(|_| json!({}))
}

pub(crate) fn entry_row(e: &Entry) -> Record {
    row(format!("e:{}:{}", e.plugin, e.id), body(e))
}

pub(crate) fn link_row(l: &Link) -> Record {
    row(format!("l:{}:{}", l.plugin, l.record_id), body(l))
}

pub(crate) fn column_row(c: &Column) -> Record {
    row(format!("c:{}:{}", c.plugin, c.provider_id), body(c))
}

pub(crate) fn periods_row(p: &Periods) -> Record {
    row(format!("p:{}", p.plugin), body(p))
}

/// The rows whose id starts with `head` (`e:<plugin>:`), each with its id tail.
fn rows_of<T: DeserializeOwned>(r: &Repository, head: &str) -> Result<Vec<(String, T)>> {
    Ok(r.records_of_kind(KIND)?
        .into_iter()
        .filter(|x| x.workspace_id.as_deref() == Some(WORKSPACE))
        .filter_map(|x| {
            let tail = x.id.strip_prefix(head)?.to_string();
            let v: T = serde_json::from_value(x.data).ok()?;
            Some((tail, v))
        })
        .collect())
}

/// The plugin's queued entries, oldest first.
pub(crate) fn entries(r: &Repository, plugin: &str) -> Result<Vec<Entry>> {
    let mut v: Vec<Entry> = rows_of::<Entry>(r, &format!("e:{plugin}:"))?
        .into_iter()
        .map(|(id, mut e)| {
            e.id = id;
            e
        })
        .collect();
    v.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    Ok(v)
}

/// Every plugin's queued entries: the ones of another identity are held, and still waiting.
pub(crate) fn all_entries(r: &Repository) -> Result<Vec<Entry>> {
    Ok(rows_of::<Entry>(r, "e:")?
        .into_iter()
        .map(|(tail, mut e)| {
            e.id = tail
                .strip_prefix(&format!("{}:", e.plugin))
                .unwrap_or(&tail)
                .to_string();
            e
        })
        .collect())
}

pub(crate) fn links(r: &Repository, plugin: &str) -> Result<Vec<Link>> {
    Ok(rows_of::<Link>(r, &format!("l:{plugin}:"))?
        .into_iter()
        .map(|(_, l)| l)
        .collect())
}

pub(crate) fn columns(r: &Repository, plugin: &str) -> Result<Vec<Column>> {
    Ok(rows_of::<Column>(r, &format!("c:{plugin}:"))?
        .into_iter()
        .map(|(id, mut c)| {
            c.provider_id = id;
            c
        })
        .collect())
}

/// Every plugin's sync periods.
pub(crate) fn all_periods(r: &Repository) -> Result<Vec<Periods>> {
    Ok(rows_of::<Periods>(r, "p:")?
        .into_iter()
        .map(|(_, p)| p)
        .collect())
}

pub(crate) fn periods(r: &Repository, plugin: &str) -> Result<Option<Periods>> {
    Ok(rows_of::<Periods>(r, &format!("p:{plugin}"))?
        .into_iter()
        .find(|(tail, _)| tail.is_empty())
        .map(|(_, p)| p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::repository::Repository;

    fn entry(id: &str, at: i64) -> Entry {
        Entry {
            id: id.into(),
            plugin: "todoist".into(),
            op: "update".into(),
            task_id: "t1".into(),
            fields: Fields {
                text: Some("Buy milk".into()),
                due: None,
            },
            state: "pending".into(),
            at,
        }
    }

    #[test]
    fn bookkeeping_is_unversioned_and_hidden() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        let before = r.snapshot().unwrap().revision;
        let link = Link {
            record_id: "rec1".into(),
            plugin: "todoist".into(),
            request_id: "req1".into(),
            provider_id: Some("p1".into()),
            state: "sent".into(),
            sent: Sent {
                text: "Buy milk".into(),
                due: None,
                status: "todo".into(),
            },
        };
        r.put_bookkeeping(
            &[
                entry_row(&entry("b", 2)),
                entry_row(&entry("a", 1)),
                link_row(&link),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(r.revision().unwrap(), before);
        assert!(r.snapshot().unwrap().records.iter().all(|x| x.kind != KIND));
        assert_eq!(
            entries(&r, "todoist").unwrap(),
            [entry("a", 1), entry("b", 2)]
        );
        assert_eq!(links(&r, "todoist").unwrap(), std::slice::from_ref(&link));
        assert!(entries(&r, "other").unwrap().is_empty());
        drop(r);
        let mut r = Repository::open(&path).unwrap();
        assert_eq!(entries(&r, "todoist").unwrap().len(), 2);
        assert_eq!(links(&r, "todoist").unwrap(), [link]);
        r.put_bookkeeping(&[], &[(KIND, "e:todoist:a")]).unwrap();
        assert_eq!(entries(&r, "todoist").unwrap(), [entry("b", 2)]);
    }

    #[test]
    fn columns_and_periods_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let col = Column {
            provider_id: "p9".into(),
            plugin: "todoist".into(),
            status: "doing".into(),
        };
        let per = Periods {
            plugin: "todoist".into(),
            periods: vec![Period {
                from: 10,
                to: Some(20),
            }],
        };
        r.put_bookkeeping(&[column_row(&col), periods_row(&per)], &[])
            .unwrap();
        assert_eq!(columns(&r, "todoist").unwrap(), [col]);
        assert_eq!(periods(&r, "todoist").unwrap(), Some(per));
        assert_eq!(periods(&r, "other").unwrap(), None);
    }
}
