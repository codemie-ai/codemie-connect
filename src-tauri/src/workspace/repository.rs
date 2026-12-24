//! Connect-owned additive SQLite repository. No CLI or Echo configuration is migrated here.
use super::models::*;
use rusqlite::{params, Connection as Sqlite, OptionalExtension, Transaction};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use std::path::Path;

pub struct Repository {
    db: Sqlite,
}
pub struct CalendarRound<'a> {
    pub window: (i64, i64),
    pub full: bool,
    pub cursor_key: &'a str,
    pub cursor: Option<&'a str>,
}
fn encode<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v)
        .map_err(|_| WorkspaceError::new("storage", "Cannot encode workspace data."))
}
fn decode<T: DeserializeOwned>(s: String) -> Result<T> {
    serde_json::from_str(&s).map_err(|_| {
        WorkspaceError::new(
            "storage",
            "Workspace data needs recovery. The database has been retained.",
        )
    })
}

/// `ai_run` records older than this are removed when the repository opens.
const AI_RUN_RETENTION_DAYS: i64 = 400;
/// The automation run log keeps 90 days and at most 200 runs per automation (DESIGN 6.6).
const AUTOMATION_RUN_RETENTION_DAYS: i64 = 90;
const AUTOMATION_RUNS_KEPT: i64 = 200;
/// The database `user_version` this build writes; a newer one is refused, never downgraded.
pub const SCHEMA_VERSION: i64 = 1;
/// The change log keeps the last this many revisions…
pub const CHANGES_KEEP_REVISIONS: i64 = 100_000;
/// …or the last this many seconds, whichever keeps more.
pub const CHANGES_KEEP_SECS: i64 = 86_400;

/// A record's key: what the window keys a snapshot's records by.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RecordKey {
    pub kind: String,
    pub id: String,
    pub connection_id: String,
    pub workspace_id: String,
}

/// What decides which records and jobs a view sees ([`Repository::snapshot_scope`]).
pub struct SnapshotScope {
    pub settings: Settings,
    pub workspaces: Vec<Workspace>,
    pub active: Workspace,
    pub connection: Option<Connection>,
    pub visible: Option<Connection>,
}

/// Whether a job shows in a view of workspace `wid` and account `cid`.
pub fn job_shown(j: &Job, wid: &str, cid: &str) -> bool {
    (j.workspace_id.is_none() || j.workspace_id.as_deref() == Some(wid))
        && (j.connection_id.is_none() || j.connection_id.as_deref() == Some(cid))
}

/// sha256 of what decides visibility: the active workspace, its account and sources, and the
/// account shown with what it may read (and its address: the Inbox projection reads it).
pub fn scope_hash_of(scope: &SnapshotScope) -> String {
    use sha2::{Digest, Sha256};
    let account = scope.visible.as_ref().map(|c| {
        json!({"id": c.id, "status": c.status, "scopes": c.scopes, "enabled": c.enabled,
            "generation": c.generation, "policyRevision": c.policy_revision,
            "sourceRevision": c.source_revision, "email": c.email})
    });
    let mut key = json!({"workspace": scope.active.id, "workspaceAccount": scope.active.connection_id,
        "sources": scope.active.sources, "account": account});
    // The tracked deadlines read the zone and the working hours; only a non-default value joins
    // the key, so the hashes of a workspace that never set them stay as they were.
    let (zone, hours) = (&scope.settings.time_zone, &scope.settings.working_hours);
    if zone != "UTC" || *hours != Default::default() {
        key["zone"] = json!(zone);
        key["hours"] = json!(hours);
    }
    // Whether tracked rows show at all.
    if scope.settings.workflows {
        key["workflows"] = json!(true);
    }
    format!("{:x}", Sha256::digest(key.to_string().as_bytes()))
}

/// One line of the change log (`changes`): a record or job written or deleted on top of
/// `revision` (meta's revision before the write's bump). A job has no kind or scope. A message's
/// `conversation` is kept, so one deleted still names the conversation to show again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    pub revision: i64,
    pub tbl: String,
    pub kind: String,
    pub id: String,
    pub connection_id: String,
    pub workspace_id: String,
    pub deleted: bool,
    pub conversation: Option<String>,
}

/// The change log and its triggers: every write to `records` and `jobs` leaves a row, however
/// it is made. Added beside the schema (no version bump: an older Connect still opens the data
/// folder; its writes are logged by the triggers too).
const CHANGE_LOG: &str = "
    CREATE TABLE IF NOT EXISTS changes (seq INTEGER PRIMARY KEY AUTOINCREMENT, revision INTEGER NOT NULL, tbl TEXT NOT NULL, kind TEXT NOT NULL, id TEXT NOT NULL, connection_id TEXT NOT NULL, workspace_id TEXT NOT NULL, deleted INTEGER NOT NULL, at INTEGER NOT NULL, conversation TEXT);
    CREATE INDEX IF NOT EXISTS changes_revision ON changes(revision);
    CREATE TABLE IF NOT EXISTS changes_meta (id INTEGER PRIMARY KEY CHECK(id=1), changes_from INTEGER NOT NULL);
    CREATE INDEX IF NOT EXISTS message_conversation ON records(COALESCE(json_extract(body,'$.conversationId'),'')) WHERE kind='message';
    CREATE TRIGGER IF NOT EXISTS records_logged_insert AFTER INSERT ON records BEGIN
      INSERT INTO changes(revision,tbl,kind,id,connection_id,workspace_id,deleted,at,conversation) VALUES((SELECT revision FROM meta WHERE id=1),'record',NEW.kind,NEW.id,NEW.connection_id,NEW.workspace_id,0,CAST(strftime('%s','now') AS INTEGER),json_extract(NEW.body,'$.conversationId')); END;
    CREATE TRIGGER IF NOT EXISTS records_logged_update AFTER UPDATE ON records BEGIN
      INSERT INTO changes(revision,tbl,kind,id,connection_id,workspace_id,deleted,at,conversation) VALUES((SELECT revision FROM meta WHERE id=1),'record',NEW.kind,NEW.id,NEW.connection_id,NEW.workspace_id,0,CAST(strftime('%s','now') AS INTEGER),json_extract(NEW.body,'$.conversationId')); END;
    CREATE TRIGGER IF NOT EXISTS records_logged_delete AFTER DELETE ON records BEGIN
      INSERT INTO changes(revision,tbl,kind,id,connection_id,workspace_id,deleted,at,conversation) VALUES((SELECT revision FROM meta WHERE id=1),'record',OLD.kind,OLD.id,OLD.connection_id,OLD.workspace_id,1,CAST(strftime('%s','now') AS INTEGER),json_extract(OLD.body,'$.conversationId')); END;
    CREATE TRIGGER IF NOT EXISTS jobs_logged_insert AFTER INSERT ON jobs BEGIN
      INSERT INTO changes(revision,tbl,kind,id,connection_id,workspace_id,deleted,at) VALUES((SELECT revision FROM meta WHERE id=1),'job','',NEW.id,'','',0,CAST(strftime('%s','now') AS INTEGER)); END;
    CREATE TRIGGER IF NOT EXISTS jobs_logged_update AFTER UPDATE ON jobs BEGIN
      INSERT INTO changes(revision,tbl,kind,id,connection_id,workspace_id,deleted,at) VALUES((SELECT revision FROM meta WHERE id=1),'job','',NEW.id,'','',0,CAST(strftime('%s','now') AS INTEGER)); END;
    CREATE TRIGGER IF NOT EXISTS jobs_logged_delete AFTER DELETE ON jobs BEGIN
      INSERT INTO changes(revision,tbl,kind,id,connection_id,workspace_id,deleted,at) VALUES((SELECT revision FROM meta WHERE id=1),'job','',OLD.id,'','',1,CAST(strftime('%s','now') AS INTEGER)); END;
";

impl Repository {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Sqlite::open(path)?)
    }
    /// Opens a database that must already exist: a missing file reads as
    /// `storage_unavailable` instead of becoming an empty workspace.
    pub fn open_existing(path: &Path) -> Result<Self> {
        let flags =
            rusqlite::OpenFlags::default().difference(rusqlite::OpenFlags::SQLITE_OPEN_CREATE);
        Self::init(Sqlite::open_with_flags(path, flags)?)
    }
    fn init(db: Sqlite) -> Result<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
        )?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(WorkspaceError::new("newer_schema", "This workspace was opened by a newer Connect version. Open that version to recover it."));
        }
        db.execute_batch(&format!("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS meta (id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL, settings TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS workspaces (id TEXT PRIMARY KEY, body TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS connections (id TEXT PRIMARY KEY, body TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS records (id TEXT NOT NULL, kind TEXT NOT NULL, connection_id TEXT NOT NULL DEFAULT '', workspace_id TEXT NOT NULL DEFAULT '', source TEXT NOT NULL, revision TEXT NOT NULL, updated_at INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY(id,kind,connection_id,workspace_id));
            CREATE INDEX IF NOT EXISTS record_scope ON records(workspace_id,connection_id,kind);
            CREATE TABLE IF NOT EXISTS jobs (id TEXT PRIMARY KEY, execution_key TEXT NOT NULL UNIQUE, state TEXT NOT NULL, due_at INTEGER NOT NULL, lease_until INTEGER, body TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS jobs_due ON jobs(state,due_at);
            CREATE TABLE IF NOT EXISTS operations (id TEXT PRIMARY KEY, created_at INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS reservations (id TEXT PRIMARY KEY, request_hash TEXT NOT NULL, result TEXT);
            CREATE TABLE IF NOT EXISTS reservation_scopes (id TEXT PRIMARY KEY, connection_id TEXT NOT NULL, scope TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS cursors (connection_id TEXT NOT NULL, resource TEXT NOT NULL, cursor TEXT NOT NULL, PRIMARY KEY(connection_id,resource));
            {CHANGE_LOG}
            PRAGMA user_version={SCHEMA_VERSION}; COMMIT;"))?;
        // The revision the change log is complete from (`changes_since`), in a table of its own:
        // every older build inserts three values into `meta` in its init, so `meta` keeps three
        // columns. A folder an earlier build of the change log gave `meta.changes_from` is mended
        // first, keeping the later of the two.
        let in_meta: i64 = db.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('meta') WHERE name='changes_from'",
            [],
            |r| r.get(0),
        )?;
        if in_meta > 0 {
            db.execute_batch("INSERT INTO changes_meta SELECT 1, COALESCE(changes_from, revision) FROM meta WHERE id=1 ON CONFLICT(id) DO UPDATE SET changes_from=MAX(changes_meta.changes_from, excluded.changes_from); ALTER TABLE meta DROP COLUMN changes_from;")?;
        }
        db.execute(
            "INSERT OR IGNORE INTO meta VALUES(1,0,?1)",
            [encode(&Settings::default())?],
        )?;
        db.execute(
            "INSERT OR IGNORE INTO changes_meta SELECT 1, revision FROM meta WHERE id=1",
            [],
        )?;
        let personal = Workspace {
            id: "personal".into(),
            name: "Personal".into(),
            color: "#2297f6".into(),
            archived: false,
            is_default: true,
            connection_id: None,
            revision: 0,
            access_revision: 0,
            profile_revision: 0,
            sources: json!({"calendars":[],"mail":false,"chats":[]}),
            layout: vec![
                "brief".into(),
                "focus".into(),
                "calendar".into(),
                "inbox".into(),
                "commitments".into(),
                "automations".into(),
            ],
            widget_widths: json!({}),
            today: json!({}),
        };
        db.execute(
            "INSERT OR IGNORE INTO workspaces VALUES('personal',?1)",
            [encode(&personal)?],
        )?;
        // Core holds the exclusive owner.lock before opening this repository. No old executor can survive here.
        db.execute("UPDATE jobs SET state='failed',lease_until=NULL,body=json_set(body,'$.state','failed','$.leaseUntil',NULL,'$.result','Interrupted OS/network submission; check Activity before creating a new occurrence') WHERE state='running' AND json_extract(body,'$.kind') IN ('notification','reminder','send','twin_reply')",[])?;
        // A workflow run that began posting may have posted: it is never run again on its own.
        db.execute("UPDATE jobs SET state='failed',lease_until=NULL,body=json_set(body,'$.state','failed','$.leaseUntil',NULL,'$.result','Interrupted while posting; the post may already be out. Check the conversation before running it again.') WHERE state='running' AND json_extract(body,'$.kind')='automation_run' AND json_extract(body,'$.payload.dispatchStartedAt') IS NOT NULL",[])?;
        db.execute("UPDATE jobs SET state='queued',lease_until=NULL,body=json_set(body,'$.state','queued','$.leaseUntil',NULL,'$.result','Recovered after app restart') WHERE state='running'",[])?;
        db.execute("UPDATE records SET body=json_set(body,'$.state','unknown_outcome','$.message','Interrupted during dispatch. Check the provider before creating another action.') WHERE kind='action' AND json_extract(body,'$.state')='dispatching'",[])?;
        // An approved Twin reply that was going out when Connect stopped: some lines may be out.
        db.execute("UPDATE records SET body=json_set(body,'$.status','unknown_outcome','$.outcomeNote','Connect stopped while this reply was being sent, so some of it may already be out. Check the thread before sending again.') WHERE kind='twin_approval' AND json_extract(body,'$.status')='dispatching'",[])?;
        // Milestone 2 removed the per-workspace AI pin (`aiProfile`, only ever `claude-api`).
        // Drop it and cancel drafts that were queued for it; no other data is touched.
        db.execute("UPDATE workspaces SET body=json_remove(body,'$.aiProfile') WHERE json_type(body,'$.aiProfile') IS NOT NULL",[])?;
        db.execute("UPDATE jobs SET state='cancelled',lease_until=NULL,body=json_set(body,'$.state','cancelled','$.leaseUntil',NULL,'$.result','AI drafts moved to Claude settings; request the draft again') WHERE state IN ('queued','blocked','running') AND json_extract(body,'$.kind')='ai_draft' AND json_extract(body,'$.payload.profile')='claude-api'",[])?;
        // The AI usage ledger keeps 400 days, enough for a year-on-year month.
        db.execute(
            "DELETE FROM records WHERE kind='ai_run' AND updated_at<?1",
            [now() - AI_RUN_RETENTION_DAYS * 86400],
        )?;
        // Milestone 2 replaced the deterministic morning brief with the Morning brief automation:
        // its jobs, its schedules and the brief it wrote go.
        db.execute(
            "DELETE FROM jobs WHERE json_extract(body,'$.kind')='brief'",
            [],
        )?;
        db.execute(
            "DELETE FROM records WHERE kind='schedule' AND json_extract(body,'$.kind')='brief'",
            [],
        )?;
        db.execute("DELETE FROM records WHERE kind='brief'", [])?;
        db.execute(
            "DELETE FROM records WHERE kind='automation_run' AND updated_at<?1",
            [now() - AUTOMATION_RUN_RETENTION_DAYS * 86400],
        )?;
        prune_automation_runs(&db, None)?;
        super::message_text::prune_orphans(&db)?;
        let mut repo = Self { db };
        let _ = repo.prune_changes(CHANGES_KEEP_REVISIONS, CHANGES_KEEP_SECS, now());
        // Earlier builds required manual binding and source picking. Best effort: never blocks opening.
        let _ = repo.bind_default_to_active();
        // Earlier builds kept every Teams message in the window; keep each chat's newest tail.
        let _ = repo.prune_chat_messages(None, super::graph::CHAT_KEEP_MESSAGES);
        let _ = repo.prune_channel_messages(None, super::graph::CHANNEL_KEEP_MESSAGES);
        Ok(repo)
    }
    /// Closes the database file before a restart (best effort). Later calls fail.
    pub fn close(&mut self) {
        if let Ok(memory) = Sqlite::open_in_memory() {
            let _ = self.db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
            let _ = std::mem::replace(&mut self.db, memory).close();
        }
    }
    /// Test failpoint: from now on every write fails the way it does when the data folder's
    /// disk goes away or turns read-only (`SQLITE_READONLY`). Reads still work.
    #[cfg(test)]
    pub fn fail_writes(&self) {
        self.db.execute_batch("PRAGMA query_only=1").unwrap();
    }
    /// Test failpoint: runs `sql` (a temporary trigger that refuses one write, say).
    #[cfg(test)]
    pub fn execute_for_tests(&self, sql: &str) {
        self.db.execute_batch(sql).unwrap();
    }
    /// Upgrade on open: earlier builds required manual binding and per-workspace source picking,
    /// which no longer has any UI. Every workspace on the active connected account switches to
    /// automatic sources. Idempotent afterwards.
    pub fn bind_default_to_active(&mut self) -> Result<bool> {
        let Some(cid) = self.settings()?.active_connection else {
            return Ok(false);
        };
        if !self.connection(&cid).is_ok_and(|c| c.status == "connected") {
            return Ok(false);
        }
        Ok(self.auto_bind(&cid)? > 0)
    }
    /// The default workspace always follows the signed-in account; other live workspaces that are
    /// unbound or already on this account are bound too. All of them use automatic sources.
    /// Workspaces explicitly bound to another account keep that binding.
    pub fn auto_bind(&mut self, cid: &str) -> Result<usize> {
        let mut changed = 0;
        for mut w in self.workspaces()? {
            let same = w.connection_id.as_deref() == Some(cid);
            if same && sources_all(&w.sources) {
                continue;
            }
            let default = w.is_default || w.id == "personal";
            if !default && (w.archived || !(w.connection_id.is_none() || same)) {
                continue;
            }
            w.connection_id = Some(cid.into());
            w.sources = json!({"all":true});
            w.revision += 1;
            self.save_workspace(&w)?;
            changed += 1;
        }
        Ok(changed)
    }
    /// Keeps the newest `keep` messages of one Teams chat (or every chat when `source` is None).
    /// Messages a person acted on (decision, draft, commitment or prepared action) are kept, and
    /// so is the latest message (`lastSourceId`) of each open tracked item.
    pub fn prune_chat_messages(&mut self, source: Option<&str>, keep: i64) -> Result<usize> {
        self.prune_messages("chat:%", source, keep)
    }
    /// The same for one watched Teams channel (or every channel when `source` is None).
    pub fn prune_channel_messages(&mut self, source: Option<&str>, keep: i64) -> Result<usize> {
        self.prune_messages("channel:%", source, keep)
    }
    fn prune_messages(&mut self, like: &str, source: Option<&str>, keep: i64) -> Result<usize> {
        let removed = self.db.execute(
            "DELETE FROM records WHERE rowid IN (
               SELECT rowid FROM (
                 SELECT rowid, id, ROW_NUMBER() OVER (PARTITION BY connection_id, source ORDER BY CAST(json_extract(body,'$.at') AS INTEGER) DESC) AS rn
                 FROM records WHERE kind='message' AND source LIKE ?3 AND (?1 IS NULL OR source=?1))
               WHERE rn > ?2
                 AND id NOT IN (SELECT id FROM records WHERE kind='decision')
                 AND id NOT IN (SELECT ifnull(json_extract(body,'$.sourceId'),'') FROM records WHERE kind IN ('draft','commitment','action'))
                 AND id NOT IN (SELECT ifnull(json_extract(body,'$.lastSourceId'),'') FROM records WHERE kind='tracked_item' AND json_extract(body,'$.doneAt') IS NULL))",
            params![source, keep, like],
        )?;
        if removed > 0 {
            self.db
                .execute("UPDATE meta SET revision=revision+1 WHERE id=1", [])?;
        }
        Ok(removed)
    }
    /// Whether a workspace may act on a calendar: any catalog calendar for automatic sources.
    pub fn calendar_selected(&self, w: &Workspace, cid: &str, cal: &str) -> bool {
        let ids = if sources_all(&w.sources) {
            self.record("catalog", "calendars", Some(cid), None)
                .ok()
                .map(|r| r.data["values"].clone())
        } else {
            Some(w.sources["calendars"].clone())
        };
        ids.as_ref()
            .and_then(Value::as_array)
            .is_some_and(|values| {
                values
                    .iter()
                    .any(|v| v.as_str().or(v["id"].as_str()) == Some(cal))
            })
    }
    /// Calendar ids a workspace reads: every catalog calendar for automatic sources, else the
    /// legacy explicit selection. Capped at 30.
    pub fn workspace_calendars(&self, w: &Workspace, cid: &str) -> Vec<String> {
        let ids: Vec<String> = if sources_all(&w.sources) {
            self.record("catalog", "calendars", Some(cid), None)
                .ok()
                .and_then(|r| {
                    r.data["values"].as_array().map(|values| {
                        values
                            .iter()
                            .filter_map(|v| v["id"].as_str())
                            .map(String::from)
                            .collect()
                    })
                })
                .unwrap_or_default()
        } else {
            w.sources["calendars"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default()
        };
        let mut seen = std::collections::HashSet::new();
        ids.into_iter()
            .filter(|id| seen.insert(id.clone()))
            .take(30)
            .collect()
    }
    /// Sends that are on their way to Microsoft right now: confirmed actions and approved Twin
    /// replies.
    pub fn dispatching_actions(&self) -> Result<i64> {
        Ok(self.db.query_row(
            "SELECT count(*) FROM records WHERE (kind='action' AND json_extract(body,'$.state')='dispatching') OR (kind='twin_approval' AND json_extract(body,'$.status')='dispatching')",
            [],
            |r| r.get(0),
        )?)
    }
    /// Ends `action` with `state` and `message` alone (no provider data) when its row is still
    /// `dispatching`; false when it is not (it ended another way, or went with its account).
    pub fn end_dispatching_action(
        &mut self,
        action: &Record,
        state: &str,
        message: &str,
    ) -> Result<bool> {
        let tx = self.db.transaction()?;
        let ended = tx.execute(
            "UPDATE records SET updated_at=?1, body=json_set(body,'$.state',?2,'$.message',?3) WHERE kind='action' AND id=?4 AND connection_id=?5 AND workspace_id=?6 AND json_extract(body,'$.state')='dispatching'",
            params![
                now(),
                state,
                message,
                action.id,
                action.connection_id.as_deref().unwrap_or(""),
                action.workspace_id.as_deref().unwrap_or("")
            ],
        )? > 0;
        if ended {
            bump(&tx)?;
        }
        tx.commit()?;
        Ok(ended)
    }
    /// How many rows the database holds: records by kind, then `jobs`, `workspaces` and
    /// `connections` (the status smoke compares them before and after a data-folder move).
    pub fn row_counts(&self) -> Result<std::collections::BTreeMap<String, i64>> {
        let mut counts = std::collections::BTreeMap::new();
        let mut kinds = self
            .db
            .prepare("SELECT kind, count(*) FROM records GROUP BY kind")?;
        for row in kinds.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (kind, n) = row?;
            counts.insert(format!("records.{kind}"), n);
        }
        for table in ["jobs", "workspaces", "connections"] {
            let n: i64 = self
                .db
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            counts.insert(table.to_string(), n);
        }
        Ok(counts)
    }
    /// Deletes one record, whatever its account and workspace; true when there was one. The status
    /// smoke removes the AI draft and summary it made (`commands::status_smoke`), and a sent reply
    /// its AI draft (`actions::forget_sent_drafts`).
    pub fn delete_record(
        &mut self,
        kind: &str,
        id: &str,
        connection_id: &str,
        workspace_id: &str,
    ) -> Result<bool> {
        let tx = self.db.transaction()?;
        let n = tx.execute(
            "DELETE FROM records WHERE id=?1 AND kind=?2 AND connection_id=?3 AND workspace_id=?4",
            params![id, kind, connection_id, workspace_id],
        )?;
        bump(&tx)?;
        tx.commit()?;
        Ok(n > 0)
    }
    /// The database, for tests that write what no repository function writes.
    #[cfg(test)]
    pub(crate) fn db_for_tests(&self) -> &Sqlite {
        &self.db
    }
    /// The revision the change log is complete from: changes since an older one may be gone.
    pub fn changes_from(&self) -> Result<i64> {
        Ok(self.db.query_row(
            "SELECT changes_from FROM changes_meta WHERE id=1",
            [],
            |r| r.get(0),
        )?)
    }
    /// What was written on top of `revision` or later: the newest line of each record and job,
    /// oldest first. A snapshot read at `revision` was taken before those writes committed.
    pub fn changes_since_rows(&self, revision: i64) -> Result<Vec<ChangeRow>> {
        let mut stmt = self.db.prepare(
            "SELECT revision,tbl,kind,id,connection_id,workspace_id,deleted,conversation FROM changes WHERE seq IN (SELECT MAX(seq) FROM changes WHERE revision>=?1 GROUP BY tbl,kind,id,connection_id,workspace_id) ORDER BY seq",
        )?;
        let rows = stmt
            .query_map([revision], |r| {
                Ok(ChangeRow {
                    revision: r.get(0)?,
                    tbl: r.get(1)?,
                    kind: r.get(2)?,
                    id: r.get(3)?,
                    connection_id: r.get(4)?,
                    workspace_id: r.get(5)?,
                    deleted: r.get::<_, i64>(6)? != 0,
                    conversation: r.get(7)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Forgets log lines older than the last `keep_revisions` revisions or `keep_secs` seconds
    /// (whichever keeps less: a window that far behind reads the whole snapshot once), and moves
    /// `changes_from` past the newest one forgotten. Returns how many went.
    pub fn prune_changes(
        &mut self,
        keep_revisions: i64,
        keep_secs: i64,
        now: i64,
    ) -> Result<usize> {
        let tx = self.db.transaction()?;
        let current: i64 =
            tx.query_row("SELECT revision FROM meta WHERE id=1", [], |r| r.get(0))?;
        let cond = "(revision<?1 OR at<?2)";
        let newest_gone: Option<i64> = tx.query_row(
            &format!("SELECT MAX(revision) FROM changes WHERE {cond}"),
            params![current - keep_revisions, now - keep_secs],
            |r| r.get(0),
        )?;
        let gone = tx.execute(
            &format!("DELETE FROM changes WHERE {cond}"),
            params![current - keep_revisions, now - keep_secs],
        )?;
        if let Some(newest) = newest_gone {
            tx.execute(
                "UPDATE changes_meta SET changes_from=MAX(changes_from,?1) WHERE id=1",
                [newest + 1],
            )?;
        }
        tx.commit()?;
        Ok(gone)
    }
    pub fn revision(&self) -> Result<i64> {
        Ok(self
            .db
            .query_row("SELECT revision FROM meta WHERE id=1", [], |r| r.get(0))?)
    }
    pub fn settings(&self) -> Result<Settings> {
        decode(
            self.db
                .query_row("SELECT settings FROM meta WHERE id=1", [], |r| r.get(0))?,
        )
    }
    /// Whether workflows are switched on (Settings › General). Everything that starts, tracks,
    /// watches or sends for one asks this.
    pub fn workflows_on(&self) -> bool {
        self.settings().is_ok_and(|s| s.workflows)
    }
    pub fn workspace(&self, id: &str) -> Result<Workspace> {
        decode(
            self.db
                .query_row("SELECT body FROM workspaces WHERE id=?1", [id], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or_else(|| WorkspaceError::new("not_found", "Workspace no longer exists."))?,
        )
    }
    pub fn connection(&self, id: &str) -> Result<Connection> {
        decode(
            self.db
                .query_row("SELECT body FROM connections WHERE id=?1", [id], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or_else(|| {
                    WorkspaceError::new("needs_login", "Connect Microsoft 365 in Settings.")
                })?,
        )
    }
    pub fn connections(&self) -> Result<Vec<Connection>> {
        self.documents("SELECT body FROM connections")
    }
    pub fn workspaces(&self) -> Result<Vec<Workspace>> {
        self.documents("SELECT body FROM workspaces ORDER BY id='personal' DESC,json_extract(body,'$.name') COLLATE NOCASE")
    }
    fn documents<T: DeserializeOwned>(&self, query: &str) -> Result<Vec<T>> {
        let mut stmt = self.db.prepare(query)?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows.into_iter().map(decode).collect()
    }
    /// What decides which records a view sees: settings, workspaces, the active one, the
    /// account and the account it may show (none while another account is signed in).
    pub fn snapshot_scope(&self) -> Result<SnapshotScope> {
        let settings = self.settings()?;
        let workspaces: Vec<Workspace> = self.documents("SELECT body FROM workspaces ORDER BY id='personal' DESC,json_extract(body,'$.name') COLLATE NOCASE")?;
        let active = workspaces
            .iter()
            .find(|w| w.id == settings.active_workspace)
            .cloned()
            .ok_or_else(|| WorkspaceError::new("storage", "Active workspace is unavailable."))?;
        let connection = settings
            .active_connection
            .as_ref()
            .and_then(|s| self.connection(s).ok());
        let visible = shown_account(connection.as_ref(), &active).cloned();
        Ok(SnapshotScope {
            settings,
            workspaces,
            active,
            connection,
            visible,
        })
    }
    /// The scope of a view of workspace `w` through account `c`, whatever is active now: what a
    /// queued job for that workspace and account may read.
    pub fn scope_of(&self, w: &Workspace, c: &Connection) -> Result<SnapshotScope> {
        Ok(SnapshotScope {
            settings: self.settings()?,
            workspaces: self.workspaces()?,
            active: w.clone(),
            connection: Some(c.clone()),
            visible: shown_account(Some(c), w).cloned(),
        })
    }
    /// The records a view sees, as the snapshot holds them before the Inbox projection. With
    /// `only`, just those keys (the automation runs only with `runs`: they come whole, the
    /// newest of each automation).
    pub fn visible_records_in(
        &self,
        scope: &SnapshotScope,
        only: Option<&[RecordKey]>,
        runs: bool,
    ) -> Result<Vec<Record>> {
        let wanted = if let Some(keys) = only {
            self.db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS wanted(kind TEXT NOT NULL, id TEXT NOT NULL, connection_id TEXT NOT NULL, workspace_id TEXT NOT NULL); DELETE FROM wanted;")?;
            let mut add = self.db.prepare("INSERT INTO wanted VALUES(?1,?2,?3,?4)")?;
            for k in keys {
                add.execute(params![k.kind, k.id, k.connection_id, k.workspace_id])?;
            }
            " AND (kind,id,connection_id,workspace_id) IN (SELECT kind,id,connection_id,workspace_id FROM wanted)"
        } else {
            ""
        };
        self.visible_where(scope, wanted, only.is_none() || runs)
    }
    /// The records of these kinds a view sees, as the snapshot holds them before the Inbox
    /// projection (no automation runs).
    pub fn visible_records_of_kinds(
        &self,
        scope: &SnapshotScope,
        kinds: &[&str],
    ) -> Result<Vec<Record>> {
        self.db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS wanted_kinds(kind TEXT NOT NULL); DELETE FROM wanted_kinds;")?;
        let mut add = self.db.prepare("INSERT INTO wanted_kinds VALUES(?1)")?;
        for k in kinds {
            add.execute([k])?;
        }
        self.visible_where(scope, " AND kind IN (SELECT kind FROM wanted_kinds)", false)
    }
    /// [`visible_records_of_kinds`] restricted to rows with `updated_at >= since`.
    pub fn visible_records_of_kinds_updated_since(
        &self,
        scope: &SnapshotScope,
        kinds: &[&str],
        since: i64,
    ) -> Result<Vec<Record>> {
        self.db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS wanted_kinds(kind TEXT NOT NULL); DELETE FROM wanted_kinds;")?;
        let mut add = self.db.prepare("INSERT INTO wanted_kinds VALUES(?1)")?;
        for k in kinds {
            add.execute([k])?;
        }
        self.visible_where(
            scope,
            &format!(" AND updated_at>={since} AND kind IN (SELECT kind FROM wanted_kinds)"),
            false,
        )
    }
    /// The messages a view sees of these conversations (`conversationId`, "" for none, as the
    /// Inbox projection groups them), as the snapshot holds them before the projection.
    pub fn visible_messages_of(
        &self,
        scope: &SnapshotScope,
        conversations: &[String],
    ) -> Result<Vec<Record>> {
        self.db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS wanted_conversations(conversation TEXT NOT NULL); DELETE FROM wanted_conversations;")?;
        let mut add = self
            .db
            .prepare("INSERT INTO wanted_conversations VALUES(?1)")?;
        for c in conversations {
            add.execute([c])?;
        }
        self.visible_where(
            scope,
            " AND kind='message' AND COALESCE(json_extract(body,'$.conversationId'),'') IN (SELECT conversation FROM wanted_conversations)",
            false,
        )
    }
    /// Every chat message a view sees (at most `graph::CHAT_KEEP_MESSAGES` a chat), as the
    /// snapshot holds them before the projection.
    pub fn visible_chat_messages(&self, scope: &SnapshotScope) -> Result<Vec<Record>> {
        self.visible_where(scope, " AND kind='message' AND source LIKE 'chat:%'", false)
    }
    /// The account records a view sees (selected sources of the shown account) that also match
    /// `wanted` (SQL whose extra placeholders start at `?4`, bound to `args`), then `tail`.
    fn shown_provider_records(
        &self,
        scope: &SnapshotScope,
        wanted: &str,
        args: Vec<rusqlite::types::Value>,
        tail: &str,
    ) -> Result<Vec<Record>> {
        let cid = scope
            .visible
            .as_ref()
            .map(|c| c.id.as_str())
            .unwrap_or("__unavailable__");
        let mut stmt=self.db.prepare(&format!("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND (workspace_id='' OR workspace_id=?2) AND (kind IN ('catalog','incident','action') OR (json_extract(?3,'$.all')=1 AND (source LIKE 'mail:%' OR source LIKE 'chat:%' OR source LIKE 'channel:%' OR source LIKE 'calendar:%')) OR (source LIKE 'mail:%' AND json_extract(?3,'$.mail')=1) OR source IN(SELECT 'chat:'||value FROM json_each(?3,'$.chats')) OR source IN(SELECT 'channel:'||value FROM json_each(?3,'$.channels')) OR source IN(SELECT 'calendar:'||value FROM json_each(?3,'$.calendars'))){wanted} {tail}"))?;
        let mut all: Vec<rusqlite::types::Value> = vec![
            cid.to_string().into(),
            scope.active.id.clone().into(),
            encode(&scope.active.sources)?.into(),
        ];
        all.extend(args);
        let rows = stmt
            .query_map(rusqlite::params_from_iter(all), record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let visible = scope.visible.as_ref();
        Ok(rows
            .into_iter()
            .filter(|r| {
                visible.is_some_and(|c| source_permitted(r, c)) && record_selected(r, &scope.active)
            })
            .collect())
    }
    /// The user's own messages a view sees that match `f` and are not older than `since`
    /// (seconds), newest first, at most `limit`: one bounded query, never a scan of every
    /// message. A Teams id matches the chats the catalog lists as one-to-one with a member of
    /// that id.
    pub fn visible_own_messages(
        &self,
        scope: &SnapshotScope,
        f: &super::plugin_m365::SentFilter,
        since: i64,
        limit: usize,
    ) -> Result<Vec<Record>> {
        use rusqlite::types::Value as Sql;
        let mut sql = String::from(
            " AND kind='message' AND json_extract(body,'$.isMine')=1 AND json_extract(body,'$.deleted') IS NOT 1 AND json_extract(body,'$.at')>=?4",
        );
        let mut args: Vec<Sql> = vec![since.into()];
        match f.channel {
            super::plugin_m365::SentChannel::Mail => {
                sql.push_str(" AND json_extract(body,'$.channel') IS NOT 'chat'")
            }
            super::plugin_m365::SentChannel::Chat => {
                sql.push_str(" AND json_extract(body,'$.channel')='chat'")
            }
            super::plugin_m365::SentChannel::All => {}
        }
        if let Some(chat) = &f.chat_id {
            args.push(chat.clone().into());
            sql.push_str(&format!(
                " AND json_extract(body,'$.channel')='chat' AND json_extract(body,'$.chatId')=?{}",
                args.len() + 3
            ));
        }
        let mut person = Vec::new();
        if let Some(address) = &f.address {
            args.push(address.clone().into());
            let n = args.len() + 3;
            for key in ["to", "cc"] {
                person.push(format!("EXISTS (SELECT 1 FROM json_each(body,'$.{key}') j WHERE lower(json_extract(j.value,'$.emailAddress.address'))=?{n})"));
            }
        }
        if let Some(teams) = &f.teams_id {
            let cid = scope.visible.as_ref().map(|c| c.id.as_str());
            let chats = self.one_to_one_chats_of(cid, teams);
            args.push(json!(chats).to_string().into());
            person.push(format!("(json_extract(body,'$.channel')='chat' AND json_extract(body,'$.chatId') IN (SELECT value FROM json_each(?{})))", args.len() + 3));
        }
        if !person.is_empty() {
            sql.push_str(&format!(" AND ({})", person.join(" OR ")));
        }
        self.shown_provider_records(
            scope,
            &sql,
            args,
            &format!(
                "ORDER BY json_extract(body,'$.at') DESC, id LIMIT {}",
                limit.min(10_000)
            ),
        )
    }
    /// The ids of the one-to-one chats of the chats catalog that have a member `user_id`.
    fn one_to_one_chats_of(&self, cid: Option<&str>, user_id: &str) -> Vec<String> {
        let Ok(catalog) = self.record("catalog", "chats", cid, None) else {
            return Vec::new();
        };
        catalog.data["values"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["chatType"] == "oneOnOne")
            .filter(|c| {
                c["members"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|m| m["userId"].as_str() == Some(user_id))
            })
            .filter_map(|c| c["id"].as_str().map(str::to_string))
            .collect()
    }
    /// The snapshot's record queries with `wanted` added to the local and account ones; the
    /// automation runs (each automation's newest) when `runs`.
    fn visible_where(
        &self,
        scope: &SnapshotScope,
        wanted: &str,
        runs: bool,
    ) -> Result<Vec<Record>> {
        let active = &scope.active;
        let visible = scope.visible.as_ref();
        let cid = visible.map(|c| c.id.as_str()).unwrap_or("__unavailable__");
        let mut local_stmt=self.db.prepare(&format!("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id='' AND (workspace_id=?1 OR (workspace_id='' AND kind IN ('plugin_item','plugin_widget'))) AND kind NOT IN ('automation_run','automation_state','twin_state','task_sync'){wanted} ORDER BY updated_at DESC"))?;
        let mut raw = local_stmt
            .query_map([&active.id], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if runs {
            // The Run log reads its pages with `automation_runs`; the snapshot keeps only what the
            // list and Today show: each automation's latest run and its latest run delivered to Today.
            let mut runs_stmt = self.db.prepare(&format!("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE rowid IN (SELECT rid FROM (SELECT rid, today, row_number() OVER (PARTITION BY automation ORDER BY started DESC, updated_at DESC, id DESC) AS latest, row_number() OVER (PARTITION BY automation, today ORDER BY started DESC, updated_at DESC, id DESC) AS latest_of_kind FROM ({VISIBLE_RUNS})) WHERE latest=1 OR (today AND latest_of_kind=1)) ORDER BY updated_at DESC"))?;
            raw.extend(
                runs_stmt
                    .query_map(params![active.id, cid, None::<&str>], record_row)?
                    .collect::<std::result::Result<Vec<_>, _>>()?,
            );
        }
        raw.extend(self.shown_provider_records(
            scope,
            wanted,
            Vec::new(),
            "ORDER BY updated_at DESC",
        )?);
        Ok(raw
            .into_iter()
            .filter(|r| {
                r.connection_id.is_none()
                    || visible.is_some_and(|c| source_permitted(r, c)) && record_selected(r, active)
            })
            .collect())
    }
    /// The jobs a view sees: the newest 300, leaving out transcript checks that found nothing
    /// (one runs per waiting meeting every few minutes and would push sync, send and AI rows out
    /// of Activity), of the active workspace and account.
    pub fn snapshot_jobs(&self, scope: &SnapshotScope) -> Result<Vec<Job>> {
        let cid = scope
            .visible
            .as_ref()
            .map(|c| c.id.as_str())
            .unwrap_or("__unavailable__");
        let jobs: Vec<Job> = self.documents(
            // Newest first, and of one second the last written first: the window takes the first of
            // a conversation's jobs as its newest (selectors.js `summaryJob`).
            "SELECT body FROM jobs WHERE NOT (state='succeeded' AND json_extract(body,'$.kind')='transcript_check') ORDER BY due_at DESC, rowid DESC LIMIT 300",
        )?;
        Ok(jobs
            .into_iter()
            .filter(|j| job_shown(j, &scope.active.id, cid))
            .collect())
    }
    pub fn snapshot(&self) -> Result<Snapshot> {
        Ok(self.snapshot_scoped()?.0)
    }
    /// The snapshot and the hash of the scope it was read in.
    pub fn snapshot_scoped(&self) -> Result<(Snapshot, String)> {
        // The revision first: a write landing while the records are read is then in a delta
        // since this revision again, never lost (its log lines are at this revision or later).
        let revision = self.revision()?;
        let scope = self.snapshot_scope()?;
        let mut records = self.visible_records_in(&scope, None, true)?;
        super::inbox::project_all(self, &scope.active, scope.visible.as_ref(), &mut records)?;
        super::ai_jobs::mark_stale_summaries(&mut records);
        let jobs = self.snapshot_jobs(&scope)?;
        let hash = scope_hash_of(&scope);
        Ok((
            Snapshot {
                revision,
                available: scope.visible.is_some(),
                workspaces: scope.workspaces,
                settings: scope.settings,
                connection: scope.connection,
                records,
                jobs,
                meetings_root: None,
                note_templates: Vec::new(),
                // Read in the same scope as the records: the account the workspace may see.
                meetings_watch: super::meetings::watch::shown(self, scope.visible.as_ref()),
                features: Vec::new(),
                recorder: Default::default(),
                meaning_use: None,
                task_provider: Value::Null,
            },
            hash,
        ))
    }
    /// The account workspace `w` shows: the active connection while it is connected and `w` is
    /// bound to it.
    pub fn visible_account(&self, w: &Workspace) -> Result<Option<String>> {
        let connection = self
            .settings()?
            .active_connection
            .and_then(|id| self.connection(&id).ok());
        Ok(shown_account(connection.as_ref(), w).map(|c| c.id.clone()))
    }
    /// One page of the Run log of workspace `wid`: the runs `account` may see, of `automation`
    /// or of every automation, newest first, that started before the cursor `before`
    /// (`startedAt`, id). Also says whether older runs follow.
    pub fn automation_runs(
        &self,
        wid: &str,
        account: Option<&str>,
        automation: Option<&str>,
        limit: usize,
        before: Option<(i64, &str)>,
    ) -> Result<(Vec<Record>, bool)> {
        let (before_at, before_id) = before.map_or((None, ""), |(at, id)| (Some(at), id));
        let mut stmt = self.db.prepare(&format!("SELECT r.id,r.kind,r.connection_id,r.workspace_id,r.source,r.revision,r.updated_at,r.body FROM ({VISIBLE_RUNS}) v JOIN records r ON r.rowid=v.rid WHERE ?4 IS NULL OR v.started<?4 OR (v.started=?4 AND v.id<?5) ORDER BY v.started DESC, v.id DESC LIMIT ?6"))?;
        let mut runs = stmt
            .query_map(
                params![
                    wid,
                    account.unwrap_or("__unavailable__"),
                    automation,
                    before_at,
                    before_id,
                    limit as i64 + 1
                ],
                record_row,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let more = runs.len() > limit;
        runs.truncate(limit);
        Ok((runs, more))
    }
    pub fn record(
        &self,
        kind: &str,
        id: &str,
        cid: Option<&str>,
        wid: Option<&str>,
    ) -> Result<Record> {
        self.db.query_row("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE kind=?1 AND id=?2 AND connection_id=?3 AND workspace_id=?4", params![kind,id,cid.unwrap_or(""),wid.unwrap_or("")], record_row).optional()?.ok_or_else(|| WorkspaceError::new("not_found", "This item is no longer available."))
    }
    pub fn put_record(&mut self, record: &Record) -> Result<()> {
        let tx = self.db.transaction()?;
        put_record(&tx, record)?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    /// Writes `records` in one transaction with one revision bump.
    pub fn put_records(&mut self, records: &[Record]) -> Result<()> {
        let tx = self.db.transaction()?;
        for r in records {
            put_record(&tx, r)?;
        }
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    /// Writes bookkeeping a view never shows (automation state) without a revision bump.
    /// Deletes one record without a revision bump: bookkeeping no view shows.
    pub fn delete_record_unversioned(
        &mut self,
        kind: &str,
        id: &str,
        connection_id: &str,
        workspace_id: &str,
    ) -> Result<bool> {
        let n = self.db.execute(
            "DELETE FROM records WHERE id=?1 AND kind=?2 AND connection_id=?3 AND workspace_id=?4",
            params![id, kind, connection_id, workspace_id],
        )?;
        Ok(n > 0)
    }
    pub fn put_record_unversioned(&mut self, record: &Record) -> Result<()> {
        let tx = self.db.transaction()?;
        put_record(&tx, record)?;
        tx.commit()?;
        Ok(())
    }
    /// Writes and deletes the task sync's bookkeeping rows in one transaction, with no revision
    /// bump. `deletes` are (kind, id) pairs of rows with no account and workspace `personal`.
    pub fn put_bookkeeping(&mut self, puts: &[Record], deletes: &[(&str, &str)]) -> Result<()> {
        let tx = self.db.transaction()?;
        for r in puts {
            put_record(&tx, r)?;
        }
        for (kind, id) in deletes {
            tx.execute(
                "DELETE FROM records WHERE kind=?1 AND id=?2 AND connection_id='' AND workspace_id='personal'",
                params![kind, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    /// Deletes plugin records (`plugin_item`, `plugin_widget`): those of `kind` (any when
    /// `None`) whose id is `id`, or starts with it when `prefix`. Returns how many went.
    pub fn delete_plugin_records(
        &mut self,
        kind: Option<&str>,
        id: &str,
        prefix: bool,
    ) -> Result<usize> {
        let tx = self.db.transaction()?;
        let gone = tx.execute(
            "DELETE FROM records WHERE connection_id='' AND workspace_id='' AND kind IN ('plugin_item','plugin_widget') AND (?1 IS NULL OR kind=?1) AND (CASE WHEN ?3 THEN substr(id,1,length(?2))=?2 ELSE id=?2 END)",
            params![kind, id, prefix],
        )?;
        if gone > 0 {
            bump(&tx)?;
        }
        tx.commit()?;
        Ok(gone)
    }
    /// Deletes the plugin records of every plugin but `keep` (by their `plugin` field).
    pub fn delete_plugin_records_except(&mut self, keep: &[String]) -> Result<usize> {
        let tx = self.db.transaction()?;
        let gone = tx.execute(
            "DELETE FROM records WHERE connection_id='' AND workspace_id='' AND kind IN ('plugin_item','plugin_widget') AND ifnull(json_extract(body,'$.plugin'),'') NOT IN (SELECT value FROM json_each(?1))",
            params![encode(&serde_json::json!(keep))?],
        )?;
        if gone > 0 {
            bump(&tx)?;
        }
        tx.commit()?;
        Ok(gone)
    }
    /// The plugin records of `kind`.
    pub fn plugin_records(&self, kind: &str) -> Result<Vec<Record>> {
        let mut stmt = self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE kind=?1 AND connection_id='' AND workspace_id='' ORDER BY updated_at DESC")?;
        let rows = stmt
            .query_map([kind], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Appends one `ai_run` usage record. It does not bump the revision: a run finishing is
    /// not a change the open views must reconcile with.
    pub fn put_ai_run(&mut self, record: &Record) -> Result<()> {
        let tx = self.db.transaction()?;
        put_record(&tx, record)?;
        tx.commit()?;
        Ok(())
    }
    /// Every record of `kind` with `id`, whatever its account or workspace.
    pub fn records_with_id(&self, kind: &str, id: &str) -> Result<Vec<Record>> {
        let mut stmt = self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE kind=?1 AND id=?2")?;
        let rows = stmt
            .query_map(params![kind, id], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    pub fn records_of_kind(&self, kind: &str) -> Result<Vec<Record>> {
        let mut stmt = self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE kind=?1")?;
        let rows = stmt
            .query_map([kind], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Records of `kind` last updated from `from` to `to` (seconds), newest first.
    pub fn records_updated_between(&self, kind: &str, from: i64, to: i64) -> Result<Vec<Record>> {
        let mut stmt = self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE kind=?1 AND updated_at BETWEEN ?2 AND ?3 ORDER BY updated_at DESC")?;
        let rows = stmt
            .query_map(params![kind, from, to], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Runs and cost of one month (`YYYY-MM`), in total and per profile.
    pub fn ai_usage(&self, month: &str) -> Result<Value> {
        let mut stmt = self.db.prepare(
            "SELECT ifnull(json_extract(body,'$.profile'),''), count(*), ifnull(sum(json_extract(body,'$.costUsd')),0.0) FROM records WHERE kind='ai_run' AND json_extract(body,'$.month')=?1 GROUP BY 1 ORDER BY 1",
        )?;
        let rows = stmt
            .query_map([month], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut by_profile = serde_json::Map::new();
        let (mut runs, mut cost) = (0, 0.0);
        for (profile, n, c) in rows {
            runs += n;
            cost += c;
            by_profile.insert(profile, json!({"runs":n,"costUsd":c}));
        }
        Ok(json!({"month":month,"runs":runs,"costUsd":cost,"byProfile":by_profile}))
    }
    pub fn settings_update(&mut self, settings: &Settings) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE meta SET settings=?1,revision=revision+1 WHERE id=1",
            [encode(settings)?],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn save_workspace(&mut self, ws: &Workspace) -> Result<()> {
        let previous = self.workspace(&ws.id).ok();
        let scope_changed = previous.as_ref().is_some_and(|old| {
            old.sources != ws.sources
                || old.connection_id != ws.connection_id
                || old.archived != ws.archived
        });
        let mut saved = ws.clone();
        saved.access_revision =
            previous.as_ref().map(|w| w.access_revision).unwrap_or(0) + i64::from(scope_changed);
        saved.profile_revision = previous.as_ref().map(|w| w.profile_revision).unwrap_or(0);
        let mut connections = Vec::new();
        if scope_changed {
            for cid in previous
                .as_ref()
                .and_then(|w| w.connection_id.as_ref())
                .into_iter()
                .chain(ws.connection_id.as_ref())
            {
                if !connections.iter().any(|c: &Connection| c.id == *cid) {
                    if let Ok(mut c) = self.connection(cid) {
                        c.source_revision += 1;
                        connections.push(c);
                    }
                }
            }
        }
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO workspaces VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET body=excluded.body",
            params![ws.id, encode(&saved)?],
        )?;
        for c in connections {
            tx.execute(
                "UPDATE connections SET body=?2 WHERE id=?1",
                params![c.id, encode(&c)?],
            )?;
        }
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn save_connection(&mut self, c: &Connection) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("INSERT INTO connections VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET body=excluded.body",params![c.id,encode(c)?])?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn check_request(&self, request: &Request) -> Result<bool> {
        let opid = request
            .operation_id
            .as_deref()
            .ok_or_else(|| WorkspaceError::new("validation", "An operation ID is required."))?;
        uuid::Uuid::parse_str(opid)
            .map_err(|_| WorkspaceError::new("validation", "Invalid operation ID."))?;
        use sha2::{Digest, Sha256};
        let hash = format!(
            "{:x}",
            Sha256::digest(encode(
                &json!({"op":request.op,"workspaceId":request.workspace_id,"data":request.data})
            )?)
        );
        let existing: Option<String> = self
            .db
            .query_row(
                "SELECT request_hash FROM reservations WHERE id=?1",
                [opid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(existing) = existing {
            if existing != hash {
                return Err(WorkspaceError::new(
                    "conflict",
                    "This operation ID belongs to different content.",
                ));
            }
            if let Some(scope) = self
                .db
                .query_row(
                    "SELECT scope FROM reservation_scopes WHERE id=?1",
                    [opid],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                if self.request_scope(request)? != decode::<Value>(scope)? {
                    return Err(WorkspaceError::new(
                        "permission_required",
                        "This saved operation belongs to a different account or access policy.",
                    ));
                }
            }
            return Ok(false);
        }
        if request.expected_revision != Some(self.revision()?) {
            return Err(WorkspaceError::new(
                "stale_view",
                "This view changed. Refresh and review the current values before saving.",
            ));
        }
        self.db.execute(
            "INSERT INTO reservations VALUES(?1,?2,NULL)",
            params![opid, hash],
        )?;
        // Reserve a revision as well as the operation ID before any asynchronous work.
        self.db
            .execute("UPDATE meta SET revision=revision+1 WHERE id=1", [])?;
        if matches!(
            request.op,
            Operation::ActionPrepare
                | Operation::ActionConfirm
                | Operation::AiDraft
                | Operation::AiSummarize
                | Operation::CalendarWindow
        ) {
            let scope = self.request_scope(request)?;
            let cid = scope["connectionId"].as_str().unwrap_or("");
            self.db.execute(
                "INSERT INTO reservation_scopes VALUES(?1,?2,?3)",
                params![opid, cid, encode(&scope)?],
            )?;
        }
        Ok(true)
    }
    fn request_scope(&self, request: &Request) -> Result<Value> {
        let s = self.settings()?;
        let cid = s.active_connection.as_deref().ok_or_else(|| {
            WorkspaceError::new(
                "needs_login",
                "The operation requires its original Microsoft connection.",
            )
        })?;
        let policy = self.policy(request.workspace_id.as_deref(), Some(cid))?;
        self.check_policy(request.workspace_id.as_deref(), Some(cid), &policy)?;
        Ok(json!({"connectionId":cid,"policy":policy}))
    }
    pub fn operation_result(&self, opid: &str) -> Result<Value> {
        let result: Option<String> =
            self.db
                .query_row("SELECT result FROM reservations WHERE id=?1", [opid], |r| {
                    r.get(0)
                })?;
        match result{Some(value)=>decode(value),None=>Err(WorkspaceError::new("in_progress","This operation is already reserved. Refresh the view and check Activity; it will not be dispatched twice."))}
    }
    pub fn finish_operation(&self, opid: &str, result: &Value) -> Result<()> {
        self.db.execute(
            "UPDATE reservations SET result=?2 WHERE id=?1",
            params![opid, encode(result)?],
        )?;
        self.db.execute(
            "INSERT OR IGNORE INTO operations VALUES(?1,?2)",
            params![opid, now()],
        )?;
        self.db.execute(
            "DELETE FROM operations WHERE created_at<?1",
            [now() - 86400 * 30],
        )?;
        Ok(())
    }
    /// Stores one finished automation run without ending a job (a failed run) and the
    /// notification that reports it, keeping at most [`AUTOMATION_RUNS_KEPT`] runs of its
    /// automation.
    pub fn put_automation_run(&mut self, run: &Record, notification: Option<&Job>) -> Result<()> {
        let tx = self.db.transaction()?;
        put_record(&tx, run)?;
        if let Some(n) = notification {
            tx.execute(
                "INSERT OR IGNORE INTO jobs VALUES(?1,?2,?3,?4,?5,?6)",
                params![n.id, n.key, n.state, n.due_at, n.lease_until, encode(n)?],
            )?;
        }
        prune_automation_runs(&tx, run.data["automationId"].as_str())?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    /// Ends a claimed automation run as one unit: the run, the reply draft it prepared, the
    /// notification it queued and the job's success. A lost claim (Stop, delete, restart)
    /// stores nothing. A notification whose key is already taken is not queued, and the run's
    /// `delivered` then doesn't claim it.
    pub fn commit_automation_run(
        &mut self,
        job: &Job,
        run: &Record,
        draft: Option<&Record>,
        notification: Option<&Job>,
        result: &str,
    ) -> Result<()> {
        self.check_claim(&job.id, job.attempts)?;
        let mut done = job.clone();
        done.state = "succeeded".into();
        done.lease_until = None;
        done.result = Some(result.into());
        let tx = self.db.transaction()?;
        let mut run = run.clone();
        if let Some(n) = notification {
            let queued = tx.execute(
                "INSERT OR IGNORE INTO jobs VALUES(?1,?2,?3,?4,?5,?6)",
                params![n.id, n.key, n.state, n.due_at, n.lease_until, encode(n)?],
            )?;
            if queued == 0 {
                if let Some(delivered) = run.data["delivered"].as_array_mut() {
                    delivered.retain(|d| d != "notification_queued");
                }
            }
        }
        put_record(&tx, &run)?;
        if let Some(draft) = draft {
            put_record(&tx, draft)?;
        }
        tx.execute(
            "UPDATE jobs SET state='succeeded',lease_until=NULL,body=?2 WHERE id=?1",
            params![job.id, encode(&done)?],
        )?;
        prune_automation_runs(&tx, run.data["automationId"].as_str())?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    /// Stores an automation run whose outbound post already went out even when the job's claim
    /// expired or changed meanwhile, so a sent message never lacks its run record or coverage.
    pub fn commit_sent_automation_run(
        &mut self,
        job: &Job,
        run: &Record,
        result: &str,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        put_record(&tx, run)?;
        if let Some(raw) = tx
            .query_row("SELECT body FROM jobs WHERE id=?1", [&job.id], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        {
            if let Ok(mut stored) = decode::<Job>(raw) {
                if stored.attempts == job.attempts
                    && matches!(stored.state.as_str(), "running" | "failed")
                {
                    stored.state = "succeeded".into();
                    stored.lease_until = None;
                    stored.result = Some(result.into());
                    stored.error_class = None;
                    stored.error_code = None;
                    tx.execute(
                        "UPDATE jobs SET state='succeeded',lease_until=NULL,body=?2 WHERE id=?1",
                        params![job.id, encode(&stored)?],
                    )?;
                }
            }
        }
        prune_automation_runs(&tx, run.data["automationId"].as_str())?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    /// Whether an automation's latest decided run (ok or failed, not `except`) failed at or
    /// after `since` (when the automation was last saved or turned on): a failure streak. Runs
    /// that started in the same second are ordered by when they were first stored (a retry
    /// rewrites its run in place).
    pub fn failing_since(&self, automation_id: &str, except: &str, since: i64) -> Result<bool> {
        let last: Option<(String, i64)> = self.db.query_row(
            "SELECT json_extract(body,'$.status'), CAST(json_extract(body,'$.startedAt') AS INTEGER) FROM records WHERE kind='automation_run' AND json_extract(body,'$.automationId')=?1 AND id<>?2 AND json_extract(body,'$.status') IN ('ok','failed') ORDER BY CAST(json_extract(body,'$.startedAt') AS INTEGER) DESC, rowid DESC LIMIT 1",
            params![automation_id, except],
            |row| Ok((row.get(0)?, row.get::<_, Option<i64>>(1)?.unwrap_or(0))),
        ).optional()?;
        Ok(last.is_some_and(|(status, started)| status == "failed" && started >= since))
    }
    /// Saves an automation and, when given, the workspace whose Today layout gains the
    /// Automation results card, as one change.
    pub fn save_automation(&mut self, record: &Record, today: Option<&Workspace>) -> Result<()> {
        let tx = self.db.transaction()?;
        put_record(&tx, record)?;
        if let Some(w) = today {
            // Only the layout changes, so the access revision and sources stay as they are.
            tx.execute(
                "UPDATE workspaces SET body=?2 WHERE id=?1",
                params![w.id, encode(w)?],
            )?;
        }
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    /// Removes the run log of a deleted automation.
    pub fn delete_automation_runs(&mut self, automation_id: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "DELETE FROM records WHERE kind='automation_run' AND json_extract(body,'$.automationId')=?1",
            [automation_id],
        )?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn delete_local(&mut self, kind: &str, id: &str, wid: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "DELETE FROM records WHERE id=?1 AND kind=?2 AND workspace_id=?3 AND connection_id=''",
            params![id, kind, wid],
        )?;
        if kind == "schedule" {
            tx.execute("UPDATE jobs SET state='cancelled',lease_until=NULL,body=json_set(body,'$.state','cancelled','$.leaseUntil',NULL,'$.result','Schedule removed') WHERE state IN ('queued','running') AND json_extract(body,'$.workspaceId')=?1 AND json_extract(body,'$.payload.scheduleId')=?2", params![wid,id])?;
        }
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn cursor(&self, cid: &str, resource: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT cursor FROM cursors WHERE connection_id=?1 AND resource=?2",
                params![cid, resource],
                |r| r.get(0),
            )
            .optional()?)
    }
    /// A completed resource round is committed with its cursor. Partial/failing HTTP rounds never remove good data.
    pub fn commit_sync(
        &mut self,
        c: &Connection,
        resource: &str,
        records: &[Record],
        removed: &[String],
        cursor: Option<&str>,
        reconcile: bool,
    ) -> Result<()> {
        self.commit_resource(c, resource, records, removed, cursor, reconcile, None, None)
    }
    pub fn commit_calendar_round(
        &mut self,
        c: &Connection,
        resource: &str,
        records: &[Record],
        removed: &[String],
        round: CalendarRound<'_>,
    ) -> Result<()> {
        let mut complete = records.to_vec();
        complete.push(Record {
            id: super::graph::canonical_id(
                resource,
                "calendar_window",
                &format!("{}:{}", round.window.0, round.window.1),
            ),
            kind: "calendar_window".into(),
            connection_id: Some(c.id.clone()),
            workspace_id: None,
            source: resource.into(),
            revision: id(),
            updated_at: now(),
            data: json!({"start":round.window.0,"end":round.window.1}),
        });
        self.commit_resource(
            c,
            resource,
            &complete,
            removed,
            round.cursor,
            round.full,
            Some(round.window),
            Some(round.cursor_key),
        )
    }
    #[cfg(test)]
    pub fn commit_calendar_sync(
        &mut self,
        c: &Connection,
        resource: &str,
        records: &[Record],
        removed: &[String],
        cursor: Option<&str>,
        range: Option<(i64, i64)>,
    ) -> Result<()> {
        self.commit_resource(
            c,
            resource,
            records,
            removed,
            cursor,
            range.is_some(),
            range,
            None,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn commit_resource(
        &mut self,
        c: &Connection,
        resource: &str,
        records: &[Record],
        removed: &[String],
        cursor: Option<&str>,
        reconcile: bool,
        range: Option<(i64, i64)>,
        cursor_resource: Option<&str>,
    ) -> Result<()> {
        let current = self.connection(&c.id)?;
        self.validate_claim(c)?;
        if current.generation != c.generation
            || current.policy_revision != c.policy_revision
            || current.source_revision != c.source_revision
            || current.status != "connected"
            || self.settings()?.active_connection.as_deref() != Some(&c.id)
        {
            return Err(WorkspaceError::new(
                "cancelled",
                "Connection policy changed during sync.",
            ));
        }
        let tx = self.db.transaction()?;
        if reconcile {
            if let Some((start, end)) = range {
                // The events of the window the round no longer has; the ones it has are written
                // below, and only when they changed (a round reads every event every time).
                let kept: Vec<&str> = records
                    .iter()
                    .filter(|r| r.kind == "event")
                    .map(|r| r.id.as_str())
                    .collect();
                tx.execute("DELETE FROM records WHERE connection_id=?1 AND source=?2 AND kind='event' AND CAST(strftime('%s',json_extract(body,'$.start')) AS INTEGER) < ?4 AND CAST(strftime('%s',json_extract(body,'$.end')) AS INTEGER) > ?3 AND id NOT IN (SELECT value FROM json_each(?5))",params![c.id,resource,start,end,encode(&kept)?])?;
            } else {
                tx.execute("DELETE FROM records WHERE connection_id=?1 AND source=?2 AND kind IN ('event','message') AND EXISTS(SELECT 1 FROM records d WHERE d.kind='decision' AND d.connection_id=records.connection_id AND d.id=records.id AND json_extract(d.body,'$.lifecycle') IN ('archived','resolved')) AND NOT EXISTS(SELECT 1 FROM workspaces w WHERE json_extract(w.body,'$.connectionId')=records.connection_id AND ((json_extract(w.body,'$.sources.all')=1 AND (records.source LIKE 'mail:%' OR records.source LIKE 'chat:%' OR records.source LIKE 'channel:%' OR records.source LIKE 'calendar:%')) OR (records.source LIKE 'mail:%' AND json_extract(w.body,'$.sources.mail')=1) OR records.source IN(SELECT 'chat:'||value FROM json_each(w.body,'$.sources.chats')) OR records.source IN(SELECT 'channel:'||value FROM json_each(w.body,'$.sources.channels'))) AND NOT EXISTS(SELECT 1 FROM records own WHERE own.kind='decision' AND own.id=records.id AND own.connection_id=records.connection_id AND own.workspace_id=w.id AND json_extract(own.body,'$.lifecycle') IN ('archived','resolved')))",params![c.id,resource])?;
            }
        }
        for id in removed {
            if let Some((start, end)) = range {
                tx.execute("DELETE FROM records WHERE connection_id=?1 AND source=?2 AND id=?3 AND kind='event' AND CAST(strftime('%s',json_extract(body,'$.start')) AS INTEGER) < ?5 AND CAST(strftime('%s',json_extract(body,'$.end')) AS INTEGER) > ?4",params![c.id,resource,id,start,end])?;
            } else {
                tx.execute("UPDATE records SET body=json_set(body,'$.unavailable',json('true')) WHERE connection_id=?1 AND source=?2 AND id=?3 AND kind='message'",params![c.id,resource,id])?;
            }
        }
        for r in records {
            // A sync round reads the catalogs every time: one that says the same is not written
            // again, so it is not a change (the change log, and the window's next read).
            if r.kind == "catalog" && same_body(&tx, r)? {
                continue;
            }
            // An event the same as stored, change key included (reminders and edits go by it).
            if r.kind == "event" && same_body(&tx, r)? && same_revision(&tx, r)? {
                continue;
            }
            if r.kind == "message" {
                if let Some((revision, stored)) = stored_body(&tx, r)? {
                    let mut next = r.clone();
                    for field in LOCAL_MESSAGE_FIELDS {
                        if let Some(value) = stored.get(*field) {
                            if next.data.get(*field).is_none() {
                                next.data[*field] = value.clone();
                            }
                        }
                    }
                    // The same message as stored (a channel round reads every thread each time):
                    // not written, so it is no change and keeps its `updated_at`.
                    if revision == next.revision && stored == next.data {
                        continue;
                    }
                    put_record(&tx, &next)?;
                    continue;
                }
            }
            put_record(&tx, r)?;
        }
        if let Some(key) = cursor_resource {
            tx.execute(
                "DELETE FROM cursors WHERE connection_id=?1 AND resource=?2",
                params![c.id, key],
            )?;
        }
        if let Some(cursor) = cursor {
            tx.execute("INSERT INTO cursors VALUES(?1,?2,?3) ON CONFLICT(connection_id,resource) DO UPDATE SET cursor=excluded.cursor",params![c.id,cursor_resource.unwrap_or(resource),cursor])?;
        }
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    /// The chats catalog, and beside it [`CHAT_LANES`] when which chats are one-to-one changed:
    /// that decides their messages' Inbox lanes, so only then does the window's next read
    /// re-project every chat (changes.rs). The catalog itself changes with every chat's newest
    /// message preview, about every sync round.
    pub fn commit_chat_catalog(
        &mut self,
        c: &Connection,
        record: &Record,
        next: Option<&str>,
    ) -> Result<()> {
        let lanes = one_to_one_chats(&record.data);
        let stored = self.record("catalog", CHAT_LANES, Some(&c.id), None).ok();
        let mut records = vec![record.clone()];
        if stored.is_none_or(|r| r.data["oneOnOne"] != lanes) {
            records.push(Record {
                id: CHAT_LANES.into(),
                kind: "catalog".into(),
                connection_id: Some(c.id.clone()),
                workspace_id: None,
                source: "catalog".into(),
                revision: id(),
                updated_at: now(),
                data: json!({ "oneOnOne": lanes }),
            });
        }
        self.commit_resource(
            c,
            "catalog",
            &records,
            &[],
            next,
            false,
            None,
            Some("catalog:chats"),
        )
    }
    /// Mail delta round whose cursor lives under a versioned key, so a changed `$select` starts a
    /// fresh delta instead of continuing an old link that omits the new fields.
    #[allow(clippy::too_many_arguments)]
    pub fn commit_keyed_sync(
        &mut self,
        c: &Connection,
        resource: &str,
        records: &[Record],
        removed: &[String],
        cursor: Option<&str>,
        reconcile: bool,
        cursor_key: &str,
    ) -> Result<()> {
        self.commit_resource(
            c,
            resource,
            records,
            removed,
            cursor,
            reconcile,
            None,
            Some(cursor_key),
        )
    }
    pub fn clear_cursor(&self, cid: &str, resource: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM cursors WHERE connection_id=?1 AND resource=?2",
            params![cid, resource],
        )?;
        Ok(())
    }
    pub fn clear_cursor_prefix(&self, cid: &str, prefix: &str) -> Result<()> {
        self.db.execute(
            "DELETE FROM cursors WHERE connection_id=?1 AND substr(resource,1,length(?2))=?2",
            params![cid, prefix],
        )?;
        Ok(())
    }
    pub fn purge_connection(&mut self, cid: &str, retain: bool) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM reservations WHERE id IN(SELECT id FROM reservation_scopes WHERE connection_id=?1)",[cid])?;
        tx.execute(
            "DELETE FROM reservation_scopes WHERE connection_id=?1",
            [cid],
        )?;
        if !retain {
            tx.execute("DELETE FROM records WHERE connection_id=?1", [cid])?;
            tx.execute(
                "DELETE FROM records WHERE kind='automation_run' AND json_extract(body,'$.connectionId')=?1",
                [cid],
            )?;
        }
        tx.execute("DELETE FROM cursors WHERE connection_id=?1", [cid])?;
        tx.execute("UPDATE jobs SET state='cancelled',body=json_set(body,'$.state','cancelled','$.result','Disconnected') WHERE json_extract(body,'$.connectionId')=?1 AND state IN ('queued','running')",[cid])?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn enqueue(&mut self, job: &Job) -> Result<()> {
        self.db.execute(
            "INSERT OR IGNORE INTO jobs VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                job.id,
                job.key,
                job.state,
                job.due_at,
                job.lease_until,
                encode(job)?
            ],
        )?;
        Ok(())
    }
    /// Writes cursor `resource` of `cid` and queues `jobs` (a key already queued is kept) in one
    /// transaction; `bump` moves the revision so the window reads the change.
    pub fn commit_cursor_and_jobs(
        &mut self,
        cid: &str,
        resource: &str,
        cursor: &str,
        jobs: &[Job],
        bump_revision: bool,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("INSERT INTO cursors VALUES(?1,?2,?3) ON CONFLICT(connection_id,resource) DO UPDATE SET cursor=excluded.cursor",params![cid,resource,cursor])?;
        for job in jobs {
            tx.execute(
                "INSERT OR IGNORE INTO jobs VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    job.id,
                    job.key,
                    job.state,
                    job.due_at,
                    job.lease_until,
                    encode(job)?
                ],
            )?;
        }
        if bump_revision {
            bump(&tx)?;
        }
        tx.commit()?;
        Ok(())
    }
    /// Done's write: puts `writes` and, in the same transaction, acknowledges each of
    /// `incidents` that exists (`acknowledgedAt = at`, `acknowledgedBy = "done"`, a new revision)
    /// and cancels the connection's queued jobs of those incidents.
    pub fn put_records_acknowledging(
        &mut self,
        writes: &[Record],
        cid: &str,
        incidents: &[String],
        at: i64,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        for r in writes {
            put_record(&tx, r)?;
        }
        for iid in incidents {
            let found = tx.query_row("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE kind='incident' AND id=?1 AND connection_id=?2 AND workspace_id=''", params![iid, cid], record_row).optional()?;
            if let Some(mut incident) = found {
                incident.data["acknowledgedAt"] = at.into();
                incident.data["acknowledgedBy"] = "done".into();
                incident.revision = id();
                put_record(&tx, &incident)?;
            }
        }
        if !incidents.is_empty() {
            tx.execute("UPDATE jobs SET state='cancelled',body=json_set(body,'$.state','cancelled','$.result','Acknowledged') WHERE state='queued' AND json_extract(body,'$.connectionId')=?1 AND json_extract(body,'$.payload.incidentId') IN (SELECT value FROM json_each(?2))", params![cid, encode(&incidents)?])?;
        }
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn commit_incident(&mut self, incident: &Record, jobs: &[Job]) -> Result<()> {
        let tx = self.db.transaction()?;
        put_record(&tx, incident)?;
        for job in jobs {
            tx.execute(
                "INSERT OR IGNORE INTO jobs VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    job.id,
                    job.key,
                    job.state,
                    job.due_at,
                    job.lease_until,
                    encode(job)?
                ],
            )?;
        }
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn defer_claim(&mut self, job: &Job, due: i64) -> Result<()> {
        self.check_claim(&job.id, job.attempts)?;
        let mut deferred = job.clone();
        deferred.state = "queued".into();
        deferred.due_at = due;
        deferred.lease_until = None;
        deferred.result = Some("Deferred by global incident snooze".into());
        self.save_job(&deferred)
    }
    /// Deletes the finished jobs (`succeeded`, `failed`, `cancelled`, `blocked`) of `kinds` that
    /// were due before `before`; queued and running ones stay. Returns how many went.
    pub fn prune_finished_jobs(&mut self, kinds: &[&str], before: i64) -> Result<usize> {
        Ok(self.db.execute(
            "DELETE FROM jobs WHERE state IN ('succeeded','failed','cancelled','blocked') AND due_at<?1 AND json_extract(body,'$.kind') IN (SELECT value FROM json_each(?2))",
            params![before, encode(&kinds)?],
        )?)
    }
    /// The jobs with these ids that are still there.
    pub fn jobs_by_id(&self, ids: &[&str]) -> Result<Vec<Job>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self
            .db
            .prepare("SELECT body FROM jobs WHERE id IN (SELECT value FROM json_each(?1))")?;
        let rows = stmt
            .query_map([encode(&ids)?], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows.iter().map(|b| decode(b.clone())).collect()
    }
    pub fn jobs(&self) -> Result<Vec<Job>> {
        self.documents("SELECT body FROM jobs ORDER BY due_at")
    }
    pub fn local_records(&self, wid: &str, kind: &str) -> Result<Vec<Record>> {
        let mut stmt=self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE workspace_id=?1 AND kind=?2 AND connection_id='' ORDER BY updated_at DESC")?;
        let rows = stmt
            .query_map(params![wid, kind], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    pub fn provider_records(&self, cid: &str, kind: &str) -> Result<Vec<Record>> {
        let mut stmt=self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND kind=?2 AND workspace_id='' ORDER BY updated_at DESC")?;
        let rows = stmt
            .query_map(params![cid, kind], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// The account's calendar events that start between `from` and `to` (unix seconds), for the
    /// meeting popup's round, which runs every few seconds and so never reads the whole calendar.
    pub fn events_starting(&self, cid: &str, from: i64, to: i64) -> Result<Vec<Record>> {
        let mut stmt = self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND kind='event' AND workspace_id='' AND CAST(strftime('%s',json_extract(body,'$.start')) AS INTEGER) BETWEEN ?2 AND ?3")?;
        let rows = stmt
            .query_map(params![cid, from, to], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Lightweight `(id, flagged)` summary of every cached message of `cid`, without decoding
    /// full message JSON payloads.
    pub fn provider_message_flags(&self, cid: &str) -> Result<Vec<(String, bool)>> {
        let mut stmt = self.db.prepare(
            "SELECT id, COALESCE(json_extract(body,'$.flagged'),0)=1 FROM records WHERE connection_id=?1 AND kind='message' AND workspace_id=''",
        )?;
        let rows = stmt
            .query_map([cid], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Fetches only the requested provider records by `ids`.
    pub fn provider_records_by_ids(
        &self,
        cid: &str,
        kind: &str,
        ids: &[String],
    ) -> Result<Vec<Record>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.db.prepare(
            "SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND kind=?2 AND workspace_id='' AND id IN (SELECT value FROM json_each(?3)) ORDER BY updated_at DESC",
        )?;
        let rows = stmt
            .query_map(params![cid, kind, encode(&ids)?], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Fetches all cached provider messages in `conversations` (`conversationId`, `""` for none).
    pub fn provider_messages_of_conversations(
        &self,
        cid: &str,
        conversations: &[String],
    ) -> Result<Vec<Record>> {
        if conversations.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.db.prepare(
            "SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND kind='message' AND workspace_id='' AND COALESCE(json_extract(body,'$.conversationId'),'') IN (SELECT value FROM json_each(?2)) ORDER BY updated_at DESC",
        )?;
        let rows = stmt
            .query_map(params![cid, encode(&conversations)?], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// Every stored post of the Teams channel threads with a post at or after `since`.
    pub fn channel_threads_since(&self, cid: &str, since: i64) -> Result<Vec<Record>> {
        let mut stmt = self.db.prepare(
            "SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND kind='message' AND workspace_id='' AND source LIKE 'channel:%' AND json_extract(body,'$.conversationId') IN (SELECT json_extract(body,'$.conversationId') FROM records WHERE connection_id=?1 AND kind='message' AND workspace_id='' AND source LIKE 'channel:%' AND json_extract(body,'$.at')>=?2)",
        )?;
        let rows = stmt
            .query_map(params![cid, since], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    /// All human `decision` overrides for `(cid, wid)`.
    pub fn workspace_decisions(&self, cid: &str, wid: &str) -> Result<Vec<Record>> {
        let mut stmt = self.db.prepare(
            "SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND (workspace_id='' OR workspace_id=?2) AND kind='decision' ORDER BY updated_at DESC",
        )?;
        let rows = stmt
            .query_map(params![cid, wid], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
    pub fn account_workspace_records(&self, cid: &str, wid: &str) -> Result<Vec<Record>> {
        let workspace = self.workspace(wid)?;
        let mut stmt=self.db.prepare("SELECT id,kind,connection_id,workspace_id,source,revision,updated_at,body FROM records WHERE connection_id=?1 AND (workspace_id='' OR workspace_id=?2) AND (kind IN ('catalog','incident','action','decision') OR (json_extract(?3,'$.all')=1 AND (source LIKE 'mail:%' OR source LIKE 'chat:%' OR source LIKE 'channel:%' OR source LIKE 'calendar:%')) OR (source LIKE 'mail:%' AND json_extract(?3,'$.mail')=1) OR source IN(SELECT 'chat:'||value FROM json_each(?3,'$.chats')) OR source IN(SELECT 'channel:'||value FROM json_each(?3,'$.channels')) OR source IN(SELECT 'calendar:'||value FROM json_each(?3,'$.calendars'))) ORDER BY updated_at DESC")?;
        let records = stmt
            .query_map(params![cid, wid, encode(&workspace.sources)?], record_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(records)
    }
    pub fn save_job(&mut self, job: &Job) -> Result<()> {
        self.db.execute(
            "UPDATE jobs SET state=?2,due_at=?3,lease_until=?4,body=?5 WHERE id=?1",
            params![job.id, job.state, job.due_at, job.lease_until, encode(job)?],
        )?;
        Ok(())
    }
    /// Keep a local job result and its terminal state on the same crash boundary.
    /// The caller validates claim/policy while holding the repository guard.
    pub fn commit_job_record(&mut self, job: &Job, record: &Record) -> Result<()> {
        self.check_claim(&job.id, job.attempts)?;
        let mut done = job.clone();
        done.state = "succeeded".into();
        done.lease_until = None;
        done.result = Some(
            match record.kind.as_str() {
                "draft" => "AI draft ready for review",
                "summary" => "Summary ready",
                "meeting" => "Notes ready",
                _ => "Saved",
            }
            .into(),
        );
        let tx = self.db.transaction()?;
        put_record(&tx, record)?;
        tx.execute(
            "UPDATE jobs SET state='succeeded',lease_until=NULL,body=?2 WHERE id=?1",
            params![job.id, encode(&done)?],
        )?;
        bump(&tx)?;
        tx.commit()?;
        Ok(())
    }
    #[cfg(test)]
    pub fn claim(&mut self, at: i64) -> Result<Option<Job>> {
        self.claim_ready(at, true)
    }
    /// The next due job. Reminders and notifications go first; then everything the person asked
    /// for one at a time ("Draft with AI", a summary, notes for one meeting) and the rest; then
    /// the notes of Make notes for all (`payload.batch`); background Claude work (automation runs
    /// and automatic meeting notes, keyed `meeting_notes:auto:…`) goes last. Claude work
    /// (drafts, summaries, automation runs, meeting notes) runs two at a time, of which at most
    /// one is background work, so a burst of automations, of meetings ending together or of a
    /// week's notes never holds up "Draft with AI", a summary or notes for one meeting.
    pub fn claim_ready(&mut self, at: i64, allow_sync: bool) -> Result<Option<Job>> {
        let tx = self.db.transaction()?;
        // Ambiguous OS/network dispatch is never automatically repeated after a crash.
        tx.execute("UPDATE jobs SET state='failed',body=json_set(body,'$.state','failed','$.result','Interrupted after dispatch; check Activity before retrying') WHERE state='running' AND lease_until<?1 AND json_extract(body,'$.kind') IN ('send','notification','reminder','twin_reply')",[at])?;
        tx.execute("UPDATE jobs SET state='failed',body=json_set(body,'$.state','failed','$.result','Interrupted while posting; the post may already be out. Check the conversation before running it again.') WHERE state='running' AND lease_until<?1 AND json_extract(body,'$.kind')='automation_run' AND json_extract(body,'$.payload.dispatchStartedAt') IS NOT NULL",[at])?;
        tx.execute("UPDATE jobs SET state='queued',body=json_set(body,'$.state','queued','$.leaseUntil',NULL) WHERE state='running' AND lease_until<?1",[at])?;
        // Background work goes last: automation runs, Reply Twin, meaning batches and automatic
        // notes one at a time, and the checks of a catch-up (`transcript_check:missed:`) two at a time, so a
        // backlog after a long break never fills the pool or holds up what the person asked for.
        let raw: Option<String> = tx
            .query_row(
                "SELECT body FROM jobs WHERE state='queued' AND due_at<=?1 AND (?2 OR json_extract(body,'$.kind')!='sync') AND (json_extract(body,'$.kind')!='calendar_window' OR NOT EXISTS(SELECT 1 FROM jobs busy WHERE busy.state='running' AND busy.lease_until>=?1 AND json_extract(busy.body,'$.kind')='calendar_window')) AND (json_extract(body,'$.kind') NOT IN ('ai_draft','ai_summarize','automation_run','meeting_notes','twin_reply','meaning_judge') OR (SELECT count(*) FROM jobs busy WHERE busy.state='running' AND busy.lease_until>=?1 AND json_extract(busy.body,'$.kind') IN ('ai_draft','ai_summarize','automation_run','meeting_notes','twin_reply','meaning_judge'))<2) AND (NOT (json_extract(body,'$.kind') IN ('automation_run','twin_reply','meaning_judge') OR json_extract(body,'$.key') LIKE 'meeting_notes:auto:%') OR NOT EXISTS(SELECT 1 FROM jobs busy WHERE busy.state='running' AND busy.lease_until>=?1 AND (json_extract(busy.body,'$.kind') IN ('automation_run','twin_reply','meaning_judge') OR json_extract(busy.body,'$.key') LIKE 'meeting_notes:auto:%'))) AND (json_extract(body,'$.key') NOT LIKE 'transcript_check:missed:%' OR (SELECT count(*) FROM jobs busy WHERE busy.state='running' AND busy.lease_until>=?1 AND json_extract(busy.body,'$.key') LIKE 'transcript_check:missed:%')<2) ORDER BY CASE WHEN json_extract(body,'$.kind') IN ('notification','reminder') THEN 0 WHEN json_extract(body,'$.kind') IN ('automation_run','twin_reply','meaning_judge') OR json_extract(body,'$.key') LIKE 'meeting_notes:auto:%' OR json_extract(body,'$.key') LIKE 'transcript_check:missed:%' THEN 3 WHEN json_extract(body,'$.kind')='meeting_notes' AND json_extract(body,'$.payload.batch')=1 THEN 2 ELSE 1 END,due_at LIMIT 1",
                params![at,allow_sync],
                |r| r.get(0),
            )
            .optional()?;
        let mut job = match raw {
            Some(v) => decode::<Job>(v)?,
            None => {
                tx.commit()?;
                return Ok(None);
            }
        };
        job.state = "running".into();
        job.attempts += 1;
        job.lease_until = Some(at + 300);
        tx.execute(
            "UPDATE jobs SET state='running',lease_until=?2,body=?3 WHERE id=?1 AND state='queued'",
            params![job.id, job.lease_until, encode(&job)?],
        )?;
        tx.commit()?;
        Ok(Some(job))
    }
    pub fn policy(&self, wid: Option<&str>, cid: Option<&str>) -> Result<Value> {
        let w = wid.map(|s| self.workspace(s)).transpose()?;
        let c = cid.map(|s| self.connection(s)).transpose()?;
        Ok(
            json!({"workspaceRevision":w.as_ref().map(|w|w.access_revision),"generation":c.as_ref().map(|c|c.generation),"policyRevision":c.as_ref().map(|c|c.policy_revision),"sourceRevision":if wid.is_none(){c.as_ref().map(|c|c.source_revision)}else{None}}),
        )
    }
    pub fn validate_claim(&self, c: &Connection) -> Result<()> {
        if self.settings()?.active_connection.as_deref() != Some(&c.id) {
            return Err(WorkspaceError::new(
                "cancelled",
                "The active Microsoft account changed.",
            ));
        }
        if let Some((id, attempt)) = &c.job_fence {
            let job = self
                .jobs_by_id(&[id.as_str()])?
                .into_iter()
                .next()
                .ok_or_else(|| WorkspaceError::new("cancelled", "Job no longer exists."))?;
            if job.state != "running"
                || job.attempts != *attempt
                || job.lease_until.unwrap_or(0) < now()
            {
                return Err(WorkspaceError::new(
                    "cancelled",
                    "The job claim is no longer active.",
                ));
            }
            self.check_policy(
                job.workspace_id.as_deref(),
                job.connection_id.as_deref(),
                &job.policy,
            )?;
        }
        Ok(())
    }
    /// Extends the lease of a running job owned by `(id, attempt)` if it has not been cancelled
    /// or reclaimed.
    pub fn renew_claim(&mut self, id: &str, attempt: i64, lease_secs: i64) -> Result<bool> {
        let until = now() + lease_secs;
        let updated = self.db.execute(
            "UPDATE jobs SET lease_until=?2,body=json_set(body,'$.leaseUntil',?2) WHERE id=?1 AND state='running' AND json_extract(body,'$.attempts')=?3",
            params![id, until, attempt],
        )?;
        Ok(updated > 0)
    }
    /// The workspace, account and source message of a claimed AI job, after checking that
    /// the claim is still held, access is unchanged and the source may still be read.
    pub fn ai_job_source(&self, job: &Job) -> Result<(Workspace, Connection, Record)> {
        self.check_claim(&job.id, job.attempts)?;
        self.check_policy(
            job.workspace_id.as_deref(),
            job.connection_id.as_deref(),
            &job.policy,
        )?;
        let wid = job
            .workspace_id
            .as_deref()
            .ok_or_else(|| WorkspaceError::new("cancelled", "Missing AI workspace."))?;
        let cid = job
            .connection_id
            .as_deref()
            .ok_or_else(|| WorkspaceError::new("cancelled", "Missing AI account."))?;
        let w = self.workspace(wid)?;
        let c = self.connection(cid)?;
        let source = self
            .record(
                "message",
                required(&job.payload["request"], "sourceId", 2000)?,
                Some(cid),
                None,
            )
            .map_err(|_| {
                WorkspaceError::new("cancelled", "This conversation is no longer available.")
            })?;
        if !source_available(&source)
            || !record_selected(&source, &w)
            || !source_permitted(&source, &c)
        {
            return Err(WorkspaceError::new(
                "cancelled",
                "This conversation is no longer available.",
            ));
        }
        Ok((w, c, source))
    }
    pub fn check_claim(&self, id: &str, attempt: i64) -> Result<()> {
        let valid:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=?1 AND state='running' AND lease_until>=?2 AND json_extract(body,'$.attempts')=?3)",params![id,now(),attempt],|r|r.get(0))?;
        if !valid {
            return Err(WorkspaceError::new(
                "cancelled",
                "The job claim is no longer active.",
            ));
        }
        Ok(())
    }
    pub fn check_policy(&self, wid: Option<&str>, cid: Option<&str>, policy: &Value) -> Result<()> {
        if self.policy(wid, cid)? != *policy {
            return Err(WorkspaceError::new(
                "cancelled",
                "Access or source selection changed.",
            ));
        }
        if let Some(wid) = wid {
            let w = self.workspace(wid)?;
            if w.archived {
                return Err(WorkspaceError::new(
                    "archived",
                    "Restore this workspace before running actions.",
                ));
            }
        }
        if let Some(cid) = cid {
            let s = self.settings()?;
            let c = self.connection(cid)?;
            if c.status != "connected" || s.active_connection.as_deref() != Some(cid) {
                return Err(WorkspaceError::new(
                    "needs_login",
                    "This Microsoft connection is unavailable.",
                ));
            }
            if let Some(wid) = wid {
                if self.workspace(wid)?.connection_id.as_deref() != Some(cid) {
                    return Err(WorkspaceError::new(
                        "permission_required",
                        "This workspace is bound to another account.",
                    ));
                }
            }
        }
        Ok(())
    }
}
/// The automation runs of workspace ?1 that account ?2 may see, of automation ?3 when it is not
/// NULL: a run that read an account's mail and calendar shows only while that account does.
const VISIBLE_RUNS: &str = "SELECT rowid AS rid, id, updated_at, json_extract(body,'$.automationId') AS automation, CAST(json_extract(body,'$.startedAt') AS INTEGER) AS started, EXISTS(SELECT 1 FROM json_each(body,'$.delivered') WHERE value='today') AS today FROM records WHERE kind='automation_run' AND connection_id='' AND workspace_id=?1 AND (json_extract(body,'$.connectionId') IS NULL OR json_extract(body,'$.connectionId')=?2) AND (?3 IS NULL OR json_extract(body,'$.automationId')=?3)";
/// The connection a workspace shows: `connection` while it is connected and `w` is bound to it.
fn shown_account<'a>(connection: Option<&'a Connection>, w: &Workspace) -> Option<&'a Connection> {
    connection.filter(|c| c.status == "connected" && w.connection_id.as_ref() == Some(&c.id))
}
/// Keeps the newest [`AUTOMATION_RUNS_KEPT`] runs of one automation, or of every automation.
fn prune_automation_runs(db: &Sqlite, automation_id: Option<&str>) -> Result<()> {
    db.execute(
        "DELETE FROM records WHERE rowid IN (SELECT rowid FROM (SELECT rowid, row_number() OVER (PARTITION BY json_extract(body,'$.automationId') ORDER BY updated_at DESC, id DESC) AS n FROM records WHERE kind='automation_run' AND (?1 IS NULL OR json_extract(body,'$.automationId')=?1)) WHERE n>?2)",
        params![automation_id, AUTOMATION_RUNS_KEPT],
    )?;
    Ok(())
}
fn bump(tx: &Transaction<'_>) -> Result<()> {
    tx.execute("UPDATE meta SET revision=revision+1 WHERE id=1", [])?;
    Ok(())
}
/// Whether `r` is stored already with this source and body.
fn same_body(tx: &Transaction<'_>, r: &Record) -> Result<bool> {
    let stored: Option<(String, String)> = tx
        .query_row(
            "SELECT source,body FROM records WHERE id=?1 AND kind=?2 AND connection_id=?3 AND workspace_id=?4",
            params![r.id, r.kind, r.connection_id.as_deref().unwrap_or(""), r.workspace_id.as_deref().unwrap_or("")],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(stored.is_some_and(|(source, body)| {
        source == r.source && body == encode(&r.data).unwrap_or_default()
    }))
}
/// What Connect itself writes into a stored provider message, which a sync round keeps: the
/// Twin marks a channel thread it found relevant (`twin/engine.rs`), and a relevance flow names
/// itself on a post it kept (`automations/relevance.rs` `mark_kept`); the Inbox lane follows.
const LOCAL_MESSAGE_FIELDS: &[&str] = &["twinRelevant", "keptBy"];
/// `r` as stored now: its revision and body.
fn stored_body(tx: &Transaction<'_>, r: &Record) -> Result<Option<(String, Value)>> {
    let stored: Option<(String, String)> = tx
        .query_row(
            "SELECT revision,body FROM records WHERE id=?1 AND kind=?2 AND connection_id=?3 AND workspace_id=?4",
            params![r.id, r.kind, r.connection_id.as_deref().unwrap_or(""), r.workspace_id.as_deref().unwrap_or("")],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(stored.and_then(|(revision, body)| {
        serde_json::from_str(&body)
            .ok()
            .map(|body| (revision, body))
    }))
}
/// Whether `r` is stored already with this revision (a provider's change key).
fn same_revision(tx: &Transaction<'_>, r: &Record) -> Result<bool> {
    let stored: Option<String> = tx
        .query_row(
            "SELECT revision FROM records WHERE id=?1 AND kind=?2 AND connection_id=?3 AND workspace_id=?4",
            params![r.id, r.kind, r.connection_id.as_deref().unwrap_or(""), r.workspace_id.as_deref().unwrap_or("")],
            |row| row.get(0),
        )
        .optional()?;
    Ok(stored.as_deref() == Some(r.revision.as_str()))
}
fn put_record(tx: &Transaction<'_>, r: &Record) -> Result<()> {
    tx.execute("INSERT INTO records VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(id,kind,connection_id,workspace_id) DO UPDATE SET source=excluded.source,revision=excluded.revision,updated_at=excluded.updated_at,body=excluded.body",params![r.id,r.kind,r.connection_id.as_deref().unwrap_or(""),r.workspace_id.as_deref().unwrap_or(""),r.source,r.revision,r.updated_at,encode(&r.data)?])?;
    Ok(())
}
fn record_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Record> {
    let cid: String = row.get(2)?;
    let wid: String = row.get(3)?;
    let body: String = row.get(7)?;
    Ok(Record {
        id: row.get(0)?,
        kind: row.get(1)?,
        connection_id: (!cid.is_empty()).then_some(cid),
        workspace_id: (!wid.is_empty()).then_some(wid),
        source: row.get(4)?,
        revision: row.get(5)?,
        updated_at: row.get(6)?,
        data: serde_json::from_str(&body).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
        })?,
    })
}
/// Automatic sources (`{"all":true}`): every catalog calendar, Outlook mail and recent Teams chats.
pub fn sources_all(sources: &Value) -> bool {
    sources["all"] == true
}
/// A legacy explicit selection with nothing ticked (or no selection at all).
pub fn sources_empty(sources: &Value) -> bool {
    !sources_all(sources)
        && sources["calendars"].as_array().is_none_or(|a| a.is_empty())
        && sources["chats"].as_array().is_none_or(|a| a.is_empty())
        && sources["mail"] != true
}
pub fn record_selected(r: &Record, w: &Workspace) -> bool {
    if r.workspace_id.as_deref() == Some(&w.id) && (r.connection_id.is_none() || r.kind == "action")
    {
        return true;
    }
    if r.kind == "catalog" {
        return true;
    }
    if sources_all(&w.sources)
        && (r.source.starts_with("calendar:")
            || r.source.starts_with("chat:")
            || r.source.starts_with("channel:")
            || r.source.starts_with("mail:"))
    {
        return true;
    }
    if r.source.starts_with("calendar:") {
        return w.sources["calendars"].as_array().is_some_and(|a| {
            a.iter()
                .any(|v| v.as_str() == r.source.strip_prefix("calendar:"))
        });
    }
    if r.source.starts_with("chat:") {
        return w.sources["chats"].as_array().is_some_and(|a| {
            a.iter()
                .any(|v| v.as_str() == r.source.strip_prefix("chat:"))
        });
    }
    if r.source.starts_with("channel:") {
        return w.sources["channels"].as_array().is_some_and(|a| {
            a.iter()
                .any(|v| v.as_str() == r.source.strip_prefix("channel:"))
        });
    }
    if r.source.starts_with("mail:") {
        return w.sources["mail"].as_bool().unwrap_or(false);
    }
    matches!(r.kind.as_str(), "incident" | "action")
}
pub fn source_available(record: &Record) -> bool {
    record.data["unavailable"] != true && record.data["deleted"] != true
}
/// The catalog record that says which chats are one-to-one (see `commit_chat_catalog`).
pub const CHAT_LANES: &str = "chat_lanes";

/// The ids of the one-to-one chats in a chats catalog, sorted.
fn one_to_one_chats(catalog: &Value) -> Value {
    let mut ids: Vec<&str> = catalog["values"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|chat| chat["chatType"] == "oneOnOne")
        .filter_map(|chat| chat["id"].as_str())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    json!(ids)
}

pub fn source_permitted(r: &Record, c: &Connection) -> bool {
    if r.kind == "catalog" && (r.id == "chats" || r.id == CHAT_LANES) {
        return super::graph::permitted(c, "chats");
    }
    if r.kind == "catalog" && r.id == "channels" {
        return super::graph::permitted(c, "channels");
    }
    if r.kind == "catalog" && r.id == "calendars" {
        return super::graph::permitted(c, "calendar");
    }
    if r.source.starts_with("calendar:") {
        super::graph::permitted(c, "calendar")
    } else if r.source.starts_with("mail:") {
        super::graph::permitted(c, "mail")
    } else if r.source.starts_with("chat:") {
        super::graph::permitted(c, "chats")
    } else if r.source.starts_with("channel:") {
        super::graph::permitted(c, "channels")
    } else {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unselected_provider_volume_never_hides_local_notes() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let mut note = item(
            "a",
            "my-note",
            "note",
            "local",
            json!({"text":"Keep this local note"}),
        );
        note.connection_id = None;
        note.workspace_id = Some("personal".into());
        note.updated_at = 0;
        r.put_record(&note).unwrap();
        r.db.execute_batch("WITH RECURSIVE n(x) AS (VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<10001) INSERT INTO records SELECT 'unselected-'||x,'message','a','','chat:unselected','v1',100,'{\"text\":\"not selected\"}' FROM n;").unwrap();
        let s = r.snapshot().unwrap();
        assert!(s.records.iter().any(|r| r.id == "my-note"));
        assert!(!s.records.iter().any(|r| r.source == "chat:unselected"));
    }
    #[test]
    fn archiving_in_one_workspace_preserves_another_workspaces_open_item() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let mut b = r.workspace("personal").unwrap();
        b.id = "second".into();
        b.is_default = false;
        r.save_workspace(&b).unwrap();
        r.put_record(&item(
            "a",
            "shared",
            "message",
            "chat:chat-a",
            json!({"text":"Shared follow-up"}),
        ))
        .unwrap();
        let mut decision = item(
            "a",
            "shared",
            "decision",
            "chat:chat-a",
            json!({"lifecycle":"archived"}),
        );
        decision.workspace_id = Some("personal".into());
        r.put_record(&decision).unwrap();
        r.commit_sync(&c, "chat:chat-a", &[], &[], None, true)
            .unwrap();
        assert!(r.record("message", "shared", Some("a"), None).is_ok());
        decision.workspace_id = Some("second".into());
        r.put_record(&decision).unwrap();
        r.commit_sync(&c, "chat:chat-a", &[], &[], None, true)
            .unwrap();
        assert!(r.record("message", "shared", Some("a"), None).is_err());
    }
    #[test]
    fn presentation_changes_preserve_armed_reminder_policy() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let policy = r.policy(Some("personal"), Some("a")).unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.name = "Renamed".into();
        w.color = "#123456".into();
        w.layout.reverse();
        w.revision += 1;
        r.save_workspace(&w).unwrap();
        r.check_policy(Some("personal"), Some("a"), &policy)
            .unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.sources["mail"] = false.into();
        r.save_workspace(&w).unwrap();
        assert!(r
            .check_policy(Some("personal"), Some("a"), &policy)
            .is_err());
    }
    #[test]
    fn saved_provider_results_cannot_replay_after_account_switch_or_purge() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let request = Request {
            op: Operation::ActionPrepare,
            workspace_id: Some("personal".into()),
            expected_revision: Some(r.revision().unwrap()),
            operation_id: Some(id()),
            data: json!({"body":"QA"}),
        };
        assert!(r.check_request(&request).unwrap());
        let opid = request.operation_id.as_deref().unwrap();
        r.finish_operation(opid, &json!({"review":"account-a-content"}))
            .unwrap();
        assert!(!r.check_request(&request).unwrap());
        let b = connection("b");
        r.save_connection(&b).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some("b".into());
        r.settings_update(&s).unwrap();
        assert!(r.check_request(&request).is_err());
        r.purge_connection("a", false).unwrap();
        assert!(r.operation_result(opid).is_err());
    }
    #[test]
    fn source_removal_hides_derived_workspace_records() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let mut draft = item(
            "a",
            "ai-draft",
            "draft",
            "chat:chat-a",
            json!({"text":"Derived source text"}),
        );
        draft.workspace_id = Some("personal".into());
        r.put_record(&draft).unwrap();
        assert!(r
            .snapshot()
            .unwrap()
            .records
            .iter()
            .any(|r| r.id == "ai-draft"));
        let mut w = r.workspace("personal").unwrap();
        w.sources["chats"] = json!([]);
        r.save_workspace(&w).unwrap();
        assert!(!r
            .snapshot()
            .unwrap()
            .records
            .iter()
            .any(|r| r.id == "ai-draft"));
    }
    #[test]
    fn delta_tombstones_are_window_scoped_and_cursor_is_atomic() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        r.put_record(&item(
            "a",
            "outside",
            "event",
            "calendar:primary",
            json!({"start":"2027-02-01T09:00:00Z","end":"2027-02-01T10:00:00Z"}),
        ))
        .unwrap();
        let start = super::super::graph::timestamp("2026-11-16T00:00:00Z");
        r.commit_calendar_round(
            &c,
            "calendar:primary",
            &[],
            &["outside".into()],
            CalendarRound {
                window: (start, start + 86400),
                full: false,
                cursor_key: "window:nov",
                cursor: Some("cursor-2"),
            },
        )
        .unwrap();
        assert!(r.record("event", "outside", Some("a"), None).is_ok());
        assert_eq!(
            r.cursor("a", "window:nov").unwrap().as_deref(),
            Some("cursor-2")
        );
        let mut changed = c.clone();
        changed.policy_revision += 1;
        r.save_connection(&changed).unwrap();
        assert!(r
            .commit_calendar_round(
                &c,
                "calendar:primary",
                &[],
                &[],
                CalendarRound {
                    window: (start, start + 86400),
                    full: false,
                    cursor_key: "window:nov",
                    cursor: Some("cursor-3")
                }
            )
            .is_err());
        assert_eq!(
            r.cursor("a", "window:nov").unwrap().as_deref(),
            Some("cursor-2")
        );
    }
    #[test]
    fn unresolved_untriaged_messages_survive_rolling_sync() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        r.put_record(&item(
            "a",
            "untriaged",
            "message",
            "chat:chat-a",
            json!({"text":"still waiting","at":now()-86400*31}),
        ))
        .unwrap();
        r.commit_sync(&c, "chat:chat-a", &[], &[], None, true)
            .unwrap();
        assert!(r.record("message", "untriaged", Some("a"), None).is_ok());
    }
    #[test]
    fn cancellation_and_claim_fencing_block_late_commits() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let mut c = connection("a");
        bind(&mut r, &c);
        let j = Job {
            id: id(),
            kind: "sync".into(),
            key: id(),
            state: "queued".into(),
            workspace_id: None,
            connection_id: Some(c.id.clone()),
            due_at: now(),
            lease_until: None,
            attempts: 0,
            policy: r.policy(None, Some(&c.id)).unwrap(),
            payload: json!({}),
            result: None,
            error_class: None,
            error_code: None,
        };
        r.enqueue(&j).unwrap();
        let mut claim = r.claim(now()).unwrap().unwrap();
        c.job_fence = Some((claim.id.clone(), claim.attempts));
        r.validate_claim(&c).unwrap();
        claim.state = "cancelled".into();
        r.save_job(&claim).unwrap();
        assert_eq!(
            r.check_claim(&claim.id, claim.attempts).unwrap_err().code,
            "cancelled"
        );
        assert!(r
            .commit_sync(&c, "chat:chat-a", &[], &[], None, true)
            .is_err());
    }
    fn connection(cid: &str) -> Connection {
        Connection {
            id: cid.into(),
            account_key: cid.into(),
            display_name: "QA".into(),
            email: "qa@example.test".into(),
            user_id: cid.into(),
            generation: 1,
            policy_revision: 1,
            source_revision: 0,
            scopes: vec![
                "Calendars.Read".into(),
                "Mail.Read".into(),
                "Chat.Read".into(),
            ],
            enabled: vec!["calendar".into(), "mail".into(), "chats".into()],
            status: "connected".into(),
            ..Default::default()
        }
    }
    fn bind_all(r: &mut Repository, c: &Connection) {
        bind(r, c);
        let mut w = r.workspace("personal").unwrap();
        w.sources = json!({"all":true});
        r.save_workspace(&w).unwrap();
    }
    fn workspace_with(sources: Value) -> Workspace {
        Workspace {
            id: "w".into(),
            name: "W".into(),
            color: "#2297f6".into(),
            archived: false,
            is_default: false,
            connection_id: Some("a".into()),
            revision: 0,
            access_revision: 0,
            profile_revision: 0,
            sources,
            layout: vec![],
            widget_widths: json!({}),
            today: json!({}),
        }
    }
    #[test]
    fn automatic_sources_select_every_provider_source_and_legacy_form_still_works() {
        let all = workspace_with(json!({"all":true}));
        let legacy =
            workspace_with(json!({"calendars":["primary"],"chats":["chat-a"],"mail":false}));
        for source in ["calendar:any", "chat:any", "mail:inbox", "mail:sentitems"] {
            let r = item("a", "x", "message", source, json!({}));
            assert!(record_selected(&r, &all), "{source}");
        }
        assert!(record_selected(
            &item("a", "x", "event", "calendar:primary", json!({})),
            &legacy
        ));
        assert!(!record_selected(
            &item("a", "x", "event", "calendar:other", json!({})),
            &legacy
        ));
        assert!(!record_selected(
            &item("a", "x", "message", "mail:inbox", json!({})),
            &legacy
        ));
        assert!(!record_selected(
            &item("a", "x", "message", "chat:any", json!({})),
            &workspace_with(json!({"all":false}))
        ));
        assert!(sources_empty(
            &json!({"calendars":[],"mail":false,"chats":[]})
        ));
        assert!(sources_empty(&json!({})));
        assert!(!sources_empty(&json!({"all":true})));
        assert!(!sources_empty(&json!({"mail":true})));
    }
    #[test]
    fn automatic_sources_include_provider_records_in_snapshot_and_account_queries() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind_all(&mut r, &c);
        for (rid, kind, source) in [
            ("m", "message", "mail:inbox"),
            ("s", "message", "mail:sentitems"),
            ("t", "message", "chat:never-ticked"),
            ("e", "event", "calendar:never-ticked"),
        ] {
            r.put_record(&item(
                "a",
                rid,
                kind,
                source,
                json!({"text":"x","at":now(),"start":"2026-11-16T09:00:00Z","end":"2026-11-16T10:00:00Z"}),
            ))
            .unwrap();
        }
        let snap = r.snapshot().unwrap();
        assert!(snap.available);
        for rid in ["m", "s", "t", "e"] {
            assert!(snap.records.iter().any(|r| r.id == rid), "snapshot {rid}");
        }
        let rows = r.account_workspace_records("a", "personal").unwrap();
        for rid in ["m", "s", "t", "e"] {
            assert!(rows.iter().any(|r| r.id == rid), "account {rid}");
        }
        // Another account's records stay out even with automatic sources.
        r.put_record(&item("b", "other", "message", "mail:inbox", json!({})))
            .unwrap();
        assert!(!r
            .account_workspace_records("a", "personal")
            .unwrap()
            .iter()
            .any(|r| r.id == "other"));
    }
    #[test]
    fn automatic_sources_reconcile_keeps_items_another_workspace_still_wants() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let mut second = r.workspace("personal").unwrap();
        second.id = "second".into();
        second.is_default = false;
        second.sources = json!({"all":true});
        r.save_workspace(&second).unwrap();
        let c = r.connection("a").unwrap();
        r.put_record(&item("a", "kept", "message", "chat:unticked", json!({})))
            .unwrap();
        let mut decision = item(
            "a",
            "kept",
            "decision",
            "chat:unticked",
            json!({"lifecycle":"archived"}),
        );
        decision.workspace_id = Some("personal".into());
        r.put_record(&decision).unwrap();
        r.commit_sync(&c, "chat:unticked", &[], &[], None, true)
            .unwrap();
        assert!(r.record("message", "kept", Some("a"), None).is_ok());
    }
    #[test]
    fn open_binds_default_workspace_to_active_connection_once() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        let c = connection("a");
        r.save_connection(&c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some("a".into());
        r.settings_update(&s).unwrap();
        drop(r);
        let mut r = Repository::open(&path).unwrap();
        let w = r.workspace("personal").unwrap();
        assert_eq!(w.connection_id.as_deref(), Some("a"));
        assert_eq!(w.sources, json!({"all":true}));
        assert!(!r.bind_default_to_active().unwrap());
        // A legacy explicit selection (one Teams chat, picked in the old Settings) upgrades too.
        let mut legacy = w.clone();
        legacy.sources = json!({"calendars":["primary"],"mail":false,"chats":["one-chat"]});
        r.save_workspace(&legacy).unwrap();
        drop(r);
        let mut r = Repository::open(&path).unwrap();
        assert_eq!(
            r.workspace("personal").unwrap().sources,
            json!({"all":true})
        );
        assert!(!r.bind_default_to_active().unwrap());
    }
    #[test]
    fn sign_in_auto_bind_makes_every_same_account_workspace_automatic() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let base = r.workspace("personal").unwrap();
        for (wid, cid, sources, archived) in [
            (
                "unbound",
                None,
                json!({"calendars":[],"mail":false,"chats":[]}),
                false,
            ),
            (
                "explicit",
                Some("a"),
                json!({"calendars":["primary"],"mail":true,"chats":[]}),
                false,
            ),
            (
                "empty",
                Some("a"),
                json!({"calendars":[],"mail":false,"chats":[]}),
                false,
            ),
            ("foreign", Some("b"), json!({"all":true}), false),
            ("archived", None, json!({}), true),
        ] {
            let mut w = base.clone();
            w.id = wid.into();
            w.is_default = false;
            w.connection_id = cid.map(String::from);
            w.sources = sources;
            w.archived = archived;
            r.save_workspace(&w).unwrap();
        }
        r.auto_bind("a").unwrap();
        let get = |id: &str| r.workspace(id).unwrap();
        assert_eq!(get("personal").sources, json!({"all":true}));
        assert_eq!(get("unbound").connection_id.as_deref(), Some("a"));
        assert_eq!(get("unbound").sources, json!({"all":true}));
        assert_eq!(get("explicit").sources, json!({"all":true}));
        assert_eq!(get("empty").sources, json!({"all":true}));
        assert_eq!(get("foreign").connection_id.as_deref(), Some("b"));
        assert!(get("archived").connection_id.is_none());
        r.auto_bind("b").unwrap();
        assert_eq!(
            r.workspace("personal").unwrap().connection_id.as_deref(),
            Some("b")
        );
    }
    #[test]
    fn automatic_calendar_selection_reads_the_catalog() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind_all(&mut r, &c);
        let values: Vec<Value> = (0..40).map(|n| json!({"id":format!("cal-{n}")})).collect();
        r.put_record(&item(
            "a",
            "calendars",
            "catalog",
            "catalog",
            json!({"values":values}),
        ))
        .unwrap();
        let w = r.workspace("personal").unwrap();
        let ids = r.workspace_calendars(&w, "a");
        assert_eq!(ids.len(), 30);
        assert_eq!(ids[0], "cal-0");
        let legacy = workspace_with(json!({"calendars":["primary"]}));
        assert_eq!(r.workspace_calendars(&legacy, "a"), vec!["primary"]);
    }
    fn bind(r: &mut Repository, c: &Connection) {
        r.save_connection(c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        r.settings_update(&s).unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some(c.id.clone());
        w.sources = json!({"calendars":["primary"],"chats":["chat-a","chat-b"],"mail":true});
        r.save_workspace(&w).unwrap();
        r.save_connection(c).unwrap();
    }
    fn item(cid: &str, rid: &str, kind: &str, source: &str, data: Value) -> Record {
        Record {
            id: rid.into(),
            kind: kind.into(),
            connection_id: Some(cid.into()),
            workspace_id: None,
            source: source.into(),
            revision: "v1".into(),
            updated_at: now(),
            data,
        }
    }
    fn local_note(id: &str) -> Record {
        let mut note = item("", id, "note", "local", json!({"text": id}));
        note.connection_id = None;
        note.workspace_id = Some("personal".into());
        note
    }
    fn test_job(id: &str) -> Job {
        Job {
            id: id.into(),
            kind: "sync".into(),
            key: id.into(),
            state: "queued".into(),
            workspace_id: None,
            connection_id: None,
            due_at: now(),
            lease_until: None,
            attempts: 0,
            policy: json!({}),
            payload: json!({}),
            result: None,
            error_class: None,
            error_code: None,
        }
    }
    #[test]
    fn writes_log_one_row_per_record_with_the_revision_before_their_bump() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let before = r.revision().unwrap();
        r.put_record(&local_note("n1")).unwrap();
        assert_eq!(r.revision().unwrap(), before + 1);
        assert_eq!(
            r.changes_since_rows(before).unwrap(),
            vec![ChangeRow {
                revision: before,
                tbl: "record".into(),
                kind: "note".into(),
                id: "n1".into(),
                connection_id: "".into(),
                workspace_id: "personal".into(),
                deleted: false,
                conversation: None,
            }]
        );
    }
    #[test]
    fn deletes_and_job_changes_are_logged() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        r.put_record(&local_note("n1")).unwrap();
        r.delete_local("note", "n1", "personal").unwrap();
        let rows = r.changes_since_rows(0).unwrap();
        assert_eq!(rows.len(), 1, "the newest row of a key: {rows:?}");
        assert!(rows[0].deleted && rows[0].id == "n1");
        let mut job = test_job("j1");
        r.enqueue(&job).unwrap();
        job.state = "succeeded".into();
        r.save_job(&job).unwrap();
        let jobs: Vec<ChangeRow> = r
            .changes_since_rows(0)
            .unwrap()
            .into_iter()
            .filter(|c| c.tbl == "job")
            .collect();
        assert_eq!(jobs.len(), 1);
        assert!(!jobs[0].deleted && jobs[0].id == "j1" && jobs[0].kind.is_empty());
        r.db.execute("DELETE FROM jobs WHERE id='j1'", []).unwrap();
        assert!(r
            .changes_since_rows(0)
            .unwrap()
            .iter()
            .any(|c| c.tbl == "job" && c.id == "j1" && c.deleted));
    }
    #[test]
    fn changes_since_a_snapshot_are_the_writes_after_it() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        r.put_record(&local_note("n0")).unwrap();
        let at = r.snapshot().unwrap().revision;
        r.put_record(&local_note("n1")).unwrap();
        r.put_record(&local_note("n2")).unwrap();
        let ids: Vec<String> = r
            .changes_since_rows(at)
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect();
        assert_eq!(ids, ["n1", "n2"]);
        assert!(r.changes_since_rows(at + 4).unwrap().is_empty());
    }
    #[test]
    fn pruning_keeps_the_newest_and_raises_changes_from() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        for i in 0..10 {
            r.put_record(&local_note(&format!("n{i}"))).unwrap();
        }
        let current = r.revision().unwrap();
        assert_eq!(r.prune_changes(3, 3600, now()).unwrap(), 7);
        let kept: Vec<i64> = r
            .changes_since_rows(0)
            .unwrap()
            .into_iter()
            .map(|c| c.revision)
            .collect();
        assert_eq!(kept, [current - 3, current - 2, current - 1]);
        assert_eq!(r.changes_from().unwrap(), current - 3);
        // Older than the time kept: gone whatever their revision (whichever keeps less).
        r.put_record(&local_note("n10")).unwrap();
        assert_eq!(r.prune_changes(1_000_000, 0, now() + 10).unwrap(), 4);
        assert_eq!(r.changes_from().unwrap(), r.revision().unwrap());
    }
    #[test]
    fn an_older_connect_still_opens_the_data_folder() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("db");
        drop(Repository::open(&path).unwrap());
        // Every build before the change log runs this in its init.
        let db = Sqlite::open(&path).unwrap();
        db.execute(
            "INSERT OR IGNORE INTO meta VALUES(1,0,?1)",
            [encode(&Settings::default()).unwrap()],
        )
        .expect("an older build's init");
        // A folder opened by an earlier build of this branch (meta.changes_from) is mended.
        db.execute_batch(
            "ALTER TABLE meta ADD COLUMN changes_from INTEGER; UPDATE meta SET changes_from=3;",
        )
        .unwrap();
        drop(db);
        let r = Repository::open(&path).unwrap();
        let columns: i64 =
            r.db.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('meta')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(columns, 3);
        assert_eq!(r.changes_from().unwrap(), 3, "its value is kept");
    }
    #[test]
    fn a_catalog_written_again_unchanged_logs_nothing() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let catalog = item(
            "a",
            "calendars",
            "catalog",
            "catalog",
            json!({"values": [{"id": "cal-1"}]}),
        );
        r.commit_sync(
            &c,
            "catalog",
            std::slice::from_ref(&catalog),
            &[],
            None,
            false,
        )
        .unwrap();
        let at = r.revision().unwrap();
        let mut again = catalog.clone();
        again.revision = "another".into();
        again.updated_at += 60;
        r.commit_sync(&c, "catalog", &[again.clone()], &[], None, false)
            .unwrap();
        r.commit_chat_catalog(
            &c,
            &item("a", "chats", "catalog", "catalog", json!({"values": []})),
            None,
        )
        .unwrap();
        r.commit_chat_catalog(
            &c,
            &item("a", "chats", "catalog", "catalog", json!({"values": []})),
            None,
        )
        .unwrap();
        let logged: Vec<String> = r
            .changes_since_rows(at)
            .unwrap()
            .into_iter()
            .map(|c| c.id)
            .collect();
        // The first chats catalog says which chats are one-to-one beside it; neither is written
        // again unchanged.
        assert_eq!(
            logged,
            ["chats", "chat_lanes"],
            "the unchanged calendars catalog is not written again"
        );
        // A changed one is.
        again.data = json!({"values": [{"id": "cal-1"}, {"id": "cal-2"}]});
        r.commit_sync(&c, "catalog", &[again], &[], None, false)
            .unwrap();
        assert!(r
            .changes_since_rows(at)
            .unwrap()
            .iter()
            .any(|c| c.id == "calendars"));
    }
    #[test]
    fn a_calendar_round_writes_only_the_events_that_changed() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let event = |id: &str, title: &str, key: &str| Record {
            id: id.into(),
            kind: "event".into(),
            connection_id: Some("a".into()),
            workspace_id: None,
            source: "calendar:cal-1".into(),
            revision: key.into(),
            updated_at: now(),
            data: json!({"title": title, "start": "2026-11-25T10:00:00Z", "end": "2026-11-25T11:00:00Z"}),
        };
        let window = (1_795_564_800, 1_795_651_200); // 25 Nov 2026, the whole day (UTC)
        let round = |r: &mut Repository, events: &[Record]| {
            r.commit_calendar_round(
                &c,
                "calendar:cal-1",
                events,
                &[],
                CalendarRound {
                    window,
                    full: true,
                    cursor_key: "calendar:cal-1",
                    cursor: None,
                },
            )
            .unwrap()
        };
        round(
            &mut r,
            &[
                event("e1", "Standup", "k1"),
                event("e2", "Review", "k2"),
                event("e4", "Lunch", "k4"),
            ],
        );
        let at = r.revision().unwrap();
        // The next round: e1 the same, e2 changed, e3 new, e4 gone from the calendar.
        round(
            &mut r,
            &[
                event("e1", "Standup", "k1"),
                event("e2", "Review moved", "k2b"),
                event("e3", "Retro", "k3"),
            ],
        );
        let mut logged: Vec<(String, bool)> = r
            .changes_since_rows(at)
            .unwrap()
            .into_iter()
            .filter(|c| c.kind == "event")
            .map(|c| (c.id, c.deleted))
            .collect();
        logged.sort();
        assert_eq!(
            logged,
            [
                ("e2".to_string(), false),
                ("e3".to_string(), false),
                ("e4".to_string(), true)
            ]
        );
        let events: Vec<String> = r
            .provider_records("a", "event")
            .unwrap()
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert!(
            events.contains(&"e1".to_string()) && !events.contains(&"e4".to_string()),
            "{events:?}"
        );
        // A new change key alone is a change: reminders and edits go by it.
        let at = r.revision().unwrap();
        round(
            &mut r,
            &[
                event("e1", "Standup", "k1b"),
                event("e2", "Review moved", "k2b"),
                event("e3", "Retro", "k3"),
            ],
        );
        let logged: Vec<String> = r
            .changes_since_rows(at)
            .unwrap()
            .into_iter()
            .filter(|c| c.kind == "event")
            .map(|c| c.id)
            .collect();
        assert_eq!(logged, ["e1"]);
    }
    #[test]
    fn an_existing_data_folder_gets_the_log_without_a_schema_bump() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("db");
        {
            // A data folder from before the change log.
            let db = Sqlite::open(&path).unwrap();
            db.execute_batch("CREATE TABLE meta (id INTEGER PRIMARY KEY CHECK(id=1), revision INTEGER NOT NULL, settings TEXT NOT NULL);
                CREATE TABLE records (id TEXT NOT NULL, kind TEXT NOT NULL, connection_id TEXT NOT NULL DEFAULT '', workspace_id TEXT NOT NULL DEFAULT '', source TEXT NOT NULL, revision TEXT NOT NULL, updated_at INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY(id,kind,connection_id,workspace_id));
                CREATE TABLE jobs (id TEXT PRIMARY KEY, execution_key TEXT NOT NULL UNIQUE, state TEXT NOT NULL, due_at INTEGER NOT NULL, lease_until INTEGER, body TEXT NOT NULL);
                PRAGMA user_version=1;").unwrap();
            db.execute(
                "INSERT INTO meta VALUES(1,7,?1)",
                [encode(&Settings::default()).unwrap()],
            )
            .unwrap();
        }
        let mut r = Repository::open(&path).unwrap();
        let version: i64 =
            r.db.query_row("PRAGMA user_version", [], |row| row.get(0))
                .unwrap();
        assert_eq!(
            version, 1,
            "no schema bump: an older Connect still opens it"
        );
        let triggers: i64 = r
            .db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='trigger' AND tbl_name IN ('records','jobs')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(triggers, 6);
        assert_eq!(r.changes_from().unwrap(), 7);
        r.put_record(&local_note("n1")).unwrap();
        assert_eq!(r.changes_since_rows(7).unwrap().len(), 1);
    }
    #[test]
    fn chat_pruning_keeps_the_newest_tail_and_anything_acted_on() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        for i in 0..30 {
            r.put_record(&item(
                "a",
                &format!("m{i}"),
                "message",
                "chat:busy",
                json!({"at": 1000 + i}),
            ))
            .unwrap();
        }
        r.put_record(&item("a", "q0", "message", "chat:quiet", json!({"at": 1})))
            .unwrap();
        r.put_record(&item(
            "a",
            "m0",
            "decision",
            "chat:busy",
            json!({"lane":"reply"}),
        ))
        .unwrap();
        let mut draft = item("a", "manual:m1", "draft", "local", json!({"sourceId":"m1"}));
        draft.connection_id = None;
        draft.workspace_id = Some("personal".into());
        r.put_record(&draft).unwrap();
        assert_eq!(r.prune_chat_messages(Some("chat:busy"), 25).unwrap(), 3);
        let kept = |id: &str| r.record("message", id, Some("a"), None).is_ok();
        assert!(kept("m29") && kept("m5"), "newest 25 stay");
        assert!(!kept("m2") && !kept("m4"), "older ones go");
        assert!(kept("m0"), "a message with a decision stays");
        assert!(kept("m1"), "a message with a draft stays");
        assert!(kept("q0"), "other chats are untouched");
        assert_eq!(r.prune_chat_messages(None, 25).unwrap(), 0, "idempotent");
    }
    #[test]
    fn prune_spares_open_item_last_source() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        for i in 0..30 {
            r.put_record(&item(
                "a",
                &format!("m{i}"),
                "message",
                "chat:busy",
                json!({"at": 1000 + i}),
            ))
            .unwrap();
        }
        let tracked = |key: &str, last: &str, done: Option<i64>| {
            let mut t = item(
                "a",
                key,
                "tracked_item",
                "tracked",
                json!({"automationId": "f", "conversationKey": key, "lastSourceId": last}),
            );
            if let Some(at) = done {
                t.data["doneAt"] = at.into();
            }
            t.workspace_id = Some("personal".into());
            t
        };
        r.put_record(&tracked("chat:busy", "m1", None)).unwrap();
        r.put_record(&tracked("chat:other", "m2", Some(5))).unwrap();
        assert_eq!(r.prune_chat_messages(Some("chat:busy"), 25).unwrap(), 4);
        let kept = |id: &str| r.record("message", id, Some("a"), None).is_ok();
        assert!(kept("m1"), "an open item's last message stays");
        assert!(!kept("m2"), "a done item's last message may go");
    }
    #[test]
    fn channel_pruning_keeps_the_newest_of_each_channel_and_anything_acted_on() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let busy = "channel:team-core:19:ops@thread.tacv2";
        for i in 0..30 {
            r.put_record(&item(
                "a",
                &format!("c{i}"),
                "message",
                busy,
                json!({"at": 1000 + i}),
            ))
            .unwrap();
        }
        r.put_record(&item(
            "a",
            "q0",
            "message",
            "channel:team-core:19:quiet@thread.tacv2",
            json!({"at": 1}),
        ))
        .unwrap();
        r.put_record(&item(
            "a",
            "chat0",
            "message",
            "chat:quiet",
            json!({"at": 1}),
        ))
        .unwrap();
        r.put_record(&item("a", "c0", "decision", busy, json!({"lane":"reply"})))
            .unwrap();
        assert_eq!(
            r.prune_chat_messages(None, 25).unwrap(),
            0,
            "chat pruning leaves channels alone"
        );
        assert_eq!(r.prune_channel_messages(Some(busy), 25).unwrap(), 4);
        let kept = |id: &str| r.record("message", id, Some("a"), None).is_ok();
        assert!(kept("c29") && kept("c5"), "newest 25 stay");
        assert!(!kept("c1") && !kept("c4"), "older ones go");
        assert!(kept("c0"), "a message with a decision stays");
        assert!(kept("q0"), "other channels are untouched");
        assert!(kept("chat0"), "chats are untouched");
        assert_eq!(r.prune_channel_messages(None, 25).unwrap(), 0, "idempotent");
    }
    #[test]
    fn accounts_and_disabled_capabilities_never_share_cached_content() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let a = connection("a");
        bind(&mut r, &a);
        r.put_record(&item(
            "a",
            "m",
            "message",
            "mail:inbox",
            json!({"text":"private-a","at":now()}),
        ))
        .unwrap();
        assert!(r.snapshot().unwrap().records.iter().any(|r| r.id == "m"));
        let mut disabled = a.clone();
        disabled.enabled.clear();
        disabled.policy_revision += 1;
        r.save_connection(&disabled).unwrap();
        assert!(!r.snapshot().unwrap().records.iter().any(|r| r.id == "m"));
        let b = connection("b");
        r.save_connection(&b).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some("b".into());
        r.settings_update(&s).unwrap();
        let snap = r.snapshot().unwrap();
        assert!(!snap.available);
        assert!(snap.records.is_empty());
        assert_eq!(
            r.workspace("personal").unwrap().connection_id,
            Some("a".into())
        );
        assert_eq!(
            r.commit_sync(&a, "mail:inbox", &[], &[], None, true)
                .unwrap_err()
                .code,
            "cancelled"
        );
    }
    #[test]
    fn calendar_reconciliation_preserves_other_windows_and_human_decisions() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let first = item(
            "a",
            "today",
            "event",
            "calendar:primary",
            json!({"start":"2026-11-16T09:00:00Z","end":"2026-11-16T10:00:00Z"}),
        );
        let second = item(
            "a",
            "future",
            "event",
            "calendar:primary",
            json!({"start":"2027-02-01T09:00:00Z","end":"2027-02-01T10:00:00Z"}),
        );
        r.put_record(&first).unwrap();
        r.put_record(&second).unwrap();
        let start = super::super::graph::timestamp("2027-02-01T00:00:00Z");
        r.commit_calendar_sync(
            &c,
            "calendar:primary",
            &[],
            &[],
            None,
            Some((start, start + 86400)),
        )
        .unwrap();
        assert!(r.record("event", "today", Some("a"), None).is_ok());
        assert!(r.record("event", "future", Some("a"), None).is_err());
    }
    #[test]
    fn operation_ids_are_reserved_before_await_and_bound_to_content() {
        let d = tempfile::tempdir().unwrap();
        let r = Repository::open(&d.path().join("db")).unwrap();
        let mut q = Request {
            op: Operation::SettingsUpdate,
            workspace_id: Some("personal".into()),
            expected_revision: Some(r.revision().unwrap()),
            operation_id: Some(id()),
            data: json!({"body":"first"}),
        };
        assert!(r.check_request(&q).unwrap());
        assert!(!r.check_request(&q).unwrap());
        assert_eq!(
            r.operation_result(q.operation_id.as_deref().unwrap())
                .unwrap_err()
                .code,
            "in_progress"
        );
        r.finish_operation(
            q.operation_id.as_deref().unwrap(),
            &json!({"id":"action-1"}),
        )
        .unwrap();
        assert_eq!(
            r.operation_result(q.operation_id.as_deref().unwrap())
                .unwrap()["id"],
            "action-1"
        );
        q.data = json!({"body":"different"});
        assert_eq!(r.check_request(&q).unwrap_err().code, "conflict");
    }
    #[test]
    fn interrupted_reminders_and_provider_actions_do_not_replay() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        let job = Job {
            id: id(),
            workspace_id: None,
            connection_id: None,
            kind: "reminder".into(),
            key: "reminder-1".into(),
            state: "queued".into(),
            due_at: 0,
            lease_until: None,
            attempts: 0,
            policy: json!({}),
            payload: json!({}),
            result: None,
            error_class: None,
            error_code: None,
        };
        r.enqueue(&job).unwrap();
        assert!(r.claim(1).unwrap().is_some());
        assert!(r.claim(400).unwrap().is_none());
        assert_eq!(r.jobs().unwrap()[0].state, "failed");
        r.put_record(&item(
            "a",
            "send",
            "action",
            "action",
            json!({"state":"dispatching"}),
        ))
        .unwrap();
        drop(r);
        let r = Repository::open(&path).unwrap();
        assert_eq!(
            r.record("action", "send", Some("a"), None).unwrap().data["state"],
            "unknown_outcome"
        );
    }
    #[test]
    fn stalled_sync_does_not_block_reminder_claim() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        for (kind, due) in [("sync", 0), ("reminder", 10)] {
            r.enqueue(&Job {
                id: id(),
                workspace_id: None,
                connection_id: None,
                kind: kind.into(),
                key: kind.into(),
                state: "queued".into(),
                due_at: due,
                lease_until: None,
                attempts: 0,
                policy: json!({}),
                payload: json!({}),
                result: None,
                error_class: None,
                error_code: None,
            })
            .unwrap();
        }
        assert_eq!(r.claim_ready(1, true).unwrap().unwrap().kind, "sync");
        assert_eq!(r.claim_ready(10, false).unwrap().unwrap().kind, "reminder");
    }
    #[test]
    fn migrations_restart_and_revision_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut repo = Repository::open(&path).unwrap();
        let mut w = repo.workspace("personal").unwrap();
        w.name = "Renamed".into();
        repo.save_workspace(&w).unwrap();
        let rev = repo.revision().unwrap();
        drop(repo);
        let repo = Repository::open(&path).unwrap();
        assert_eq!(repo.workspace("personal").unwrap().name, "Renamed");
        assert_eq!(repo.revision().unwrap(), rev);
        let req = Request {
            op: Operation::SettingsUpdate,
            workspace_id: None,
            expected_revision: Some(rev - 1),
            operation_id: Some(id()),
            data: json!({}),
        };
        assert_eq!(repo.check_request(&req).unwrap_err().code, "stale_view");
    }
    #[test]
    fn stale_revision_returns_stale_view_code() {
        let dir = tempfile::tempdir().unwrap();
        let repo = Repository::open(&dir.path().join("db")).unwrap();
        let rev = repo.revision().unwrap();
        let req = |expected| Request {
            op: Operation::SettingsUpdate,
            workspace_id: None,
            expected_revision: Some(expected),
            operation_id: Some(id()),
            data: json!({}),
        };
        assert_eq!(
            repo.check_request(&req(rev.wrapping_sub(1)))
                .unwrap_err()
                .code,
            "stale_view"
        );
        assert!(repo.check_request(&req(rev)).unwrap());
    }
    #[test]
    fn job_claim_is_unique_and_recovers_only_safe_work() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        for kind in ["sync", "notification"] {
            let j = Job {
                id: id(),
                workspace_id: None,
                connection_id: None,
                kind: kind.into(),
                key: kind.into(),
                state: "queued".into(),
                due_at: 10,
                lease_until: None,
                attempts: 0,
                policy: json!({}),
                payload: json!({}),
                result: None,
                error_class: None,
                error_code: None,
            };
            r.enqueue(&j).unwrap();
            r.enqueue(&j).unwrap();
        }
        let a = r.claim(10).unwrap().unwrap();
        let b = r.claim(10).unwrap().unwrap();
        assert_ne!(a.id, b.id);
        assert!(r.claim(11).unwrap().is_none());
        let c = r.claim(400).unwrap().unwrap();
        assert_eq!(c.kind, "sync");
        assert_eq!(c.attempts, 2);
        assert!(r
            .jobs()
            .unwrap()
            .iter()
            .any(|j| j.kind == "notification" && j.state == "failed"));
    }
    #[test]
    fn io_class_sqlite_errors_report_storage_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        r.fail_writes();
        let note = item("", "n1", "note", "local", json!({"text":"x"}));
        assert_eq!(r.put_record(&note).unwrap_err().code, "storage_unavailable");
        // Reads still work, so the snapshot behind the recovery page can load.
        assert!(r.snapshot().is_ok());
        // A data folder that vanished before the database opened reads the same way.
        let gone = dir.path().join("gone").join("workspace.sqlite");
        assert!(matches!(Repository::open(&gone), Err(e) if e.code == "storage_unavailable"));
        // Other database errors keep the generic storage code.
        let bad = r.db.execute("INSERT INTO nope VALUES(1)", []).unwrap_err();
        assert_eq!(WorkspaceError::from(bad).code, "storage");
        let other = tempfile::tempdir().unwrap();
        let path = other.path().join("db");
        let fresh = Repository::open(&path).unwrap();
        let unique = fresh
            .db
            .execute("INSERT INTO workspaces VALUES('personal','{}')", [])
            .unwrap_err();
        assert_eq!(
            unique.sqlite_error_code(),
            Some(rusqlite::ErrorCode::ConstraintViolation)
        );
        assert_eq!(WorkspaceError::from(unique).code, "storage");
        // Another connection holds the write lock: busy, not unavailable.
        fresh.db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let second = Sqlite::open(&path).unwrap();
        second.busy_timeout(std::time::Duration::ZERO).unwrap();
        let busy = second
            .execute("UPDATE meta SET revision=revision+1", [])
            .unwrap_err();
        assert_eq!(
            busy.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy)
        );
        assert_eq!(WorkspaceError::from(busy).code, "storage");
        fresh.db.execute_batch("ROLLBACK").unwrap();
    }
    #[test]
    fn newer_schema_is_retained() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let r = Repository::open(&path).unwrap();
        r.db.execute_batch("PRAGMA user_version=99").unwrap();
        drop(r);
        assert!(matches!(Repository::open(&path),Err(e) if e.code=="newer_schema"));
        assert_eq!(
            Sqlite::open(&path)
                .unwrap()
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            99
        );
    }
    #[test]
    fn deleting_schedule_fences_claimed_work_and_preserves_other_schedules() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        for sid in ["removed", "kept"] {
            let job = Job {
                id: sid.into(),
                workspace_id: Some("personal".into()),
                connection_id: None,
                kind: "reminder".into(),
                key: sid.into(),
                state: "queued".into(),
                due_at: now() - 1,
                lease_until: None,
                attempts: 0,
                policy: r.policy(Some("personal"), None).unwrap(),
                payload: json!({"scheduleId":sid}),
                result: None,
                error_class: None,
                error_code: None,
            };
            r.enqueue(&job).unwrap();
        }
        let running = r.claim(now()).unwrap().unwrap();
        r.delete_local("schedule", &running.id, "personal").unwrap();
        assert_eq!(
            r.check_claim(&running.id, running.attempts)
                .unwrap_err()
                .code,
            "cancelled"
        );
        assert!(r.claim(now()).unwrap().is_some());
    }
    fn job_of(kind: &str, key: &str, state: &str, payload: Value) -> Job {
        Job {
            id: id(),
            workspace_id: Some("personal".into()),
            connection_id: None,
            kind: kind.into(),
            key: key.into(),
            state: state.into(),
            due_at: now() - 1,
            lease_until: None,
            attempts: 0,
            policy: json!({}),
            payload,
            result: None,
            error_class: None,
            error_code: None,
        }
    }
    fn automation_run(automation: &str, n: usize, at: i64) -> Record {
        Record {
            id: format!("{automation}-run-{n}"),
            kind: "automation_run".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "automation".into(),
            revision: "v1".into(),
            updated_at: at,
            data: json!({"automationId": automation, "status": "ok"}),
        }
    }
    #[test]
    fn retention_prunes_old_runs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        // 205 recent runs of one automation, one 91 days old, and three of another.
        for n in 0..205 {
            r.put_record(&automation_run("busy", n, now() - 1_000 + n as i64))
                .unwrap();
        }
        r.put_record(&automation_run("busy", 999, now() - 91 * 86_400))
            .unwrap();
        for n in 0..3 {
            r.put_record(&automation_run("quiet", n, now() - 89 * 86_400))
                .unwrap();
        }
        r.put_record(&automation_run("quiet", 9, now() - 91 * 86_400))
            .unwrap();
        drop(r);
        let r = Repository::open(&path).unwrap();
        let runs = r.local_records("personal", "automation_run").unwrap();
        let of = |a: &str| {
            runs.iter()
                .filter(|x| x.data["automationId"] == a)
                .map(|x| x.id.clone())
                .collect::<Vec<_>>()
        };
        let busy = of("busy");
        assert_eq!(busy.len(), 200, "at most 200 runs per automation");
        assert!(
            busy.contains(&"busy-run-204".to_string()),
            "the newest stay"
        );
        assert!(!busy.contains(&"busy-run-4".to_string()), "the oldest go");
        assert!(!busy.contains(&"busy-run-999".to_string()));
        assert_eq!(of("quiet").len(), 3, "older than 90 days goes");
        // A run kept by the same automation's cap is pruned as it is stored, too.
        let mut r = r;
        let mut stored = automation_run("busy", 500, now());
        stored.id = "busy-run-new".into();
        r.put_automation_run(&stored, None).unwrap();
        let busy = r
            .local_records("personal", "automation_run")
            .unwrap()
            .into_iter()
            .filter(|x| x.data["automationId"] == "busy")
            .count();
        assert_eq!(busy, 200);
    }
    #[test]
    fn open_removes_brief_jobs_and_schedules() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        for (n, state) in ["queued", "running", "failed", "succeeded"]
            .iter()
            .enumerate()
        {
            r.enqueue(&job_of("brief", &format!("brief-{n}"), state, json!({})))
                .unwrap();
        }
        r.enqueue(&job_of("reminder", "reminder-1", "queued", json!({})))
            .unwrap();
        for (sid, kind) in [("morning", "brief"), ("standup", "reminder")] {
            r.put_record(&Record {
                id: sid.into(),
                kind: "schedule".into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "v1".into(),
                updated_at: 1,
                data: json!({"kind": kind, "time": "08:45", "timeZone": "UTC", "enabled": true, "nextAt": 1}),
            })
            .unwrap();
        }
        r.put_record(&Record {
            id: "daily".into(),
            kind: "brief".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "deterministic".into(),
            revision: "v1".into(),
            updated_at: 1,
            data: json!({"text": "2 upcoming events"}),
        })
        .unwrap();
        drop(r);
        let r = Repository::open(&path).unwrap();
        let kinds: Vec<String> = r.jobs().unwrap().into_iter().map(|j| j.kind).collect();
        assert_eq!(kinds, ["reminder"]);
        let schedules: Vec<String> = r
            .local_records("personal", "schedule")
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(schedules, ["standup"]);
        assert!(r.local_records("personal", "brief").unwrap().is_empty());
    }
    #[test]
    fn job_result_and_completion_commit_together_and_reject_cancelled_claim() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let mut job = job_of("ai_summarize", &id(), "queued", json!({}));
        job.policy = r.policy(Some("personal"), None).unwrap();
        r.enqueue(&job).unwrap();
        let mut claimed = r.claim(now()).unwrap().unwrap();
        let record = Record {
            id: "mail:conv-1".into(),
            kind: "summary".into(),
            workspace_id: Some("personal".into()),
            connection_id: None,
            source: "mail:inbox".into(),
            revision: id(),
            updated_at: now(),
            data: json!({"text":"confirmed"}),
        };
        r.commit_job_record(&claimed, &record).unwrap();
        let done = r.jobs().unwrap().remove(0);
        assert_eq!(done.state, "succeeded");
        assert_eq!(done.result.as_deref(), Some("Summary ready"));
        assert_eq!(
            r.record("summary", "mail:conv-1", None, Some("personal"))
                .unwrap()
                .data["text"],
            "confirmed"
        );
        claimed.state = "cancelled".into();
        r.save_job(&claimed).unwrap();
        assert_eq!(
            r.commit_job_record(&claimed, &record).unwrap_err().code,
            "cancelled"
        );
    }
    #[test]
    fn incident_and_alert_occurrences_roll_back_as_one_unit() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let incident = item(
            "a",
            "incident",
            "incident",
            "chat:chat-a",
            json!({"acknowledgedAt":null}),
        );
        let job = Job {
            id: id(),
            kind: "notification".into(),
            key: id(),
            state: "queued".into(),
            workspace_id: Some("personal".into()),
            connection_id: Some("a".into()),
            due_at: now(),
            lease_until: None,
            attempts: 0,
            policy: json!({}),
            payload: json!({"incidentId":"incident"}),
            result: None,
            error_class: None,
            error_code: None,
        };
        r.db.execute_batch("CREATE TRIGGER reject_alert BEFORE INSERT ON jobs BEGIN SELECT RAISE(ABORT,'simulated interruption'); END").unwrap();
        assert!(r
            .commit_incident(&incident, std::slice::from_ref(&job))
            .is_err());
        assert!(r.record("incident", "incident", Some("a"), None).is_err());
        assert!(r.jobs().unwrap().is_empty());
        r.db.execute_batch("DROP TRIGGER reject_alert").unwrap();
        r.commit_incident(&incident, &[job]).unwrap();
        assert_eq!(r.jobs().unwrap().len(), 1);
    }
    #[test]
    fn snooze_defers_claim_without_allowing_old_attempt_to_finish() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let job = Job {
            id: id(),
            kind: "notification".into(),
            key: id(),
            state: "queued".into(),
            workspace_id: Some("personal".into()),
            connection_id: None,
            due_at: now(),
            lease_until: None,
            attempts: 0,
            policy: json!({}),
            payload: json!({}),
            result: None,
            error_class: None,
            error_code: None,
        };
        r.enqueue(&job).unwrap();
        let claimed = r.claim(now()).unwrap().unwrap();
        let later = now() + 3600;
        r.defer_claim(&claimed, later).unwrap();
        assert!(r.check_claim(&claimed.id, claimed.attempts).is_err());
        assert!(r.claim(now()).unwrap().is_none());
        let next = r.claim(later).unwrap().unwrap();
        assert_eq!(next.attempts, 2);
    }
    #[test]
    fn manual_calendar_round_rejects_source_change_before_commit() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let captured = r.connection("a").unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.sources["calendars"] = json!([]);
        r.save_workspace(&w).unwrap();
        let e = item(
            "a",
            "late",
            "event",
            "calendar:primary",
            json!({"title":"late"}),
        );
        assert_eq!(
            r.commit_sync(
                &captured,
                "calendar:primary",
                &[e],
                &[],
                Some("late-cursor"),
                true
            )
            .unwrap_err()
            .code,
            "cancelled"
        );
        assert!(r.cursor("a", "calendar:primary").unwrap().is_none());
        assert!(r.provider_records("a", "event").unwrap().is_empty());
    }
    #[test]
    fn critical_source_query_is_scoped_before_account_volume() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let mut message = item(
            "a",
            "selected-critical",
            "message",
            "chat:chat-a",
            json!({"text":"urgent outage","at":1}),
        );
        message.updated_at = 1;
        r.put_record(&message).unwrap();
        r.db.execute_batch("WITH RECURSIVE n(x) AS (VALUES(0) UNION ALL SELECT x+1 FROM n WHERE x<20001) INSERT INTO records SELECT 'unselected-'||x,'message','a','','chat:unselected','v1',100,'{}' FROM n").unwrap();
        let rows = r.account_workspace_records("a", "personal").unwrap();
        assert_eq!(rows.iter().filter(|m| m.kind == "message").count(), 1);
        assert!(rows.iter().any(|m| m.id == "selected-critical"));
    }
    #[test]
    fn inbox_exclusions_manual_overrides_rules_and_sent_fallback_have_explicit_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let w = r.workspace("personal").unwrap();
        let mut rule = item(
            "a",
            "urgent-rule",
            "rule",
            "local",
            json!({"text":"Urgent","keyword":"urgent","lane":"critical","enabled":true}),
        );
        rule.connection_id = None;
        rule.workspace_id = Some(w.id.clone());
        r.put_record(&rule).unwrap();
        let automated = item(
            "a",
            "automated",
            "message",
            "mail:inbox",
            json!({"text":"urgent","fromAddress":"no-reply@example.test","conversationId":"a"}),
        );
        let ordinary = item(
            "a",
            "ordinary",
            "message",
            "mail:inbox",
            json!({"text":"urgent","fromAddress":"person@example.test","conversationId":"b"}),
        );
        let mine = item(
            "a",
            "mine",
            "message",
            "mail:sentitems",
            json!({"text":"Sent by me","isMine":true,"conversationId":"c"}),
        );
        let mut decision = item(
            "a",
            "automated",
            "decision",
            "mail:inbox",
            json!({"lane":"critical"}),
        );
        decision.workspace_id = Some(w.id.clone());
        let mut rows = vec![automated, ordinary, mine, decision];
        super::super::inbox::project(&r, &w, Some(&c), &mut rows).unwrap();
        assert_eq!(rows[0].data["lane"], "low");
        assert_eq!(rows[0].data["reason"], "Sent from an automated address");
        assert_eq!(rows[1].data["lane"], "critical");
        // The reason names the rule's keyword, so the user can tell which rule fired.
        assert_eq!(
            rows[1].data["reason"],
            "Critical rule: \u{201c}urgent\u{201d} in the subject or text"
        );
        assert_eq!(rows[2].data["lane"], "fyi");
        assert_eq!(
            rows[2].data["reason"],
            "You sent it; move it to Waiting to track the answer"
        );
        rows[3].id = "ordinary".into();
        rows[3].data = json!({"lane":"waiting"});
        super::super::inbox::project(&r, &w, Some(&c), &mut rows).unwrap();
        assert_eq!(rows[1].data["lane"], "waiting");
        assert_eq!(rows[1].data["reason"], "You moved it here");
    }
    #[test]
    fn open_migrates_claude_api_pin_away() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        drop(Repository::open(&path).unwrap());
        {
            let raw = Sqlite::open(&path).unwrap();
            raw.execute(
                "UPDATE workspaces SET body=json_set(body,'$.aiProfile','claude-api','$.name','Mine') WHERE id='personal'",
                [],
            )
            .unwrap();
            raw.execute(
                "INSERT INTO workspaces VALUES('atlas',json_set((SELECT body FROM workspaces WHERE id='personal'),'$.id','atlas','$.isDefault',json('false'),'$.aiProfile',json('null')))",
                [],
            )
            .unwrap();
            let job = Job {
                id: "j1".into(),
                kind: "ai_draft".into(),
                key: "k1".into(),
                state: "queued".into(),
                workspace_id: Some("personal".into()),
                connection_id: None,
                due_at: now(),
                lease_until: None,
                attempts: 0,
                policy: json!({}),
                payload: json!({"profile":"claude-api"}),
                result: None,
                error_class: None,
                error_code: None,
            };
            raw.execute(
                "INSERT INTO jobs VALUES('j1','k1','queued',?1,NULL,?2)",
                params![job.due_at, encode(&job).unwrap()],
            )
            .unwrap();
        }
        let r = Repository::open(&path).unwrap();
        for id in ["personal", "atlas"] {
            let body: String =
                r.db.query_row("SELECT body FROM workspaces WHERE id=?1", [id], |x| {
                    x.get(0)
                })
                .unwrap();
            assert!(!body.contains("aiProfile"), "{id}: {body}");
            assert!(r.workspace(id).is_ok());
        }
        assert_eq!(r.workspace("personal").unwrap().name, "Mine");
        assert_eq!(r.jobs().unwrap()[0].state, "cancelled");
        // Idempotent.
        drop(r);
        assert!(Repository::open(&path).is_ok());
    }
    #[test]
    fn interactive_ai_jobs_are_claimed_before_automation_runs() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let at = now();
        let queued = |kind: &str, key: &str, due: i64| {
            let mut j = job_of(kind, key, "queued", json!({}));
            j.due_at = due;
            j
        };
        // A burst of automation runs, then a "Draft with AI" asked for later.
        for n in 0..3 {
            r.enqueue(&queued("automation_run", &format!("auto-{n}"), at - 60 + n))
                .unwrap();
        }
        r.enqueue(&queued("ai_draft", "draft-0", at)).unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "draft-0");
        assert_eq!(r.claim(at).unwrap().unwrap().key, "auto-0");
        assert!(r.claim(at).unwrap().is_none(), "both AI slots are busy");
        // Automation runs take one slot at most, so the other stays free for the user.
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        for n in 0..3 {
            r.enqueue(&queued("automation_run", &format!("auto-{n}"), at - 60 + n))
                .unwrap();
        }
        assert_eq!(r.claim(at).unwrap().unwrap().key, "auto-0");
        assert!(
            r.claim(at).unwrap().is_none(),
            "one automation run at a time"
        );
        r.enqueue(&queued("ai_summarize", "summary-0", at)).unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "summary-0");
    }
    #[test]
    fn meaning_judge_claimed_below_interactive_and_one_background() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let at = now();
        let queued = |kind: &str, key: &str, due: i64| {
            let mut j = job_of(kind, key, "queued", json!({}));
            j.due_at = due;
            j
        };
        // A meaning batch queued first, then a "Draft with AI" asked for later.
        r.enqueue(&queued("meaning_judge", "meaning-0", at - 60))
            .unwrap();
        r.enqueue(&queued("meaning_judge", "meaning-1", at - 59))
            .unwrap();
        r.enqueue(&queued("ai_draft", "draft-0", at)).unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "draft-0");
        assert_eq!(r.claim(at).unwrap().unwrap().key, "meaning-0");
        assert!(r.claim(at).unwrap().is_none(), "both AI slots are busy");
        // One background Claude job at a time: a meaning batch and an automation run share it.
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        r.enqueue(&queued("meaning_judge", "meaning-0", at - 60))
            .unwrap();
        r.enqueue(&queued("automation_run", "auto-0", at - 59))
            .unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "meaning-0");
        assert!(
            r.claim(at).unwrap().is_none(),
            "one background job at a time"
        );
        r.enqueue(&queued("ai_summarize", "summary-0", at)).unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "summary-0");
    }
    #[test]
    fn caught_up_checks_wait_behind_new_work_and_take_two_slots_at_most() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let at = now();
        let queued = |kind: &str, key: &str, due: i64| {
            let mut j = job_of(kind, key, "queued", json!({}));
            j.due_at = due;
            j
        };
        // Back from a break: a backlog of the gap's checks, then the person asks for work.
        for n in 0..4 {
            r.enqueue(&queued(
                "transcript_check",
                &format!("transcript_check:missed:m{n}:{at}"),
                at - 60 + n,
            ))
            .unwrap();
        }
        r.enqueue(&queued("ai_draft", "draft-0", at)).unwrap();
        r.enqueue(&queued("calendar_window", "calendar-window:1", at))
            .unwrap();
        r.enqueue(&queued(
            "transcript_check",
            &format!("transcript_check:now-on:{at}"),
            at,
        ))
        .unwrap();
        let mut order = Vec::new();
        while let Some(j) = r.claim(at).unwrap() {
            order.push(j.key);
        }
        assert_eq!(
            order,
            [
                "draft-0".to_string(),
                "calendar-window:1".into(),
                format!("transcript_check:now-on:{at}"),
                format!("transcript_check:missed:m0:{at}"),
                format!("transcript_check:missed:m1:{at}"),
            ],
            "the backlog goes last, two checks at a time"
        );
    }
    #[test]
    fn routine_transcript_checks_never_push_other_work_out_of_the_snapshot() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let at = now();
        let mut sync = job_of("sync", "sync:1", "succeeded", json!({}));
        sync.due_at = at - 3600;
        r.enqueue(&sync).unwrap();
        // 400 checks that found nothing, all newer than the sync: the snapshot keeps 300 rows.
        for n in 0..400 {
            let mut check = job_of(
                "transcript_check",
                &format!("transcript_check:m{n}:1"),
                "succeeded",
                json!({"meetingId": format!("m{n}")}),
            );
            check.due_at = at - 600 + n;
            r.enqueue(&check).unwrap();
        }
        // A check that failed and one waiting to run still show, as Activity needs them.
        for (key, state) in [
            ("transcript_check:failed:1", "failed"),
            ("transcript_check:queued:1", "queued"),
        ] {
            let mut j = job_of("transcript_check", key, state, json!({}));
            j.due_at = at;
            r.enqueue(&j).unwrap();
        }
        let s = r.snapshot().unwrap();
        let keys: Vec<&str> = s.jobs.iter().map(|j| j.key.as_str()).collect();
        assert!(keys.contains(&"sync:1"), "the sync is still in Activity");
        assert!(keys.contains(&"transcript_check:failed:1"));
        assert!(keys.contains(&"transcript_check:queued:1"));
        assert!(
            !s.jobs
                .iter()
                .any(|j| j.kind == "transcript_check" && j.state == "succeeded"),
            "routine checks that found nothing stay out"
        );
        // The rows are still there for the round (pruned after two days, not here).
        assert_eq!(
            r.jobs()
                .unwrap()
                .iter()
                .filter(|j| j.kind == "transcript_check")
                .count(),
            402
        );
    }
    #[test]
    fn automatic_notes_take_one_claude_slot_and_person_notes_two() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let at = now();
        let queued = |kind: &str, key: &str, due: i64| {
            let mut j = job_of(kind, key, "queued", json!({}));
            j.due_at = due;
            j
        };
        // Several meetings ended together: their automatic notes run one at a time, after
        // what the person asked for.
        for n in 0..3 {
            r.enqueue(&queued(
                "meeting_notes",
                &format!("meeting_notes:auto:m{n}"),
                at - 60 + n,
            ))
            .unwrap();
        }
        r.enqueue(&queued("meeting_notes", "meeting_notes:op-1", at))
            .unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "meeting_notes:op-1");
        assert_eq!(r.claim(at).unwrap().unwrap().key, "meeting_notes:auto:m0");
        assert!(r.claim(at).unwrap().is_none(), "both Claude slots are busy");
        // With only automatic notes waiting, one runs and the other slot stays free for a draft.
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        for n in 0..3 {
            r.enqueue(&queued(
                "meeting_notes",
                &format!("meeting_notes:auto:m{n}"),
                at - 60 + n,
            ))
            .unwrap();
        }
        assert_eq!(r.claim(at).unwrap().unwrap().key, "meeting_notes:auto:m0");
        assert!(
            r.claim(at).unwrap().is_none(),
            "one automatic notes run at a time"
        );
        r.enqueue(&queued("ai_draft", "draft-0", at)).unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "draft-0");
        // Automation runs and automatic notes share that one background slot.
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        r.enqueue(&queued("automation_run", "auto-0", at - 60))
            .unwrap();
        r.enqueue(&queued("meeting_notes", "meeting_notes:auto:m0", at - 30))
            .unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "auto-0");
        assert!(r.claim(at).unwrap().is_none());
        // Notes a person asked for still get the second slot.
        r.enqueue(&queued("meeting_notes", "meeting_notes:op-2", at))
            .unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "meeting_notes:op-2");
    }
    #[test]
    fn ai_claims_cap_at_two_runs_and_leave_capacity_for_due_reminders() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let at = now();
        let queued = |kind: &str, key: &str, due: i64| Job {
            id: id(),
            kind: kind.into(),
            key: key.into(),
            state: "queued".into(),
            workspace_id: Some("personal".into()),
            connection_id: None,
            due_at: due,
            lease_until: None,
            attempts: 0,
            policy: json!({}),
            payload: json!({}),
            result: None,
            error_class: None,
            error_code: None,
        };
        r.enqueue(&queued("ai_draft", "draft-0", at - 3)).unwrap();
        r.enqueue(&queued("ai_draft", "draft-1", at - 2)).unwrap();
        r.enqueue(&queued("ai_summarize", "summary-0", at - 1))
            .unwrap();
        // Two drafts (in different conversations) run together, as the runner has 2 slots;
        // the summary waits for a slot.
        let first = r.claim(at).unwrap().unwrap();
        let second = r.claim(at).unwrap().unwrap();
        assert_eq!(
            (first.key.as_str(), second.key.as_str()),
            ("draft-0", "draft-1")
        );
        assert!(r.claim(at).unwrap().is_none());
        r.enqueue(&queued("reminder", "urgent-reminder", at))
            .unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().kind, "reminder");
        // When one finishes, the waiting one can start.
        let mut done = first;
        done.state = "succeeded".into();
        r.save_job(&done).unwrap();
        assert_eq!(r.claim(at).unwrap().unwrap().key, "summary-0");
    }
    #[test]
    fn ai_job_source_is_fenced_by_claim_and_source_access() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let w = r.workspace("personal").unwrap();
        r.put_record(&item(
            "a",
            "source",
            "message",
            "chat:chat-a",
            json!({"channel":"chat","text":"Synthetic private source"}),
        ))
        .unwrap();
        let job = Job {
            id: id(),
            kind: "ai_draft".into(),
            key: id(),
            state: "queued".into(),
            workspace_id: Some(w.id.clone()),
            connection_id: Some(c.id.clone()),
            due_at: now(),
            lease_until: None,
            attempts: 0,
            policy: r.policy(Some(&w.id), Some(&c.id)).unwrap(),
            payload: json!({"request":{"sourceId":"source"}}),
            result: None,
            error_class: None,
            error_code: None,
        };
        r.enqueue(&job).unwrap();
        let claim = r.claim(now()).unwrap().unwrap();
        let (_, _, source) = r.ai_job_source(&claim).unwrap();
        assert_eq!(source.id, "source");
        // A source that became unavailable is never read for Claude.
        let mut unavailable = r.record("message", "source", Some("a"), None).unwrap();
        unavailable.data["unavailable"] = true.into();
        r.put_record(&unavailable).unwrap();
        assert_eq!(r.ai_job_source(&claim).unwrap_err().code, "cancelled");
        unavailable.data["unavailable"] = false.into();
        r.put_record(&unavailable).unwrap();
        // Neither is it read once the claim is gone (cancelled) or the access changed.
        let mut cancelled = claim.clone();
        cancelled.state = "cancelled".into();
        r.save_job(&cancelled).unwrap();
        assert_eq!(r.ai_job_source(&claim).unwrap_err().code, "cancelled");
        let mut running = claim.clone();
        running.state = "running".into();
        r.save_job(&running).unwrap();
        assert!(r.ai_job_source(&claim).is_ok());
        let mut revoked = c.clone();
        revoked.policy_revision += 1;
        r.save_connection(&revoked).unwrap();
        assert_eq!(r.ai_job_source(&claim).unwrap_err().code, "cancelled");
    }
    #[test]
    fn open_prunes_ai_runs_older_than_400_days() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        let run = |rid: &str, age_days: i64| Record {
            id: rid.into(),
            kind: "ai_run".into(),
            connection_id: None,
            workspace_id: None,
            source: "ai".into(),
            revision: id(),
            updated_at: now() - age_days * 86400,
            data: json!({"purpose":"summary","profile":"claude","status":"ok"}),
        };
        r.put_ai_run(&run("old", 401)).unwrap();
        r.put_ai_run(&run("kept", 399)).unwrap();
        r.put_record(&Record {
            kind: "note".into(),
            workspace_id: Some("personal".into()),
            ..run("old-note", 900)
        })
        .unwrap();
        drop(r);
        let r = Repository::open(&path).unwrap();
        let ids: Vec<String> = r
            .records_of_kind("ai_run")
            .unwrap()
            .into_iter()
            .map(|x| x.id)
            .collect();
        assert_eq!(ids, vec!["kept".to_string()]);
        assert!(r.record("note", "old-note", None, Some("personal")).is_ok());
    }
    #[test]
    fn paged_chat_discovery_commits_catalog_with_cursor_and_clears_terminal_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let catalog = item(
            "a",
            "chats",
            "catalog",
            "catalog",
            json!({"values":[{"id":"chat-a"}],"hasMore":true}),
        );
        r.commit_chat_catalog(&c, &catalog, Some("page-two"))
            .unwrap();
        assert_eq!(
            r.cursor("a", "catalog:chats").unwrap().as_deref(),
            Some("page-two")
        );
        let mut complete = catalog.clone();
        complete.data["hasMore"] = false.into();
        r.commit_chat_catalog(&c, &complete, None).unwrap();
        assert!(r.cursor("a", "catalog:chats").unwrap().is_none());
        assert_eq!(
            r.record("catalog", "chats", Some("a"), None).unwrap().data["hasMore"],
            false
        );
        let mut revoked = r.connection("a").unwrap();
        revoked.generation += 1;
        r.save_connection(&revoked).unwrap();
        assert!(r
            .commit_chat_catalog(&c, &catalog, Some("late-page"))
            .is_err());
        assert!(r.cursor("a", "catalog:chats").unwrap().is_none());
    }
    #[test]
    fn exclusive_owner_restart_recovers_safe_work_immediately_without_waiting_for_old_lease() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        for kind in ["sync", "notification"] {
            let job = Job {
                id: id(),
                kind: kind.into(),
                key: kind.into(),
                state: "running".into(),
                workspace_id: None,
                connection_id: None,
                due_at: now(),
                lease_until: Some(now() + 300),
                attempts: 1,
                policy: json!({}),
                payload: json!({}),
                result: None,
                error_class: None,
                error_code: None,
            };
            r.enqueue(&job).unwrap();
        }
        drop(r);
        let mut reopened = Repository::open(&path).unwrap();
        assert_eq!(reopened.claim(now()).unwrap().unwrap().kind, "sync");
        assert!(reopened
            .jobs()
            .unwrap()
            .iter()
            .any(|j| j.kind == "notification" && j.state == "failed"));
    }
    #[test]
    fn direct_mail_requires_a_request_while_waiting_responses_reopen_for_review() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        let w = r.workspace("personal").unwrap();
        let addressed = json!([{"emailAddress":{"address":c.email}}]);
        let newsletter = item(
            "a",
            "news",
            "message",
            "mail:inbox",
            json!({"title":"A webinar invitation","text":"Join our upcoming webinar https://example.test/?p=1","to":addressed,"conversationId":"news","at":10}),
        );
        let question = item(
            "a",
            "question",
            "message",
            "mail:inbox",
            json!({"text":"Could you review the proposal?","to":addressed,"conversationId":"question","at":10}),
        );
        let sent = item(
            "a",
            "sent",
            "message",
            "mail:sentitems",
            json!({"text":"Awaiting your response","isMine":true,"conversationId":"waiting","at":10}),
        );
        let response = item(
            "a",
            "response",
            "message",
            "mail:inbox",
            json!({"text":"Done","conversationId":"waiting","at":30}),
        );
        for m in [&newsletter, &question, &sent, &response] {
            r.put_record(m).unwrap();
        }
        let mut decision = item(
            "a",
            "sent",
            "decision",
            "mail:sentitems",
            json!({"lane":"waiting","waitingSince":20}),
        );
        decision.workspace_id = Some(w.id.clone());
        let mut rows = vec![newsletter, question, sent, response, decision];
        super::super::inbox::project(&r, &w, Some(&c), &mut rows).unwrap();
        assert_eq!(rows[0].data["lane"], "fyi");
        assert_eq!(rows[1].data["lane"], "reply");
        assert_eq!(rows[2].data["lane"], "waiting");
        assert_eq!(rows[2].data["responseSourceId"], "response");
        assert_eq!(rows[3].data["lane"], "reply");
    }
    #[test]
    fn disabling_read_capability_hides_its_source_catalog_too() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        let c = connection("a");
        bind(&mut r, &c);
        r.put_record(&item(
            "a",
            "chats",
            "catalog",
            "catalog",
            json!({"values":[{"id":"chat-a"}]}),
        ))
        .unwrap();
        assert!(r
            .snapshot()
            .unwrap()
            .records
            .iter()
            .any(|v| v.kind == "catalog" && v.id == "chats"));
        let mut current = r.connection("a").unwrap();
        current.enabled.retain(|cap| cap != "chats");
        r.save_connection(&current).unwrap();
        assert!(!r
            .snapshot()
            .unwrap()
            .records
            .iter()
            .any(|v| v.kind == "catalog" && v.id == "chats"));
    }
}
