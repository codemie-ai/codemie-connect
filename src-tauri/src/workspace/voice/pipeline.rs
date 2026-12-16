//! The voice of one reply, assembled the same way for every reply path (spec 2b item 1): the
//! layer list, the ask, the built-in layer from the shared pack selection, the gather, the
//! user's own examples, merge with budgets, and render. Private sources are barred by the
//! gather; nothing here runs Claude.
use std::collections::HashSet;
use std::time::Instant;

use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

use super::super::models::{Connection, Record, Result, Workspace};
use super::super::prompts::FullTexts;
use super::super::reply_context::{internal::Recipients, GatherResult, Skip, SourceUse, Status};
use super::super::twin::engine::{load_autopilot_settings, resolve_dispatch_surface};
use super::super::twin::pack::{readiness, PackReadiness, UnavailableReason};
use super::super::twin::rules::CommRule;
use super::super::Core;
use super::ask::{ask_person, build_ask, Around, PlaybookRef, Purpose};
use super::cleanup::Cleaned;
use super::examples::{audience_for_reply, examples_for, Audience, Person};
use super::layers::{read_layers, Layer, LayerKey};
use super::merge::{merge, LayerCaps, LayerInput, LayerParts, Merged};
use super::render::render;

/// What came of the Reply skill (folder) layer. Decisions read this, never a provenance row.
#[derive(Debug, Clone, PartialEq)]
pub enum BuiltinStatus {
    /// The layer is off (or no layer is on).
    Off,
    /// The pack selection shaped the reply.
    Used,
    /// No Reply skill pack is set up.
    NotSetUp,
    /// The pack resolves but has nothing to follow.
    Empty,
    /// The pack redirects Claude or could not be read; the layer was skipped.
    Unavailable(UnavailableReason),
}

/// The `<voice>` block, and `<facts>` when any layer gave facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub voice: String,
    pub facts: Option<String>,
}

/// One reply's voice request. The pin is fixed before the run.
pub(crate) struct VoiceRequest<'a> {
    pub purpose: Purpose,
    pub workspace: &'a Workspace,
    pub account: &'a Connection,
    /// The message replied to.
    pub source: &'a Record,
    /// The Communication Rule the reply runs under; the built-in layer selects by it.
    pub rule: Option<&'a CommRule>,
    pub pin: PlaybookRef,
    /// Full Outlook texts read for the reply, by message id.
    pub texts: &'a FullTexts,
    /// The conversation as the reply reads it, oldest first.
    pub thread: &'a [Record],
    /// The message ids the reply reads (never used as examples).
    pub window: &'a [String],
    /// Who the reply reaches, built before the run: examples only for that one person.
    pub audience: Audience,
    pub cancel: &'a CancellationToken,
}

/// What the voice layers gave one reply.
#[derive(Debug, Clone)]
pub(crate) struct VoiceAssembly {
    pub merged: Merged,
    /// `None` when no layer gave anything.
    pub rendered: Option<Rendered>,
    pub builtin: BuiltinStatus,
    /// The merged parts hold a style, `person.writing`, a playbook or a rule.
    pub voice_given: bool,
    /// The plugins with an on, non-private layer that was asked and gave no answer (timeout,
    /// error, invalid, not loaded, cancelled). A rule pinning one of their playbooks holds.
    pub silent: Vec<String>,
    /// The plugins with an on, non-private layer that answered. A rule pinning one of their
    /// playbooks that the answer no longer offers holds.
    pub answered: Vec<String>,
    /// One provenance row per layer that is on, in rank order, rendered from the statuses.
    pub provenance: Vec<Value>,
    /// Some layer gave something or a source was asked: the reply records `provenance.voice`.
    pub recorded: bool,
}

impl VoiceAssembly {
    /// `provenance.voice`: the layers, the playbook used, the example count, the facts given,
    /// what was cut, and what the cleanup changed or flagged. Names and titles only, no text.
    pub fn voice_provenance(&self, playbook: &Option<String>, cleaned: &Cleaned) -> Value {
        let facts: Vec<Value> = self
            .merged
            .layers
            .iter()
            .flat_map(|l| {
                l.facts
                    .iter()
                    .map(move |f| json!({"title": f.title, "plugin": l.plugin}))
            })
            .collect();
        let cut: Vec<Value> = self
            .merged
            .cut
            .iter()
            .map(|(layer, parts)| json!({"layer": layer, "parts": parts}))
            .collect();
        json!({
            "layers": self.provenance,
            "playbook": playbook,
            "examples": self.merged.examples.len(),
            "facts": facts,
            "cut": cut,
            "cleaned": cleaned.cleaned,
            "flagged": cleaned.flagged,
        })
    }
}

/// Whether `m` holds a voice: a style, `person.writing`, a playbook or a rule from any layer.
/// Examples alone and facts alone are not a voice.
pub fn voice_given(m: &Merged) -> bool {
    m.layers.iter().any(|l| {
        l.style.is_some()
            || l.person.as_ref().is_some_and(|p| p.writing.is_some())
            || !l.playbooks.is_empty()
            || l.rule.is_some()
            || !l.rules.is_empty()
    })
}

/// What a layer gave, as its provenance row names it: `style`, `rules:2`, ...
fn parts_of(p: &LayerParts) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut flag = |name: &str, on: bool| {
        if on {
            out.push(name.into());
        }
    };
    flag("style", p.style.is_some());
    flag("person", p.person.is_some());
    flag("rule", p.rule.is_some());
    for (name, n) in [
        ("notes", p.notes.len()),
        ("playbooks", p.playbooks.len()),
        ("rules", p.rules.len()),
        ("facts", p.facts.len()),
        ("never", p.never.len()),
        ("examples", p.examples.len()),
    ] {
        if n > 0 {
            out.push(format!("{name}:{n}"));
        }
    }
    out
}

fn elapsed_ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn row(name: &str, plugin: Option<&str>, rank: usize) -> Value {
    json!({"plugin": plugin, "name": name, "rank": rank})
}

/// The person an ask names, if any.
fn person_of(v: &Value) -> Option<Person> {
    v.as_object().map(|p| Person {
        name: p.get("name").and_then(Value::as_str).map(String::from),
        address: p.get("address").and_then(Value::as_str).map(String::from),
        teams_id: p.get("teamsId").and_then(Value::as_str).map(String::from),
    })
}

impl Core {
    /// The chats catalog entry of `source`'s Teams chat, if the catalog has it.
    fn chat_entry(&self, c: &Connection, source: &Record) -> Result<Option<Value>> {
        let Some(id) = source.data["chatId"].as_str() else {
            return Ok(None);
        };
        Ok(self
            .repo()?
            .record("catalog", "chats", Some(&c.id), None)
            .ok()
            .and_then(|cat| {
                cat.data["values"]
                    .as_array()?
                    .iter()
                    .find(|e| e["id"] == id)
                    .cloned()
            }))
    }

    /// Who a reply to `source` reaches, built before the run from its dispatch surface (with
    /// `reply_all` when the reply chooses it), the person the ask names and the chats catalog.
    /// A source with no dispatch surface is `Unknown`.
    pub(crate) fn reply_audience(
        &self,
        c: &Connection,
        source: &Record,
        reply_all: Option<bool>,
    ) -> Result<Audience> {
        let Ok(surface) = resolve_dispatch_surface(source) else {
            return Ok(Audience::Unknown);
        };
        let chat = self.chat_entry(c, source)?;
        let around = Around {
            chat: chat.as_ref(),
            me_id: &c.user_id,
            ..Default::default()
        };
        let person = person_of(&ask_person(source, &around));
        Ok(audience_for_reply(
            &surface.with_reply_all(reply_all),
            source,
            person.as_ref(),
            chat.as_ref(),
        ))
    }

    /// Why an on built-in layer gave no pack selection, from the pack's readiness.
    fn builtin_not_used(&self, w: &Workspace) -> BuiltinStatus {
        let pack = self
            .repo()
            .and_then(|r| load_autopilot_settings(&r, &w.id))
            .and_then(|autopilot| self.reply_skill_pack(&autopilot));
        match pack.map(|p| readiness(&p)) {
            Err(e) => BuiltinStatus::Unavailable(UnavailableReason::Error(e.message)),
            Ok(PackReadiness::Empty) => BuiltinStatus::Empty,
            Ok(PackReadiness::Unavailable(UnavailableReason::Missing) | PackReadiness::Ready) => {
                BuiltinStatus::NotSetUp
            }
            Ok(PackReadiness::Unavailable(why)) => BuiltinStatus::Unavailable(why),
        }
    }

    /// The voice of one reply from the workspace's layer list. The built-in layer's kb
    /// presearch and the reply-context gather run at the same time; private sources are barred
    /// by the gather.
    pub(crate) async fn assemble_voice(&self, req: VoiceRequest<'_>) -> Result<VoiceAssembly> {
        let (w, c, source) = (req.workspace, req.account, req.source);
        let listing = self.reply_source_listing().await;
        let layers: Vec<Layer> = read_layers(&*self.repo()?, &w.id, &listing)
            .into_iter()
            .filter(|l| l.on && l.key != LayerKey::Defaults)
            .collect();
        if layers.is_empty() {
            return Ok(VoiceAssembly {
                merged: Merged::default(),
                rendered: None,
                builtin: BuiltinStatus::Off,
                voice_given: false,
                silent: Vec::new(),
                answered: Vec::new(),
                provenance: Vec::new(),
                recorded: false,
            });
        }
        let chat = self.chat_entry(c, source)?;
        let ask = build_ask(
            source,
            req.purpose,
            &req.pin,
            &Around {
                thread: req.thread,
                texts: Some(req.texts),
                chat: chat.as_ref(),
                me_id: &c.user_id,
            },
        );
        let person = person_of(&ask["person"]);
        let sources: Vec<SourceUse> = layers
            .iter()
            .filter_map(|l| match &l.key {
                LayerKey::Source { plugin, source } => Some(SourceUse {
                    plugin: plugin.clone(),
                    source: source.clone(),
                    private: l.private,
                    use_for: l.use_for,
                }),
                _ => None,
            })
            .collect();
        let builtin_on = layers.iter().any(|l| l.key == LayerKey::Builtin);
        let builtin = async {
            if !builtin_on {
                return (BuiltinStatus::Off, None);
            }
            let started = Instant::now();
            match self
                .draft_pack_selection(w, req.rule, source, req.texts, req.cancel)
                .await
            {
                Ok(Some(selection)) => {
                    (BuiltinStatus::Used, Some((selection, elapsed_ms(started))))
                }
                Ok(None) => (self.builtin_not_used(w), None),
                // The layer is skipped; the reply goes ahead without it.
                Err(e) => {
                    log::warn!("voice: the Reply skill layer failed: {}", e.message);
                    let why = UnavailableReason::Error(e.message);
                    (BuiltinStatus::Unavailable(why), None)
                }
            }
        };
        let gather = async {
            if sources.is_empty() {
                GatherResult::default()
            } else {
                self.gather_reply_context(
                    ask,
                    sources,
                    Recipients::Chat { verdict: None },
                    req.cancel,
                )
                .await
            }
        };
        let ((status, selection), gathered) = tokio::join!(builtin, gather);

        let mut inputs = Vec::new();
        let mut rows = Vec::new();
        let mut silent: Vec<String> = Vec::new();
        let mut answered: Vec<String> = Vec::new();
        for l in &layers {
            match &l.key {
                LayerKey::Builtin => {
                    let mut r = row(&l.name, None, l.rank);
                    let Some((selection, ms)) = &selection else {
                        // On, but it shaped nothing: the row says why, from the status.
                        r["skipped"] = match &status {
                            BuiltinStatus::Unavailable(UnavailableReason::Error(_)) => "error",
                            _ => "not ready",
                        }
                        .into();
                        rows.push(r);
                        continue;
                    };
                    let parts = LayerParts::from_selection(selection);
                    r["parts"] = json!(parts_of(&parts));
                    r["ms"] = (*ms).into();
                    rows.push(r);
                    inputs.push(LayerInput {
                        name: l.name.clone(),
                        plugin: None,
                        rank: l.rank,
                        caps: LayerCaps::builtin(),
                        parts,
                    });
                }
                LayerKey::Source { plugin, source } => {
                    let id = format!("{plugin}:{source}");
                    let mut r = row(&l.name, Some(plugin), l.rank);
                    let status = gathered.sources.iter().find(|s| s.id == id);
                    let answer = gathered.answers.iter().find(|a| a.id == id);
                    match (status.map(|s| &s.status), answer) {
                        (Some(Status::Answered { ms }), Some(a)) => {
                            let parts = LayerParts::from_answer(&a.answer);
                            r["parts"] = json!(parts_of(&parts));
                            r["ms"] = (*ms).into();
                            if !l.private && !answered.contains(plugin) {
                                answered.push(plugin.clone());
                            }
                            inputs.push(LayerInput {
                                name: l.name.clone(),
                                plugin: Some(plugin.clone()),
                                rank: l.rank,
                                caps: LayerCaps::plugin(),
                                parts,
                            });
                        }
                        (Some(Status::Skipped(skip)), _) => {
                            r["skipped"] = skip.reason().into();
                            // A private source is off for this reply, not silent.
                            let off = l.private
                                || matches!(
                                    skip,
                                    Skip::Private | Skip::ExternalRecipient | Skip::OrgUnknown
                                );
                            if !off && !silent.contains(plugin) {
                                silent.push(plugin.clone());
                            }
                        }
                        // Every source given comes back with a status.
                        _ => {
                            r["skipped"] = "error".into();
                            if !l.private && !silent.contains(plugin) {
                                silent.push(plugin.clone());
                            }
                        }
                    }
                    rows.push(r);
                }
                LayerKey::Examples => {
                    let started = Instant::now();
                    let window: HashSet<String> = req.window.iter().cloned().collect();
                    let r = self.repo()?;
                    let examples = examples_for(
                        &r,
                        &r.scope_of(w, c)?,
                        person.as_ref(),
                        &req.audience,
                        &window,
                    );
                    let parts = LayerParts::from_examples(examples);
                    let mut r = row(&l.name, None, l.rank);
                    r["parts"] = json!(parts_of(&parts));
                    r["ms"] = elapsed_ms(started).into();
                    rows.push(r);
                    if !parts.examples.is_empty() {
                        inputs.push(LayerInput {
                            name: l.name.clone(),
                            plugin: None,
                            rank: l.rank,
                            caps: LayerCaps::plugin(),
                            parts,
                        });
                    }
                }
                LayerKey::Defaults => {}
            }
        }
        // Nothing to say: no layer gave anything and no source was asked (a reply as today).
        let recorded = !inputs.is_empty()
            || layers
                .iter()
                .any(|l| matches!(l.key, LayerKey::Source { .. }));
        let given = !inputs.is_empty();
        let merged = merge(inputs, req.pin);
        Ok(VoiceAssembly {
            rendered: given.then(|| {
                let (voice, facts) = render(&merged);
                Rendered { voice, facts }
            }),
            voice_given: voice_given(&merged),
            silent,
            answered,
            merged,
            builtin: status,
            provenance: rows,
            recorded,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::examples::Example;
    use super::super::merge::{FactPart, RulePart};
    use super::*;

    fn layer(parts: LayerParts) -> LayerInput {
        LayerInput {
            name: "Knowledge".into(),
            plugin: Some("knowledge".into()),
            rank: 1,
            caps: LayerCaps::plugin(),
            parts,
        }
    }

    #[test]
    fn voice_given_false_for_examples_only() {
        let parts = LayerParts::from_examples(vec![Example {
            id: "m1".into(),
            at: 1,
            text: "Sure, will do.".into(),
        }]);
        let merged = merge(vec![layer(parts)], PlaybookRef::Auto);
        assert_eq!(merged.examples.len(), 1);
        assert!(!voice_given(&merged));
    }

    #[test]
    fn voice_given_false_for_facts_only() {
        let parts = LayerParts {
            facts: vec![FactPart {
                title: "Quota".into(),
                text: "The quota is 40.".into(),
            }],
            ..Default::default()
        };
        let merged = merge(vec![layer(parts)], PlaybookRef::Auto);
        assert_eq!(merged.layers[0].facts.len(), 1);
        assert!(!voice_given(&merged));
    }

    #[test]
    fn voice_given_by_a_style_or_a_rule() {
        let style = LayerParts {
            style: Some("Short.".into()),
            ..Default::default()
        };
        assert!(voice_given(&merge(vec![layer(style)], PlaybookRef::Auto)));
        let rules = LayerParts {
            rules: vec![RulePart {
                text: "Name the quota.".into(),
                why: None,
            }],
            ..Default::default()
        };
        assert!(voice_given(&merge(vec![layer(rules)], PlaybookRef::Auto)));
        assert!(!voice_given(&Merged::default()));
    }
}
