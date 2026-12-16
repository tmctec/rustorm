use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::OnceLock;

use serde::Deserialize;

use crate::{auto_ssh, build_program, exe_name, rustorm_bin, Fixture};

#[derive(Deserialize)]
struct State {
    focus: String,
    selected: String,
    settings_key: String,
    view: String,
    shown_file: PathBuf,
    editor_row: usize,
    editor_col: usize,
    status: String,
    conflict_selected: String,
    combine_conflict: String,
    cleanup_selected: String,
    probing: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Focus {
    Sections,
    Table,
    Other,
}

pub struct Tui {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    state: State,
}

pub fn binary() -> &'static Path {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        if let Some(path) = std::env::var_os("RUSTORM_GO_TUI_BIN") {
            return path.into();
        }
        build_program("rustorm-tui", |target, profile| {
            let built = target.join(profile).join(exe_name("rustorm-tui"));
            let mut go = Command::new("go");
            go.current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tui"))
                .args(["build", "-o"])
                .arg(&built)
                .arg(".");
            (go, built)
        })
    })
}

fn optional(text: &str) -> Option<&str> {
    (!text.is_empty()).then_some(text)
}

impl Tui {
    pub fn new(fixture: &Fixture) -> Self {
        let mut command = Command::new(binary());
        fixture.set_env(&mut command);
        let mut child = command
            .arg("--config")
            .arg(&fixture.root)
            .args(["--no-probe", "--script", "-"])
            .env("NO_COLOR", "1")
            .env("RUSTORM_SSH", auto_ssh())
            .env("RUSTORM_BIN", rustorm_bin())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("launch Go TUI in script mode");
        let mut input = child.stdin.take().unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        writeln!(input, "state").unwrap();
        let state = read_json(&mut output);
        Self {
            child,
            input,
            output,
            state,
        }
    }

    pub fn handle(&mut self, key: String) {
        writeln!(self.input, "key {key}").unwrap();
        self.tick();
    }

    pub fn tick(&mut self) {
        writeln!(self.input, "state").unwrap();
        self.state = read_json(&mut self.output);
    }

    pub fn screen(&mut self) -> String {
        writeln!(self.input, "screen_json").unwrap();
        read_json(&mut self.output)
    }

    pub fn focus(&self) -> Focus {
        match self.state.focus.as_str() {
            "sections" => Focus::Sections,
            "table" => Focus::Table,
            _ => Focus::Other,
        }
    }

    pub fn selected(&self) -> Option<&str> {
        optional(&self.state.selected)
    }
    pub fn message(&self) -> Option<&str> {
        optional(&self.state.status)
    }
    pub fn settings_key(&self) -> Option<&str> {
        optional(&self.state.settings_key)
    }
    pub fn view_name(&self) -> Option<&str> {
        optional(&self.state.view)
    }
    pub fn shown_file(&self) -> &Path {
        &self.state.shown_file
    }
    pub fn editor_cursor(&self) -> (usize, usize) {
        (self.state.editor_row, self.state.editor_col)
    }
    pub fn conflict_selected(&self) -> Option<&str> {
        optional(&self.state.conflict_selected)
    }
    pub fn combine_conflict(&self) -> Option<&str> {
        optional(&self.state.combine_conflict)
    }
    pub fn cleanup_selected(&self) -> Option<&str> {
        optional(&self.state.cleanup_selected)
    }
    pub fn is_probing(&self) -> bool {
        self.state.probing
    }
}

fn read_json<T: serde::de::DeserializeOwned>(output: &mut impl BufRead) -> T {
    let mut line = String::new();
    assert_ne!(
        output.read_line(&mut line).unwrap(),
        0,
        "Go TUI closed stdout"
    );
    serde_json::from_str(&line).unwrap_or_else(|err| panic!("Go TUI reply {line:?}: {err}"))
}

impl Drop for Tui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
