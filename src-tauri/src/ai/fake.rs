//! Test double for [`ClaudeRunner`]: plays back scripted outcomes and records specs.
use super::command::RunSpec;
use super::profiles::AiProfile;
use super::runner::ClaudeRunner;
use super::stream::{AiError, ErrorClass, RunEvent, RunOutcome};
use futures_util::future::BoxFuture;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// Holds a run open: `started` is notified when a run begins, and the run returns only after
/// `release` is notified (or it is cancelled).
#[derive(Clone, Default)]
pub struct Gate {
    pub started: Arc<Notify>,
    pub release: Arc<Notify>,
}

/// What a scripted run does besides answering (Claude editing files in its folder).
type OnRun = Box<dyn Fn(&RunSpec) + Send + Sync>;

#[derive(Default)]
pub struct FakeRunner {
    script: Mutex<VecDeque<Result<RunOutcome, AiError>>>,
    calls: Mutex<Vec<RunSpec>>,
    gate: Option<Gate>,
    on_run: Mutex<Option<OnRun>>,
}

impl FakeRunner {
    pub fn new(script: Vec<Result<RunOutcome, AiError>>) -> Self {
        Self {
            script: Mutex::new(script.into()),
            calls: Mutex::new(Vec::new()),
            gate: None,
            on_run: Mutex::new(None),
        }
    }

    /// Every run calls `f` with its spec before it answers (as Claude would change files in
    /// the run's folder).
    pub fn on_run(&self, f: impl Fn(&RunSpec) + Send + Sync + 'static) {
        *self.on_run.lock().unwrap() = Some(Box::new(f));
    }

    /// A runner whose runs wait at the returned [`Gate`].
    pub fn gated(script: Vec<Result<RunOutcome, AiError>>) -> (Self, Gate) {
        let gate = Gate::default();
        let runner = Self {
            gate: Some(gate.clone()),
            ..Self::new(script)
        };
        (runner, gate)
    }

    /// Appends a scripted JSON structured response to the runner queue.
    pub fn push_json(&self, structured: serde_json::Value) {
        let text = structured.to_string();
        self.script.lock().unwrap().push_back(Ok(RunOutcome {
            structured: Some(structured),
            text,
            usage: super::stream::Usage {
                input_tokens: 400,
                output_tokens: 80,
                ..Default::default()
            },
            cost_usd: Some(0.008),
            duration_ms: 850,
            model: Some("claude-sonnet-4-5".into()),
        }));
    }

    /// Every spec that was run, in order.
    pub fn calls(&self) -> Vec<RunSpec> {
        self.calls.lock().unwrap().clone()
    }
}

impl ClaudeRunner for FakeRunner {
    fn run<'a>(
        &'a self,
        spec: RunSpec,
        _profile: &'a AiProfile,
        cancel: CancellationToken,
        on_event: Box<dyn Fn(RunEvent) + Send>,
    ) -> BoxFuture<'a, Result<RunOutcome, AiError>> {
        if let Some(f) = self.on_run.lock().unwrap().as_ref() {
            f(&spec);
        }
        self.calls.lock().unwrap().push(spec);
        let next = self.script.lock().unwrap().pop_front();
        let gate = self.gate.clone();
        // Like the CLI, the start event names the model the answer will come from.
        let model = next
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|o| o.model.clone());
        Box::pin(async move {
            on_event(RunEvent::Started {
                version: None,
                model,
            });
            if let Some(gate) = gate {
                gate.started.notify_one();
                tokio::select! {
                    _ = gate.release.notified() => {}
                    _ = cancel.cancelled() => {}
                }
            }
            if cancel.is_cancelled() {
                return Err(AiError::new(ErrorClass::Cancelled));
            }
            next.unwrap_or_else(|| Err(AiError::new(ErrorClass::Failed)))
        })
    }
}
