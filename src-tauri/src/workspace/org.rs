//! The organisation behind a Microsoft connection: its tenant id and verified domains, read
//! from `GET /organization` off the gather path and kept in memory per connection id.
//! `Core::org_for` only reads the cache, so the reply-context gather never waits for Graph.

use super::graph::endpoint;
use super::models::WorkspaceError;
use super::Core;
use serde_json::Value;
use std::{sync::Arc, time::Duration};

/// The tenant id Microsoft gives personal accounts.
pub(crate) const CONSUMER_TENANT: &str = "9188040d-6c67-4c5b-b112-36a3a6f8b6d7";

/// The organisation read: the tenant id and its verified domains.
fn org_url() -> String {
    endpoint("/organization?$select=id,verifiedDomains")
}

/// Pauses before each retry of a failed read: bounded, so a tenant that refuses `/organization`
/// stops being asked.
const RETRY_DELAYS: [Duration; 4] = [
    Duration::from_secs(2),
    Duration::from_secs(15),
    Duration::from_secs(60),
    Duration::from_secs(300),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Org {
    pub tenant_id: String,
    /// Lower-case verified domain names; empty when Graph listed none.
    pub verified_domains: Vec<String>,
    /// A personal Microsoft account (the consumer tenant), not a work one.
    pub consumer: bool,
}

/// Reads `value[0]` of a `/organization` answer; `None` when it has no tenant id.
pub(crate) fn parse_organization(v: &Value) -> Option<Org> {
    let org = v["value"].as_array()?.first()?;
    let tenant_id = org["id"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let verified_domains = org["verifiedDomains"]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|d| d["name"].as_str())
                .map(|n| n.trim().to_lowercase())
                .filter(|n| !n.is_empty())
                .collect()
        })
        .unwrap_or_default();
    Some(Org {
        tenant_id: tenant_id.to_string(),
        verified_domains,
        consumer: tenant_id.eq_ignore_ascii_case(CONSUMER_TENANT),
    })
}

/// Runs `fetch`, and again after each pause in `delays` while it fails or answers nothing usable.
pub(crate) async fn fetch_with_retry<F, Fut>(delays: &[Duration], mut fetch: F) -> Option<Org>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Value, WorkspaceError>>,
{
    let mut attempt = 0;
    loop {
        if let Ok(v) = fetch().await {
            if let Some(org) = parse_organization(&v) {
                return Some(org);
            }
        }
        let pause = *delays.get(attempt)?;
        attempt += 1;
        tokio::time::sleep(pause).await;
    }
}

impl Core {
    /// The cached organisation of one connection; `None` while its read is pending or failed.
    /// Never awaits Graph, and never answers from another connection's entry.
    // Used by the reply-context gather (Task 12).
    #[allow(dead_code)]
    pub(crate) fn org_for(&self, conn_id: &str) -> Option<Org> {
        self.orgs.lock().ok()?.get(conn_id).cloned()
    }

    fn store_org(&self, conn_id: &str, org: Org) {
        if let Ok(mut orgs) = self.orgs.lock() {
            orgs.insert(conn_id.to_string(), org);
        }
    }

    /// Reads the active connection's organisation in the background (sign-in, start, connection
    /// change). One read per connection runs at a time.
    pub(crate) fn refresh_org(self: &Arc<Self>) {
        let Some(conn) = self.repo().ok().and_then(|r| {
            let cid = r.settings().ok()?.active_connection?;
            r.connection(&cid).ok().filter(|c| c.status == "connected")
        }) else {
            return;
        };
        let Ok(mut busy) = self.orgs_reading.lock() else {
            return;
        };
        if !busy.insert(conn.id.clone()) {
            return;
        }
        drop(busy);
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let found = fetch_with_retry(&RETRY_DELAYS, || async {
                // Re-read the connection so a sign-out or account change ends the read.
                let c = this.repo()?.connection(&conn.id)?;
                this.graph_reads.get(&this, &c, &org_url()).await
            })
            .await;
            if let Some(org) = found {
                this.store_org(&conn.id, org);
            }
            if let Ok(mut busy) = this.orgs_reading.lock() {
                busy.remove(&conn.id);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use serde_json::json;

    fn core(dir: &std::path::Path) -> Arc<Core> {
        crate::workspace::test_core(dir, Arc::new(FakeRunner::new(vec![])), vec![])
    }

    fn response(tenant: &str, domains: &[&str]) -> serde_json::Value {
        json!({"value":[{"id":tenant,"verifiedDomains":
            domains.iter().map(|d| json!({"name":d,"isDefault":false})).collect::<Vec<_>>()}]})
    }

    #[test]
    fn org_cache_is_keyed_by_connection() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        // Pending: nothing read yet.
        assert_eq!(core.org_for("conn-a"), None);
        core.store_org(
            "conn-a",
            parse_organization(&response("tenant-a", &["a.test", "b.test"])).unwrap(),
        );
        let a = core.org_for("conn-a").unwrap();
        assert_eq!(a.tenant_id, "tenant-a");
        assert_eq!(a.verified_domains, vec!["a.test", "b.test"]);
        assert!(!a.consumer);
        // Switching accounts: A's organisation never answers for B.
        assert_eq!(core.org_for("conn-b"), None);
        core.store_org(
            "conn-b",
            parse_organization(&response("tenant-b", &[])).unwrap(),
        );
        assert_eq!(core.org_for("conn-b").unwrap().tenant_id, "tenant-b");
        assert_eq!(core.org_for("conn-a").unwrap().tenant_id, "tenant-a");
    }

    #[test]
    fn consumer_tenant_is_flagged_and_bad_responses_are_refused() {
        let consumer = parse_organization(&response(CONSUMER_TENANT, &[])).unwrap();
        assert!(consumer.consumer);
        assert!(parse_organization(&json!({"value":[]})).is_none());
        assert!(parse_organization(&json!({})).is_none());
        let org = parse_organization(
            &json!({"value":[{"id":"t","verifiedDomains":[{"name":" A.Test "},{"x":1}]}]}),
        )
        .unwrap();
        assert_eq!(org.verified_domains, vec!["a.test"]);
    }

    #[tokio::test]
    async fn refresh_org_reads_and_caches_the_active_connections_organisation() {
        assert!(super::super::graph::validate_graph_url(&org_url()).is_ok());
        let dir = tempfile::tempdir().unwrap();
        let graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        graph.answer(&org_url(), response("tenant-a", &["A.test", "b.test"]));
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(FakeRunner::new(vec![])),
            vec![],
            graph,
        );
        {
            let mut r = core.repo().unwrap();
            let c = crate::workspace::models::Connection {
                id: "conn-a".into(),
                status: "connected".into(),
                ..Default::default()
            };
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
        }
        core.refresh_org();
        let started = std::time::Instant::now();
        while core.org_for("conn-a").is_none() && started.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let org = core.org_for("conn-a").expect("the organisation was cached");
        assert_eq!(org.tenant_id, "tenant-a");
        assert_eq!(org.verified_domains, vec!["a.test", "b.test"]);
        assert!(!org.consumer);
    }

    #[tokio::test]
    async fn fetch_retries_with_bounded_backoff() {
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let got = fetch_with_retry(&[Duration::ZERO, Duration::ZERO], || async {
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 {
                Err(WorkspaceError::new("provider", "down"))
            } else {
                Ok(response("t", &["a.test"]))
            }
        })
        .await;
        assert_eq!(got.unwrap().tenant_id, "t");
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let none = fetch_with_retry(&[Duration::ZERO], || async {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err(WorkspaceError::new("provider", "down"))
        })
        .await;
        assert!(none.is_none());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
