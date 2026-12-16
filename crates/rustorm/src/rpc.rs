//! `rustorm rpc` (docs/cli.md D38): the rustorm-core operations as JSON
//! lines over stdio, for the Go TUI and the parity harness.
//!
//! Each request is one line, `{"id": ID, "method": "...", "params": {...}}`,
//! and gets exactly one response line, `{"id": ID, "result": ...}` or
//! `{"id": ID, "error": {"code": N, "kind": "...", "message": "..."}}`. A
//! probing request (`reconcile`, `cleanup` with a probe, `combine_preview`
//! with a probe) first streams one `{"id": ID, "event": "probe", "data":
//! {...}}` line per probe result. `cancel` stops a probing request; it is
//! read while the probe runs, and the request answers at once: the probes
//! already started end in the background, within their bound. The first
//! request must be `hello`. Every
//! write reads the files again, writes each changed file once after its
//! backup with the same atomic rename the commands use, and refuses a block
//! that changed since the report or plan it decides.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use rustorm_core::{
    complete_line, complete_setting, host_decisions, pair_up, parse_option, premade_value,
    swap_value, AddSpec, Change, CleanupReport, CloneSpec, CombinePreview, CombineRequest, Config,
    Decision, EditSpec, Env, Error, Fingerprint, HostDecision, HostSelector, Lexer, OnConflict,
    ProbeResult, ProbeStatus, ProbeTarget, Prober, ProblemKind, ReconcileReport, ResolvePlan, Rule,
    SettingChange, SettingsDraft, SshProber, TcpProber, Workspace, WriteOptions, DEFAULT_JOBS,
};
use rustorm_ui::auto::AutoPlan;
use rustorm_ui::diff::{BlockDiff, RowKind, Take};
use serde_json::{json, Map, Value};

/// The protocol version `hello` reports and requires.
pub const PROTOCOL: u64 = 1;

/// Every method, in the order `hello` lists them.
pub const METHODS: &[&str] = &[
    "hello",
    "load",
    "rows",
    "sections",
    "files",
    "show",
    "dump",
    "check",
    "add",
    "edit",
    "set",
    "unset",
    "clone",
    "move",
    "delete",
    "delete_all",
    "alias",
    "unalias",
    "add_section",
    "rename_section",
    "settings",
    "apply_settings",
    "save_text",
    "combine_preview",
    "combine_commit",
    "reconcile",
    "reconcile_apply",
    "reconcile_list",
    "reconcile_decide",
    "retire",
    "cleanup",
    "cleanup_apply",
    "cleanup_fold",
    "complete",
    "swap",
    "lex",
    "check_text",
    "cancel",
];

/// An rpc-level failure: a code (the exit status the same failure has on
/// the command line), a kind and a message.
struct Fail {
    code: i32,
    kind: &'static str,
    message: String,
}

impl Fail {
    fn new(code: i32, kind: &'static str, message: impl Into<String>) -> Fail {
        Fail {
            code,
            kind,
            message: message.into(),
        }
    }

    fn params(message: impl Into<String>) -> Fail {
        Fail::new(2, "params", message)
    }
}

impl From<Error> for Fail {
    fn from(e: Error) -> Fail {
        Fail::new(e.exit_code(), "core", e.to_string())
    }
}

type Reply = std::result::Result<Value, Fail>;

/// The `params` object of a request.
struct Params<'a>(&'a Value);

impl Params<'_> {
    fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    fn str(&self, key: &str) -> std::result::Result<String, Fail> {
        self.opt_str(key)?
            .ok_or_else(|| Fail::params(format!("{key} is required.")))
    }

    fn opt_str(&self, key: &str) -> std::result::Result<Option<String>, Fail> {
        match self.get(key) {
            None => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(Fail::params(format!("{key} must be a string."))),
        }
    }

    fn strings(&self, key: &str) -> std::result::Result<Vec<String>, Fail> {
        match self.get(key) {
            None => Ok(Vec::new()),
            Some(Value::Array(a)) => a
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| Fail::params(format!("{key} must be a list of strings.")))
                })
                .collect(),
            Some(_) => Err(Fail::params(format!("{key} must be a list of strings."))),
        }
    }

    fn bool(&self, key: &str) -> std::result::Result<bool, Fail> {
        match self.get(key) {
            None => Ok(false),
            Some(Value::Bool(b)) => Ok(*b),
            Some(_) => Err(Fail::params(format!("{key} must be true or false."))),
        }
    }

    fn u64(&self, key: &str, default: u64) -> std::result::Result<u64, Fail> {
        match self.get(key) {
            None => Ok(default),
            Some(v) => v
                .as_u64()
                .ok_or_else(|| Fail::params(format!("{key} must be a whole number."))),
        }
    }
}

/// One request line, parsed.
struct Request {
    id: Value,
    method: String,
    params: Value,
}

fn parse(line: &str) -> std::result::Result<Request, (Value, Fail)> {
    let v: Value = serde_json::from_str(line).map_err(|e| {
        (
            Value::Null,
            Fail::new(2, "parse", format!("not JSON: {e}.")),
        )
    })?;
    let id = v.get("id").cloned().unwrap_or(Value::Null);
    let method = v
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            (
                id.clone(),
                Fail::new(2, "parse", "a request needs a method."),
            )
        })?
        .to_string();
    let params = v.get("params").cloned().unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return Err((id, Fail::new(2, "parse", "params must be an object.")));
    }
    Ok(Request { id, method, params })
}

/// `v` with the keys of every object in alphabetical order. A `Map` keeps
/// insertion order when any crate of the build turns on serde_json's
/// `preserve_order`, so the order is set here.
fn sorted(v: Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k, sorted(v)))
                    .collect::<Map<_, _>>(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// Writes one line to stdout, keys sorted, and flushes it.
fn emit(v: &Value) {
    let line = sorted(v.clone()).to_string();
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

/// The cancel flags of in-flight (or announced) requests, by id.
type Flags = Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>;

fn flag(flags: &Flags, id: &Value) -> Arc<AtomicBool> {
    flags
        .lock()
        .expect("flags lock")
        .entry(id.to_string())
        .or_default()
        .clone()
}

/// Session state: the root, the write options and the reports, plans and
/// previews later requests decide.
struct Session {
    root: PathBuf,
    write: WriteOptions,
    env: Env,
    greeted: bool,
    next: u64,
    plans: HashMap<u64, (ResolvePlan, Option<Vec<String>>)>,
    reports: HashMap<u64, (ReconcileReport, Option<Vec<String>>)>,
    cleanups: HashMap<u64, (CleanupReport, Option<Vec<String>>)>,
    previews: HashMap<u64, (CombineRequest, CombinePreview, Option<ResolvePlan>)>,
    /// Probe threads whose request was cancelled, still ending.
    ending: Vec<JoinHandle<()>>,
}

/// What a probe thread sends: each result as it lands, then its value.
enum Landed<E, T> {
    Event(E),
    Done(T),
}

/// Runs `work` on its own thread and hands each event it sends to
/// `on_event` here. `None` as soon as `cancel` is set: `work` sees the
/// flag too, starts no further probe, and ends in the background; its
/// thread joins `ending`.
fn off_thread<E: Send + 'static, T: Send + 'static>(
    cancel: &Arc<AtomicBool>,
    ending: &mut Vec<JoinHandle<()>>,
    work: impl FnOnce(&AtomicBool, &mut dyn FnMut(E)) -> T + Send + 'static,
    on_event: &mut dyn FnMut(E),
) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::clone(cancel);
    let thread = std::thread::spawn(move || {
        let value = work(&stop, &mut |e| {
            let _ = tx.send(Landed::Event(e));
        });
        let _ = tx.send(Landed::Done(value));
    });
    loop {
        match rx.recv_timeout(Duration::from_millis(20)) {
            Ok(Landed::Event(e)) => on_event(e),
            Ok(Landed::Done(value)) => return Some(value),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        }
        if cancel.load(Ordering::SeqCst) {
            ending.push(thread);
            return None;
        }
    }
}

/// Logs in to what `plan` leaves undecided, streaming each result as an
/// event of request `id`. A cancelled run marks the plan cancelled.
fn probe_plan(
    plan: &mut ResolvePlan,
    timeout: Duration,
    id: &Value,
    cancel: &Arc<AtomicBool>,
    ending: &mut Vec<JoinHandle<()>>,
) {
    let mut work = plan.clone();
    let probed = off_thread(
        cancel,
        ending,
        move |stop, send| {
            work.probe(
                &SshProber::from_env(),
                timeout,
                DEFAULT_JOBS,
                Some(stop),
                &mut |e| send(json!(e)),
            );
            work
        },
        &mut |data| probe_event(id, data),
    );
    match probed {
        Some(p) => *plan = p,
        None => plan.cancelled = true,
    }
}

/// `fresh` with the login results `old` holds for every set whose blocks
/// are unchanged.
fn carried(old: &ResolvePlan, fresh: ResolvePlan) -> ResolvePlan {
    let mut plan = AutoPlan::new(old.clone());
    plan.replace(fresh);
    let mut plan = plan.plan().clone();
    plan.cancelled = false;
    plan
}

/// Serves requests from stdin until it closes. Returns the exit status: 0
/// at end of input, 2 after a `hello` whose version does not match.
pub fn serve(root: PathBuf, write: WriteOptions, env: Env) -> i32 {
    let flags: Flags = Arc::default();
    let (tx, rx) = mpsc::channel::<String>();
    let reader_flags = flags.clone();
    std::thread::spawn(move || {
        let stdin = std::io::stdin();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            // A cancel takes effect at once, even while a probe runs.
            if let Ok(r) = parse(&line) {
                if r.method == "cancel" {
                    if let Some(target) = r.params.get("request") {
                        flag(&reader_flags, target).store(true, Ordering::SeqCst);
                    }
                }
            }
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut s = Session {
        root,
        write,
        env,
        greeted: false,
        next: 1,
        plans: HashMap::new(),
        reports: HashMap::new(),
        cleanups: HashMap::new(),
        previews: HashMap::new(),
        ending: Vec::new(),
    };
    for line in rx {
        if line.trim().is_empty() {
            continue;
        }
        let req = match parse(&line) {
            Ok(r) => r,
            Err((id, fail)) => {
                emit(&error_line(&id, &fail));
                continue;
            }
        };
        let cancel = flag(&flags, &req.id);
        let reply = s.dispatch(&req, &cancel);
        flags
            .lock()
            .expect("flags lock")
            .remove(&req.id.to_string());
        match reply {
            Ok(result) => emit(&json!({"id": req.id, "result": result})),
            Err(fail) => {
                emit(&error_line(&req.id, &fail));
                if fail.kind == "version" {
                    return 2;
                }
            }
        }
        s.ending.retain(|t| !t.is_finished());
    }
    // A probe removes its temporary config when it ends.
    for t in s.ending {
        let _ = t.join();
    }
    0
}

fn error_line(id: &Value, f: &Fail) -> Value {
    json!({"id": id, "error": {"code": f.code, "kind": f.kind, "message": f.message}})
}

/// The `{"messages", "warnings", "files"}` result of a write.
fn written<T>(ws: &Workspace, change: &Change<T>, saved: &[usize]) -> Value {
    let files: Vec<String> = saved
        .iter()
        .map(|&i| ws.abs(i).display().to_string())
        .collect();
    json!({"messages": change.messages, "warnings": change.warnings, "files": files})
}

fn probe_event(id: &Value, data: Value) {
    emit(&json!({"id": id, "event": "probe", "data": data}));
}

impl Session {
    fn load(&self) -> std::result::Result<Workspace, Fail> {
        Ok(Workspace::load(&self.root)?)
    }

    fn save<T>(&self, ws: &mut Workspace, change: Change<T>) -> Reply {
        let saved = ws.save(self.write)?;
        Ok(written(ws, &change, &saved))
    }

    fn id(&mut self) -> u64 {
        let n = self.next;
        self.next += 1;
        n
    }

    fn scope(
        &self,
        ws: &mut Workspace,
        files: &[String],
    ) -> std::result::Result<Option<Vec<usize>>, Fail> {
        Ok(if files.is_empty() {
            None
        } else {
            Some(ws.reconcile_scope(files)?)
        })
    }

    fn dispatch(&mut self, req: &Request, cancel: &Arc<AtomicBool>) -> Reply {
        let p = Params(&req.params);
        if req.method == "hello" {
            return self.hello(&p);
        }
        if !self.greeted {
            return Err(Fail::new(
                2,
                "handshake",
                "send hello first: {\"method\": \"hello\", \"params\": {\"protocol\": 1}}.",
            ));
        }
        let file = p.opt_str("file")?;
        let file = file.as_deref();
        let section = p.opt_str("section")?;
        match req.method.as_str() {
            "load" => {
                if let Some(c) = p.opt_str("config")? {
                    self.root = PathBuf::from(c);
                }
                let ws = self.load()?;
                Ok(json!({
                    "root": ws.abs(0),
                    "files": ws.load_order,
                    "hosts": ws.host_count(),
                    "multi": ws.is_multi(),
                    "warnings": ws.load_warnings(),
                }))
            }
            "rows" => {
                let ws = self.load()?;
                let rows: Vec<Value> = ws
                    .list(&self.env)
                    .into_iter()
                    .map(|r| {
                        let mut v = serde_json::to_value(&r.row).unwrap_or(Value::Null);
                        v["file"] = json!(r.path);
                        // The host's own User and Port, its `list` line and
                        // its block text, for the TUI table and its
                        // changed-on-disk check.
                        let config = &ws.files[r.file].config;
                        let own = config.find_primary(&r.row.name).map(|l| config.host(l));
                        v["own_user"] = json!(own.and_then(|h| h.get("User")));
                        v["own_port"] = json!(own.and_then(|h| h.get("Port")));
                        v["text"] = json!(own.map(|h| h.text()));
                        v["target"] = json!(r.row.line());
                        v["file_index"] = json!(r.file);
                        v
                    })
                    .collect();
                Ok(json!(rows))
            }
            "sections" => Ok(json!(self.load()?.sections())),
            "files" => {
                let ws = self.load()?;
                Ok(json!({"load_order": ws.load_order, "includes": ws.includes_json()}))
            }
            "show" => {
                let ws = self.load()?;
                let (shown, warnings) = ws.show(&p.strings("names")?)?;
                Ok(json!({"hosts": shown, "warnings": warnings}))
            }
            "dump" => {
                let mut ws = self.load()?;
                let (i, text) = ws.dump(file)?;
                Ok(json!({"file": ws.abs(i), "text": text}))
            }
            "check" => Ok(json!(self.load()?.check(&self.env))),
            "add" | "edit" => {
                let options: Vec<(String, String)> = p
                    .strings("options")?
                    .iter()
                    .map(|o| parse_option(o))
                    .collect::<rustorm_core::Result<_>>()?;
                let mut ws = self.load()?;
                let (name, uri, identity) = (p.str("name")?, p.str("uri")?, p.opt_str("identity")?);
                if req.method == "add" {
                    let spec = AddSpec {
                        name,
                        uri,
                        identity,
                        options,
                        section,
                    };
                    let change = ws.add(&spec, file, &self.env)?;
                    self.save(&mut ws, change)
                } else {
                    let spec = EditSpec {
                        name,
                        uri,
                        identity,
                        options,
                        section,
                    };
                    let change = ws.edit(&spec, file, &self.env)?;
                    // The TUI's emptied identity field: every IdentityFile
                    // goes, in the same write.
                    if p.bool("remove_identity")? {
                        ws.unset(
                            &HostSelector::Name(change.value.name.clone()),
                            &["IdentityFile".to_string()],
                            file,
                        )?;
                    }
                    self.save(&mut ws, change)
                }
            }
            "set" => {
                let (tags, untags) = (p.strings("tags")?, p.strings("untags")?);
                let pairs = p.strings("pairs")?;
                if pairs.is_empty() && tags.is_empty() && untags.is_empty() {
                    return Err(Error::Usage(
                        "set needs KEY VALUE pairs, --tag or --untag.".to_string(),
                    )
                    .into());
                }
                let pairs = pair_up(&pairs)?;
                let mut ws = self.load()?;
                let change = ws.set_with_tags(
                    &selector(&p)?,
                    &pairs,
                    p.bool("append")?,
                    &tags,
                    &untags,
                    file,
                )?;
                self.save(&mut ws, change)
            }
            "unset" => {
                let mut ws = self.load()?;
                let change = ws.unset(&selector(&p)?, &p.strings("keys")?, file)?;
                self.save(&mut ws, change)
            }
            "clone" => {
                let spec = CloneSpec {
                    source: p.str("name")?,
                    new_name: p.str("new_name")?,
                    keep_hostname: p.bool("keep_hostname")?,
                    overrides: pair_up(&p.strings("pairs")?)?,
                    section,
                };
                let mut ws = self.load()?;
                let change = ws.clone_host(&spec, file)?;
                self.save(&mut ws, change)
            }
            "move" => {
                let new_name = p.opt_str("new_name")?;
                if new_name.is_none() && section.is_none() {
                    return Err(Error::MoveNeedsTarget.into());
                }
                let mut ws = self.load()?;
                let change = ws.move_host(
                    &p.str("name")?,
                    new_name.as_deref(),
                    section.as_deref(),
                    file,
                )?;
                self.save(&mut ws, change)
            }
            "delete" => {
                let mut ws = self.load()?;
                let change = ws.delete(&p.strings("names")?, file)?;
                self.save(&mut ws, change)
            }
            "delete_all" => {
                let mut ws = self.load()?;
                let change = ws.delete_all(file)?;
                self.save(&mut ws, change)
            }
            "alias" => {
                let mut ws = self.load()?;
                let change = ws.alias(&p.str("name")?, &p.strings("aliases")?, file)?;
                self.save(&mut ws, change)
            }
            "unalias" => {
                let host = p.opt_str("name")?;
                let mut ws = self.load()?;
                let change = ws.unalias(host.as_deref(), &p.strings("aliases")?, file)?;
                self.save(&mut ws, change)
            }
            "add_section" => {
                let before = p.opt_str("before")?;
                let mut ws = self.load()?;
                let change = ws.add_section(&p.str("name")?, before.as_deref(), file)?;
                self.save(&mut ws, change)
            }
            "rename_section" => {
                let mut ws = self.load()?;
                let change = ws.rename_section(&p.str("old")?, &p.str("new")?, file)?;
                self.save(&mut ws, change)
            }
            "settings" => self.settings(&p),
            "apply_settings" => {
                let changes = p
                    .get("changes")
                    .and_then(Value::as_array)
                    .ok_or_else(|| Fail::params("changes is required."))?
                    .iter()
                    .map(|c| {
                        let key = c.get("key").and_then(Value::as_str);
                        let values = c.get("values").and_then(Value::as_array);
                        match (key, values) {
                            (Some(k), Some(vs)) => Ok(SettingChange {
                                key: rustorm_core::canonical_key(k),
                                values: vs
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect(),
                            }),
                            _ => Err(Fail::params("each change needs key and values.")),
                        }
                    })
                    .collect::<std::result::Result<Vec<_>, Fail>>()?;
                let mut ws = self.load()?;
                let change = ws.apply_settings(&p.str("name")?, &changes, file)?;
                self.save(&mut ws, change)
            }
            "save_text" => {
                let mut ws = self.load()?;
                let target = p.str("file")?;
                let i = ws.resolve_file(&target)?;
                ws.save_text(i, &p.str("text")?, self.write)?;
                Ok(
                    json!({"messages": [format!("{} saved.", ws.display(i))], "warnings": [], "files": [ws.abs(i)]}),
                )
            }
            "combine_preview" => self.combine_preview(&p, &req.id, cancel),
            "combine_commit" => self.combine_commit(&p),
            "reconcile" => self.reconcile(&p, &req.id, cancel),
            "reconcile_apply" => self.reconcile_apply(&p),
            "reconcile_list" => {
                let mut ws = self.load()?;
                let files = p.strings("files")?;
                let scope = self.scope(&mut ws, &files)?;
                let report = ws.reconcile_report(scope.as_deref());
                let n = self.id();
                let v = json!({"report_id": n, "report": report, "text": report.list_text()});
                self.reports.insert(n, (report, Some(files)));
                Ok(v)
            }
            "reconcile_decide" => self.reconcile_decide(&p),
            "retire" => {
                let mut ws = self.load()?;
                let i = ws.resolve_file(&p.str("file")?)?;
                if p.bool("check")? {
                    // Refuses as the move would, and moves nothing.
                    if i == 0 {
                        return Err(Error::RetireRoot(ws.display(0)).into());
                    }
                    let remaining = ws.retire_blockers(i, &p.strings("decided")?);
                    if !remaining.is_empty() {
                        return Err(Error::RetireUnresolved {
                            file: ws.display(i),
                            remaining,
                        }
                        .into());
                    }
                    return Ok(json!({"file": ws.abs(i), "blockers": []}));
                }
                let change = ws.retire(i, &p.strings("decided")?, self.write)?;
                Ok(
                    json!({"messages": change.messages, "warnings": change.warnings, "files": [change.value.from, change.value.to]}),
                )
            }
            "cleanup" => self.cleanup(&p, &req.id, cancel),
            "cleanup_apply" => self.cleanup_apply(&p),
            "cleanup_fold" => {
                let (report, _) = self.cleanup_of(&p)?;
                let mut ws = self.load()?;
                let change = ws.fold_host(&report, &p.str("host")?)?;
                self.save(&mut ws, change)
            }
            "complete" => complete(&p),
            "swap" => {
                let (line, col) = (p.str("line")?, p.u64("col", 0)? as usize);
                Ok(match swap_value(&line, col) {
                    Some((range, next)) => {
                        json!({"start": range.start, "end": range.end, "next": next})
                    }
                    None => Value::Null,
                })
            }
            "lex" => {
                let text = p.str("text")?;
                let mut lexer = Lexer::new();
                let lines: Vec<Value> = text
                    .split('\n')
                    .map(|line| {
                        let spans: Vec<Value> = lexer
                            .next_line(line)
                            .iter()
                            .map(|sp| json!([sp.start, sp.end, sp.kind]))
                            .collect();
                        json!(spans)
                    })
                    .collect();
                Ok(json!({"lines": lines}))
            }
            "check_text" => check_text(&p.str("text")?, &self.env),
            "cancel" => {
                let target = p
                    .get("request")
                    .ok_or_else(|| Fail::params("request is required."))?;
                Ok(json!({"request": target}))
            }
            other => Err(Fail::new(
                2,
                "unknown_method",
                format!("{other} is not an rpc method; hello lists them."),
            )),
        }
    }

    fn hello(&mut self, p: &Params) -> Reply {
        let protocol = p.u64("protocol", PROTOCOL)?;
        let version = p.opt_str("version")?;
        let ours = rustorm_core::version();
        let mismatch = protocol != PROTOCOL || version.as_deref().is_some_and(|v| v != ours);
        if mismatch {
            return Err(Fail::new(
                2,
                "version",
                format!(
                    "rustorm {ours} speaks rpc protocol {PROTOCOL}; the client is {} with protocol {protocol}.",
                    version.as_deref().unwrap_or("unversioned")
                ),
            ));
        }
        self.greeted = true;
        Ok(json!({"rustorm": ours, "protocol": PROTOCOL, "methods": METHODS}))
    }

    fn settings(&self, p: &Params) -> Reply {
        let ws = self.load()?;
        let name = p.str("name")?;
        let at = ws
            .find_host(&name)
            .ok_or_else(|| Error::HostNotFound(name.clone()))?;
        let draft = SettingsDraft::new(&name, ws.host(at), ws.defaults());
        let rows: Vec<Value> = draft
            .rows
            .iter()
            .map(|r| {
                json!({
                    "key": r.spec.key,
                    "group": format!("{:?}", r.spec.group),
                    "title": r.spec.group.title(),
                    "multi": r.spec.multi,
                    "value": r.value,
                    "inherited": r.inherited,
                    "choices": r.choices(),
                    "typed": r.typed(),
                    "premade": premade_value(r.spec.key),
                })
            })
            .collect();
        Ok(json!({"host": draft.host, "file": ws.abs(at.file), "rows": rows}))
    }

    fn reconcile(&mut self, p: &Params, id: &Value, cancel: &Arc<AtomicBool>) -> Reply {
        let mut ws = self.load()?;
        let files = p.strings("files")?;
        let scope = self.scope(&mut ws, &files)?;
        let mut plan = ws.resolve_plan(scope.as_deref(), &self.env);
        if let Some(from) = carry(p, "plan_id", &self.plans)? {
            plan = carried(&from.0, plan);
        }
        if p.bool("probe")? && plan.items.iter().any(|i| i.rule == Rule::NotProbed) {
            let timeout = Duration::from_secs(p.u64("timeout", 5)?.max(1));
            probe_plan(&mut plan, timeout, id, cancel, &mut self.ending);
        }
        let n = self.id();
        let v = json!({"plan_id": n, "plan": plan, "text": plan.text()});
        self.plans.insert(n, (plan, Some(files)));
        Ok(v)
    }

    fn reconcile_apply(&mut self, p: &Params) -> Reply {
        let n = p.u64("plan_id", 0)?;
        let (mut plan, _) = self
            .plans
            .get(&n)
            .cloned()
            .ok_or_else(|| Fail::params(format!("no plan {n}; run reconcile first.")))?;
        if let Some(Value::Array(choices)) = p.get("choices") {
            for c in choices {
                let host = c.get("host").and_then(Value::as_str);
                let side = c.get("side").and_then(Value::as_u64);
                let (Some(host), Some(side)) = (host, side) else {
                    return Err(Fail::params("each choice needs host and side."));
                };
                let i = plan
                    .find(host)
                    .ok_or_else(|| Error::NotDuplicated(host.to_string()))?;
                plan.decide(i, side as usize)?;
            }
        }
        let mut ws = self.load()?;
        let change = ws.apply_plan(&plan)?;
        let retire = change.value.retire.clone();
        for &f in &retire {
            ws.reload_file(f)?;
        }
        let saved = ws.save(self.write)?;
        let mut v = written(&ws, &change, &saved);
        let mut retired = Vec::new();
        for f in retire {
            if let Ok(r) = ws.retire_file(f) {
                retired.push(json!({"from": r.value.from, "to": r.value.to}));
                if let Some(m) = v["messages"].as_array_mut() {
                    m.extend(r.messages.into_iter().map(Value::String));
                }
            }
        }
        v["retired"] = json!(retired);
        v["resolved"] = json!(change.value.resolved);
        v["need_you"] = json!(change.value.need_you);
        v["summary"] = json!(plan.summary());
        Ok(v)
    }

    fn reconcile_decide(&mut self, p: &Params) -> Reply {
        let n = p.u64("report_id", 0)?;
        let (report, _) = self
            .reports
            .get(&n)
            .cloned()
            .ok_or_else(|| Fail::params(format!("no report {n}; run reconcile_list first.")))?;
        let mut decisions: Vec<(usize, Decision)> = Vec::new();
        for d in p
            .get("decisions")
            .and_then(Value::as_array)
            .ok_or_else(|| Fail::params("decisions is required."))?
        {
            let host = d
                .get("host")
                .and_then(Value::as_str)
                .ok_or_else(|| Fail::params("each decision needs host."))?;
            let decision: Decision =
                serde_json::from_value(d.get("decision").cloned().unwrap_or(Value::Null))
                    .map_err(|e| Fail::params(format!("{host}: not a decision: {e}.")))?;
            decisions.push((report.lookup(host)?, decision));
        }
        let mut ws = self.load()?;
        let add_to = match p.opt_str("add_to")? {
            Some(f) => Some(ws.resolve_file(&f)?),
            None => None,
        };
        let change = ws.apply_decisions(&report, &decisions, add_to)?;
        let (decided, remaining) = (change.value.decided.clone(), change.value.remaining);
        let mut v = self.save(&mut ws, change)?;
        v["decided"] = json!(decided);
        v["remaining"] = json!(remaining);
        Ok(v)
    }

    fn cleanup_of(
        &self,
        p: &Params,
    ) -> std::result::Result<(CleanupReport, Option<Vec<String>>), Fail> {
        let n = p.u64("report_id", 0)?;
        self.cleanups
            .get(&n)
            .cloned()
            .ok_or_else(|| Fail::params(format!("no cleanup report {n}; run cleanup first.")))
    }

    fn cleanup(&mut self, p: &Params, id: &Value, cancel: &Arc<AtomicBool>) -> Reply {
        let mut ws = self.load()?;
        let files = p.strings("files")?;
        let scope = self.scope(&mut ws, &files)?;
        let mut report = ws.cleanup_report(scope.as_deref(), &self.env);
        if let Some(from) = carry(p, "report_id", &self.cleanups)? {
            let plan = carried(&from.0.plan, report.plan.clone());
            report.set_plan(plan);
        }
        let probe = p.opt_str("probe")?.unwrap_or_else(|| "none".to_string());
        let timeout = Duration::from_secs(p.u64("timeout", 5)?.max(1));
        let prober: Option<Box<dyn Prober>> = match probe.as_str() {
            "none" | "login" => None,
            "tcp" => Some(Box::new(TcpProber)),
            "auth" => Some(Box::new(SshProber::from_env())),
            other => {
                return Err(Fail::params(format!(
                    "probe is none, login, tcp or auth, not {other}."
                )))
            }
        };
        // Results of earlier probes carry over to a definition whose temp
        // config is unchanged (the TUI re-reads its findings after a write).
        if let Some(Value::Array(results)) = p.get("results") {
            let targets = report.probe_targets(timeout);
            for r in results {
                let (Some(host), Some(config), Some(status)) = (
                    r.get("host").and_then(Value::as_str),
                    r.get("config").and_then(Value::as_str),
                    r.get("status").cloned(),
                ) else {
                    return Err(Fail::params("each result needs host, config and status."));
                };
                let status: ProbeStatus = serde_json::from_value(status)
                    .map_err(|e| Fail::params(format!("{host}: not a probe status: {e}.")))?;
                let detail = r.get("detail").and_then(Value::as_str).map(str::to_string);
                for t in targets
                    .iter()
                    .filter(|t| t.name == host && t.config == config)
                {
                    report.record(
                        t,
                        &ProbeResult {
                            status,
                            detail: detail.clone(),
                        },
                    );
                }
            }
        }
        if let Some(prober) = prober {
            let total = report.probe_targets(timeout).len();
            emit(&json!({"id": id, "event": "probe_start", "data": {"total": total}}));
            let mut work = report.clone();
            let probed = off_thread(
                cancel,
                &mut self.ending,
                move |stop, send| {
                    work.probe(
                        prober.as_ref(),
                        timeout,
                        DEFAULT_JOBS,
                        Some(stop),
                        &mut |t, r| send((t.clone(), r.clone())),
                    );
                    work
                },
                &mut |(t, r): (ProbeTarget, ProbeResult)| {
                    report.record(&t, &r);
                    probe_event(
                        id,
                        json!({"host": t.name, "file": t.file, "line": t.line, "config": t.config, "status": r.status, "detail": r.detail}),
                    );
                },
            );
            if let Some(r) = probed {
                report = r;
            }
        }
        let login = matches!(probe.as_str(), "login" | "auth");
        if login
            && !cancel.load(Ordering::SeqCst)
            && report.plan.items.iter().any(|i| i.rule == Rule::NotProbed)
        {
            let mut plan = report.plan.clone();
            probe_plan(&mut plan, timeout, id, cancel, &mut self.ending);
            if !plan.cancelled {
                report.set_plan(plan);
            }
        }
        let n = self.id();
        let v = json!({
            "report_id": n,
            "report": report,
            "applicable": report.applicable(),
            "summary": report.auto_summary(),
            "text": report.text(),
            "cancelled": cancel.load(Ordering::SeqCst),
        });
        self.cleanups.insert(n, (report, Some(files)));
        Ok(v)
    }

    fn cleanup_apply(&mut self, p: &Params) -> Reply {
        let (report, files) = self.cleanup_of(p)?;
        let chosen: Vec<usize> = match p.get("findings") {
            None => report.applicable(),
            Some(Value::Array(a)) => a
                .iter()
                .map(|v| v.as_u64().map(|n| n as usize))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| Fail::params("findings must be a list of indices."))?,
            Some(_) => return Err(Fail::params("findings must be a list of indices.")),
        };
        let mut ws = self.load()?;
        let change = ws.apply_cleanup(&report, &chosen)?;
        let mut v = self.save(&mut ws, change)?;
        let scope = self.scope(&mut ws, &files.unwrap_or_default())?;
        let left = ws
            .cleanup_report(scope.as_deref(), &self.env)
            .findings
            .len();
        v["remaining"] = json!(left);
        Ok(v)
    }

    fn combine_request(&self, p: &Params) -> std::result::Result<CombineRequest, Fail> {
        let policy: OnConflict = p
            .opt_str("policy")?
            .unwrap_or_else(|| "auto".to_string())
            .parse()?;
        Ok(CombineRequest {
            inputs: p
                .strings("inputs")?
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            output: p.opt_str("output")?.map(PathBuf::from),
            policy,
            decisions: host_decisions(&p.strings("keep")?, &p.strings("replace")?)?,
            retire: p.bool("retire")?,
            sections: sections(p)?,
            merged: BTreeMap::new(),
        })
    }

    fn combine_preview(&mut self, p: &Params, id: &Value, cancel: &Arc<AtomicBool>) -> Reply {
        let mut request = self.combine_request(p)?;
        let takes = takes(p)?;
        let home = self.env.home.clone();
        let home = home.as_deref();
        let plan = if request.policy == OnConflict::Auto {
            let mut plan = request.resolve(home)?;
            if let Some((_, _, Some(from))) = carry(p, "preview_id", &self.previews)? {
                plan = carried(from, plan);
            }
            if p.bool("probe")? {
                // A host you decide is never probed, and your decision
                // stays out of the plan later previews carry.
                let timeout = Duration::from_secs(p.u64("timeout", 5)?.max(1));
                let mut probing = plan.clone();
                for host in request.decisions.keys().chain(takes.keys()) {
                    if let Some(i) = probing.find(host) {
                        probing.decide(i, 0)?;
                    }
                }
                probe_plan(&mut probing, timeout, id, cancel, &mut self.ending);
                if !probing.cancelled {
                    probing.items.retain(|i| i.rule != Rule::YourChoice);
                    plan = carried(&probing, plan);
                }
            }
            Some(plan)
        } else {
            None
        };
        if !takes.is_empty() {
            let plain = request.preview_with(home, plan.as_ref())?;
            for (host, takes) in &takes {
                let c = plain
                    .conflicts
                    .iter()
                    .find(|c| c.name == *host)
                    .ok_or_else(|| Error::Usage(format!("{host} is not a conflict.")))?;
                let diff = BlockDiff::new(&c.first_text, &c.second_text);
                if takes.len() != diff.chunks {
                    return Err(Fail::params(format!(
                        "{host} has {} changes; takes names {}.",
                        diff.chunks,
                        takes.len()
                    )));
                }
                // One side throughout is that side's decision; a mix is
                // the merged block.
                if takes.iter().all(|t| *t == Take::Earlier) {
                    request.decisions.insert(host.clone(), HostDecision::Keep);
                } else if takes.iter().all(|t| *t == Take::Later) {
                    request
                        .decisions
                        .insert(host.clone(), HostDecision::Replace);
                } else {
                    request.merged.insert(host.clone(), diff.compose(takes));
                }
            }
        }
        let preview = request.preview_with(home, plan.as_ref())?;
        let mut shown = json!(preview);
        for (c, v) in preview
            .conflicts
            .iter()
            .zip(shown["conflicts"].as_array_mut().into_iter().flatten())
        {
            let diff = BlockDiff::new(&c.first_text, &c.second_text);
            v["changes"] = json!(diff.chunks);
            v["rows"] = diff_rows(&diff);
        }
        let n = self.id();
        let v = json!({"preview_id": n, "preview": shown, "ready": preview.is_ready() && preview.report.need_you.is_empty()});
        self.previews.insert(n, (request, preview, plan));
        Ok(v)
    }

    fn combine_commit(&mut self, p: &Params) -> Reply {
        let n = p.u64("preview_id", 0)?;
        let (mut request, preview, plan) =
            self.previews.get(&n).cloned().ok_or_else(|| {
                Fail::params(format!("no preview {n}; run combine_preview first."))
            })?;
        let more = host_decisions(&p.strings("keep")?, &p.strings("replace")?)?;
        request.decisions.extend(more);
        let fingerprints: Vec<Fingerprint> = preview.fingerprints.clone();
        let home = self.env.home.clone();
        let outcome = request.commit_with(
            Some(&fingerprints),
            self.write,
            home.as_deref(),
            plan.as_ref(),
        )?;
        self.previews.remove(&n);
        let summary = outcome.report.summary(Some(Path::new(&outcome.output)));
        let resolved: Vec<String> = outcome
            .report
            .resolved
            .iter()
            .map(|r| format!("{}: {}.", r.name, r.reason))
            .collect();
        let retired: Vec<Value> = outcome
            .retired
            .iter()
            .map(|r| json!({"from": r.from, "to": r.to, "message": r.message()}))
            .collect();
        Ok(json!({
            "output": outcome.output,
            "report": outcome.report,
            "messages": resolved,
            "summary": summary,
            "retired": retired,
        }))
    }
}

/// The report, plan or preview `carry` names, whose login results a fresh
/// one takes over. `id` is the field that named it.
fn carry<'a, T>(
    p: &Params,
    id: &str,
    held: &'a HashMap<u64, T>,
) -> std::result::Result<Option<&'a T>, Fail> {
    if p.get("carry").is_none() {
        return Ok(None);
    }
    let n = p.u64("carry", 0)?;
    held.get(&n)
        .map(Some)
        .ok_or_else(|| Fail::params(format!("carry: no {id} {n} in this session.")))
}

/// `sections`: an input file to the section its hosts join, as
/// `--file-section`.
fn sections(p: &Params) -> std::result::Result<BTreeMap<PathBuf, String>, Fail> {
    let bad = || Fail::params("sections must map a file to a section name.");
    let Some(v) = p.get("sections") else {
        return Ok(BTreeMap::new());
    };
    v.as_object()
        .ok_or_else(bad)?
        .iter()
        .map(|(f, s)| Ok((PathBuf::from(f), s.as_str().ok_or_else(bad)?.to_string())))
        .collect()
}

/// `takes`: a conflicting host to the side each of its changes takes, in
/// order.
fn takes(p: &Params) -> std::result::Result<BTreeMap<String, Vec<Take>>, Fail> {
    let bad = || Fail::params("takes must map a host to a list of earlier, later or both.");
    let Some(v) = p.get("takes") else {
        return Ok(BTreeMap::new());
    };
    v.as_object()
        .ok_or_else(bad)?
        .iter()
        .map(|(host, list)| {
            let list = list
                .as_array()
                .ok_or_else(bad)?
                .iter()
                .map(|t| match t.as_str() {
                    Some("earlier") => Ok(Take::Earlier),
                    Some("later") => Ok(Take::Later),
                    Some("both") => Ok(Take::Both),
                    _ => Err(bad()),
                })
                .collect::<std::result::Result<Vec<_>, Fail>>()?;
            Ok((host.clone(), list))
        })
        .collect()
}

/// A conflict's blocks side by side, one object per row. `spans` is the
/// bytes of each line that differ.
fn diff_rows(diff: &BlockDiff) -> Value {
    diff.rows
        .iter()
        .map(|r| {
            let kind = match r.kind {
                RowKind::Equal => "equal",
                RowKind::Changed => "changed",
                RowKind::EarlierOnly => "earlier_only",
                RowKind::LaterOnly => "later_only",
            };
            let spans = r
                .spans
                .as_ref()
                .map(|(a, b)| [[a.start, a.end], [b.start, b.end]]);
            json!({"earlier": r.earlier, "later": r.later, "kind": kind, "change": r.chunk, "spans": spans})
        })
        .collect()
}

fn selector(p: &Params) -> std::result::Result<HostSelector, Fail> {
    let name = p.str("name")?;
    Ok(if p.bool("regex")? {
        HostSelector::Regex(name)
    } else {
        HostSelector::Name(name)
    })
}

/// `complete`: with `text`, the keywords Add setting offers for it; with
/// `line` and `col`, the editor's suggestion for the word ending at the
/// cursor, and the line after accepting it. Columns count characters.
fn complete(p: &Params) -> Reply {
    if let Some(text) = p.opt_str("text")? {
        return Ok(json!({"matches": complete_setting(&text)}));
    }
    let (line, col) = (p.str("line")?, p.u64("col", 0)? as usize);
    let Some(c) = complete_line(&line, col) else {
        return Ok(json!({"completion": null}));
    };
    let done = c.accept(&line);
    Ok(json!({"completion": {
        "keyword": c.keyword,
        "start": c.word.start,
        "end": c.word.end,
        "premade": c.premade,
        "ghost": c.ghost(&line),
        "line": done.line,
        "cursor": done.cursor,
        "select": done.select.map(|r| [r.start, r.end]),
    }}))
}

/// `check_text`: an editor buffer as the editor saves it. An unparsable
/// buffer, or the first unparsable line `check` finds, is the `problem`
/// (with its 1-based `line` when known) and `text` is null; otherwise
/// `text` is the buffer parsed, its sections sorted and rendered.
fn check_text(text: &str, env: &Env) -> Reply {
    let mut parsed = match Config::parse(text) {
        Ok(c) => c,
        Err(e) => {
            return Ok(json!({"problem": {"line": null, "message": e.to_string()}, "text": null}))
        }
    };
    let bad = parsed
        .check(env)
        .problems
        .into_iter()
        .find(|p| p.kind == ProblemKind::UnparsableLine);
    if let Some(p) = bad {
        return Ok(json!({"problem": {"line": p.line, "message": p.to_string()}, "text": null}));
    }
    parsed.sort_sections();
    Ok(json!({"problem": null, "text": parsed.render()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    // TESTMASTER: id=rpc_lines_sort_every_key tier=? parallel=yes
    #[test]
    fn rpc_lines_sort_every_key() {
        let v = json!({"b": [{"z": 1, "a": 2}], "a": {"d": 1, "c": null}});
        assert_eq!(
            sorted(v).to_string(),
            r#"{"a":{"c":null,"d":1},"b":[{"a":2,"z":1}]}"#
        );
    }
}
