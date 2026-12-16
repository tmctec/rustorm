//! Automatic duplicate resolution (docs/cli.md D39–D41).
//!
//! [`Workspace::resolve_plan`] groups every host defined in two or more
//! workspace files into one [`ResolveItem`] per set of blocks that share a
//! name, so three or more copies converge in one pass. Each item goes down
//! a ladder, and the first rule that decides it is recorded with a reason:
//!
//! 1. [`Rule::Identical`]: the directives match after normalization (key
//!    case, whitespace, key order) and so does the metadata.
//! 2. [`Rule::MetadataOnly`] and [`Rule::MetadataMerged`]: the directives
//!    match and only the metadata differs. The definition with metadata
//!    wins; metadata on several sides merges, and on a key clash the value
//!    from the most recently written file wins.
//! 3. [`Rule::Superset`]: one definition holds every directive of the
//!    others, with no contradicting value.
//! 4. Contradicting values: [`ResolvePlan::probe`] logs in with each side
//!    alone, then with merged candidates when no side does. One working
//!    side is [`Rule::OnlyOneLogsIn`]; several go to the tie-break
//!    ([`Rule::Maintained`], [`Rule::NonBackup`], [`Rule::NewerFile`],
//!    [`Rule::ReadFirst`]); a working merged candidate is
//!    [`Rule::MergedLogsIn`]. Nothing working, or no probe, leaves the item
//!    for the user ([`Rule::NoneLogsIn`], [`Rule::NotProbed`]).
//!
//! A choice the user made ([`ResolvePlan::decide`]) is [`Rule::YourChoice`]
//! and is never probed or overridden. [`Workspace::apply_plan`] writes the
//! result into one definition (the first in ssh's reading order that sits
//! in a non-backup file), removes the others, and names each backup-named
//! file left with no host so the caller can retire it. Nothing is written
//! until [`Workspace::save`], and no file is ever deleted.

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::cleanup::{
    chain_text, resolve_endpoint, run_probes, Endpoint, ProbeResult, ProbeStatus, ProbeTarget,
    Prober,
};
use crate::include::looks_like_backup;
use crate::keys::{canonical_key, is_multi_valued};
use crate::keyspec::{key_spec, KeyType};
use crate::meta::{HostMeta, MetaKey};
use crate::model::{Config, HostBlock};
use crate::ops::Env;
use crate::reconcile::{take_copy, take_key, BlockRef};
use crate::workspace::{Change, Workspace, WorkspaceLocation};
use crate::{Error, Result};

/// A place in ssh's reading order (see `Workspace::read_paths`).
type Rank = Vec<(usize, usize)>;

/// Merged metadata: the values per key.
type MetaValues = Vec<(MetaKey, Vec<String>)>;

/// Where each merged metadata key came from, and whether it was a clash.
type MetaFrom = Vec<(Take, bool)>;

/// The most merged candidates one item is probed with.
pub const MAX_MERGED: usize = 16;

/// The rule that decided an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// The directives and the metadata match after normalization.
    Identical,
    /// The directives match; one side carries metadata and wins.
    MetadataOnly,
    /// The directives match; metadata from several sides merges.
    MetadataMerged,
    /// One side holds every directive of the others.
    Superset,
    /// Of the contradicting sides, only one logs in.
    OnlyOneLogsIn,
    /// No side logs in alone; a merged candidate does.
    MergedLogsIn,
    /// Several log in; the rustorm-maintained one wins (metadata or a
    /// section banner).
    Maintained,
    /// Several log in; the one in a non-backup file wins.
    NonBackup,
    /// Several log in; the one in the most recently written file wins.
    NewerFile,
    /// Several log in; the one ssh reads first wins.
    ReadFirst,
    /// The user chose the side.
    YourChoice,
    /// Values contradict and nothing was probed.
    NotProbed,
    /// Values contradict and no side or merged candidate logs in.
    NoneLogsIn,
}

impl Rule {
    /// The rule as the reason line starts: `identical`, `metadata only`, ...
    pub fn label(self) -> &'static str {
        match self {
            Rule::Identical => "identical",
            Rule::MetadataOnly => "metadata only",
            Rule::MetadataMerged => "metadata merged",
            Rule::Superset => "superset",
            Rule::OnlyOneLogsIn => "only this one logs in",
            Rule::MergedLogsIn => "merged definition logs in",
            Rule::Maintained => "rustorm-maintained",
            Rule::NonBackup => "non-backup file",
            Rule::NewerFile => "newer file",
            Rule::ReadFirst => "read first by ssh",
            Rule::YourChoice => "your choice",
            Rule::NotProbed => "not probed",
            Rule::NoneLogsIn => "nothing logs in",
        }
    }

    /// True for the rules that leave the item for the user.
    pub fn needs_you(self) -> bool {
        matches!(self, Rule::NotProbed | Rule::NoneLogsIn)
    }
}

/// Whether an item is decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Decided, by a rule or by the user; `--apply` writes it.
    Resolved,
    /// Left for the user.
    NeedYou,
}

/// One definition of an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Side {
    /// The block and where it is.
    #[serde(flatten)]
    pub block: BlockRef,
    /// It carries metadata lines or sits under a section banner.
    pub maintained: bool,
    /// Its file looks like a backup.
    pub backup: bool,
    /// Its file's modification time, seconds since the epoch.
    pub modified: Option<u64>,
    /// The probe's status; `None` until probed.
    pub status: Option<ProbeStatus>,
    /// The probe's error text.
    pub detail: Option<String>,
    #[serde(skip)]
    rank: Vec<(usize, usize)>,
    #[serde(skip)]
    endpoint: Endpoint,
}

/// A key a merged result takes from one side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Take {
    /// The ssh keyword or metadata key.
    pub key: String,
    /// The index into [`ResolveItem::sides`] it comes from.
    pub side: usize,
}

/// A merged candidate: the base side's definition with some keys taken from
/// other sides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Merged {
    /// The side whose definition it starts from.
    pub base: usize,
    /// The keys taken from other sides.
    pub takes: Vec<Take>,
    /// The probe's status; `None` until probed.
    pub status: Option<ProbeStatus>,
    /// The probe's error text.
    pub detail: Option<String>,
    #[serde(skip)]
    endpoint: Endpoint,
}

/// A group of a contradicting set that resolves on its own (D39): its
/// sides match one another, so one block stands for them.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Partial {
    home: usize,
    result: String,
    drops: Vec<usize>,
}

/// The normalized directives of a block.
type Norm = BTreeMap<String, Vec<String>>;

/// One host defined in two or more files and how it resolves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolveItem {
    /// The primary name of the first side.
    pub name: String,
    /// Every concrete name on any side's `Host` line.
    pub names: Vec<String>,
    /// Every definition, in ssh's reading order.
    pub sides: Vec<Side>,
    /// Keys whose values contradict across the sides.
    pub differs: Vec<String>,
    /// The rule that decided it.
    pub rule: Rule,
    /// Resolved or left for the user.
    pub outcome: Outcome,
    /// `<rule>: <what happens>`, one line, no final period.
    pub reason: String,
    /// The side that holds the result after applying.
    pub home: usize,
    /// The side the result's directives come from; `None` when merged or
    /// undecided.
    pub keep: Option<usize>,
    /// The merged candidate that won, if any.
    pub merged: Option<Merged>,
    /// Metadata keys whose value one side decided: a clash (the most
    /// recently written file wins) or a key `keep` lacks.
    pub meta_from: Vec<Take>,
    /// The block as `--apply` writes it; `None` while undecided.
    pub result: Option<String>,
    /// In a set whose values contradict: the sides grouped so that within
    /// a group each side matches or holds the others' directives. The first
    /// of each group stands for it in the probes; empty otherwise.
    pub groups: Vec<Vec<usize>>,
    /// Every merged candidate generated for probing.
    #[serde(skip)]
    pub candidates: Vec<Merged>,
    /// For a set that needs you: per group with copies, the block written
    /// into the group's first non-backup side, and the sides dropped.
    #[serde(skip)]
    partial: Vec<Partial>,
    #[serde(skip)]
    context: Vec<(Vec<(usize, usize)>, String)>,
}

impl ResolveItem {
    /// True when `host` is one of the item's names.
    pub fn answers_to(&self, host: &str) -> bool {
        self.name == host || self.names.iter().any(|n| n == host)
    }

    /// The reason line: `<name>: <reason>.`
    pub fn line(&self) -> String {
        format!("{}: {}.", self.name, self.reason)
    }

    fn blocks(&self) -> Vec<HostBlock> {
        self.sides.iter().map(|s| block_of(&s.block.text)).collect()
    }
}

/// Every duplicate set in scope and how each resolves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvePlan {
    /// Items decided by a rule or by the user.
    pub resolved: usize,
    /// Items left for the user.
    pub need_you: usize,
    /// One per duplicate set, in ssh's reading order of the first side.
    pub items: Vec<ResolveItem>,
    /// True once [`ResolvePlan::probe`] ran to the end.
    pub probed: bool,
    /// True when a probe run was cancelled; such a plan never applies.
    pub cancelled: bool,
}

/// One probe result as [`ResolvePlan::probe`] reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProbeEvent {
    /// The item's name.
    pub host: String,
    /// The index into [`ResolvePlan::items`].
    pub item: usize,
    /// `~/.ssh/config.d/a:3` for a side, `merged: HostName from ...` for a
    /// merged candidate.
    pub candidate: String,
    /// What the probe found.
    pub status: ProbeStatus,
    /// The probe's error text.
    pub detail: Option<String>,
}

/// What [`Workspace::apply_plan`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PlanApplied {
    /// The names of the items written.
    pub resolved: Vec<String>,
    /// Items left for the user.
    pub need_you: usize,
    /// Items left for the user whose matching copies were dropped.
    pub partial: Vec<String>,
    /// Backup-named files left with no host, to retire after saving.
    pub retire: Vec<usize>,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn is_pattern(name: &str) -> bool {
    name.contains(['*', '?', '!'])
}

fn collapse(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses one block's text back into a [`HostBlock`].
pub(crate) fn block_of(text: &str) -> HostBlock {
    let mut text = text.to_string();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Config::parse(&text)
        .ok()
        .and_then(|c| c.hosts().first().map(|h| (*h).clone()))
        .unwrap_or_else(|| HostBlock::new(&[]))
}

fn norm_value(key: &str, value: &str) -> String {
    let v = collapse(value);
    let lower = key.eq_ignore_ascii_case("hostname")
        || key_spec(key).is_some_and(|s| matches!(s.kind, KeyType::Flag | KeyType::Choice { .. }));
    if lower {
        v.to_ascii_lowercase()
    } else {
        v
    }
}

/// The directives as compared: canonical key (lowercased) to its values,
/// whitespace collapsed, value order kept, only the first value of a
/// single-valued key, keys in any order.
fn normalized(block: &HostBlock) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for d in block.directives() {
        let key = canonical_key(&d.key);
        let slot = out.entry(key.to_ascii_lowercase()).or_default();
        if slot.is_empty() || is_multi_valued(&key) {
            slot.push(norm_value(&key, &d.value));
        }
    }
    out
}

fn canonical_of(lower: &str, blocks: &[HostBlock]) -> String {
    blocks
        .iter()
        .flat_map(HostBlock::directives)
        .find(|d| d.key.eq_ignore_ascii_case(lower))
        .map_or_else(|| lower.to_string(), |d| canonical_key(&d.key))
}

/// Metadata compared with tags as a case-insensitive set.
fn meta_key(meta: &HostMeta) -> HostMeta {
    let mut m = meta.clone();
    let mut tags: Vec<String> = m.tags.iter().map(|t| t.to_ascii_lowercase()).collect();
    tags.sort();
    m.tags = tags;
    m
}

/// True when `big` holds every directive of `small` with no contradicting
/// value.
fn covers(big: &BTreeMap<String, Vec<String>>, small: &BTreeMap<String, Vec<String>>) -> bool {
    small.iter().all(|(k, vals)| match big.get(k) {
        None => false,
        Some(b) if is_multi_valued(k) => vals.iter().all(|v| b.contains(v)),
        Some(b) => b == vals,
    })
}

/// Keys whose values are not the same on every side.
fn differing(norms: &[BTreeMap<String, Vec<String>>]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for n in norms {
        for k in n.keys() {
            if !keys.contains(k) {
                keys.push(k.clone());
            }
        }
    }
    keys.retain(|k| {
        let first = norms[0].get(k);
        norms.iter().any(|n| n.get(k) != first)
    });
    keys
}

/// The full tie-break order of `candidates`: rustorm-maintained, then a
/// non-backup file, then the newest file, then ssh's reading order.
fn ranked(sides: &[Side], candidates: &[usize]) -> Vec<usize> {
    let mut order = candidates.to_vec();
    order.sort_by(|&a, &b| {
        let (x, y) = (&sides[a], &sides[b]);
        y.maintained
            .cmp(&x.maintained)
            .then(x.backup.cmp(&y.backup))
            .then(y.modified.cmp(&x.modified))
            .then(a.cmp(&b))
    });
    order
}

/// The winner of `candidates` and the tie-break rule that set it apart
/// from the runner-up.
fn tie_break(sides: &[Side], candidates: &[usize]) -> (usize, Rule) {
    let order = ranked(sides, candidates);
    let (w, r) = (order[0], order[1]);
    let (x, y) = (&sides[w], &sides[r]);
    let rule = if x.maintained != y.maintained {
        Rule::Maintained
    } else if x.backup != y.backup {
        Rule::NonBackup
    } else if x.modified != y.modified {
        Rule::NewerFile
    } else {
        Rule::ReadFirst
    };
    (w, rule)
}

fn tie_text(rule: Rule) -> &'static str {
    match rule {
        Rule::Maintained => "which has metadata or a section banner",
        Rule::NonBackup => "which is not in a backup file",
        Rule::NewerFile => "whose file was written more recently",
        _ => "which ssh reads first",
    }
}

/// Merged metadata: every key from every side; tags as a union; a clash
/// takes the value of the most recently written file (reading order on a
/// tie). Returns the values per key and, for each key whose value came from
/// a side other than `keep`, that side, with a flag for a clash.
fn merge_meta(sides: &[Side], blocks: &[HostBlock], keep: usize) -> (MetaValues, MetaFrom) {
    let metas: Vec<HostMeta> = blocks.iter().map(HostBlock::meta).collect();
    let mut by_time: Vec<usize> = (0..sides.len()).collect();
    by_time.sort_by(|&a, &b| sides[b].modified.cmp(&sides[a].modified).then(a.cmp(&b)));
    let mut values = Vec::new();
    let mut from = Vec::new();
    for key in MetaKey::ALL {
        if key == MetaKey::Tags {
            let mut tags: Vec<String> = Vec::new();
            for (i, m) in metas.iter().enumerate() {
                for t in &m.tags {
                    if !tags.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                        tags.push(t.clone());
                        if i != keep && !from.iter().any(|(f, _): &(Take, bool)| f.key == "tags") {
                            from.push((
                                Take {
                                    key: "tags".to_string(),
                                    side: i,
                                },
                                false,
                            ));
                        }
                    }
                }
            }
            values.push((key, tags));
            continue;
        }
        let set: Vec<usize> = (0..sides.len())
            .filter(|&i| !metas[i].get(key).is_empty())
            .collect();
        let Some(&first) = set.first() else {
            values.push((key, Vec::new()));
            continue;
        };
        let clash = set
            .iter()
            .any(|&i| metas[i].get(key) != metas[first].get(key));
        let pick = if clash {
            *by_time
                .iter()
                .find(|i| set.contains(i))
                .expect("a side sets it")
        } else if set.contains(&keep) {
            keep
        } else {
            first
        };
        if clash || (pick != keep && metas[pick].get(key) != metas[keep].get(key)) {
            from.push((
                Take {
                    key: key.name().to_string(),
                    side: pick,
                },
                clash,
            ));
        }
        values.push((key, metas[pick].get(key)));
    }
    (values, from)
}

/// The block `--apply` writes: `base`'s directives with `takes` from other
/// sides and `meta` merged, installed into `home`'s `Host` line, section
/// and plain comments, with every side's names on the `Host` line.
fn build_result(
    blocks: &[HostBlock],
    home: usize,
    base: usize,
    takes: &[Take],
    meta: &[(MetaKey, Vec<String>)],
) -> HostBlock {
    let mut b = blocks[base].clone();
    for t in takes {
        take_key(&mut b, &blocks[t.side], &t.key);
    }
    for (k, v) in meta {
        b.set_meta(*k, v);
    }
    let mut h = blocks[home].clone();
    take_copy(&mut h, &b);
    let mut names = h.names();
    for blk in blocks {
        for n in blk.names() {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    if names != h.names() {
        h.set_names(&names);
    }
    h
}

/// The candidate block a probe logs in with: `Host <name>` and the
/// directives of `base` with `takes`.
fn probe_block(blocks: &[HostBlock], name: &str, base: usize, takes: &[Take]) -> HostBlock {
    let mut b = blocks[base].clone();
    for t in takes {
        take_key(&mut b, &blocks[t.side], &t.key);
    }
    let mut out = HostBlock::new(&[name.to_string()]);
    out.body = b.body;
    out
}

impl ResolvePlan {
    /// `3 resolved automatically, 1 need you.`
    pub fn summary(&self) -> String {
        format!(
            "{} resolved automatically, {} need you.",
            self.automatic(),
            self.need_you
        )
    }

    /// Items resolved by a rule, not by the user.
    pub fn automatic(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.outcome == Outcome::Resolved && i.rule != Rule::YourChoice)
            .count()
    }

    /// The text plan: one reason line per item, then [`ResolvePlan::summary`],
    /// or `no duplicates to resolve.` when there is none. Ends in `\n`.
    pub fn text(&self) -> String {
        if self.items.is_empty() {
            return "no duplicates to resolve.\n".to_string();
        }
        let mut out = String::new();
        for i in &self.items {
            out.push_str(&i.line());
            out.push('\n');
        }
        out.push_str(&self.summary());
        out.push('\n');
        out
    }

    /// The index of the item answering to `host`.
    pub fn find(&self, host: &str) -> Option<usize> {
        self.items.iter().position(|i| i.answers_to(host))
    }

    /// Items left for the user.
    pub fn need_you_items(&self) -> Vec<usize> {
        (0..self.items.len())
            .filter(|&i| self.items[i].outcome == Outcome::NeedYou)
            .collect()
    }

    fn count(&mut self) {
        self.resolved = self
            .items
            .iter()
            .filter(|i| i.outcome == Outcome::Resolved)
            .count();
        self.need_you = self.items.len() - self.resolved;
    }

    /// Records the user's choice for item `item`: side `side` wins, with
    /// [`Rule::YourChoice`]. A later probe never changes it. Metadata from
    /// the other sides merges as for every resolution.
    pub fn decide(&mut self, item: usize, side: usize) -> Result<()> {
        let it = self
            .items
            .get_mut(item)
            .ok_or_else(|| Error::Usage(format!("no resolve item {item}.")))?;
        if side >= it.sides.len() {
            return Err(Error::Usage(format!(
                "{} has {} definitions; there is no side {side}.",
                it.name,
                it.sides.len()
            )));
        }
        let label = it.sides[side].block.label.clone();
        settle(
            it,
            Rule::YourChoice,
            Some(side),
            None,
            format!("your choice: keeps {label}"),
        );
        self.count();
        Ok(())
    }

    /// Records the user's per-key choice for item `item`: the first side's
    /// definition with each key of `picks` taken from the side it names,
    /// with [`Rule::YourChoice`]. A pick of the first side changes nothing.
    pub fn decide_keys(&mut self, item: usize, picks: &[Take]) -> Result<()> {
        let it = self
            .items
            .get_mut(item)
            .ok_or_else(|| Error::Usage(format!("no resolve item {item}.")))?;
        if let Some(p) = picks.iter().find(|p| p.side >= it.sides.len()) {
            return Err(Error::Usage(format!(
                "{} has {} definitions; there is no side {}.",
                it.name,
                it.sides.len(),
                p.side
            )));
        }
        let takes: Vec<Take> = picks.iter().filter(|p| p.side != 0).cloned().collect();
        if takes.is_empty() {
            return self.decide(item, 0);
        }
        let merged = Merged {
            base: 0,
            takes,
            status: None,
            detail: None,
            endpoint: Endpoint::default(),
        };
        let reason = format!("your choice: {}", merged_text(&it.sides, &merged));
        settle(it, Rule::YourChoice, None, Some(merged), reason);
        self.count();
        Ok(())
    }

    /// Carries every decision of `self` (rules, probe results, the user's
    /// choices) onto `fresh`, a plan built again from the files as they are
    /// now, matching items by the file and text of every side. Fails with
    /// the name of a resolved item whose sides changed.
    pub fn carry(&self, fresh: &mut ResolvePlan) -> std::result::Result<(), String> {
        let key = |it: &ResolveItem| -> Vec<(std::path::PathBuf, String)> {
            it.sides
                .iter()
                .map(|s| (s.block.file.clone(), s.block.text.clone()))
                .collect()
        };
        for old in &self.items {
            match fresh.items.iter_mut().find(|f| key(f) == key(old)) {
                Some(f) => {
                    for (fs, os) in f.sides.iter_mut().zip(&old.sides) {
                        fs.status = os.status;
                        fs.detail = os.detail.clone();
                    }
                    f.differs = old.differs.clone();
                    f.rule = old.rule;
                    f.outcome = old.outcome;
                    f.reason = old.reason.clone();
                    f.keep = old.keep;
                    f.merged = old.merged.clone();
                    f.meta_from = old.meta_from.clone();
                    f.result = old.result.clone();
                    f.groups = old.groups.clone();
                    f.candidates = old.candidates.clone();
                    f.partial = old.partial.clone();
                }
                None if old.outcome == Outcome::Resolved => return Err(old.name.clone()),
                None => {}
            }
        }
        fresh.probed = self.probed;
        fresh.cancelled = self.cancelled;
        fresh.count();
        Ok(())
    }

    /// Every probe the plan needs: each side of each item that is still
    /// [`Rule::NotProbed`]. Item and side index per target.
    fn side_targets(&self, timeout: Duration) -> (Vec<ProbeTarget>, Vec<(usize, usize)>) {
        let mut targets = Vec::new();
        let mut index = Vec::new();
        for (i, it) in self.items.iter().enumerate() {
            if it.rule != Rule::NotProbed {
                continue;
            }
            let blocks = it.blocks();
            for s in leads(it) {
                let side = &it.sides[s];
                let block = probe_block(&blocks, &it.name, s, &[]);
                targets.push(ProbeTarget {
                    name: it.name.clone(),
                    file: side.block.file.clone(),
                    line: side.block.line,
                    endpoint: side.endpoint.clone(),
                    config: probe_config(&it.context, &side.rank, &block),
                    timeout,
                });
                index.push((i, s));
            }
        }
        (targets, index)
    }

    /// Logs in with every side of each contradicting item through
    /// `prober`, `jobs` at a time, each bounded by `timeout`; then, for each
    /// item where no side logs in, with its merged candidates. Each result
    /// goes to `on_event` as it lands. Items that are not contradicting are
    /// never probed. Once `cancel` is set no further probe starts, and the
    /// plan is marked cancelled.
    pub fn probe(
        &mut self,
        prober: &dyn Prober,
        timeout: Duration,
        jobs: usize,
        cancel: Option<&AtomicBool>,
        on_event: &mut dyn FnMut(&ProbeEvent),
    ) {
        let stopped = || cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::SeqCst));
        let (targets, index) = self.side_targets(timeout);
        let mut got: Vec<Option<ProbeResult>> = vec![None; targets.len()];
        run_probes(&targets, prober, jobs, cancel, &mut |n, r| {
            let (i, s) = index[n];
            let it = &mut self.items[i];
            it.sides[s].status = Some(r.status);
            it.sides[s].detail = r.detail.clone();
            on_event(&ProbeEvent {
                host: it.name.clone(),
                item: i,
                candidate: format!("{}:{}", it.sides[s].block.label, it.sides[s].block.line),
                status: r.status,
                detail: r.detail.clone(),
            });
            got[n] = Some(r);
        });
        if stopped() || got.iter().any(Option::is_none) {
            self.cancelled = true;
            self.count();
            return;
        }
        let pending: Vec<usize> = index.iter().map(|(i, _)| *i).collect();
        let mut pending: Vec<usize> = pending;
        pending.dedup();
        let mut merged_targets = Vec::new();
        let mut merged_index = Vec::new();
        for &i in &pending {
            let it = &mut self.items[i];
            let reps = leads(it);
            let working: Vec<usize> = reps
                .iter()
                .copied()
                .filter(|&s| it.sides[s].status.is_some_and(ProbeStatus::works))
                .collect();
            match working.len() {
                0 => {
                    let blocks = it.blocks();
                    let home_rank = it.sides[it.home].rank.clone();
                    for (c, cand) in it.candidates.iter().enumerate() {
                        let block = probe_block(&blocks, &it.name, cand.base, &cand.takes);
                        merged_targets.push(ProbeTarget {
                            name: it.name.clone(),
                            file: it.sides[it.home].block.file.clone(),
                            line: 0,
                            endpoint: cand.endpoint.clone(),
                            config: probe_config(&it.context, &home_rank, &block),
                            timeout,
                        });
                        merged_index.push((i, c));
                    }
                }
                1 => {
                    let w = working[0];
                    let failing: Vec<String> = reps
                        .iter()
                        .filter(|&&s| s != w)
                        .map(|&s| side_status(&it.sides[s]))
                        .collect();
                    let reason = format!(
                        "only this one logs in: keeps {} ({})",
                        it.sides[w].block.label,
                        failing.join(", ")
                    );
                    settle(it, Rule::OnlyOneLogsIn, Some(w), None, reason);
                }
                n => {
                    let (w, rule) = tie_break(&it.sides, &working);
                    let reason = format!(
                        "{}: {n} log in; keeps {}, {}",
                        rule.label(),
                        it.sides[w].block.label,
                        tie_text(rule)
                    );
                    settle(it, rule, Some(w), None, reason);
                }
            }
        }
        let mut mgot: Vec<bool> = vec![false; merged_targets.len()];
        run_probes(&merged_targets, prober, jobs, cancel, &mut |n, r| {
            let (i, c) = merged_index[n];
            let it = &mut self.items[i];
            it.candidates[c].status = Some(r.status);
            it.candidates[c].detail = r.detail.clone();
            let text = merged_text(&it.sides, &it.candidates[c]);
            on_event(&ProbeEvent {
                host: it.name.clone(),
                item: i,
                candidate: format!("merged: {text}"),
                status: r.status,
                detail: r.detail.clone(),
            });
            mgot[n] = true;
        });
        if stopped() || mgot.iter().any(|g| !g) {
            self.cancelled = true;
            self.count();
            return;
        }
        for &i in &pending {
            let it = &mut self.items[i];
            if it.rule != Rule::NotProbed {
                continue;
            }
            match it
                .candidates
                .iter()
                .position(|c| c.status.is_some_and(ProbeStatus::works))
            {
                Some(c) => {
                    let cand = it.candidates[c].clone();
                    let reason = format!(
                        "merged definition logs in: {}",
                        merged_text(&it.sides, &cand)
                    );
                    settle(it, Rule::MergedLogsIn, None, Some(cand), reason);
                }
                None => {
                    let statuses: Vec<String> =
                        leads(it).iter().map(|&s| side_status(&it.sides[s])).collect();
                    let extra = if it.candidates.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "; {} fail too",
                            plural(it.candidates.len(), "merged candidate", "merged candidates")
                        )
                    };
                    it.rule = Rule::NoneLogsIn;
                    it.outcome = Outcome::NeedYou;
                    it.reason =
                        format!("need you: nothing logs in ({}{extra})", statuses.join(", "));
                }
            }
        }
        self.probed = true;
        self.count();
    }
}

fn side_status(s: &Side) -> String {
    format!(
        "{}: {}",
        s.block.label,
        s.status.map_or("not probed", ProbeStatus::label)
    )
}

/// `HostName from ~/.ssh/a, User from ~/.ssh/b`: each contradicting key
/// and the side its value comes from.
fn merged_text(sides: &[Side], cand: &Merged) -> String {
    let base = &sides[cand.base].block.label;
    let mut by_side: Vec<(usize, Vec<String>)> = Vec::new();
    for t in &cand.takes {
        match by_side.iter_mut().find(|(s, _)| *s == t.side) {
            Some((_, keys)) => keys.push(t.key.clone()),
            None => by_side.push((t.side, vec![t.key.clone()])),
        }
    }
    let mut parts: Vec<String> = by_side
        .iter()
        .map(|(s, keys)| format!("{} from {}", keys.join(", "), sides[*s].block.label))
        .collect();
    parts.push(format!("the rest from {base}"));
    parts.join(", ")
}

/// The temp config of a probe: the context blocks (`Host *` and jump hosts)
/// and the candidate at `rank`, in ssh's reading order, `Include` lines
/// left out.
fn probe_config(
    context: &[(Vec<(usize, usize)>, String)],
    rank: &[(usize, usize)],
    block: &HostBlock,
) -> String {
    let mut parts: Vec<(&[(usize, usize)], String)> = context
        .iter()
        .map(|(r, t)| (r.as_slice(), t.clone()))
        .collect();
    parts.push((rank, chain_text(&[block])));
    parts.sort_by(|a, b| a.0.cmp(b.0));
    parts
        .into_iter()
        .map(|(_, t)| t)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Marks `it` resolved by `rule`: `keep` (or the merged candidate) wins,
/// metadata from every side merges, and the result text is computed.
fn settle(
    it: &mut ResolveItem,
    rule: Rule,
    keep: Option<usize>,
    merged: Option<Merged>,
    reason: String,
) {
    let blocks = it.blocks();
    let base = keep.or(merged.as_ref().map(|m| m.base)).unwrap_or(it.home);
    let takes = merged.as_ref().map(|m| m.takes.clone()).unwrap_or_default();
    let (meta, from) = merge_meta(&it.sides, &blocks, base);
    let result = build_result(&blocks, it.home, base, &takes, &meta);
    let mut reason = reason;
    let clashes: Vec<String> = from
        .iter()
        .filter(|(_, clash)| *clash)
        .map(|(t, _)| {
            format!(
                "{} from {} (newer file)",
                t.key, it.sides[t.side].block.label
            )
        })
        .collect();
    if !clashes.is_empty() && rule != Rule::MetadataMerged {
        reason.push_str(&format!("; {}", clashes.join(", ")));
    }
    it.rule = rule;
    it.outcome = Outcome::Resolved;
    it.reason = reason;
    it.keep = keep;
    it.merged = merged;
    it.meta_from = from.into_iter().map(|(t, _)| t).collect();
    it.result = Some(result.text());
}

/// Decides `it` without probing: identical, metadata, superset, else
/// [`Rule::NotProbed`].
fn ladder(it: &mut ResolveItem) {
    let blocks = it.blocks();
    let norms: Vec<_> = blocks.iter().map(normalized).collect();
    let metas: Vec<HostMeta> = blocks.iter().map(|b| meta_key(&b.meta())).collect();
    let all: Vec<usize> = (0..it.sides.len()).collect();
    let others = |keep: usize| -> String {
        let v: Vec<String> = (0..it.sides.len())
            .filter(|&s| s != keep)
            .map(|s| it.sides[s].block.label.clone())
            .collect();
        v.join(", ")
    };
    if norms.iter().all(|n| *n == norms[0]) {
        if metas.iter().all(|m| *m == metas[0]) {
            let home = it.home;
            let reason = format!(
                "identical: keeps {}, drops {}",
                it.sides[home].block.label,
                others(home)
            );
            settle(it, Rule::Identical, Some(home), None, reason);
            return;
        }
        let with: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&s| !metas[s].is_empty())
            .collect();
        // One metadata version (on one side or several) is metadata only.
        if with.iter().all(|&w| metas[w] == metas[with[0]]) {
            let k = ranked(&it.sides, &with)[0];
            let reason = format!(
                "metadata only: keeps the definition with metadata in {}, drops {}",
                it.sides[k].block.label,
                others(k)
            );
            settle(it, Rule::MetadataOnly, Some(k), None, reason);
            return;
        }
        let order = ranked(&it.sides, &with);
        let k = order[0];
        let (_, from) = merge_meta(&it.sides, &blocks, k);
        let labels: Vec<String> = with
            .iter()
            .map(|&s| it.sides[s].block.label.clone())
            .collect();
        let mut reason = format!(
            "metadata merged: keeps metadata from {}",
            labels.join(" and ")
        );
        let clashes: Vec<String> = from
            .iter()
            .filter(|(_, c)| *c)
            .map(|(t, _)| {
                format!(
                    "{} from {} (newer file)",
                    t.key, it.sides[t.side].block.label
                )
            })
            .collect();
        if !clashes.is_empty() {
            reason.push_str(&format!("; {}", clashes.join(", ")));
        }
        settle(it, Rule::MetadataMerged, Some(k), None, reason);
        return;
    }
    let supers: Vec<usize> = all
        .iter()
        .copied()
        .filter(|&s| all.iter().all(|&o| covers(&norms[s], &norms[o])))
        .collect();
    if !supers.is_empty() {
        let k = ranked(&it.sides, &supers)[0];
        let mut adds: Vec<String> = Vec::new();
        for d in blocks[k].directives() {
            let key = canonical_key(&d.key).to_ascii_lowercase();
            let vals = &norms[k][&key];
            let missing = all.iter().any(|&o| match norms[o].get(&key) {
                None => true,
                Some(v) => vals.iter().any(|x| !v.contains(x)),
            });
            let name = canonical_key(&d.key);
            if missing && !adds.contains(&name) {
                adds.push(name);
            }
        }
        let reason = format!(
            "superset: keeps {}, which adds {}",
            it.sides[k].block.label,
            crate::error::join_and(&adds)
        );
        settle(it, Rule::Superset, Some(k), None, reason);
        return;
    }
    let groups = group_sides(&it.sides, &norms);
    let reps: Vec<usize> = groups.iter().map(|g| g[0]).collect();
    let rep_norms: Vec<Norm> = reps.iter().map(|&r| norms[r].clone()).collect();
    let keys: Vec<String> = differing(&rep_norms)
        .iter()
        .map(|k| canonical_of(k, &blocks))
        .collect();
    it.differs = keys.clone();
    it.rule = Rule::NotProbed;
    it.outcome = Outcome::NeedYou;
    it.reason = format!(
        "need you: {} {}; not probed",
        crate::error::join_and(&keys),
        if keys.len() == 1 { "differs" } else { "differ" }
    );
    it.result = None;
    it.keep = None;
    it.merged = None;
    it.partial = partials(it, &blocks, &groups);
    it.groups = groups;
    it.candidates = merged_candidates(it, &blocks, &norms, &reps);
}

/// Groups the sides of a contradicting set: a side joins the first group
/// whose every member it matches or covers, or is covered by; the side
/// that covers its whole group (the tie-break's first among several)
/// leads it.
fn group_sides(sides: &[Side], norms: &[Norm]) -> Vec<Vec<usize>> {
    let fits = |a: usize, b: usize| covers(&norms[a], &norms[b]) || covers(&norms[b], &norms[a]);
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for s in 0..sides.len() {
        match groups.iter_mut().find(|g| g.iter().all(|&m| fits(m, s))) {
            Some(g) => g.push(s),
            None => groups.push(vec![s]),
        }
    }
    for g in &mut groups {
        let leads: Vec<usize> = g
            .iter()
            .copied()
            .filter(|&c| g.iter().all(|&m| covers(&norms[c], &norms[m])))
            .collect();
        let lead = ranked(sides, &leads)[0];
        g.retain(|&m| m != lead);
        g.insert(0, lead);
    }
    groups
}

/// The groups with copies of a set that needs you: each resolves on its
/// own into its first non-backup side (its lead's directives, every
/// member's metadata), and its other sides drop.
fn partials(it: &ResolveItem, blocks: &[HostBlock], groups: &[Vec<usize>]) -> Vec<Partial> {
    let mut out = Vec::new();
    for g in groups.iter().filter(|g| g.len() > 1) {
        let sides: Vec<Side> = g.iter().map(|&s| it.sides[s].clone()).collect();
        let sub: Vec<HostBlock> = g.iter().map(|&s| blocks[s].clone()).collect();
        let mut by_order = g.clone();
        by_order.sort_unstable();
        let home = by_order
            .iter()
            .copied()
            .find(|&s| !it.sides[s].backup)
            .unwrap_or(by_order[0]);
        let local = g.iter().position(|&s| s == home).expect("home is a member");
        let (meta, _) = merge_meta(&sides, &sub, 0);
        let result = build_result(&sub, local, 0, &[], &meta);
        out.push(Partial {
            home,
            result: result.text(),
            drops: g.iter().copied().filter(|&s| s != home).collect(),
        });
    }
    out
}

/// The sides that stand for an item in the probes: each group's lead, or
/// every side.
fn leads(it: &ResolveItem) -> Vec<usize> {
    if it.groups.is_empty() {
        (0..it.sides.len()).collect()
    } else {
        it.groups.iter().map(|g| g[0]).collect()
    }
}

/// The merged candidates of a contradicting item: one value (or absence)
/// per differing key, each from some side, excluding every combination
/// equal to a side. Ordered by the tie-break rank of the sides they draw
/// from; at most [`MAX_MERGED`].
fn merged_candidates(
    it: &ResolveItem,
    blocks: &[HostBlock],
    norms: &[Norm],
    reps: &[usize],
) -> Vec<Merged> {
    let order = ranked(&it.sides, reps);
    let rank_of = |s: usize| order.iter().position(|&x| x == s).unwrap_or(usize::MAX);
    let rep_norms: Vec<Norm> = reps.iter().map(|&r| norms[r].clone()).collect();
    let keys = differing(&rep_norms);
    // Per key: the distinct values, each with the best-ranked side holding it.
    let options: Vec<Vec<usize>> = keys
        .iter()
        .map(|k| {
            let mut opts: Vec<(Option<&Vec<String>>, usize)> = Vec::new();
            for &s in &order {
                let v = norms[s].get(k);
                if !opts.iter().any(|(x, _)| *x == v) {
                    opts.push((v, s));
                }
            }
            opts.into_iter().map(|(_, s)| s).collect()
        })
        .collect();
    let mut combos: Vec<Vec<usize>> = vec![Vec::new()];
    for opts in &options {
        let mut next = Vec::new();
        for c in &combos {
            for &s in opts {
                let mut c = c.clone();
                c.push(s);
                next.push(c);
            }
        }
        combos = next;
        if combos.len() > 4096 {
            break;
        }
    }
    combos.retain(|c| c.len() == keys.len());
    combos.sort_by_key(|c| c.iter().map(|&s| rank_of(s)).collect::<Vec<_>>());
    let base = order[0];
    let mut out = Vec::new();
    for c in combos {
        let takes: Vec<Take> = keys
            .iter()
            .zip(&c)
            .filter(|(k, &s)| norms[s].get(*k) != norms[base].get(*k))
            .map(|(k, &s)| Take {
                key: canonical_of(k, blocks),
                side: s,
            })
            .collect();
        let block = probe_block(blocks, &it.name, base, &takes);
        let n = normalized(&block);
        if rep_norms.contains(&n) {
            continue;
        }
        let context: Vec<HostBlock> = it
            .context
            .iter()
            .map(|(_, t)| block_of(t))
            .filter(HostBlock::is_defaults)
            .collect();
        let mut chain: Vec<&HostBlock> = vec![&block];
        chain.extend(context.iter());
        let endpoint = resolve_endpoint(&chain, &it.name, &Env::default());
        out.push(Merged {
            base,
            takes,
            status: None,
            detail: None,
            endpoint,
        });
        if out.len() == MAX_MERGED {
            break;
        }
    }
    out
}

/// The jump host names a `ProxyJump` value names: each hop's host, without
/// `user@` and `:port`; `none` names nothing.
fn jump_names(value: &str) -> Vec<String> {
    if value.trim().eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    value
        .split(',')
        .filter_map(|hop| {
            let hop = hop.trim();
            let hop = hop.strip_prefix("ssh://").unwrap_or(hop);
            let host = hop.rsplit_once('@').map_or(hop, |(_, h)| h);
            let host = if let Some(rest) = host.strip_prefix('[') {
                rest.split(']').next().unwrap_or(rest)
            } else {
                host.split(':').next().unwrap_or(host)
            };
            (!host.is_empty()).then(|| host.to_string())
        })
        .collect()
}

fn mtime(path: &std::path::Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

struct Def {
    at: WorkspaceLocation,
    names: Vec<String>,
    rank: Vec<(usize, usize)>,
}

impl Workspace {
    fn resolve_defs(&self) -> (Vec<Def>, Vec<(Rank, WorkspaceLocation)>) {
        let paths = self.read_paths();
        let mut defs = Vec::new();
        let mut stars = Vec::new();
        for (file, f) in self.files.iter().enumerate() {
            for loc in f.config.host_locations() {
                let h = f.config.host(loc);
                let mut rank = paths[file].clone();
                rank.push((f.config.host_line(loc), usize::MAX));
                let at = WorkspaceLocation { file, loc };
                if h.is_defaults() {
                    stars.push((rank, at));
                    continue;
                }
                let names: Vec<String> = h.names().into_iter().filter(|n| !is_pattern(n)).collect();
                if !names.is_empty() {
                    defs.push(Def { at, names, rank });
                }
            }
        }
        defs.sort_by(|a, b| a.rank.cmp(&b.rank));
        (defs, stars)
    }

    /// The automatic resolution plan (D39): one item per set of blocks in
    /// different files that share a name, decided by the ladder down to the
    /// point that needs a probe. With `scope`, only the sets with a side in
    /// one of those files other than the first. Glob patterns and `Host *`
    /// never take part, and only the first block of a name in each file
    /// does (later ones are `cleanup`'s dead blocks). Reads only.
    pub fn resolve_plan(&self, scope: Option<&[usize]>, env: &Env) -> ResolvePlan {
        let (defs, stars) = self.resolve_defs();
        // The first def per (file, name); later ones in the same file are
        // dead blocks.
        let mut by_name: Vec<(String, Vec<usize>)> = Vec::new();
        for (d, def) in defs.iter().enumerate() {
            for n in &def.names {
                match by_name.iter_mut().find(|(k, _)| k == n) {
                    Some((_, ds)) => {
                        if !ds.iter().any(|&x| defs[x].at.file == def.at.file) {
                            ds.push(d);
                        }
                    }
                    None => by_name.push((n.clone(), vec![d])),
                }
            }
        }
        // Union-find over defs sharing a name across files.
        let mut parent: Vec<usize> = (0..defs.len()).collect();
        fn root(p: &mut [usize], x: usize) -> usize {
            let mut x = x;
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        let mut in_set = vec![false; defs.len()];
        for (_, ds) in &by_name {
            if ds.len() < 2 {
                continue;
            }
            for &d in ds {
                in_set[d] = true;
            }
            for w in ds.windows(2) {
                let (a, b) = (root(&mut parent, w[0]), root(&mut parent, w[1]));
                if a != b {
                    parent[b.max(a)] = a.min(b);
                }
            }
        }
        let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
        for (d, _) in in_set.iter().enumerate().filter(|(_, x)| **x) {
            let r = root(&mut parent, d);
            match groups.iter_mut().find(|(k, _)| *k == r) {
                Some((_, v)) => v.push(d),
                None => groups.push((r, vec![d])),
            }
        }
        let in_scope = |file: usize| scope.is_none_or(|s| s.contains(&file));
        let live_of = |name: &str| -> Option<usize> {
            by_name
                .iter()
                .find(|(k, _)| k == name)
                .and_then(|(_, ds)| ds.first().copied())
        };
        let mut items = Vec::new();
        for (_, ds) in groups {
            if !ds[1..].iter().any(|&d| in_scope(defs[d].at.file)) {
                continue;
            }
            let mut names: Vec<String> = Vec::new();
            for &d in &ds {
                for n in &defs[d].names {
                    if !names.contains(n) {
                        names.push(n.clone());
                    }
                }
            }
            let sides: Vec<Side> = ds
                .iter()
                .map(|&d| {
                    let at = defs[d].at;
                    let block = self.block_ref(at);
                    let h = self.host(at);
                    let file = &self.files[at.file].path;
                    let mut chain: Vec<&HostBlock> = stars
                        .iter()
                        .filter(|(r, _)| *r < defs[d].rank)
                        .map(|(_, l)| self.host(*l))
                        .collect();
                    chain.push(h);
                    chain.extend(
                        stars
                            .iter()
                            .filter(|(r, _)| *r > defs[d].rank)
                            .map(|(_, l)| self.host(*l)),
                    );
                    Side {
                        maintained: !h.meta().is_empty() || block.section.is_some(),
                        backup: looks_like_backup(file),
                        modified: mtime(file),
                        status: None,
                        detail: None,
                        endpoint: resolve_endpoint(&chain, &names[0], env),
                        rank: defs[d].rank.clone(),
                        block,
                    }
                })
                .collect();
            let home = (0..sides.len()).find(|&s| !sides[s].backup).unwrap_or(0);
            // Context: every Host * block, then the jump hosts the sides
            // name, followed transitively.
            let mut context: Vec<(Vec<(usize, usize)>, String)> = stars
                .iter()
                .map(|(r, l)| (r.clone(), chain_text(&[self.host(*l)])))
                .collect();
            let mut jumps: Vec<String> = Vec::new();
            let mut queue: Vec<String> = Vec::new();
            for &d in &ds {
                let h = self.host(defs[d].at);
                for d in h.directives() {
                    if d.key.eq_ignore_ascii_case("proxyjump") {
                        queue.extend(jump_names(&d.value));
                    }
                }
            }
            for (_, l) in &stars {
                if let Some(v) = self.host(*l).get("ProxyJump") {
                    queue.extend(jump_names(&v));
                }
            }
            while let Some(j) = queue.pop() {
                if names.contains(&j) || jumps.contains(&j) || jumps.len() > 16 {
                    continue;
                }
                jumps.push(j.clone());
                if let Some(d) = live_of(&j) {
                    let h = self.host(defs[d].at);
                    context.push((defs[d].rank.clone(), chain_text(&[h])));
                    if let Some(v) = h.get("ProxyJump") {
                        queue.extend(jump_names(&v));
                    }
                }
            }
            let first = self.host(defs[ds[0]].at).primary();
            let mut item = ResolveItem {
                name: first,
                names,
                sides,
                differs: Vec::new(),
                rule: Rule::NotProbed,
                outcome: Outcome::NeedYou,
                reason: String::new(),
                home,
                keep: None,
                merged: None,
                meta_from: Vec::new(),
                result: None,
                groups: Vec::new(),
                candidates: Vec::new(),
                partial: Vec::new(),
                context,
            };
            ladder(&mut item);
            items.push(item);
        }
        let mut plan = ResolvePlan {
            resolved: 0,
            need_you: 0,
            items,
            probed: false,
            cancelled: false,
        };
        plan.count();
        plan
    }

    /// Applies every resolved item of `plan` in memory: the result goes
    /// into the item's home block (its `Host` line, section and place stay,
    /// D31) and every other side's block, leading comments included, leaves
    /// its file. Items left for the user are untouched. Every side is
    /// checked first: a block that changed since the plan is
    /// [`Error::ReconcileStale`], and a cancelled plan is [`Error::Usage`];
    /// either writes nothing. Messages are each item's reason line. The
    /// value names the backup-named files left with no host, which the
    /// caller retires after [`Workspace::save`].
    pub fn apply_plan(&mut self, plan: &ResolvePlan) -> Result<Change<PlanApplied>> {
        if plan.cancelled {
            return Err(Error::Usage(
                "probing was interrupted; nothing written.".to_string(),
            ));
        }
        // Each write: the item, the side that takes the result, the
        // result, and the sides that leave their files. A resolved item is
        // one write; a set that needs you writes each group that resolves
        // on its own.
        let mut writes: Vec<(&ResolveItem, usize, &str, Vec<usize>)> = Vec::new();
        for it in &plan.items {
            if it.outcome == Outcome::Resolved {
                let result = it.result.as_deref().expect("a resolved item has a result");
                let drops = (0..it.sides.len()).filter(|&s| s != it.home).collect();
                writes.push((it, it.home, result, drops));
            } else {
                for p in &it.partial {
                    writes.push((it, p.home, p.result.as_str(), p.drops.clone()));
                }
            }
        }
        for (it, _, _, _) in &writes {
            for s in &it.sides {
                if s.block.index >= self.files.len() || !self.is_current(&s.block) {
                    return Err(Error::ReconcileStale(it.name.clone()));
                }
            }
        }
        let mut touched: Vec<usize> = Vec::new();
        let mut removals: Vec<WorkspaceLocation> = Vec::new();
        let mut messages = Vec::new();
        let mut applied = PlanApplied {
            need_you: plan.need_you,
            ..PlanApplied::default()
        };
        for (it, home, result, drops) in &writes {
            let home = &it.sides[*home].block;
            let current = self.host(home.location()).clone();
            let mut new = block_of(result);
            // Keep the home block's own line endings at the end of a file.
            if current.last_line_eol_is_empty() {
                new.strip_final_eol();
            }
            if new.text() != current.text() {
                *self.files[home.index].config.host_mut(home.loc) = new;
                if !touched.contains(&home.index) {
                    touched.push(home.index);
                }
            }
            for &d in drops {
                removals.push(it.sides[d].block.location());
            }
            if it.outcome == Outcome::Resolved {
                applied.resolved.push(it.name.clone());
                messages.push(it.line());
            } else {
                let labels: Vec<String> = drops
                    .iter()
                    .map(|&d| it.sides[d].block.label.clone())
                    .collect();
                messages.push(format!(
                    "{}: keeps {} over the matching {} in {}; the rest needs you.",
                    it.name,
                    home.label,
                    if drops.len() == 1 { "copy" } else { "copies" },
                    labels.join(", ")
                ));
                if !applied.partial.contains(&it.name) {
                    applied.partial.push(it.name.clone());
                }
            }
        }
        removals.sort_by_key(|a| std::cmp::Reverse((a.file, a.loc.section, a.loc.index)));
        removals.dedup();
        for at in removals {
            self.files[at.file].config.remove_host(at.loc);
            if !touched.contains(&at.file) {
                touched.push(at.file);
            }
        }
        for &f in &touched {
            let cfg = &self.files[f].config;
            let hosts = cfg.hosts().iter().filter(|h| !h.is_defaults()).count();
            if f != 0 && hosts == 0 && looks_like_backup(&self.files[f].path) {
                applied.retire.push(f);
            }
        }
        Ok(self.change(applied, touched, messages, Vec::new()))
    }
}

impl HostBlock {
    fn last_line_eol_is_empty(&self) -> bool {
        self.lines().last().is_some_and(|l| l.eol().is_empty())
    }

    fn strip_final_eol(&mut self) {
        let last = self.last_line_mut();
        *last = crate::model::Line::from_raw(last.text().to_string());
    }
}
