//! Reply-context sources: validation of what a source answers (`validate`), whether the
//! recipients are inside the organisation (`internal`) and the gather that asks the sources.
//!
//! The gather asks every eligible source at once under one deadline taken at entry: 3 s per
//! source and 3.5 s in all. It never waits for Graph or for a plugin reload, a source that fails
//! never fails the gather, and each source gets the caller's ask alone, never another answer.

pub(crate) mod internal;
pub(crate) mod validate;

use super::plugin_data::AskError;
use super::Core;
use internal::{is_internal, Recipients, Verdict};
use serde_json::Value;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use validate::{validate_answer, Answer};

/// How long the gather may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Budget {
    /// Each source's limit.
    pub source: Duration,
    /// The whole gather's limit, from entry.
    pub total: Duration,
}

pub(crate) const BUDGET: Budget = Budget {
    source: Duration::from_secs(3),
    total: Duration::from_millis(3_500),
};

/// How long past a source's deadline the gather still waits for its ask. The ask owns the
/// deadline: at it, a call still queued on the plugin is claimed so it never starts, and that
/// claim needs the ask polled once more. The gather's own timeout is only a backstop for an ask
/// that never returns, so it must not drop the ask at the same instant.
const CLAIM_GRACE: Duration = Duration::from_millis(50);

/// A source's "Use for" setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum UseFor {
    /// People in my organisation (the default).
    #[default]
    Organisation,
    Everyone,
}

/// One source to ask, as the caller chose it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceUse {
    pub plugin: String,
    pub source: String,
    pub private: bool,
    pub use_for: UseFor,
}

/// Why a source gave nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Skip {
    Timeout,
    Error,
    Invalid,
    ExternalRecipient,
    OrgUnknown,
    NotLoaded,
    /// A private source is never asked for a draft.
    Private,
    /// The run was cancelled before the source was asked.
    Cancelled,
}

impl Skip {
    /// The skip as the result lists it.
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Skip::Timeout => "timeout",
            Skip::Error => "error",
            Skip::Invalid => "invalid",
            Skip::ExternalRecipient => "external recipient",
            Skip::OrgUnknown => "organisation unknown",
            Skip::NotLoaded => "not loaded",
            Skip::Private => "private",
            Skip::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    Answered { ms: u64 },
    Skipped(Skip),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SourceStatus {
    /// `<plugin>:<source>`.
    pub id: String,
    pub status: Status,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SourceAnswer {
    pub id: String,
    pub answer: Answer,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct GatherResult {
    /// The validated answers, in the order the sources were given.
    pub answers: Vec<SourceAnswer>,
    /// Every source given, in order, with what came of it.
    pub sources: Vec<SourceStatus>,
}

impl Core {
    /// Asks `sources` for reply context about `ask`, within [`BUDGET`].
    pub(crate) async fn gather_reply_context(
        &self,
        ask: Value,
        sources: Vec<SourceUse>,
        recipients: Recipients,
        cancel: &CancellationToken,
    ) -> GatherResult {
        self.gather_within(ask, sources, recipients, BUDGET, cancel)
            .await
    }

    pub(crate) async fn gather_within(
        &self,
        ask: Value,
        sources: Vec<SourceUse>,
        recipients: Recipients,
        budget: Budget,
        cancel: &CancellationToken,
    ) -> GatherResult {
        let entry = tokio::time::Instant::now();
        let deadline = entry + budget.source.min(budget.total);
        // The total caps the whole gather: past it no source is waited for, claim grace included.
        let backstop = (deadline + CLAIM_GRACE).min(entry + budget.total);
        // Judged once, from the cached organisation: never waits for Graph.
        let org = self
            .repo()
            .ok()
            .and_then(|r| r.settings().ok()?.active_connection)
            .and_then(|cid| self.org_for(&cid));
        let verdict = is_internal(org.as_ref(), &recipients);
        let caller = self.plugin_caller.get().cloned();
        let asks = sources.iter().map(|s| {
            let id = format!("{}:{}", s.plugin, s.source);
            let barred = s.private && s.use_for == UseFor::Organisation;
            // The bar: a private source is never asked, whatever its "Use for".
            let skip = match verdict {
                _ if s.private => Some(Skip::Private),
                Verdict::External if barred => Some(Skip::ExternalRecipient),
                Verdict::OrgUnknown if barred => Some(Skip::OrgUnknown),
                _ => None,
            };
            // The call starts only when its turn comes and the run is still on.
            let start = match (skip, &caller) {
                (None, Some(c)) => {
                    let (c, plugin, source, ask) =
                        (c.clone(), s.plugin.clone(), s.source.clone(), ask.clone());
                    Some(move || c.ask_reply_source(&plugin, &source, ask, deadline.into_std()))
                }
                _ => None,
            };
            let cancel = cancel.clone();
            async move {
                let outcome = match (skip, start) {
                    (Some(skip), _) => Err(skip),
                    (None, None) => Err(Skip::NotLoaded),
                    // After cancel no new call starts; one already started runs to its limit.
                    (None, Some(_)) if cancel.is_cancelled() => Err(Skip::Cancelled),
                    (None, Some(start)) => match tokio::time::timeout_at(backstop, start()).await {
                        Err(_) | Ok(Err(AskError::Timeout)) => Err(Skip::Timeout),
                        Ok(Err(AskError::NotLoaded)) => Err(Skip::NotLoaded),
                        Ok(Err(AskError::Error(why))) => {
                            log::info!("reply context: {id} failed: {why}");
                            Err(Skip::Error)
                        }
                        Ok(Ok(raw)) => {
                            let ms = u64::try_from(entry.elapsed().as_millis()).unwrap_or(u64::MAX);
                            validate_answer(raw).map(|a| (a, ms)).map_err(|e| {
                                log::info!("reply context: {id} answered invalid {}", e.0);
                                Skip::Invalid
                            })
                        }
                    },
                };
                (id, outcome)
            }
        });
        let done = futures_util::future::join_all(asks).await;
        let mut out = GatherResult::default();
        for (id, outcome) in done {
            let status = match outcome {
                Ok((answer, ms)) => {
                    out.answers.push(SourceAnswer {
                        id: id.clone(),
                        answer,
                    });
                    Status::Answered { ms }
                }
                Err(skip) => Status::Skipped(skip),
            };
            out.sources.push(SourceStatus { id, status });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::internal::Recipients;
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::org::Org;
    use crate::workspace::plugin_data::{AskError, PluginCaller};
    use crate::workspace::Core;
    use futures_util::future::BoxFuture;
    use serde_json::{json, Value};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    /// What the fake does when one source is asked.
    #[derive(Clone)]
    enum Act {
        Answer(Value),
        Hang,
        NotLoaded,
        Fail,
        /// Waits for the plugin's one worker, then holds it for `HOLD` (a started call left to
        /// the host's limit); a call still queued at its deadline never starts.
        Slow,
        /// Like the host's `ask_by` at its deadline: one more poll after the deadline, then it
        /// claims the still-queued call and answers Timeout.
        ClaimAtDeadline,
    }

    const HOLD: Duration = Duration::from_secs(5);

    #[derive(Default)]
    struct Fake {
        acts: HashMap<String, Act>,
        asks: Mutex<Vec<(String, Value)>>,
        worker: Arc<tokio::sync::Mutex<()>>,
        claimed: Arc<std::sync::atomic::AtomicBool>,
        /// Cancelled by the first ask: the run's cancel fires once a call has started.
        cancel_on_ask: Option<CancellationToken>,
    }

    impl Fake {
        fn with(acts: &[(&str, Act)]) -> Arc<Self> {
            Arc::new(Self {
                acts: acts
                    .iter()
                    .map(|(k, a)| (k.to_string(), a.clone()))
                    .collect(),
                ..Default::default()
            })
        }
    }

    impl PluginCaller for Fake {
        fn call_plugin(
            &self,
            _: &str,
            _: &str,
            _: Value,
        ) -> BoxFuture<'static, Result<Value, String>> {
            Box::pin(async { Err("unused".into()) })
        }

        fn ask_reply_source(
            &self,
            plugin: &str,
            source_id: &str,
            ask: Value,
            deadline: std::time::Instant,
        ) -> BoxFuture<'static, Result<Value, AskError>> {
            let key = format!("{plugin}:{source_id}");
            self.asks.lock().unwrap().push((key.clone(), ask));
            if let Some(cancel) = &self.cancel_on_ask {
                cancel.cancel();
            }
            let act = self.acts.get(&key).cloned().unwrap_or(Act::Fail);
            let worker = self.worker.clone();
            let claimed = self.claimed.clone();
            Box::pin(async move {
                match act {
                    Act::Answer(v) => Ok(v),
                    Act::Hang => futures_util::future::pending().await,
                    Act::NotLoaded => Err(AskError::NotLoaded),
                    Act::Fail => Err(AskError::Error("boom".into())),
                    Act::ClaimAtDeadline => {
                        tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
                        tokio::task::yield_now().await;
                        claimed.store(true, std::sync::atomic::Ordering::SeqCst);
                        Err(AskError::Timeout)
                    }
                    Act::Slow => {
                        let dl = tokio::time::Instant::from_std(deadline);
                        let Ok(guard) = tokio::time::timeout_at(dl, worker.lock_owned()).await
                        else {
                            return Err(AskError::Timeout);
                        };
                        let run = tokio::spawn(async move {
                            tokio::time::sleep(HOLD).await;
                            drop(guard);
                            json!({})
                        });
                        match tokio::time::timeout_at(dl, run).await {
                            Ok(Ok(v)) => Ok(v),
                            _ => Err(AskError::Timeout),
                        }
                    }
                }
            })
        }
    }

    fn core(dir: &std::path::Path, fake: Arc<Fake>) -> Arc<Core> {
        let core = crate::workspace::test_core(dir, Arc::new(FakeRunner::new(vec![])), vec![]);
        core.set_plugin_caller(fake);
        core
    }

    /// Makes `conn-a` the active connection, with its organisation cached when `org` is set.
    fn signed_in(core: &Core, org: Option<Org>) {
        let mut r = core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some("conn-a".into());
        r.settings_update(&s).unwrap();
        if let Some(org) = org {
            core.orgs.lock().unwrap().insert("conn-a".into(), org);
        }
    }

    fn org() -> Org {
        Org {
            tenant_id: "tenant-a".into(),
            verified_domains: vec!["a.test".into()],
            consumer: false,
        }
    }

    fn mail(domain: &str) -> Recipients {
        Recipients::Mail {
            domains: vec![domain.into()],
            own_domain: None,
        }
    }

    fn src(plugin: &str, source: &str, private: bool, use_for: UseFor) -> SourceUse {
        SourceUse {
            plugin: plugin.into(),
            source: source.into(),
            private,
            use_for,
        }
    }

    fn status<'a>(r: &'a GatherResult, id: &str) -> &'a Status {
        &r.sources.iter().find(|s| s.id == id).unwrap().status
    }

    fn ask() -> Value {
        json!({"channel": "mail", "subject": "Budget", "text": "Can you approve?"})
    }

    #[tokio::test]
    async fn gather_returns_within_3500ms_with_hung_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[
            ("hung:s", Act::Hang),
            ("ok:s", Act::Answer(json!({"style": "Short."}))),
        ]);
        let core = core(dir.path(), fake);
        signed_in(&core, Some(org()));
        let start = std::time::Instant::now();
        let r = core
            .gather_reply_context(
                ask(),
                vec![
                    src("hung", "s", false, UseFor::Organisation),
                    src("ok", "s", false, UseFor::Organisation),
                ],
                mail("a.test"),
                &CancellationToken::new(),
            )
            .await;
        let took = start.elapsed();
        assert!(took >= Duration::from_secs(3), "{took:?}");
        assert!(took < Duration::from_millis(3_500), "{took:?}");
        assert_eq!(status(&r, "hung:s"), &Status::Skipped(Skip::Timeout));
        assert!(matches!(status(&r, "ok:s"), Status::Answered { .. }));
        assert_eq!(r.answers.len(), 1);
        assert_eq!(r.answers[0].id, "ok:s");
        assert_eq!(r.answers[0].answer.style.as_deref(), Some("Short."));
    }

    #[tokio::test]
    async fn gather_with_reload_pending_returns_at_once() {
        let dir = tempfile::tempdir().unwrap();
        // The real caller answers NotLoaded at once while a reload is pending.
        let fake = Fake::with(&[("p:a", Act::NotLoaded), ("p:b", Act::NotLoaded)]);
        let core = core(dir.path(), fake);
        signed_in(&core, Some(org()));
        let start = std::time::Instant::now();
        let r = core
            .gather_reply_context(
                ask(),
                vec![
                    src("p", "a", false, UseFor::Organisation),
                    src("p", "b", false, UseFor::Everyone),
                ],
                mail("x.test"),
                &CancellationToken::new(),
            )
            .await;
        // Well under the 3.5 s gather deadline; room for a busy CI machine.
        assert!(
            start.elapsed() < Duration::from_millis(2_000),
            "{:?}",
            start.elapsed()
        );
        assert_eq!(status(&r, "p:a"), &Status::Skipped(Skip::NotLoaded));
        assert_eq!(status(&r, "p:b"), &Status::Skipped(Skip::NotLoaded));
        assert_eq!(Skip::NotLoaded.reason(), "not loaded");
    }

    #[tokio::test]
    async fn second_gather_after_a_slow_plugin_still_keeps_its_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[
            ("slow:a", Act::Slow),
            ("slow:b", Act::Slow),
            ("slow:c", Act::Slow),
        ]);
        let core = core(dir.path(), fake);
        signed_in(&core, Some(org()));
        let budget = Budget {
            source: Duration::from_millis(300),
            total: Duration::from_millis(350),
        };
        let sources = || {
            ["a", "b", "c"]
                .iter()
                .map(|s| src("slow", s, false, UseFor::Organisation))
                .collect::<Vec<_>>()
        };
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let r = core
                .gather_within(
                    ask(),
                    sources(),
                    mail("a.test"),
                    budget,
                    &CancellationToken::new(),
                )
                .await;
            let took = start.elapsed();
            assert!(took < Duration::from_millis(350 + 150), "{took:?}");
            for s in &r.sources {
                assert_eq!(s.status, Status::Skipped(Skip::Timeout));
            }
        }
    }

    #[tokio::test]
    async fn the_source_claims_its_queued_call_before_the_gather_gives_up() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[("p:s", Act::ClaimAtDeadline)]);
        let core = core(dir.path(), fake.clone());
        signed_in(&core, Some(org()));
        let budget = Budget {
            source: Duration::from_millis(100),
            total: Duration::from_millis(150),
        };
        let r = core
            .gather_within(
                ask(),
                vec![src("p", "s", false, UseFor::Organisation)],
                mail("a.test"),
                budget,
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(status(&r, "p:s"), &Status::Skipped(Skip::Timeout));
        assert!(
            fake.claimed.load(std::sync::atomic::Ordering::SeqCst),
            "the gather dropped the ask before it could claim its queued call"
        );
    }

    #[test]
    fn the_budget_is_3s_per_source_and_3500ms_in_all() {
        assert_eq!(BUDGET.source, Duration::from_secs(3));
        assert_eq!(BUDGET.total, Duration::from_millis(3_500));
    }

    #[tokio::test]
    async fn one_failure_or_bad_answer_does_not_fail_the_gather() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[
            ("p:bad", Act::Fail),
            ("p:junk", Act::Answer(json!("not an object"))),
            (
                "p:good",
                Act::Answer(json!({"rules": [{"text": "Be brief."}]})),
            ),
        ]);
        let core = core(dir.path(), fake);
        signed_in(&core, Some(org()));
        let r = core
            .gather_reply_context(
                ask(),
                ["bad", "junk", "good"]
                    .iter()
                    .map(|s| src("p", s, false, UseFor::Organisation))
                    .collect(),
                mail("a.test"),
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(status(&r, "p:bad"), &Status::Skipped(Skip::Error));
        assert_eq!(status(&r, "p:junk"), &Status::Skipped(Skip::Invalid));
        assert!(matches!(status(&r, "p:good"), Status::Answered { .. }));
        assert_eq!(r.answers.len(), 1);
        assert_eq!(r.answers[0].answer.rules[0].text, "Be brief.");
        // Sources are listed in the order they were given.
        let ids: Vec<_> = r.sources.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["p:bad", "p:junk", "p:good"]);
        assert_eq!(Skip::Error.reason(), "error");
        assert_eq!(Skip::Invalid.reason(), "invalid");
        assert_eq!(Skip::Timeout.reason(), "timeout");
    }

    #[tokio::test]
    async fn no_ask_contains_another_sources_answer() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[
            ("one:s", Act::Answer(json!({"style": "SECRET-ONE"}))),
            (
                "two:s",
                Act::Answer(json!({"facts": [{"text": "SECRET-TWO"}]})),
            ),
        ]);
        let core = core(dir.path(), fake.clone());
        signed_in(&core, Some(org()));
        // Twice, so the second gather's asks could see the first's answers if they leaked.
        for _ in 0..2 {
            let r = core
                .gather_reply_context(
                    ask(),
                    vec![
                        src("one", "s", false, UseFor::Organisation),
                        src("two", "s", false, UseFor::Organisation),
                    ],
                    mail("a.test"),
                    &CancellationToken::new(),
                )
                .await;
            assert_eq!(r.answers.len(), 2);
        }
        let asks = fake.asks.lock().unwrap();
        assert_eq!(asks.len(), 4);
        for (_, a) in asks.iter() {
            assert_eq!(a, &ask());
        }
    }

    #[tokio::test]
    async fn open_sources_are_asked_whoever_the_recipient_is() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[
            ("p:open", Act::Answer(json!({"style": "y"}))),
            ("p:everyone", Act::Answer(json!({"style": "z"}))),
        ]);
        let core = core(dir.path(), fake);
        let sources = || {
            vec![
                src("p", "open", false, UseFor::Organisation),
                src("p", "everyone", false, UseFor::Everyone),
            ]
        };
        signed_in(&core, None);
        let r = core
            .gather_reply_context(ask(), sources(), mail("a.test"), &CancellationToken::new())
            .await;
        assert_eq!(r.answers.len(), 2);
        signed_in(&core, Some(org()));
        let r = core
            .gather_reply_context(
                ask(),
                sources(),
                mail("outside.test"),
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(r.answers.len(), 2);
        assert_eq!(Skip::OrgUnknown.reason(), "organisation unknown");
        assert_eq!(Skip::ExternalRecipient.reason(), "external recipient");
    }

    #[tokio::test]
    async fn private_source_is_never_asked_under_either_use_for() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[
            ("p:org", Act::Answer(json!({"style": "x"}))),
            ("p:all", Act::Answer(json!({"style": "y"}))),
        ]);
        let core = core(dir.path(), fake.clone());
        signed_in(&core, Some(org()));
        let r = core
            .gather_reply_context(
                ask(),
                vec![
                    src("p", "org", true, UseFor::Organisation),
                    src("p", "all", true, UseFor::Everyone),
                ],
                mail("a.test"),
                &CancellationToken::new(),
            )
            .await;
        assert!(fake.asks.lock().unwrap().is_empty());
        assert_eq!(status(&r, "p:org"), &Status::Skipped(Skip::Private));
        assert_eq!(status(&r, "p:all"), &Status::Skipped(Skip::Private));
        assert_eq!(Skip::Private.reason(), "private");
    }

    /// The total is a cap of its own on the whole gather: a source that hangs past its own
    /// deadline is not waited for beyond it, claim grace included.
    #[tokio::test(start_paused = true)]
    async fn budget_total_caps_the_whole_gather() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[("p:s", Act::Hang)]);
        let core = core(dir.path(), fake);
        signed_in(&core, Some(org()));
        let budget = Budget {
            source: Duration::from_millis(300),
            total: Duration::from_millis(320),
        };
        let start = tokio::time::Instant::now();
        let r = core
            .gather_within(
                ask(),
                vec![src("p", "s", false, UseFor::Organisation)],
                mail("a.test"),
                budget,
                &CancellationToken::new(),
            )
            .await;
        let took = start.elapsed();
        assert!(took <= budget.total, "{took:?}");
        assert_eq!(status(&r, "p:s"), &Status::Skipped(Skip::Timeout));
    }

    #[tokio::test]
    async fn signed_out_private_source_is_skipped_as_private() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake::with(&[("p:private", Act::Answer(json!({})))]);
        let core = core(dir.path(), fake);
        let r = core
            .gather_reply_context(
                ask(),
                vec![src("p", "private", true, UseFor::Organisation)],
                mail("a.test"),
                &CancellationToken::new(),
            )
            .await;
        assert_eq!(status(&r, "p:private"), &Status::Skipped(Skip::Private));
    }

    #[tokio::test]
    async fn cr020_no_plugin_call_after_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let cancel = CancellationToken::new();
        let fake = Arc::new(Fake {
            acts: [
                ("one:s", "Short."),
                ("two:s", "Long."),
                ("three:s", "Plain."),
            ]
            .into_iter()
            .map(|(k, s)| (k.to_string(), Act::Answer(json!({"style": s}))))
            .collect(),
            cancel_on_ask: Some(cancel.clone()),
            ..Default::default()
        });
        let core = core(dir.path(), fake.clone());
        signed_in(&core, Some(org()));
        let r = core
            .gather_reply_context(
                ask(),
                vec![
                    src("one", "s", false, UseFor::Organisation),
                    src("two", "s", false, UseFor::Organisation),
                    src("three", "s", false, UseFor::Organisation),
                ],
                mail("a.test"),
                &cancel,
            )
            .await;
        assert_eq!(
            fake.asks.lock().unwrap().len(),
            1,
            "no call starts after cancel"
        );
        assert_eq!(r.sources.len(), 3, "every source given has a status");
        assert_eq!(status(&r, "two:s"), &Status::Skipped(Skip::Cancelled));
    }
}
