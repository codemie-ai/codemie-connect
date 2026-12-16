//! Merges what the voice layers gave a manual draft (spec §4): style from the highest layer,
//! person from the highest that has one, playbooks pinned or offered, rules and facts in rank
//! order, `never` as the union. Every layer carries its own part caps; merge applies them the
//! same way for every layer, cuts what is over at a line end with "…" and records the cut.
use super::super::reply_context::validate::Answer;
use super::super::twin::selection::{PackSelection, RuleMeta, SKILL_MD_MAX_CHARS};
use super::ask::PlaybookRef;
use super::examples::{Example, EXAMPLE_CHARS};

/// The part caps of one layer, in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerCaps {
    pub style: usize,
    /// `person.writing`.
    pub person: usize,
    pub person_about: usize,
    /// All of the layer's playbook text; a pinned playbook's full text is held to it too.
    pub playbooks: usize,
    /// Each offered (not pinned) playbook's text.
    pub playbook_preview: usize,
    pub rules: usize,
    pub facts: usize,
    pub examples: usize,
    pub example: usize,
    /// Each titled note (a Reply skill context file).
    pub note: usize,
    /// All of the layer's voice text (everything but facts).
    pub voice: usize,
    /// Whether the caps are one budget shared with every other `shared` layer, held in rank
    /// order, rather than this layer's own.
    pub shared: bool,
}

/// The voice budget plugin layers and Your messages are held to together.
pub const VOICE_BUDGET: usize = 9_000;
/// The facts budget plugin layers and Your messages are held to together.
pub const FACTS_BUDGET: usize = 2_500;

impl LayerCaps {
    /// Plugin layers and Your messages (§4 table), shared between them.
    pub fn plugin() -> Self {
        Self {
            style: 1_500,
            person: 3_000,
            person_about: 600,
            // Room for one plugin playbook whole (a source's procedure is often 2-3k): the
            // best-matching offered one goes whole, the rest as previews.
            playbooks: 4_000,
            playbook_preview: 300,
            rules: 1_200,
            facts: FACTS_BUDGET,
            examples: 1_200,
            example: EXAMPLE_CHARS,
            note: 0,
            voice: VOICE_BUDGET,
            shared: true,
        }
    }

    /// The Reply skill (folder) layer: today's sizes (`select_pack`), its own budget.
    pub fn builtin() -> Self {
        Self {
            style: SKILL_MD_MAX_CHARS,
            person: 0,
            person_about: 0,
            // Today's: a pinned playbook (8,000) with its excerpt (4,000) and 12 available.
            playbooks: 8_000 + 4_000 + 12 * 3_000,
            playbook_preview: 3_000,
            rules: 0,
            facts: 4_000,
            examples: 0,
            example: 0,
            note: 4_000,
            voice: usize::MAX,
            shared: false,
        }
    }
}

/// A titled item kept whatever style wins.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PersonPart {
    pub name: Option<String>,
    pub writing: Option<String>,
    pub about: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlaybookPart {
    pub slug: String,
    pub name: String,
    pub audience: Option<String>,
    pub language: Option<String>,
    pub delivery: Option<String>,
    /// The confidence the plugin asks for before this playbook sends on its own. After merge,
    /// the highest across the layers that offer the same id.
    pub confidence_threshold: Option<f32>,
    pub markdown: String,
    /// The excerpt a pinning rule's `source_ref` names.
    pub excerpt: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RulePart {
    pub text: String,
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FactPart {
    pub title: String,
    pub text: String,
}

/// What one layer gave, before merge.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayerParts {
    pub style: Option<String>,
    pub notes: Vec<Note>,
    pub person: Option<PersonPart>,
    /// The pinned playbook, when any, comes first.
    pub playbooks: Vec<PlaybookPart>,
    pub rule: Option<RuleMeta>,
    pub rules: Vec<RulePart>,
    pub facts: Vec<FactPart>,
    pub never: Vec<String>,
    pub examples: Vec<Example>,
}

impl LayerParts {
    /// The Reply skill pack selection: SKILL.md as style, context files as titled notes, the
    /// pinned playbook (with its excerpt) then the available ones, the rule's metadata and the
    /// kb hits as one fact.
    pub fn from_selection(s: &PackSelection) -> Self {
        let preview = |p: &super::super::twin::selection::PlaybookPreview| PlaybookPart {
            slug: p.slug.clone(),
            name: p.name.clone(),
            audience: Some(p.audience.clone()).filter(|s| !s.is_empty()),
            language: Some(p.language.clone()).filter(|s| !s.is_empty()),
            delivery: Some(p.delivery.clone()).filter(|s| !s.is_empty()),
            confidence_threshold: None,
            markdown: p.markdown.clone(),
            excerpt: None,
        };
        let mut playbooks = Vec::new();
        if let Some(p) = &s.pinned {
            playbooks.push(PlaybookPart {
                excerpt: p.source_excerpt.clone(),
                ..preview(&p.playbook)
            });
        }
        playbooks.extend(s.available.iter().map(preview));
        let facts = s
            .kb_hits
            .as_deref()
            .map(strip_kb_tags)
            .filter(|t| !t.is_empty())
            .map(|text| FactPart {
                title: "Knowledge base".into(),
                text,
            })
            .into_iter()
            .collect();
        Self {
            style: s.skill_md.as_ref().map(|m| m.markdown.clone()),
            notes: s
                .context_files
                .iter()
                .map(|c| Note {
                    title: c.title.clone(),
                    text: c.markdown.clone(),
                })
                .collect(),
            playbooks,
            rule: s.rule_meta.clone(),
            facts,
            ..Self::default()
        }
    }

    /// A validated plugin answer.
    pub(crate) fn from_answer(a: &Answer) -> Self {
        Self {
            style: a.style.clone(),
            person: a.person.as_ref().map(|p| PersonPart {
                name: p.name.clone(),
                writing: p.writing.clone(),
                about: p.about.clone(),
            }),
            playbooks: a
                .playbooks
                .iter()
                .map(|p| PlaybookPart {
                    slug: p.item.slug.clone(),
                    name: p.item.name.clone(),
                    audience: p.item.audience.clone(),
                    language: p.item.language.clone(),
                    delivery: p.item.delivery.clone(),
                    confidence_threshold: p.item.confidence_threshold.map(|t| t as f32),
                    markdown: p.markdown.clone(),
                    excerpt: None,
                })
                .collect(),
            rules: a
                .rules
                .iter()
                .map(|r| RulePart {
                    text: r.text.clone(),
                    why: r.why.clone(),
                })
                .collect(),
            facts: a
                .facts
                .iter()
                .map(|f| FactPart {
                    title: f
                        .title
                        .clone()
                        .or_else(|| f.reference.clone())
                        .unwrap_or_default(),
                    text: f.text.clone(),
                })
                .collect(),
            never: a.never.clone(),
            ..Self::default()
        }
    }

    /// Your messages.
    pub fn from_examples(examples: Vec<Example>) -> Self {
        Self {
            examples,
            ..Self::default()
        }
    }
}

/// The `<kb_hits>` block's inner text.
fn strip_kb_tags(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix("<kb_hits>").unwrap_or(s);
    let s = s.strip_suffix("</kb_hits>").unwrap_or(s);
    s.trim().to_string()
}

/// One layer for merge.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerInput {
    /// The name the user sees, also the `from` of its facts.
    pub name: String,
    /// The plugin id, `None` for core layers; prefixes the layer's playbook ids.
    pub plugin: Option<String>,
    /// 1 is the top.
    pub rank: usize,
    pub caps: LayerCaps,
    pub parts: LayerParts,
}

impl LayerInput {
    fn playbook_id(&self, slug: &str) -> String {
        match &self.plugin {
            Some(p) => format!("{p}:{slug}"),
            None => slug.to_string(),
        }
    }
}

/// A playbook as merged, with the id the model returns as `playbookUsed`.
#[derive(Debug, Clone, PartialEq)]
pub struct MergedPlaybook {
    pub id: String,
    pub pinned: bool,
    pub part: PlaybookPart,
}

/// What survives of one layer, in rank order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MergedLayer {
    pub name: String,
    pub plugin: Option<String>,
    pub rank: usize,
    pub style: Option<String>,
    pub notes: Vec<Note>,
    pub person: Option<PersonPart>,
    pub playbooks: Vec<MergedPlaybook>,
    pub rule: Option<RuleMeta>,
    pub rules: Vec<RulePart>,
    pub facts: Vec<FactPart>,
}

/// A fact or playbook a draft may cite: its `from` and `title`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Citation {
    pub source: String,
    pub title: String,
}

/// What the prompt offers to cite.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Offered {
    /// Playbook ids: a bare slug or `<plugin>:<slug>`.
    pub playbooks: Vec<String>,
    pub facts: Vec<Citation>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Merged {
    pub layers: Vec<MergedLayer>,
    pub never: Vec<String>,
    pub examples: Vec<Example>,
    /// Per layer name, the parts that were cut or dropped.
    pub cut: Vec<(String, Vec<String>)>,
    pub offered: Offered,
}

/// Cuts `text` to `limit` characters, back to the last line end when it is cut, with "…"
/// (counted). A line end at index 0 does not empty it; a limit of 0 does.
fn cut_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    if limit == 0 {
        return String::new();
    }
    let head: String = text.chars().take(limit - 1).collect();
    let kept = match head.rfind('\n') {
        Some(i) if i > 0 && !head[..i].trim().is_empty() => head[..i].trim_end(),
        _ => head.trim_end(),
    };
    format!("{kept}…")
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// A part a layer's caps hold.
#[derive(Debug, Clone, Copy)]
enum Part {
    Style,
    Person,
    PersonAbout,
    Playbooks,
    Rules,
    Facts,
    Examples,
    Notes,
}

const PARTS: usize = 8;

impl Part {
    fn cap(self, c: &LayerCaps) -> usize {
        match self {
            Part::Style => c.style,
            Part::Person => c.person,
            Part::PersonAbout => c.person_about,
            Part::Playbooks => c.playbooks,
            Part::Rules => c.rules,
            Part::Facts => c.facts,
            Part::Examples => c.examples,
            // Notes are held one by one (`note`) and by the voice budget.
            Part::Notes => usize::MAX,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Part::Style => "style",
            Part::Person | Part::PersonAbout => "person",
            Part::Playbooks => "playbooks",
            Part::Rules => "rules",
            Part::Facts => "facts",
            Part::Examples => "examples",
            Part::Notes => "notes",
        }
    }
}

/// What a budget has used: one per shared layers, one per layer with its own caps.
#[derive(Default)]
struct Meter {
    used: [usize; PARTS],
    /// A part whose items overflowed: the rest of it is dropped.
    full: [bool; PARTS],
    voice: usize,
}

impl Meter {
    fn room(&self, part: Part, caps: &LayerCaps) -> usize {
        if self.full[part as usize] {
            return 0;
        }
        let left = part.cap(caps).saturating_sub(self.used[part as usize]);
        match part {
            Part::Facts => left,
            _ => left.min(caps.voice.saturating_sub(self.voice)),
        }
    }

    fn count(&mut self, part: Part, n: usize) {
        self.used[part as usize] += n;
        if !matches!(part, Part::Facts) {
            self.voice += n;
        }
    }

    /// `text` cut to what is left of `part`, counted; `None` when nothing is left.
    fn text(
        &mut self,
        part: Part,
        caps: &LayerCaps,
        text: &str,
        cut: &mut Vec<&'static str>,
    ) -> Option<String> {
        let kept = cut_text(text, self.room(part, caps));
        if kept != text {
            cut.push(part.name());
        }
        self.count(part, chars(&kept));
        (!kept.is_empty()).then_some(kept)
    }

    /// Whether an item of `n` characters fits what is left of `part`; counted when it does.
    /// The first item that does not fit drops the rest of the part.
    fn item(
        &mut self,
        part: Part,
        caps: &LayerCaps,
        n: usize,
        cut: &mut Vec<&'static str>,
    ) -> bool {
        if n <= self.room(part, caps) {
            self.count(part, n);
            return true;
        }
        self.full[part as usize] = true;
        cut.push(part.name());
        false
    }
}

/// Merges `layers` (any order; ranked here) for one draft whose rule names `pinned`. Every
/// layer is held to its own caps; `shared` layers draw on one budget in rank order, so a
/// lower layer is cut first.
pub fn merge(mut layers: Vec<LayerInput>, pinned: PlaybookRef) -> Merged {
    layers.sort_by_key(|l| l.rank);
    let style_from = layers.iter().position(|l| l.parts.style.is_some());
    let person_from = layers.iter().position(|l| l.parts.person.is_some());
    let pin_id = match &pinned {
        PlaybookRef::Auto => None,
        PlaybookRef::Builtin(slug) => Some(slug.clone()),
        PlaybookRef::Plugin { plugin, slug } => Some(format!("{plugin}:{slug}")),
    };
    // A pin no layer offers falls back to offering every playbook, as without a pin.
    let pin = pin_id.filter(|id| {
        layers.iter().any(|l| {
            l.parts
                .playbooks
                .iter()
                .any(|p| l.playbook_id(&p.slug) == *id)
        })
    });
    // The same playbook id offered by several layers: the top-ranked layer's part is kept and
    // it carries the highest threshold any of them asks for.
    let mut top_threshold: std::collections::HashMap<String, f32> = Default::default();
    for l in &layers {
        for p in &l.parts.playbooks {
            if let Some(t) = p.confidence_threshold {
                let e = top_threshold.entry(l.playbook_id(&p.slug)).or_insert(t);
                *e = e.max(t);
            }
        }
    }
    let mut seen_ids: std::collections::HashSet<String> = Default::default();
    let mut pin_taken = false;
    let mut shared = Meter::default();
    let mut out = Merged::default();
    for (i, l) in layers.into_iter().enumerate() {
        let mut own = Meter::default();
        let meter = if l.caps.shared { &mut shared } else { &mut own };
        let caps = l.caps;
        let mut cut: Vec<&'static str> = Vec::new();
        let ids: Vec<String> = l
            .parts
            .playbooks
            .iter()
            .map(|p| l.playbook_id(&p.slug))
            .collect();
        // A core layer (the built-in one) keeps its available playbooks beside a pin, as today.
        let core_layer = l.plugin.is_none();
        let parts = l.parts;
        let mut m = MergedLayer {
            name: l.name,
            plugin: l.plugin,
            rank: l.rank,
            rule: parts.rule,
            ..MergedLayer::default()
        };
        if Some(i) == style_from {
            if let Some(s) = &parts.style {
                m.style = meter.text(Part::Style, &caps, s, &mut cut);
            }
        }
        for n in &parts.notes {
            let room = caps.note.min(meter.room(Part::Notes, &caps));
            let text = cut_text(&n.text, room);
            if text != n.text {
                cut.push(Part::Notes.name());
            }
            meter.count(Part::Notes, chars(&text));
            if !text.is_empty() {
                m.notes.push(Note {
                    title: n.title.clone(),
                    text,
                });
            }
        }
        if Some(i) == person_from {
            if let Some(p) = &parts.person {
                m.person = Some(PersonPart {
                    name: p.name.clone(),
                    writing: p
                        .writing
                        .as_deref()
                        .and_then(|w| meter.text(Part::Person, &caps, w, &mut cut)),
                    about: p
                        .about
                        .as_deref()
                        .and_then(|a| meter.text(Part::PersonAbout, &caps, a, &mut cut)),
                });
            }
        }
        let mut offered_whole = false;
        for (mut p, id) in parts.playbooks.into_iter().zip(ids) {
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            if let Some(t) = top_threshold.get(&id) {
                p.confidence_threshold = Some(*t);
            }
            let pinning = match &pin {
                Some(pin) if *pin == id && !pin_taken => true,
                // The pin's own preview is not offered twice; other layers' playbooks yield.
                Some(pin) if *pin == id || !core_layer => continue,
                _ => false,
            };
            match pinning {
                true => {
                    pin_taken = true;
                    let markdown = meter
                        .text(Part::Playbooks, &caps, &p.markdown, &mut cut)
                        .unwrap_or_default();
                    let excerpt = p
                        .excerpt
                        .as_deref()
                        .and_then(|e| meter.text(Part::Playbooks, &caps, e, &mut cut));
                    m.playbooks.push(MergedPlaybook {
                        id,
                        pinned: true,
                        part: PlaybookPart {
                            markdown,
                            excerpt,
                            ..p
                        },
                    });
                }
                false => {
                    // A plugin layer's first offered playbook (its best match) goes whole when it
                    // fits, so the model can follow it; the others stay previews, leaving room for
                    // rules and examples. The built-in layer keeps its previews as they were.
                    let whole = caps.shared
                        && !offered_whole
                        && chars(&p.markdown) <= meter.room(Part::Playbooks, &caps);
                    offered_whole |= whole;
                    let markdown = if whole {
                        p.markdown.clone()
                    } else {
                        cut_text(&p.markdown, caps.playbook_preview)
                    };
                    if markdown != p.markdown {
                        cut.push(Part::Playbooks.name());
                    }
                    if !meter.item(Part::Playbooks, &caps, chars(&markdown), &mut cut) {
                        continue;
                    }
                    m.playbooks.push(MergedPlaybook {
                        id,
                        pinned: false,
                        part: PlaybookPart {
                            markdown,
                            excerpt: None,
                            ..p
                        },
                    });
                }
            }
        }
        for r in parts.rules {
            let n = chars(&r.text) + r.why.as_deref().map_or(0, chars);
            if meter.item(Part::Rules, &caps, n, &mut cut) {
                m.rules.push(r);
            }
        }
        for f in parts.facts {
            if meter.item(Part::Facts, &caps, chars(&f.text), &mut cut) {
                m.facts.push(f);
            }
        }
        for e in parts.examples {
            let text = cut_text(&e.text, caps.example);
            if text != e.text {
                cut.push(Part::Examples.name());
            }
            if meter.item(Part::Examples, &caps, chars(&text), &mut cut) {
                out.examples.push(Example { text, ..e });
            }
        }
        for n in parts.never {
            if !out.never.contains(&n) {
                out.never.push(n);
            }
        }
        let mut names: Vec<String> = Vec::new();
        for c in cut {
            if !names.iter().any(|n| n == c) {
                names.push(c.to_string());
            }
        }
        if !names.is_empty() {
            out.cut.push((m.name.clone(), names));
        }
        out.offered
            .playbooks
            .extend(m.playbooks.iter().map(|p| p.id.clone()));
        out.offered
            .facts
            .extend(
                m.facts
                    .iter()
                    .filter(|f| !f.title.is_empty())
                    .map(|f| Citation {
                        source: m.name.clone(),
                        title: f.title.clone(),
                    }),
            );
        out.layers.push(m);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::render::render;
    use super::*;
    use crate::workspace::twin::selection::{
        ContextFile, PinnedPlaybook, PlaybookPreview, SkillInstructions,
    };

    fn plugin(name: &str, id: &str, rank: usize, parts: LayerParts) -> LayerInput {
        LayerInput {
            name: name.into(),
            plugin: Some(id.into()),
            rank,
            caps: LayerCaps::plugin(),
            parts,
        }
    }

    fn builtin(rank: usize, s: &PackSelection) -> LayerInput {
        LayerInput {
            name: "Reply skill (folder)".into(),
            plugin: None,
            rank,
            caps: LayerCaps::builtin(),
            parts: LayerParts::from_selection(s),
        }
    }

    fn examples_layer(rank: usize, examples: Vec<Example>) -> LayerInput {
        LayerInput {
            name: "Your messages".into(),
            plugin: None,
            rank,
            caps: LayerCaps::plugin(),
            parts: LayerParts::from_examples(examples),
        }
    }

    fn layer<'a>(m: &'a Merged, name: &str) -> &'a MergedLayer {
        m.layers.iter().find(|l| l.name == name).unwrap()
    }

    fn cut_of<'a>(m: &'a Merged, name: &str) -> Option<&'a Vec<String>> {
        m.cut.iter().find(|(n, _)| n == name).map(|(_, p)| p)
    }

    fn person(name: &str) -> PersonPart {
        PersonPart {
            name: Some(name.into()),
            writing: Some(format!("{name} writes short")),
            about: None,
        }
    }

    fn rules(n: usize, len: usize, tag: char) -> Vec<RulePart> {
        (0..n)
            .map(|_| RulePart {
                text: tag.to_string().repeat(len),
                why: None,
            })
            .collect()
    }

    fn facts(titles: &[&str], len: usize) -> Vec<FactPart> {
        titles
            .iter()
            .map(|t| FactPart {
                title: (*t).into(),
                text: "f".repeat(len),
            })
            .collect()
    }

    fn preview(slug: &str, len: usize) -> PlaybookPreview {
        PlaybookPreview {
            slug: slug.into(),
            path: format!("playbooks/{slug}.md"),
            name: format!("{slug} name"),
            audience: "team".into(),
            language: "en".into(),
            delivery: "single".into(),
            markdown: "p".repeat(len),
        }
    }

    #[test]
    fn auto_plugin_best_playbook_goes_whole_the_rest_previews() {
        let a = plugin(
            "Knowledge",
            "knowledge",
            1,
            LayerParts {
                playbooks: vec![playbook("budget", 2_534), playbook("other", 2_000)],
                ..LayerParts::default()
            },
        );
        let m = merge(vec![a], PlaybookRef::Auto);
        let pbs = &layer(&m, "Knowledge").playbooks;
        assert_eq!(
            pbs[0].part.markdown.chars().count(),
            2_534,
            "the first is whole"
        );
        assert!(
            pbs[1].part.markdown.chars().count() <= 300,
            "the next falls back to a preview"
        );
        let pinned = merge(
            vec![plugin(
                "Knowledge",
                "knowledge",
                1,
                LayerParts {
                    playbooks: vec![playbook("budget", 2_534)],
                    ..LayerParts::default()
                },
            )],
            PlaybookRef::Plugin {
                plugin: "knowledge".into(),
                slug: "budget".into(),
            },
        );
        assert_eq!(
            layer(&pinned, "Knowledge").playbooks[0]
                .part
                .markdown
                .chars()
                .count(),
            2_534,
            "a pinned plugin playbook is whole"
        );
    }

    fn playbook(slug: &str, len: usize) -> PlaybookPart {
        PlaybookPart {
            slug: slug.into(),
            name: format!("{slug} name"),
            markdown: "q".repeat(len),
            ..PlaybookPart::default()
        }
    }

    fn lines(n: usize, width: usize) -> String {
        (0..n)
            .map(|_| "w".repeat(width))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn duplicate_prefixed_id_uses_top_layer_and_max_threshold() {
        let offer = |markdown: &str, t: f32| LayerParts {
            playbooks: vec![PlaybookPart {
                markdown: markdown.into(),
                confidence_threshold: Some(t),
                delivery: Some("single".into()),
                ..playbook("reply", 0)
            }],
            ..LayerParts::default()
        };
        let m = merge(
            vec![
                plugin("B", "p", 2, offer("from B", 0.9)),
                plugin("A", "p", 1, offer("from A", 0.8)),
            ],
            PlaybookRef::Auto,
        );
        let all: Vec<&MergedPlaybook> = m.layers.iter().flat_map(|l| &l.playbooks).collect();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "p:reply");
        assert_eq!(all[0].part.markdown, "from A");
        assert_eq!(all[0].part.confidence_threshold, Some(0.9));
        assert_eq!(all[0].part.delivery.as_deref(), Some("single"));
        assert_eq!(m.offered.playbooks, vec!["p:reply".to_string()]);
    }

    #[test]
    fn style_and_person_from_highest_layer() {
        let a = plugin(
            "A",
            "a",
            1,
            LayerParts {
                style: Some("A style".into()),
                ..LayerParts::default()
            },
        );
        let b = plugin(
            "B",
            "b",
            2,
            LayerParts {
                style: Some("B style".into()),
                person: Some(person("Priya")),
                ..LayerParts::default()
            },
        );
        let c = plugin(
            "C",
            "c",
            3,
            LayerParts {
                person: Some(person("Other")),
                ..LayerParts::default()
            },
        );
        let m = merge(vec![c, a, b], PlaybookRef::Auto);
        let ranks: Vec<usize> = m.layers.iter().map(|l| l.rank).collect();
        assert_eq!(ranks, vec![1, 2, 3]);
        assert_eq!(layer(&m, "A").style.as_deref(), Some("A style"));
        assert_eq!(layer(&m, "B").style, None);
        assert_eq!(layer(&m, "A").person, None);
        assert_eq!(layer(&m, "B").person, Some(person("Priya")));
        assert_eq!(layer(&m, "C").person, None);
    }

    #[test]
    fn lower_layer_rules_dropped_first() {
        let a = plugin(
            "A",
            "a",
            1,
            LayerParts {
                rules: rules(2, 500, 'a'),
                ..LayerParts::default()
            },
        );
        let b = plugin(
            "B",
            "b",
            2,
            LayerParts {
                rules: rules(2, 500, 'b'),
                ..LayerParts::default()
            },
        );
        let m = merge(vec![b, a], PlaybookRef::Auto);
        assert_eq!(layer(&m, "A").rules, rules(2, 500, 'a'));
        assert!(layer(&m, "B").rules.is_empty());
        assert_eq!(cut_of(&m, "B"), Some(&vec!["rules".to_string()]));
        assert_eq!(cut_of(&m, "A"), None);
    }

    #[test]
    fn never_is_union() {
        let a = plugin(
            "A",
            "a",
            1,
            LayerParts {
                never: vec!["em-dash".into(), "Kindly".into()],
                ..LayerParts::default()
            },
        );
        let b = plugin(
            "B",
            "b",
            2,
            LayerParts {
                never: vec!["Kindly".into(), "greeting:teams".into()],
                ..LayerParts::default()
            },
        );
        let m = merge(vec![a, b], PlaybookRef::Auto);
        assert_eq!(m.never, vec!["em-dash", "Kindly", "greeting:teams"]);
    }

    fn selection() -> PackSelection {
        PackSelection {
            skill_md: Some(SkillInstructions {
                path: "SKILL.md".into(),
                markdown: "SKILL body".into(),
            }),
            context_files: vec![
                ContextFile {
                    key: "me".into(),
                    path: Some("context/me.md".into()),
                    title: "About me".into(),
                    markdown: "I run the platform team.".into(),
                },
                ContextFile {
                    key: "work".into(),
                    path: None,
                    title: "My work".into(),
                    markdown: "Budgets and presales.".into(),
                },
            ],
            ..PackSelection::default()
        }
    }

    #[test]
    fn plugin_style_above_builtin_keeps_context_files() {
        let k = plugin(
            "Knowledge",
            "knowledge",
            1,
            LayerParts {
                style: Some("Plugin style".into()),
                ..LayerParts::default()
            },
        );
        let m = merge(vec![builtin(2, &selection()), k], PlaybookRef::Auto);
        let b = layer(&m, "Reply skill (folder)");
        assert_eq!(b.style, None);
        let titles: Vec<&str> = b.notes.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(titles, vec!["About me", "My work"]);
        let (voice, _) = render(&m);
        assert!(voice.contains("Plugin style"), "{voice}");
        assert!(!voice.contains("SKILL body"), "{voice}");
        assert!(voice.contains("About me") && voice.contains("I run the platform team."));
    }

    #[test]
    fn pinned_pack_slug_pins_only_builtin_playbook() {
        let mut s = selection();
        s.pinned = Some(PinnedPlaybook {
            playbook: preview("support", 100),
            source_excerpt: Some("the excerpt".into()),
        });
        s.available = vec![preview("support", 100), preview("other", 100)];
        let k = plugin(
            "Knowledge",
            "knowledge",
            1,
            LayerParts {
                playbooks: vec![playbook("support", 100), playbook("x", 100)],
                ..LayerParts::default()
            },
        );
        let m = merge(
            vec![k, builtin(2, &s)],
            PlaybookRef::Builtin("support".into()),
        );
        let all: Vec<&MergedPlaybook> = m.layers.iter().flat_map(|l| &l.playbooks).collect();
        // The pin, then the built-in layer's available playbooks beside it as today (the pin's
        // own preview is not offered twice); no other layer's playbooks.
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!(all[0].id, "support");
        assert!(all[0].pinned);
        assert_eq!(all[0].part.excerpt.as_deref(), Some("the excerpt"));
        assert_eq!(all[1].id, "other");
        assert!(!all[1].pinned);
        assert!(layer(&m, "Knowledge").playbooks.is_empty());
        assert_eq!(m.offered.playbooks, vec!["support", "other"]);
    }

    #[test]
    fn plugin_budget_9000_2500_cut_at_line_end_with_ellipsis_and_recorded() {
        let style = lines(100, 40);
        // A single line longer than its cap after a line end at index 0.
        let writing = format!("\n{}", "x".repeat(5_000));
        let a = plugin(
            "A",
            "a",
            1,
            LayerParts {
                style: Some(style.clone()),
                person: Some(PersonPart {
                    name: Some("Priya".into()),
                    writing: Some(writing),
                    about: Some(lines(30, 30)),
                }),
                playbooks: (0..6).map(|i| playbook(&format!("p{i}"), 600)).collect(),
                rules: rules(3, 500, 'r'),
                facts: facts(&["F1", "F2", "F3", "F4", "F5", "F6"], 600),
                ..LayerParts::default()
            },
        );
        let b = plugin(
            "B",
            "b",
            2,
            LayerParts {
                facts: facts(&["G1"], 300),
                ..LayerParts::default()
            },
        );
        let ex: Vec<Example> = (0..4)
            .map(|i| Example {
                id: format!("e{i}"),
                at: 1_700_000_000,
                text: "e".repeat(400),
            })
            .collect();
        let m = merge(vec![a, b, examples_layer(3, ex)], PlaybookRef::Auto);
        let la = layer(&m, "A");

        let s = la.style.as_deref().unwrap();
        assert!(
            s.chars().count() <= 1_500 && s.ends_with('…'),
            "{}",
            s.len()
        );
        let kept = s.trim_end_matches('…');
        assert!(style.starts_with(kept) && style[kept.len()..].starts_with('\n'));

        let p = la.person.as_ref().unwrap();
        let w = p.writing.as_deref().unwrap();
        assert!(w.trim().len() > 1 && w.ends_with('…') && w.chars().count() <= 3_000);
        let about = p.about.as_deref().unwrap();
        assert!(about.chars().count() <= 600 && about.ends_with('…'));

        let pb: usize = la
            .playbooks
            .iter()
            .map(|p| p.part.markdown.chars().count())
            .sum();
        assert!(pb <= 4_000, "{pb}");
        // The first offered goes whole, the rest are previews (300, cut with "…").
        assert!(la
            .playbooks
            .iter()
            .all(|p| p.part.markdown.chars().count() == 600 || p.part.markdown.ends_with('…')));

        let rule_chars: usize = la.rules.iter().map(|r| r.text.chars().count()).sum();
        assert!(rule_chars <= 1_200);
        assert_eq!(la.rules.len(), 2);

        let fact_chars: usize = m
            .layers
            .iter()
            .flat_map(|l| &l.facts)
            .map(|f| f.text.chars().count())
            .sum();
        assert!(fact_chars <= 2_500, "{fact_chars}");
        assert_eq!(la.facts.len(), 4);
        assert!(layer(&m, "B").facts.is_empty());

        // The best playbook whole leaves room for two of the four examples in this full budget.
        assert_eq!(m.examples.len(), 2);

        let voice: usize = s.chars().count()
            + w.chars().count()
            + about.chars().count()
            + pb
            + rule_chars
            + m.examples
                .iter()
                .map(|e| e.text.chars().count())
                .sum::<usize>();
        assert!(voice <= 9_000, "{voice}");

        let a_cut = cut_of(&m, "A").unwrap();
        for part in ["style", "person", "playbooks", "rules", "facts"] {
            assert!(a_cut.iter().any(|c| c == part), "{a_cut:?}");
        }
        assert_eq!(cut_of(&m, "B"), Some(&vec!["facts".to_string()]));
        assert_eq!(
            cut_of(&m, "Your messages"),
            Some(&vec!["examples".to_string()])
        );
    }

    #[test]
    fn builtin_layer_keeps_todays_sizes() {
        let mut s = PackSelection {
            skill_md: Some(SkillInstructions {
                path: "SKILL.md".into(),
                markdown: "s".repeat(12_000),
            }),
            context_files: (0..6)
                .map(|i| ContextFile {
                    key: format!("k{i}"),
                    path: None,
                    title: format!("T{i}"),
                    markdown: "c".repeat(4_000),
                })
                .collect(),
            available: (0..12).map(|i| preview(&format!("p{i}"), 3_000)).collect(),
            kb_hits: Some(format!("<kb_hits>\n{}\n</kb_hits>", "k".repeat(4_000))),
            ..PackSelection::default()
        };
        let m = merge(vec![builtin(1, &s)], PlaybookRef::Auto);
        let b = layer(&m, "Reply skill (folder)");
        assert_eq!(b.style.as_deref().map(str::len), Some(12_000));
        assert_eq!(b.notes.len(), 6);
        assert!(b.notes.iter().all(|n| n.text.len() == 4_000));
        assert_eq!(b.playbooks.len(), 12);
        assert!(b.playbooks.iter().all(|p| p.part.markdown.len() == 3_000));
        assert_eq!(b.facts.len(), 1);
        assert_eq!(b.facts[0].text.len(), 4_000);
        assert!(m.cut.is_empty(), "{:?}", m.cut);

        s.pinned = Some(PinnedPlaybook {
            playbook: preview("p0", 8_000),
            source_excerpt: Some("excerpt".into()),
        });
        let m = merge(vec![builtin(1, &s)], PlaybookRef::Builtin("p0".into()));
        let b = layer(&m, "Reply skill (folder)");
        assert_eq!(b.playbooks.len(), 12, "the pin and the other 11 available");
        assert!(b.playbooks[0].pinned);
        assert_eq!(b.playbooks[0].part.markdown.len(), 8_000);
        assert!(b.playbooks[1..]
            .iter()
            .all(|p| !p.pinned && p.part.markdown.len() == 3_000));
        assert!(m.cut.is_empty(), "{:?}", m.cut);
    }

    #[test]
    fn offered_lists_surviving_playbooks_and_fact_source_titles() {
        let mut s = selection();
        s.available = vec![preview("a", 100), preview("b", 100)];
        let k = plugin(
            "Knowledge",
            "knowledge",
            2,
            LayerParts {
                playbooks: vec![playbook("x", 100)],
                facts: facts(&["EPM-1", "EPM-2"], 600),
                ..LayerParts::default()
            },
        );
        let p = plugin(
            "Projects",
            "projects",
            3,
            LayerParts {
                facts: facts(&["EPM-3", "EPM-4"], 1_000),
                ..LayerParts::default()
            },
        );
        let m = merge(vec![p, k, builtin(1, &s)], PlaybookRef::Auto);
        assert_eq!(m.offered.playbooks, vec!["a", "b", "knowledge:x"]);
        let cite = |source: &str, title: &str| Citation {
            source: source.into(),
            title: title.into(),
        };
        assert_eq!(
            m.offered.facts,
            vec![
                cite("Knowledge", "EPM-1"),
                cite("Knowledge", "EPM-2"),
                cite("Projects", "EPM-3")
            ]
        );
    }
}
