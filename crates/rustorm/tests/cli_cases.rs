//! Behavior the docs/cli.md examples do not show: option placement,
//! config-path precedence, color, JSON, usage errors and backups.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const MOVE_FIXTURE: &str = "\
Host github
    HostName github.com
    User git

Host vps
    HostName vps.example.com
    User root
    Port 2222
";

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        let dir = tempfile::tempdir().expect("temp home");
        std::fs::create_dir_all(dir.path().join(".ssh")).unwrap();
        Home { dir }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// `rel` under the home, with the platform's separators.
    fn at(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.path().to_path_buf(), |p, c| p.join(c))
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let p = self.at(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    /// Writes rustorm's own config.toml where `dirs::config_dir` looks.
    fn user_config(&self, text: &str) {
        for dir in [
            self.path().join("Library/Application Support/rustorm"),
            self.path().join(".config/rustorm"),
            self.path().join("AppData/rustorm"),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("config.toml"), text).unwrap();
        }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_rustorm"));
        c.env("HOME", self.path())
            .env("USERPROFILE", self.path())
            .env("APPDATA", self.path().join("AppData"))
            .env("XDG_CONFIG_HOME", self.path().join(".config"))
            .env("USER", "travis")
            .env_remove("RUSTORM_CONFIG")
            .env_remove("RUSTORM_ASSUME_TTY")
            .env_remove("NO_COLOR")
            // No test logs in anywhere: a probe that is not given a stub
            // cannot start ssh and reports the host unreachable.
            .env("RUSTORM_SSH", "/nonexistent/rustorm-test-ssh")
            .stdin(Stdio::null());
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd().args(args).output().expect("run rustorm")
    }
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn err(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

const READ_FIXTURE: &str = "\
Host *
    Port 2200

# tags: db
Host d72
    HostName 10.7.112.72
    User travis

Host plain
    HostName plain.example.com
";

/// `set --tag/--untag` round-trip through the real binary (clap used to
/// swallow `--tag` into the KEY VALUE positional); `show --filter` reads it.
#[test]
fn set_tag_and_untag_through_the_cli() {
    let home = Home::new();
    let c = home.file("read.conf", READ_FIXTURE);
    let c = c.to_str().unwrap();
    let out = home.run(&[
        "--config", c, "set", "d72", "location", "Austin", "--tag", "prod", "--tag", "DB",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let file = std::fs::read_to_string(c).unwrap();
    assert!(
        file.contains("# location: Austin\n# tags: db, prod\nHost d72\n"),
        "{file}"
    );
    assert!(
        !file.contains("--tag"),
        "a flag must never land in the body: {file}"
    );
    let out = home.run(&[
        "--config",
        c,
        "show",
        "d72",
        "--filter",
        "tags,location",
        "--just-value",
    ]);
    assert_eq!(text(&out), "db\nprod\nAustin\n");
    let out = home.run(&["--config", c, "set", "d72", "--untag", "db"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let out = home.run(&[
        "--config", c, "show", "d72", "--filter", "tags", "--format", "json",
    ]);
    assert_eq!(text(&out), "[{\"tags\":[\"prod\"]}]\n");
    let out = home.run(&["--config", c, "set", "d72"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        err(&out),
        "error: set needs KEY VALUE pairs, --tag or --untag.\n"
    );
    let out = home.run(&[
        "--config",
        c,
        "set",
        "d72",
        "--",
        "privateKeyLocation",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    assert_eq!(
        err(&out),
        "error: privateKeyLocation holds a reference to a key, not the key itself.\n"
    );
}

/// D27: a missing key warns and exits 4 after printing everything;
/// --allow-missing exits 0; exit 1 wins over 4.
#[test]
fn missing_key_exits_4_unless_allowed() {
    let home = Home::new();
    let c = home.file("read.conf", READ_FIXTURE);
    let c = c.to_str().unwrap();
    let out = home.run(&[
        "--config",
        c,
        "show",
        "d72",
        "plain",
        "--filter",
        "Host,Port,proxyjump",
        "--format",
        "csv",
    ]);
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(text(&out), "Host,Port,proxyjump\nd72,2200,\nplain,2200,\n");
    assert_eq!(
        err(&out),
        "warning: d72 has no 'proxyjump'\nwarning: plain has no 'proxyjump'\n"
    );
    let out = home.run(&[
        "--config",
        c,
        "show",
        "d72",
        "--filter",
        "proxyjump",
        "--allow-missing",
    ]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out), "");
    assert_eq!(err(&out), "");
    let out = home.run(&["--config", c, "show", "nope", "--filter", "proxyjump"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err(&out), "error: nope does not exist.\n");
    let out = home.run(&[
        "--config",
        c,
        "list",
        "--filter",
        "Host,tags",
        "--format",
        "yml",
    ]);
    assert_eq!(out.status.code(), Some(0), "tags is never missing");
    assert_eq!(
        text(&out),
        "- Host: d72\n  tags: [db]\n- Host: plain\n  tags: []\n"
    );
}

/// Selection and format edge cases: --json with another --format, show
/// without a selection, a --where that selects nothing, --section on show.
#[test]
fn read_option_errors_and_selection() {
    let home = Home::new();
    let c = home.file("read.conf", READ_FIXTURE);
    let c = c.to_str().unwrap();
    let out = home.run(&["--config", c, "--json", "list", "--format", "csv"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(err(&out), "error: --json and --format csv conflict.\n");
    let out = home.run(&["--config", c, "--json", "list", "--format", "json"]);
    assert_eq!(out.status.code(), Some(0), "the same format twice is fine");
    let out = home.run(&["--config", c, "show"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(
        err(&out),
        "error: show needs a host name, --where or --section.\n"
    );
    let out = home.run(&["--config", c, "show", "--where", "tags=nothing"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(text(&out), "");
    let out = home.run(&["--config", c, "show", "--where", "tags=db"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(text(&out).starts_with("# tags: db\nHost d72\n"));
    let out = home.run(&[
        "--config",
        c,
        "list",
        "--where",
        "tags!=db",
        "--filter",
        "Host",
        "--just-value",
    ]);
    assert_eq!(text(&out), "plain\n");
    let out = home.run(&["--config", c, "show", "d72", "--section", "nope"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err(&out), "error: section nope does not exist.\n");
    let out = home.run(&["--config", c, "search", "10.7", "--format", "csv"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        format!("Host,hostname,user,port,section,file\nd72,10.7.112.72,travis,2200,,{c}\n")
    );
    // `plain` matches through its $USER fallback but sets no User itself, so
    // the default csv keys report it missing (D27).
    let out = home.run(&["--config", c, "search", "travis", "--format", "csv"]);
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(err(&out), "warning: plain has no 'user'\n");
    let out = home.run(&["--config", c, "list", "--where", "nonsense"]);
    assert_eq!(out.status.code(), Some(2));
    let out = home.run(&["--config", c, "list", "--format", "xml"]);
    assert_eq!(
        out.status.code(),
        Some(2),
        "clap rejects an unknown format name"
    );
}

#[test]
fn four_move_forms_write_identical_files() {
    let forms: [&[&str]; 4] = [
        &["move", "vps", "vps2", "--section", "bob"],
        &["move", "--section", "bob", "vps", "vps2"],
        &["move", "vps", "--section", "bob", "vps2"],
        &["--section", "bob", "move", "vps", "vps2"],
    ];
    let mut results = Vec::new();
    for form in forms {
        let home = Home::new();
        let config = home.file("config", MOVE_FIXTURE);
        let mut args = vec!["--config", config.to_str().unwrap()];
        args.extend_from_slice(form);
        let out = home.run(&args);
        assert_eq!(out.status.code(), Some(0), "{form:?}: {}", err(&out));
        assert_eq!(
            text(&out),
            "vps renamed to vps2 and moved to section bob. Connect with: ssh vps2\n"
        );
        results.push(std::fs::read(&config).unwrap());
    }
    assert!(
        results.windows(2).all(|w| w[0] == w[1]),
        "move forms differ"
    );
    let file = String::from_utf8(results.remove(0)).unwrap();
    assert!(file.contains("section: bob") && file.contains("Host vps2"));
}

#[test]
fn config_flag_wins_over_rustorm_config() {
    let home = Home::new();
    let from_env = home.file("env.conf", "Host envhost\n    HostName e.example.com\n");
    let from_flag = home.file("flag.conf", "Host flaghost\n    HostName f.example.com\n");
    let out = home
        .cmd()
        .env("RUSTORM_CONFIG", &from_env)
        .args(["list", "-n"])
        .output()
        .unwrap();
    assert_eq!(text(&out), "envhost\n");
    let out = home
        .cmd()
        .env("RUSTORM_CONFIG", &from_env)
        .args(["list", "-n", "--config"])
        .arg(&from_flag)
        .output()
        .unwrap();
    assert_eq!(text(&out), "flaghost\n");
    // Without either, ~/.ssh/config under HOME.
    home.file(".ssh/config", "Host homehost\n    HostName h.example.com\n");
    assert_eq!(text(&home.run(&["ls", "-n"])), "homehost\n");
}

#[test]
fn global_options_go_before_or_after_the_command() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let c = config.to_str().unwrap();
    let a = home.run(&["--json", "-c", c, "list"]);
    let b = home.run(&["list", "--config", c, "--json"]);
    assert_eq!(text(&a), text(&b));
    assert_eq!(home.run(&["-V"]).stdout, home.run(&["dump", "-V"]).stdout);
    assert_eq!(
        text(&home.run(&["version"])),
        format!("rustorm {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn read_commands_emit_no_ansi_without_a_terminal_or_with_no_color() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let c = config.to_str().unwrap();
    let reads: [&[&str]; 5] = [
        &["list"],
        &["show", "vps"],
        &["dump"],
        &["search", "vps"],
        &["check"],
    ];
    for args in reads {
        let out = home.cmd().arg("-c").arg(c).args(args).output().unwrap();
        assert!(
            !text(&out).contains('\x1b'),
            "{args:?} colored off a terminal"
        );
    }
    // color = "always" in rustorm's config colors a pipe; --no-color and
    // NO_COLOR still win.
    home.user_config("[defaults]\ncolor = \"always\"\n");
    let forced = home.cmd().args(["-c", c, "list"]).output().unwrap();
    assert!(text(&forced).contains('\x1b'), "color = always");
    for args in reads {
        let flag = home
            .cmd()
            .args(["--no-color", "-c", c])
            .args(args)
            .output()
            .unwrap();
        assert!(!text(&flag).contains('\x1b'), "{args:?} with --no-color");
        let env = home
            .cmd()
            .env("NO_COLOR", "1")
            .args(["-c", c])
            .args(args)
            .output()
            .unwrap();
        assert!(!text(&env).contains('\x1b'), "{args:?} with NO_COLOR");
    }
}

#[test]
fn json_list_rows_carry_section() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let c = config.to_str().unwrap();
    assert_eq!(
        home.run(&[
            "-c",
            c,
            "add",
            "db1",
            "postgres@db1.example.com",
            "-s",
            "data foundry"
        ])
        .status
        .code(),
        Some(0)
    );
    let out = home.run(&["--json", "list", "--config", c]);
    let rows: serde_json::Value = serde_json::from_slice(&out.stdout).expect("JSON");
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|r| r.get("section").is_some()));
    assert_eq!(rows[0]["section"], "data foundry");
    let keys: Vec<&String> = rows[0].as_object().unwrap().keys().collect();
    assert_eq!(keys.len(), 9);
    assert_eq!(rows[0]["meta"], serde_json::json!({}));
    // D23: every row names its file, on a workspace of one file too.
    assert!(rows.iter().all(|r| r["file"] == c));
    for cmd in [
        &["show", "vps"][..],
        &["dump"],
        &["search", "git"],
        &["check"],
    ] {
        let out = home
            .cmd()
            .args(["--json", "-c", c])
            .args(cmd)
            .output()
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&out.stdout)
            .unwrap_or_else(|e| panic!("{cmd:?}: {e}"));
    }
}

#[test]
fn usage_errors_exit_2() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let c = config.to_str().unwrap();
    for args in [
        &["frobnicate"][..],
        &["list", "--bogus"],
        &["add", "only-name"],
        &["completion", "ksh"],
        &["set", "vps", "User"],
        &["move", "vps"],
        &["search", "("],
        &["delete", "vps", "--section", "x"],
    ] {
        let out = home.cmd().args(["-c", c]).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", err(&out));
        assert!(!err(&out).is_empty(), "{args:?} printed nothing");
    }
    let out = home.run(&["-c", c, "set", "vps", "User"]);
    assert_eq!(err(&out), "error: keys and values must come in pairs.\n");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), MOVE_FIXTURE);
}

#[test]
fn quiet_backup_and_no_backup() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let c = config.to_str().unwrap();
    let backup = home.at("config~");
    let out = home.run(&["-q", "-c", c, "set", "vps", "User", "deploy"]);
    assert_eq!((out.status.code(), text(&out)), (Some(0), String::new()));
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), MOVE_FIXTURE);
    std::fs::remove_file(&backup).unwrap();
    home.run(&["--no-backup", "-c", c, "set", "vps", "User", "root"]);
    assert!(!backup.exists());
    // Errors still print under -q.
    let out = home.run(&["-q", "-c", c, "show", "nope"]);
    assert_eq!(
        (out.status.code(), err(&out)),
        (Some(1), "error: nope does not exist.\n".into())
    );
}

#[test]
fn delete_all_prompt_declined_leaves_file() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let mut child = home
        .cmd()
        .env("RUSTORM_ASSUME_TTY", "1")
        .args(["-c", config.to_str().unwrap(), "delete-all"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(b"n\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(
        err(&out).ends_with("[y/N] error: nothing deleted.\n"),
        "{}",
        err(&out)
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), MOVE_FIXTURE);
    let out = home.run(&["-c", config.to_str().unwrap(), "delete-all", "--yes"]);
    assert_eq!(text(&out), "2 hosts deleted.\n");
}

#[test]
fn user_config_command_aliases() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    home.user_config("[aliases]\nlist = [\"hosts\"]\n");
    let out = home.run(&["-c", config.to_str().unwrap(), "hosts", "-n"]);
    assert_eq!(text(&out), "github\nvps\n", "{}", err(&out));
}

#[test]
fn every_documented_alias_parses() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let c = config.to_str().unwrap();
    for (alias, rest) in [
        ("update", &["vps", "User", "x"][..]),
        ("copy", &["vps", "vps-a"]),
        ("cp", &["vps", "vps-b"]),
        ("rename", &["vps-a", "vps-c"]),
        ("mv", &["vps-c", "vps-d"]),
        ("rm", &["vps-d"]),
        ("del", &["vps-b"]),
        ("ls", &[]),
        ("cat", &[]),
        ("find", &["git"]),
        ("grep", &["git"]),
        ("lint", &[]),
        ("delete_all", &["-y"]),
    ] {
        let out = home
            .cmd()
            .args(["-c", c, alias])
            .args(rest)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0), "{alias}: {}", err(&out));
    }
}

#[test]
fn completion_scripts() {
    let home = Home::new();
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let out = home.run(&["completion", shell]);
        assert_eq!(out.status.code(), Some(0));
        assert!(!out.stdout.is_empty());
    }
    let zsh = text(&home.run(&["completion", "zsh"]));
    assert!(zsh.starts_with("#compdef rustorm"));
    assert!(zsh.contains("rustorm list -n") && zsh.contains(":_rustorm_hosts'"));
    assert!(text(&home.run(&["completion", "bash"])).contains("rustorm list -n"));
    assert!(text(&home.run(&["completion", "fish"])).contains("rustorm list -n"));
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(format!("{name}.conf"))
}

/// combine-1..4, combine-8, combine-9, combine-11 end to end: a duplicate
/// name fails and lists it, `keep` writes with a backup, `--stdout` and
/// `-o` leave the inputs alone, a missing input exits 3.
#[test]
fn combine_end_to_end_on_fixtures() {
    let home = Home::new();
    let base = home.at(".ssh/config");
    let second = home.at(".ssh/legacy");
    std::fs::copy(fixture("combine-base"), &base).unwrap();
    std::fs::copy(fixture("combine-legacy"), &second).unwrap();
    let before = std::fs::read_to_string(&base).unwrap();
    let b = base.to_str().unwrap();
    let s = second.to_str().unwrap();

    let out = home.run(&["combine", "--on-conflict", "fail", b, s]);
    assert_eq!(out.status.code(), Some(1));
    let e = err(&out);
    assert!(
        e.starts_with("error: 2 hosts are defined more than once; nothing written."),
        "{e}"
    );
    assert!(
        e.contains(&format!("\n  nas: {b}, {s}\n")) && e.contains(&format!("\n  vps: {b}, {s}\n")),
        "{e}"
    );
    assert_eq!(std::fs::read_to_string(&base).unwrap(), before);
    assert!(!base.with_file_name("config~").exists());

    let out = home.run(&["combine", b, s, "--stdout", "--on-conflict", "fail"]);
    assert_eq!(out.status.code(), Some(1), "fail applies to --stdout too");

    let out = home.run(&["combine", "--on-conflict", "keep", b, s]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        format!("combined 2 files into {b}: 4 hosts, 2 sections, 2 conflicts.\n")
    );
    assert_eq!(
        std::fs::read_to_string(base.with_file_name("config~")).unwrap(),
        before
    );
    let merged = std::fs::read_to_string(&base).unwrap();
    assert!(
        merged.contains("Host printer\n    HostName 192.168.1.20\n"),
        "{merged}"
    );
    assert!(
        merged.contains("HostName 192.168.1.10") && !merged.contains("nas.local"),
        "keep holds the base's nas"
    );
    assert_eq!(
        std::fs::read_to_string(&second).unwrap(),
        std::fs::read_to_string(fixture("combine-legacy")).unwrap()
    );

    let out = home.run(&[
        "--json",
        "combine",
        b,
        s,
        "--on-conflict",
        "replace",
        "--stdout",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["files"], 2);
    assert_eq!(v["hosts"], 4);
    assert_eq!(
        v["conflicts"].as_array().unwrap().len(),
        3,
        "printer is now in the base too"
    );
    assert!(v["output"].is_null());
    assert!(
        v["text"].as_str().unwrap().contains("HostName nas.local"),
        "replace takes legacy's nas"
    );
    assert_eq!(
        std::fs::read_to_string(&base).unwrap(),
        merged,
        "--stdout writes nothing"
    );

    let other = home.at("other.conf");
    let out = home.run(&[
        "combine",
        s,
        b,
        "-o",
        other.to_str().unwrap(),
        "--on-conflict",
        "keep",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(other.exists() && !home.at("other.conf~").exists());
    assert_eq!(
        std::fs::read_to_string(&base).unwrap(),
        merged,
        "-o leaves the inputs alone"
    );

    let out = home.run(&["combine", b, home.at("missing").to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3));
    assert!(
        err(&out).starts_with("error: cannot read "),
        "{}",
        err(&out)
    );

    let out = home.run(&["--section", "x", "combine", b, s]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(err(&out), "error: --section does not apply to combine.\n");
    let out = home.run(&["combine", b, s, "--on-conflict", "drop"]);
    assert_eq!(out.status.code(), Some(2));
    let out = home.run(&["merge", s, b, "--stdout", "--on-conflict", "keep"]);
    assert_eq!(out.status.code(), Some(0), "merge is an alias of combine");
}

/// addsec-1 and addsec-2 end to end: the first section on an unsectioned
/// file creates the catch-all, and `sections` lists a later one above it.
#[test]
fn add_section_on_an_unsectioned_fixture_then_sections_lists_it_above_the_catch_all() {
    let home = Home::new();
    let config = home.at("config");
    std::fs::copy(fixture("list-flat"), &config).unwrap();
    let c = config.to_str().unwrap();
    let out = home.run(&["--config", c, "add-section", "work"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "section work added; other created with 3 hosts.\n"
    );
    assert!(home.at("config~").exists());
    let out = home.run(&["add-section", "lab", "--config", c]);
    assert_eq!(text(&out), "section lab added.\n");
    let out = home.run(&["--config", c, "sections"]);
    assert_eq!(text(&out), "work    0\nlab     0\nother   3\n");
    let out = home.run(&[
        "--config",
        c,
        "--json",
        "add-section",
        "home",
        "--before",
        "lab",
    ]);
    assert_eq!(out.status.code(), Some(0));
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["before"], "lab");
    let out = home.run(&["--config", c, "add-section", "LAB"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err(&out), "error: section LAB already exists.\n");
    let out = home.run(&["--config", c, "sections"]);
    assert_eq!(text(&out), "work    0\nhome    0\nlab     0\nother   3\n");
}

// ----- Included files (docs/cli.md "Included files"): a temp HOME whose
// ~/.ssh/config includes ~/.ssh/config.d/*, run without --config -----

/// The docs' workspace under a temp HOME: `~/.ssh/config` (Include
/// `~/.ssh/config.d/*`, `Host *`, github), `config.d/cypress`,
/// `config.d/df-austin` (section `data foundry`), `config.d/ranch`
/// (Include `ranch.d/*`) and `ranch.d/lab`.
fn workspace_home() -> Home {
    let home = Home::new();
    for (name, rel) in [
        ("includes-root", "config"),
        ("includes-cypress", "config.d/cypress"),
        ("includes-df-austin", "config.d/df-austin"),
        ("includes-ranch", "config.d/ranch"),
        ("includes-lab", "ranch.d/lab"),
    ] {
        let dest = home.at(".ssh").join(rel);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(fixture(name), dest).unwrap();
    }
    home
}

/// Every file under `~/.ssh`, relative path to bytes.
fn snapshot(home: &Home) -> std::collections::BTreeMap<String, Vec<u8>> {
    fn walk(dir: &Path, base: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, base, out);
            } else {
                let rel = p.strip_prefix(base).unwrap().display().to_string();
                let rel = rel.replace(std::path::MAIN_SEPARATOR, "/");
                out.insert(rel, std::fs::read(&p).unwrap());
            }
        }
    }
    let base = home.at(".ssh");
    let mut out = std::collections::BTreeMap::new();
    walk(&base, &base, &mut out);
    out
}

/// The paths whose bytes differ between two snapshots, or that exist in
/// only one of them.
fn changed(
    before: &std::collections::BTreeMap<String, Vec<u8>>,
    after: &std::collections::BTreeMap<String, Vec<u8>>,
) -> Vec<String> {
    let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| before.get(*k) != after.get(*k))
        .cloned()
        .collect()
}

fn ssh_text(home: &Home, rel: &str) -> String {
    std::fs::read_to_string(home.at(".ssh").join(rel)).unwrap()
}

#[test]
fn inc_1_list_prints_every_host_under_a_heading_per_file() {
    let home = workspace_home();
    let out = home.run(&["list"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "\
~/.ssh/config
github           -> git@github.com:22
~/.ssh/config.d/cypress
cypressPro       -> travis@10.10.0.2:22
cypressPro-ext   -> travis@cypress.example.com:22
~/.ssh/config.d/df-austin
[data foundry]
db1              -> postgres@db1.example.com:22
dcaustin-pfsense -> admin@10.20.0.1:22
~/.ssh/config.d/ranch
dcevant          -> travis@dcevant.ranch.lan:22
ranch-nas        -> travis@nas.ranch.lan:22
~/.ssh/ranch.d/lab
lab-1            -> travis@10.30.0.5:22
"
    );
    // Shell completion reads `list -n`: every host of the workspace.
    assert_eq!(
        text(&home.run(&["list", "-n"])),
        "github\ncypressPro\ncypressPro-ext\ndb1\ndcaustin-pfsense\ndcevant\nranch-nas\nlab-1\n"
    );
    // --section keeps the file that holds it, under its heading.
    assert_eq!(
        text(&home.run(&["list", "--section", "data foundry"])),
        "~/.ssh/config.d/df-austin\n[data foundry]\ndb1              -> postgres@db1.example.com:22\ndcaustin-pfsense -> admin@10.20.0.1:22\n"
    );
    assert_eq!(
        text(&home.run(&["sections"])),
        "~/.ssh/config.d/df-austin\ndata foundry   2\n"
    );
}

#[test]
fn inc_5_add_with_section_writes_only_the_file_holding_the_section() {
    let home = workspace_home();
    let before = snapshot(&home);
    let out = home.run(&["add", "db2", "postgres@h", "--section", "data foundry"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "db2 added to section data foundry in ~/.ssh/config.d/df-austin. Connect with: ssh db2\n"
    );
    let after = snapshot(&home);
    // The backup of a file inside the Include glob is a dot file, so the
    // glob never loads it (core's backup rule).
    assert_eq!(
        changed(&before, &after),
        ["config.d/.df-austin~", "config.d/df-austin"]
    );
    assert_eq!(after["config.d/.df-austin~"], before["config.d/df-austin"]);
    let df = ssh_text(&home, "config.d/df-austin");
    assert!(df.contains("section: data foundry") && df.contains("Host db2\n"));
    assert!(df.find("Host db2").unwrap() > df.find("section: data foundry").unwrap());
}

#[test]
fn inc_6_add_without_section_goes_to_the_root() {
    let home = workspace_home();
    let before = snapshot(&home);
    let out = home.run(&["add", "scratch", "root@h"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "scratch added in ~/.ssh/config. Connect with: ssh scratch\n"
    );
    let after = snapshot(&home);
    assert_eq!(changed(&before, &after), ["config", "config~"]);
    let root = ssh_text(&home, "config");
    // An unsectioned root: the new host is its last entry.
    assert_eq!(root.rfind("Host "), root.find("Host scratch\n"), "{root}");
}

/// `text` with the sections of `rustorm add-section NAME` applied, made by
/// running rustorm on a scratch copy outside the workspace.
fn with_section(home: &Home, text: &str, name: &str) -> String {
    let scratch = home.file("scratch.conf", text);
    let out = home.run(&["-c", scratch.to_str().unwrap(), "add-section", name]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let result = std::fs::read_to_string(&scratch).unwrap();
    std::fs::remove_file(&scratch).unwrap();
    let _ = std::fs::remove_file(home.at("scratch.conf~"));
    result
}

#[test]
fn inc_9_a_section_in_two_files_is_ambiguous_and_writes_nothing() {
    let home = workspace_home();
    for rel in ["config.d/cypress", "config.d/ranch"] {
        let sectioned = with_section(&home, &ssh_text(&home, rel), "lab");
        std::fs::write(home.at(".ssh").join(rel), sectioned).unwrap();
    }
    let before = snapshot(&home);
    let out = home.run(&["add", "x", "root@h", "--section", "lab"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        err(&out),
        "error: section lab exists in ~/.ssh/config.d/cypress and ~/.ssh/config.d/ranch. Say which with --file.\n"
    );
    assert_eq!(text(&out), "");
    assert!(changed(&before, &snapshot(&home)).is_empty());
    // --file settles it.
    let out = home.run(&["add", "x", "root@h", "--section", "lab", "--file", "ranch"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(ssh_text(&home, "config.d/ranch").contains("Host x\n"));
    assert!(!ssh_text(&home, "config.d/cypress").contains("Host x\n"));
}

#[test]
fn inc_10_set_writes_the_file_holding_the_host() {
    let home = workspace_home();
    let before = snapshot(&home);
    let out = home.run(&["set", "cypressPro-ext", "Port", "22"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "cypressPro-ext updated in ~/.ssh/config.d/cypress.\n"
    );
    assert_eq!(
        changed(&before, &snapshot(&home)),
        ["config.d/.cypress~", "config.d/cypress"]
    );
    assert!(ssh_text(&home, "config.d/cypress").contains("    Port 22\n"));
    // The dot backup is not loaded on the next run: no duplicate warning.
    let out = home.run(&["set", "cypressPro-ext", "Port", "23"]);
    assert_eq!(err(&out), "");
    assert_eq!(
        text(&home.run(&["includes"])).lines().last(),
        Some("5 files, 8 hosts.")
    );
}

#[test]
fn inc_11_move_between_files_backs_up_both_and_names_both() {
    let home = workspace_home();
    let before = snapshot(&home);
    let out = home.run(&["move", "dcevant", "--section", "data foundry"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "dcevant moved from ~/.ssh/config.d/ranch to section data foundry in ~/.ssh/config.d/df-austin.\n"
    );
    assert_eq!(
        changed(&before, &snapshot(&home)),
        [
            "config.d/.df-austin~",
            "config.d/.ranch~",
            "config.d/df-austin",
            "config.d/ranch"
        ]
    );
    assert!(!ssh_text(&home, "config.d/ranch").contains("dcevant"));
    assert!(ssh_text(&home, "config.d/df-austin")
        .contains("Host dcevant\n    HostName dcevant.ranch.lan"));
}

#[test]
fn inc_13_file_resolves_a_bare_name_a_path_and_refuses_an_unknown_name() {
    let home = workspace_home();
    // Bare name: the loaded file with that name.
    let out = home.run(&["add", "x1", "root@h", "--file", "cypress"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(ssh_text(&home, "config.d/cypress").contains("Host x1\n"));
    assert!(
        text(&out).contains("~/.ssh/config.d/cypress"),
        "{}",
        text(&out)
    );
    // A path, used as given.
    let ranch = home.at(".ssh/config.d/ranch");
    let out = home.run(&["-f", ranch.to_str().unwrap(), "add", "x2", "root@h"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(ssh_text(&home, "config.d/ranch").contains("Host x2\n"));
    // `config` names the root.
    let out = home.run(&["add", "x3", "root@h", "--file", "config"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(ssh_text(&home, "config").contains("Host x3\n"));
    // Unknown name: exit 1, nothing written.
    let before = snapshot(&home);
    let out = home.run(&["add", "x4", "root@h", "--file", "nas"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(err(&out), "error: no such file nas in the workspace.\n");
    assert!(changed(&before, &snapshot(&home)).is_empty());
    // dump --file prints that file; --file on list is a usage error.
    let out = home.run(&["dump", "--file", "df-austin"]);
    assert_eq!(
        out.stdout,
        std::fs::read(home.at(".ssh/config.d/df-austin")).unwrap()
    );
    assert_eq!(
        home.run(&["list", "--file", "cypress"]).status.code(),
        Some(2)
    );
}

#[test]
fn inc_15_check_reports_the_duplicate_the_backup_and_the_include_in_host_star() {
    let home = workspace_home();
    std::fs::write(
        home.at(".ssh/config"),
        "Host *\n    ServerAliveInterval 60\n    Include ~/.ssh/config.d/*\n\nHost github\n    HostName github.com\n    User git\n",
    )
    .unwrap();
    std::fs::write(
        home.at(".ssh/config.d/df-austin.bak.20260628232757"),
        "Host dcaustin-pfsense\n    HostName 10.20.0.1\n    User admin\n",
    )
    .unwrap();
    let before = snapshot(&home);
    let out = home.run(&["check"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    assert_eq!(
        text(&out),
        "\
dcaustin-pfsense: defined in ~/.ssh/config.d/df-austin and ~/.ssh/config.d/df-austin.bak.20260628232757; ssh uses the first
Include ~/.ssh/config.d/*: loads ~/.ssh/config.d/df-austin.bak.20260628232757, which looks like a backup
Include ~/.ssh/config.d/*: inside Host * in ~/.ssh/config; treated as global
3 problems in 9 hosts.
"
    );
    assert!(changed(&before, &snapshot(&home)).is_empty());
}

#[test]
fn inc_16_includes_lists_the_workspace_in_text_and_json() {
    let home = workspace_home();
    let out = home.run(&["includes"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "\
~/.ssh/config: Include ~/.ssh/config.d/*
  ~/.ssh/config.d/cypress    2 hosts
  ~/.ssh/config.d/df-austin  2 hosts
  ~/.ssh/config.d/ranch      2 hosts
    ~/.ssh/config.d/ranch: Include ranch.d/*
      ~/.ssh/ranch.d/lab     1 host
5 files, 8 hosts.
"
    );
    // Each path as a JSON string: Windows separators are escaped in it.
    let abs = |rel: &str| serde_json::to_string(&home.at(rel)).unwrap();
    let (config, cypress, df_austin, ranch, lab) = (
        abs(".ssh/config"),
        abs(".ssh/config.d/cypress"),
        abs(".ssh/config.d/df-austin"),
        abs(".ssh/config.d/ranch"),
        abs(".ssh/ranch.d/lab"),
    );
    let out = home.run(&["--json", "includes"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        text(&out),
        format!(
            "[{{\"pattern\":\"~/.ssh/config.d/*\",\"from\":{config},\"file\":{cypress},\"hosts\":2,\"nested\":[]}},\
{{\"pattern\":\"~/.ssh/config.d/*\",\"from\":{config},\"file\":{df_austin},\"hosts\":2,\"nested\":[]}},\
{{\"pattern\":\"~/.ssh/config.d/*\",\"from\":{config},\"file\":{ranch},\"hosts\":2,\"nested\":[\
{{\"pattern\":\"ranch.d/*\",\"from\":{ranch},\"file\":{lab},\"hosts\":1,\"nested\":[]}}]}}]\n"
        )
    );
    // A root without Include.
    std::fs::write(home.at(".ssh/config"), MOVE_FIXTURE).unwrap();
    let out = home.run(&["includes"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(text(&out), "no Include lines in ~/.ssh/config\n");
    assert_eq!(text(&home.run(&["--json", "includes"])), "[]\n");
}

#[test]
fn inc_17_every_json_row_carries_its_file() {
    let home = workspace_home();
    std::fs::write(
        home.at(".ssh/config.d/df-austin.bak.20260628232757"),
        "Host dcaustin-pfsense\n    HostName 10.20.0.1\n",
    )
    .unwrap();
    let abs = |rel: &str| home.at(&format!(".ssh/{rel}")).display().to_string();
    let json = |args: &[&str]| -> serde_json::Value {
        let out = home.run(args);
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: {e}"))
    };
    let rows = json(&["--json", "list"]);
    let rows = rows.as_array().unwrap();
    assert_eq!(rows.len(), 9);
    let file_of = |rows: &[serde_json::Value], name: &str| -> String {
        rows.iter().find(|r| r["name"] == name).unwrap()["file"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(file_of(rows, "github"), abs("config"));
    assert_eq!(file_of(rows, "cypressPro"), abs("config.d/cypress"));
    assert_eq!(file_of(rows, "lab-1"), abs("ranch.d/lab"));
    let rows = json(&["--json", "search", "^d"]);
    let rows = rows.as_array().unwrap();
    assert!(rows.iter().all(|r| r["file"].is_string()));
    assert_eq!(file_of(rows, "db1"), abs("config.d/df-austin"));
    assert_eq!(file_of(rows, "dcevant"), abs("config.d/ranch"));
    let report = json(&["--json", "check"]);
    let problems = report["problems"].as_array().expect("problems array");
    assert!(!problems.is_empty());
    assert!(problems.iter().all(|p| p["file"].is_string()), "{report}");
    let sections = json(&["--json", "sections"]);
    assert_eq!(sections[0]["file"], abs("config.d/df-austin"));
    let shown = json(&["--json", "show", "lab-1"]);
    assert_eq!(shown[0]["file"], abs("ranch.d/lab"));
}

// ----- reconcile (docs/cli.md "reconcile"): the docs' workspace under a
// temp HOME, run without --config -----

/// `~/.ssh/config` (Include `~/.ssh/config.d/*`, github),
/// `config.d/cypress` (cypressPro, cypressPro-ext, lab-1 with a location)
/// and `config.d/cypress.bak` (the same three, cypressPro differing, lab-1
/// without the location, then printer).
fn reconcile_home() -> Home {
    let home = Home::new();
    for (name, rel) in [
        ("reconcile-root", "config"),
        ("reconcile-cypress", "config.d/cypress"),
        ("reconcile-cypress-bak", "config.d/cypress.bak"),
    ] {
        let dest = home.at(".ssh").join(rel);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(fixture(name), dest).unwrap();
    }
    home
}

/// Runs `args` with `RUSTORM_ASSUME_TTY=1` and `answers` on stdin.
fn answered(home: &Home, args: &[&str], answers: &str) -> Output {
    use std::io::Write;
    let mut child = home
        .cmd()
        .env("RUSTORM_ASSUME_TTY", "1")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(answers.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

const CYPRESS_TOOK_COPY: &str =
    "cypressPro: took the copy from ~/.ssh/config.d/cypress.bak into ~/.ssh/config.d/cypress.\n";

const AUTO_LINES: &str = "cypressPro-ext: identical: keeps ~/.ssh/config.d/cypress, drops ~/.ssh/config.d/cypress.bak.\n\
lab-1: metadata only: keeps the definition with metadata in ~/.ssh/config.d/cypress, drops ~/.ssh/config.d/cypress.bak.\n";

// rcl-1: --review on a terminal asks only about the host that needs you; c takes the copy, l keeps live
#[test]
fn rcl_1_prompt_copy_and_live() {
    let home = reconcile_home();
    let out = answered(&home, &["reconcile", "--review", "--no-probe"], "c\n");
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        format!("cypressPro: your choice: keeps ~/.ssh/config.d/cypress.bak.\n{AUTO_LINES}2 resolved automatically, 1 by your choice, 0 need you.\n")
    );
    let e = err(&out);
    assert!(
        e.starts_with("cypressPro: need you: HostName differs; not probed.\n"),
        "{e}"
    );
    assert!(
        e.contains("[1] ~/.ssh/config.d/cypress:1\nHost cypressPro\n    HostName 10.10.0.2\n"),
        "{e}"
    );
    assert!(
        e.contains("[2] ~/.ssh/config.d/cypress.bak:1\nHost cypressPro\n    HostName 10.10.0.9\n"),
        "{e}"
    );
    assert!(
        e.contains("cypressPro: [l]ive / [c]opy / [k]eys / [s]kip / [q]uit? "),
        "{e}"
    );
    assert_eq!(
        e.matches("[q]uit? ").count(),
        1,
        "only the host that needs you is asked: {e}"
    );
    let cypress = ssh_text(&home, "config.d/cypress");
    assert!(
        cypress.contains("Host cypressPro\n    HostName 10.10.0.9\n"),
        "{cypress}"
    );
    assert!(
        cypress.contains("# location: Austin DC, rack 4\nHost lab-1\n"),
        "{cypress}"
    );
    assert_eq!(
        ssh_text(&home, "config.d/cypress.bak"),
        "Host printer\n    HostName 192.168.1.20\n"
    );
    // l keeps the live definition.
    let home = reconcile_home();
    let out = answered(&home, &["reconcile", "--review", "--no-probe"], "l\n");
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(text(&out).starts_with("cypressPro: your choice: keeps ~/.ssh/config.d/cypress.\n"));
    assert!(ssh_text(&home, "config.d/cypress").contains("HostName 10.10.0.2\n"));
}

// rcl-2: under --review, s skips and q stops; the skipped host stays as it is and exits 1
#[test]
fn rcl_2_prompt_skip_quit_and_end_of_input() {
    for answers in ["s\n", "q\n", "", "x\ns\n"] {
        let home = reconcile_home();
        let cypress = ssh_text(&home, "config.d/cypress");
        let out = answered(&home, &["reconcile", "--review", "--no-probe"], answers);
        assert_eq!(out.status.code(), Some(1), "{answers:?}: {}", err(&out));
        assert_eq!(
            text(&out),
            format!("{AUTO_LINES}cypressPro: need you: HostName differs; not probed.\n2 resolved automatically, 1 need you.\n"),
            "{answers:?}"
        );
        assert!(ssh_text(&home, "config.d/cypress").starts_with(&cypress[..40]));
        assert!(ssh_text(&home, "config.d/cypress.bak")
            .contains("Host cypressPro\n    HostName 10.10.0.9\n"));
    }
}

// rcl-3: under --review, k asks once per differing key and builds the result from the picks
#[test]
fn rcl_3_prompt_keys_per_key() {
    let home = reconcile_home();
    let out = answered(&home, &["resolve", "--review", "--no-probe"], "k\nc\n");
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        format!("cypressPro: your choice: HostName from ~/.ssh/config.d/cypress.bak, the rest from ~/.ssh/config.d/cypress.\n{AUTO_LINES}2 resolved automatically, 1 by your choice, 0 need you.\n")
    );
    let e = err(&out);
    assert!(
        e.contains("  HostName: 10.10.0.2 (live) / 10.10.0.9 (copy)  [l]ive / [c]opy? "),
        "{e}"
    );
    let cypress = ssh_text(&home, "config.d/cypress");
    assert!(cypress.contains("HostName 10.10.0.9"), "{cypress}");
    // Every key kept live is a plain keep.
    let home = reconcile_home();
    let out = answered(&home, &["reconcile", "--review", "--no-probe"], "k\nl\n");
    assert_eq!(out.status.code(), Some(0));
    assert!(
        text(&out).starts_with("cypressPro: your choice: keeps ~/.ssh/config.d/cypress.\n"),
        "{}",
        text(&out)
    );
}

// rcl-4: --review with FILE asks [a]dd / [s]kip / [q]uit for an orphan and a adds it to the root
#[test]
fn rcl_4_prompt_adds_an_orphan() {
    let home = reconcile_home();
    let out = answered(
        &home,
        &["reconcile", "cypress.bak", "--review", "--no-probe"],
        "l\na\n",
    );
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        format!("cypressPro: your choice: keeps ~/.ssh/config.d/cypress.\n{AUTO_LINES}\
printer added to ~/.ssh/config from ~/.ssh/config.d/cypress.bak.\n2 resolved automatically, 1 by your choice, 0 need you.\n")
    );
    assert!(err(&out).contains("printer: [a]dd / [s]kip / [q]uit? "));
    assert!(ssh_text(&home, "config").contains("Host printer\n    HostName 192.168.1.20\n"));
    assert!(!ssh_text(&home, "config.d/cypress.bak").contains("printer"));
}

// rcl-5: --take-copy and --keep-live decide named hosts; host flags repeat; a decision prints even off a terminal
#[test]
fn rcl_5_take_copy_and_keep_live() {
    let home = reconcile_home();
    let out = home.run(&[
        "reconcile",
        "--take-copy",
        "cypressPro",
        "--keep-live",
        "lab-1",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        format!("{CYPRESS_TOOK_COPY}lab-1: kept ~/.ssh/config.d/cypress.\nno conflicts remain.\n")
    );
    assert!(home.at(".ssh/config.d/.cypress~").exists());
    assert!(!home.at(".ssh/config.d/.cypress.bak~").exists());
    let home = reconcile_home();
    let out = home.run(&[
        "reconcile",
        "--take-copy",
        "cypressPro",
        "--take-copy",
        "lab-1",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(text(&out).contains("lab-1: took the copy"));
    let cypress = ssh_text(&home, "config.d/cypress");
    assert!(!cypress.contains("# location:"), "{cypress}");
    // -q keeps the messages back, the exit status still counts.
    let home = reconcile_home();
    let out = home.run(&["-q", "reconcile", "--keep-live", "lab-1"]);
    assert_eq!((out.status.code(), text(&out)), (Some(1), String::new()));
}

// rcl-6: --all-live and --all-copy decide every conflict not named otherwise
#[test]
fn rcl_6_all_live_and_all_copy() {
    let home = reconcile_home();
    let before = snapshot(&home);
    let out = home.run(&["reconcile", "--all-live"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "cypressPro: kept ~/.ssh/config.d/cypress.\nlab-1: kept ~/.ssh/config.d/cypress.\nno conflicts remain.\n"
    );
    assert!(changed(&before, &snapshot(&home)).is_empty());
    let out = home.run(&["reconcile", "--all-copy", "--keep-live", "lab-1"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        format!("{CYPRESS_TOOK_COPY}lab-1: kept ~/.ssh/config.d/cypress.\nno conflicts remain.\n")
    );
}

// rcl-7: --drop-identical removes only identical copies, leading comments included; the live file is untouched
#[test]
fn rcl_7_drop_identical() {
    let home = reconcile_home();
    let cypress = ssh_text(&home, "config.d/cypress");
    let out = home.run(&["reconcile", "--drop-identical"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    assert_eq!(
        text(&out),
        "1 identical copy dropped from ~/.ssh/config.d/cypress.bak.\n2 conflicts remain.\n"
    );
    assert_eq!(ssh_text(&home, "config.d/cypress"), cypress);
    let bak = ssh_text(&home, "config.d/cypress.bak");
    assert!(
        !bak.contains("cypressPro-ext") && !bak.contains("# old box"),
        "{bak}"
    );
    assert!(
        bak.contains("Host cypressPro\n") && bak.contains("Host printer\n"),
        "{bak}"
    );
}

// rcl-8: --add moves an orphan into the root, or into the --file target
#[test]
fn rcl_8_add_into_root_or_file() {
    let home = reconcile_home();
    let out = home.run(&[
        "reconcile",
        "cypress.bak",
        "--add",
        "printer",
        "--file",
        "cypress",
    ]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    assert_eq!(
        text(&out),
        "printer added to ~/.ssh/config.d/cypress from ~/.ssh/config.d/cypress.bak.\n2 conflicts remain.\n"
    );
    assert!(ssh_text(&home, "config.d/cypress").contains("Host printer\n"));
    assert!(!ssh_text(&home, "config").contains("printer"));
    // --keep-live on an orphan leaves it out.
    let home = reconcile_home();
    let out = home.run(&["reconcile", "cypress.bak", "--keep-live", "printer"]);
    assert_eq!(
        text(&out),
        "printer: left out; it stays in ~/.ssh/config.d/cypress.bak.\n2 conflicts remain.\n"
    );
}

// rcl-9: --list --json prints the report object and applies nothing
#[test]
fn rcl_9_json_shape() {
    let home = reconcile_home();
    let before = snapshot(&home);
    let out = home.run(&["--json", "reconcile", "cypress.bak", "--list"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (&v["conflicts"], &v["identical"], &v["orphans"], &v["files"]),
        (&2.into(), &1.into(), &1.into(), &2.into())
    );
    let items = v["items"].as_array().unwrap();
    let keys: Vec<&str> = items[0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut want = [
        "name",
        "names",
        "kind",
        "live",
        "copy",
        "live_is_backup",
        "note",
        "keys",
        "diff",
    ];
    want.sort_unstable();
    let mut got = keys.clone();
    got.sort_unstable();
    assert_eq!(got, want);
    let ssh = home.at(".ssh");
    let first = &items[0];
    assert_eq!(first["name"], "cypressPro");
    assert_eq!(first["kind"], "conflict");
    assert_eq!(
        first["live"]["file"],
        ssh.join("config.d").join("cypress").display().to_string()
    );
    assert_eq!(first["live"]["line"], 1);
    assert!(first["live"]["section"].is_null());
    assert!(first["copy"]["text"]
        .as_str()
        .unwrap()
        .starts_with("Host cypressPro\n"));
    assert_eq!(first["keys"][0]["key"], "HostName");
    assert_eq!(first["keys"][0]["live"][0], "10.10.0.2");
    assert_eq!(first["keys"][0]["copy"][0], "10.10.0.9");
    assert!(first["diff"]
        .as_str()
        .unwrap()
        .starts_with("--- ~/.ssh/config.d/cypress (live)\n"));
    let kinds: Vec<&str> = items.iter().map(|i| i["kind"].as_str().unwrap()).collect();
    assert_eq!(kinds, ["conflict", "identical", "conflict", "orphan"]);
    assert!(items[3]["live"].is_null());
    assert!(changed(&before, &snapshot(&home)).is_empty());
}

// rcl-10: usage errors exit 2 and write nothing
#[test]
fn rcl_10_usage_errors_exit_2() {
    let home = reconcile_home();
    let before = snapshot(&home);
    for (args, message) in [
        (
            &["reconcile", "--retire"][..],
            "error: --retire needs FILE.\n",
        ),
        (
            &["--json", "reconcile", "--take-copy", "cypressPro"],
            "error: --json prints the report only; drop it to decide.\n",
        ),
        (
            &["reconcile", "--list", "--all-live"],
            "error: --list prints the report only; drop it to decide.\n",
        ),
        (
            &["reconcile", "--all-live", "--all-copy"],
            "error: --all-live and --all-copy conflict.\n",
        ),
        (
            &["reconcile", "--take-copy", "nas"],
            "error: nas is not defined in two workspace files.\n",
        ),
        (
            &[
                "reconcile",
                "--take-copy",
                "cypressPro",
                "--keep-live",
                "cypressPro",
            ],
            "error: cypressPro is decided twice.\n",
        ),
        (
            &["reconcile", "cypress.bak", "--take-copy", "printer"],
            "error: printer is an orphan; add it or leave it out.\n",
        ),
        (
            &["reconcile", "--add", "lab-1"],
            "error: lab-1 is not an orphan; only a host no other file defines is added.\n",
        ),
        (
            &["reconcile", "--take-copy", "cypressPro", "--section", "x"],
            "error: --section does not apply to reconcile.\n",
        ),
        (&["reconcile", "--bogus"], ""),
    ] {
        let out = home.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", err(&out));
        if !message.is_empty() {
            assert_eq!(err(&out), message, "{args:?}");
        }
    }
    assert!(changed(&before, &snapshot(&home)).is_empty());
}

// rcl-11: --list and listing off a terminal exit 1 while conflicts remain, 0 once none are left
#[test]
fn rcl_11_listing_exit_status() {
    let home = reconcile_home();
    let listed = home.run(&["reconcile", "--list"]);
    assert_eq!(listed.status.code(), Some(1));
    assert!(text(&listed).starts_with("2 conflicts, 1 identical, 0 orphans across 2 files\n--- "));
    // Without a decision, reconcile prints the automatic plan and writes
    // nothing.
    let before = snapshot(&home);
    let plan = home.run(&["reconcile", "--no-probe"]);
    assert_eq!(plan.status.code(), Some(1));
    assert!(
        text(&plan).ends_with("2 resolved automatically, 1 need you.\n"),
        "{}",
        text(&plan)
    );
    assert!(changed(&before, &snapshot(&home)).is_empty());
    let out = home.run(&["reconcile", "--take-copy", "cypressPro"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(text(&out).ends_with("1 conflict remains.\n"));
    let out = home.run(&["reconcile", "--take-copy", "lab-1"]);
    assert_eq!(out.status.code(), Some(0));
    let out = home.run(&["reconcile", "--list"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        text(&out),
        "0 conflicts, 3 identical, 0 orphans across 2 files\n"
    );
}

// rcl-12: --retire is refused while a host is undecided, then moves the file to ~/.ssh/retired/ and the workspace drops it
#[test]
fn rcl_12_retire_refused_then_allowed() {
    let home = reconcile_home();
    let before = snapshot(&home);
    let out = home.run(&["reconcile", "cypress.bak", "--retire"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        err(&out),
        "error: ~/.ssh/config.d/cypress.bak not retired; undecided: cypressPro (conflict), lab-1 (conflict), printer (orphan).\n"
    );
    assert!(changed(&before, &snapshot(&home)).is_empty());
    let out = home.run(&["reconcile", "config", "--retire"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        err(&out).contains("is the root config and never retires."),
        "{}",
        err(&out)
    );
    let out = home.run(&[
        "reconcile",
        "cypress.bak",
        "--all-live",
        "--keep-live",
        "printer",
        "--retire",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "cypressPro: kept ~/.ssh/config.d/cypress.\nlab-1: kept ~/.ssh/config.d/cypress.\n\
printer: left out; it stays in ~/.ssh/config.d/cypress.bak.\nno conflicts remain.\n\
~/.ssh/config.d/cypress.bak retired to ~/.ssh/retired/cypress.bak.\n"
    );
    let retired = home.at(".ssh/retired");
    assert!(retired.join("cypress.bak").is_file());
    assert!(!home.at(".ssh/config.d/cypress.bak").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&retired).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
    let includes = text(&home.run(&["includes"]));
    assert!(!includes.contains("cypress.bak"), "{includes}");
    let out = home.run(&["check"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out));
    // A second copy under the same name gets .1.
    std::fs::copy(
        fixture("reconcile-cypress"),
        home.at(".ssh/config.d/cypress.bak"),
    )
    .unwrap();
    let out = home.run(&["reconcile", "cypress.bak", "--retire"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "~/.ssh/config.d/cypress.bak retired to ~/.ssh/retired/cypress.bak.1.\n"
    );
    assert!(retired.join("cypress.bak.1").is_file());
}

// rcl-13: a terminal with --retire asks first, then retires what the answers resolved
#[test]
fn rcl_13_prompt_then_retire() {
    let home = reconcile_home();
    let out = answered(
        &home,
        &["reconcile", "cypress.bak", "--retire"],
        "c\nl\na\n",
    );
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(
        text(&out).ends_with("no conflicts remain.\n~/.ssh/config.d/cypress.bak retired to ~/.ssh/retired/cypress.bak.\n"),
        "{}",
        text(&out)
    );
    assert!(ssh_text(&home, "config").contains("Host printer\n"));
    assert!(home.at(".ssh/retired/cypress.bak").is_file());
}

// ----- cleanup (docs/cli.md "cleanup") and combine --keep/--replace/--retire:
// the docs' cleanup workspace under a temp HOME, run without --config -----

/// `~/.ssh/config` (nas twice, web and web-prod on one target, `Host *`),
/// `config.d/vps` (vps as admin) and `config.d/vps.bak` (vps as travis).
fn cleanup_home() -> Home {
    let home = Home::new();
    for (name, rel) in [
        ("cleanup-root", "config"),
        ("cleanup-vps", "config.d/vps"),
        ("cleanup-vps-bak", "config.d/vps.bak"),
    ] {
        let dest = home.at(".ssh").join(rel);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(fixture(name), dest).unwrap();
    }
    home
}

// cln-25 (CLI): findings remain → 1, nothing left → 0, usage errors → 2
#[test]
fn cln_25_cleanup_exit_codes() {
    let home = cleanup_home();
    let before = snapshot(&home);
    assert_eq!(home.run(&["cleanup", "--no-probe"]).status.code(), Some(1));
    assert_eq!(home.run(&["dedupe", "--no-probe"]).status.code(), Some(1));
    for (args, msg) in [
        (
            &["cleanup", "--no-probe", "--auth"][..],
            "error: --no-probe and --auth conflict.\n",
        ),
        (
            &["--json", "cleanup", "--apply"][..],
            "error: --json prints the report only; drop it to apply or fold.\n",
        ),
        (
            &["cleanup", "--timeout", "0"][..],
            "error: --timeout must be at least 1.\n",
        ),
        (
            &["cleanup", "--fold", "nas"][..],
            "error: nas is in no same-target finding.\n",
        ),
    ] {
        let out = home.run(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {}", err(&out));
        assert_eq!(err(&out), msg, "{args:?}");
    }
    let out = home.run(&["cleanup", "-f", "vps", "--no-probe"]);
    assert_eq!(out.status.code(), Some(2), "{}", err(&out));
    assert!(changed(&before, &snapshot(&home)).is_empty());
    let clean = Home::new();
    clean.file(".ssh/config", "Host a\n    HostName a.example.com\n");
    let out = clean.run(&["cleanup"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(text(&out), "no duplicates in 1 host.\n");
}

// cleanup on a terminal: [a]pply on the dead block, [f]old on the
// same-target pair; the unprobed conflict asks nothing and remains
#[test]
fn cleanup_prompt_applies_and_folds() {
    let home = cleanup_home();
    let out = answered(&home, &["cleanup", "--no-probe"], "a\nf\n");
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    let t = text(&out);
    assert!(t.starts_with("same name: vps\n"), "{t}");
    assert!(
        t.ends_with("3 findings in 6 hosts.\nnas: dropped the dead block at ~/.ssh/config:15.\nweb-prod folded into web in ~/.ssh/config.\n1 finding remains.\n"),
        "{t}"
    );
    let e = err(&out);
    assert!(
        e.contains("nas: drop the dead block at ~/.ssh/config:15. [a]pply / [s]kip / [q]uit? "),
        "{e}"
    );
    assert!(
        e.contains("web, web-prod: fold web-prod into web with --fold web-prod. [f]old / [s]kip / [q]uit? "),
        "{e}"
    );
    assert_eq!(
        ssh_text(&home, "config"),
        "Include ~/.ssh/config.d/*\n\nHost nas\n    HostName 192.168.1.10\n    User travis\n\nHost web web-prod\n    HostName web.example.com\n    User deploy\n\nHost *\n    ServerAliveInterval 30\n"
    );
    assert!(home.at(".ssh/config~").exists());
}

// cleanup on a terminal: s skips, q and end of input stop; nothing written
#[test]
fn cleanup_prompt_skip_and_quit_write_nothing() {
    let home = cleanup_home();
    let before = snapshot(&home);
    for answers in ["s\ns\n", "q\n", ""] {
        let out = answered(&home, &["cleanup", "--no-probe"], answers);
        assert_eq!(out.status.code(), Some(1), "{answers:?}: {}", err(&out));
        assert!(text(&out).ends_with("3 findings remain.\n"), "{answers:?}");
    }
    assert!(changed(&before, &snapshot(&home)).is_empty());
}

// cleanup FILE...: only the copies, dead blocks and same-target names there
#[test]
fn cleanup_scopes_to_named_files() {
    let home = cleanup_home();
    let out = home.run(&["cleanup", "vps.bak", "--no-probe"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    let t = text(&out);
    assert!(t.starts_with("same name: vps\n"), "{t}");
    assert!(t.ends_with("\n1 finding in 6 hosts.\n"), "{t}");
}

// cleanup --json: one object; every finding carries kind, names, files
// and one status per definition
#[test]
fn cleanup_json_shape() {
    let home = cleanup_home();
    let out = home.run(&["--json", "cleanup", "--no-probe"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["hosts"], 6);
    let kinds: Vec<&str> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["same_name", "dead", "same_target"]);
    let live = &v["findings"][0]["definitions"][0];
    assert_eq!(
        live["file"],
        home.at(".ssh/config.d/vps").display().to_string()
    );
    assert_eq!(live["status"], serde_json::Value::Null);
    assert_eq!(v["findings"][2]["recommendation"]["action"], "fold");
}

// combine --keep/--replace on the command line, decided twice, and
// --json --retire carrying the retired list
#[test]
fn combine_per_host_flags_and_json_retire() {
    let home = Home::new();
    let a = home.file("a", "Host x\n    HostName x1\n\nHost y\n    HostName y1\n");
    let b = home.file("b", "Host x\n    HostName x2\n\nHost y\n    HostName y2\n");
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    let out = home.run(&["combine", a, b, "--keep", "x", "--replace", "y", "--stdout"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert_eq!(
        text(&out),
        "Host x\n    HostName x1\n\nHost y\n    HostName y2\n"
    );
    let out = home.run(&["combine", a, b, "--keep", "x", "--replace", "x"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(err(&out), "error: x is decided twice.\n");
    let root = home.file(".ssh/config", "Include config.d/*\n");
    std::fs::create_dir_all(home.at(".ssh/config.d")).unwrap();
    let inc = home.file(".ssh/config.d/extra", "Host e\n    HostName e\n");
    let out = home.run(&[
        "--json",
        "combine",
        root.to_str().unwrap(),
        inc.to_str().unwrap(),
        "--retire",
    ]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let v: serde_json::Value = serde_json::from_str(&text(&out)).unwrap();
    assert_eq!(v["retired"][0]["from"], inc.display().to_string());
    assert_eq!(
        v["retired"][0]["to"],
        home.at(".ssh/retired/extra").display().to_string()
    );
    assert!(!inc.exists());
}

// completion knows cleanup, its alias and its flags
#[test]
fn completion_lists_cleanup() {
    let home = Home::new();
    let bash = text(&home.run(&["completion", "bash"]));
    assert!(bash.contains("cleanup") && bash.contains("dedupe"));
    assert!(bash.contains("--no-probe") && bash.contains("--fold"));
    assert!(bash.contains("--fold|--keep|--replace|--take-copy|--keep-live)"));
    let zsh = text(&home.run(&["completion", "zsh"]));
    assert!(
        zsh.contains("--fold=[") && zsh.contains(":HOST:_rustorm_hosts'"),
        "zsh host flags"
    );
}

// ----- automatic resolution (docs/cli.md D39–D41): reconcile, cleanup and
// combine decide every duplicate set they can and leave only the rest -----

/// An ssh for the probes: it logs each call to `~/ssh.log`, refuses a login
/// whose temp config says `User admin`, sleeps 30 s when `~/slow` exists,
/// and never connects anywhere.
#[cfg(unix)]
const AUTO_SSH: (&str, &str) = ("bin/ssh", "#!/bin/sh\necho \"$@\" >> \"$HOME/ssh.log\"\nif [ -e \"$HOME/slow\" ]; then sleep 30; fi\nif grep -q 'User admin' \"$2\"; then echo \"$7: Permission denied (publickey).\" >&2; exit 255; fi\nexit 0\n");
#[cfg(windows)]
const AUTO_SSH: (&str, &str) = ("bin/ssh.cmd", "@echo off\r\n:log\r\n2>nul (>>\"%HOME%\\ssh.log\" echo %~1 %~2 %~3 %~4 %~5 %~6 %~7 %~8) || goto log\r\nif exist \"%HOME%\\slow\" ping -n 30 127.0.0.1 >nul\r\nfindstr /C:\"User admin\" \"%~2\" >nul || exit 0\r\n>&2 echo %~7: Permission denied (publickey).\r\nexit 255\r\n");

/// `~/.ssh/config` including `config.d/*`: `alma` in `a` without metadata
/// and in `b` with `# privateKeyLocation: keepassxc` (identical directives),
/// `web` identical in `a` and `a.bak`, `vps` with `User admin` in `a` and
/// `User travis` in `b`.
fn auto_home() -> (Home, PathBuf) {
    let home = Home::new();
    let ssh = home.at(".ssh");
    std::fs::create_dir_all(ssh.join("config.d")).unwrap();
    std::fs::write(
        ssh.join("config"),
        "Include ~/.ssh/config.d/*\n\nHost *\n    ServerAliveInterval 30\n",
    )
    .unwrap();
    let alma = "Host alma\n    HostName 10.0.0.7\n    User travis\n    ProxyJump jump\n";
    std::fs::write(
        ssh.join("config.d").join("a"),
        format!("Host jump\n    HostName 10.0.0.1\n\n{alma}\nHost vps\n    HostName vps.example.com\n    User admin\n"),
    )
    .unwrap();
    std::fs::write(
        ssh.join("config.d").join("a.bak.20260628"),
        "Host web\n    HostName web.example.com\n",
    )
    .unwrap();
    std::fs::write(
        ssh.join("config.d").join("b"),
        format!("# privateKeyLocation: keepassxc\n{alma}\nHost vps\n    HostName vps.example.com\n    User travis\n\nHost web\n    hostname  web.example.com\n"),
    )
    .unwrap();
    let stub = home.at(AUTO_SSH.0);
    std::fs::create_dir_all(stub.parent().unwrap()).unwrap();
    std::fs::write(&stub, AUTO_SSH.1).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    (home, stub)
}

fn auto_run(home: &Home, stub: &Path, args: &[&str]) -> Output {
    home.cmd()
        .env("RUSTORM_SSH", stub)
        .args(args)
        .output()
        .expect("run rustorm")
}

/// Every file under `~/.ssh` with its bytes and modification time.
fn ssh_state(home: &Home) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![home.at(".ssh")];
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let m = std::fs::metadata(&p).unwrap().modified().unwrap();
                out.push((p.clone(), std::fs::read(&p).unwrap(), m));
            }
        }
    }
    out.sort();
    out
}

// TESTMASTER: id=auto-9 tier=? parallel=no
#[test]
fn auto_9_no_probe_makes_no_connection_and_leaves_contradictions_for_you() {
    let (home, stub) = auto_home();
    let out = auto_run(&home, &stub, &["reconcile", "--no-probe"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    assert_eq!(
        text(&out),
        "alma: metadata only: keeps the definition with metadata in ~/.ssh/config.d/b, drops ~/.ssh/config.d/a.\n\
vps: need you: User differs; not probed.\n\
web: identical: keeps ~/.ssh/config.d/b, drops ~/.ssh/config.d/a.bak.20260628.\n\
2 resolved automatically, 1 need you.\n"
    );
    assert!(!home.at("ssh.log").exists(), "--no-probe ran ssh");
    for args in [
        &["cleanup", "--no-probe"][..],
        &["combine", "--no-probe", "--stdout", "x", "y"],
    ] {
        let _ = auto_run(&home, &stub, args);
    }
    assert!(!home.at("ssh.log").exists(), "--no-probe ran ssh");
}

// TESTMASTER: id=auto-10 tier=? parallel=no
#[test]
fn auto_10_interrupt_mid_probe_writes_nothing() {
    let (home, stub) = auto_home();
    std::fs::write(home.at("slow"), "").unwrap();
    let before = ssh_state(&home);
    let mut child = home
        .cmd()
        .env("RUSTORM_SSH", &stub)
        .args(["reconcile", "--apply"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    // Wait until a probe is running, then interrupt.
    let log = home.at("ssh.log");
    let start = std::time::Instant::now();
    while !log.exists() && start.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert!(log.exists(), "no probe started");
    #[cfg(unix)]
    {
        let kill = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status()
            .unwrap();
        assert!(kill.success());
    }
    // Windows has no signal to send one process; end it outright.
    #[cfg(windows)]
    child.kill().unwrap();
    let status = child.wait().unwrap();
    assert!(!status.success());
    assert_eq!(
        ssh_state(&home),
        before,
        "an interrupted probe wrote something"
    );
}

// TESTMASTER: id=auto-11 tier=? parallel=no
#[test]
fn auto_11_plan_changes_nothing_and_apply_writes_everything_after_backups() {
    let (home, stub) = auto_home();
    let before = ssh_state(&home);
    let out = auto_run(&home, &stub, &["reconcile"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    let plan = text(&out);
    assert!(
        plan.contains("vps: only this one logs in: keeps ~/.ssh/config.d/b (~/.ssh/config.d/a: auth failure).\n"),
        "{plan}"
    );
    assert!(
        plan.ends_with("3 resolved automatically, 0 need you.\n"),
        "{plan}"
    );
    assert_eq!(ssh_state(&home), before, "the plan wrote something");
    let out = auto_run(&home, &stub, &["cleanup"]);
    assert!(
        text(&out).contains("resolved automatically"),
        "{}",
        text(&out)
    );
    assert_eq!(
        ssh_state(&home),
        before,
        "cleanup without --apply wrote something"
    );

    let out = auto_run(&home, &stub, &["reconcile", "--apply"]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let t = text(&out);
    assert!(
        t.ends_with("3 resolved automatically, 0 need you.\n"),
        "{t}"
    );
    let ssh = home.at(".ssh");
    let a = std::fs::read_to_string(ssh.join("config.d").join("a")).unwrap();
    assert!(
        a.contains("# privateKeyLocation: keepassxc\nHost alma\n") && a.contains("User travis\n"),
        "{a}"
    );
    assert!(!a.contains("User admin"), "{a}");
    assert_eq!(
        std::fs::read_to_string(ssh.join("config.d").join("b")).unwrap(),
        "Host web\n    hostname  web.example.com\n"
    );
    // Each changed file was backed up first.
    let backups = [".a~", ".b~"];
    for b in backups {
        assert!(ssh.join("config.d").join(b).is_file(), "no backup {b}");
    }
    // Nothing is left: the listing shows no pair.
    let out = auto_run(&home, &stub, &["reconcile", "--list"]);
    assert_eq!(
        text(&out),
        "0 conflicts, 0 identical, 0 orphans across 0 files\n"
    );
    // --json carries each rule and reason.
    let (home, stub) = auto_home();
    let out = auto_run(&home, &stub, &["--json", "reconcile", "--no-probe"]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        (v["resolved"].as_u64(), v["need_you"].as_u64()),
        (Some(2), Some(1))
    );
    let rules: Vec<&str> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["rule"].as_str().unwrap())
        .collect();
    assert_eq!(rules, ["metadata_only", "not_probed", "identical"]);
    assert!(v["items"][0]["reason"]
        .as_str()
        .unwrap()
        .starts_with("metadata only"));
    assert_eq!(v["items"][1]["outcome"], "need_you");
}

// TESTMASTER: id=auto-12 tier=? parallel=no
#[test]
fn auto_12_combine_resolves_conflicts_instead_of_refusing() {
    let home = Home::new();
    let base = home.at(".ssh/config");
    let second = home.at(".ssh/legacy");
    std::fs::copy(fixture("combine-base"), &base).unwrap();
    std::fs::copy(fixture("combine-legacy"), &second).unwrap();
    let (_stub_home, stub) = auto_home();
    let (b, s) = (base.to_str().unwrap(), second.to_str().unwrap());
    let out = auto_run(&home, &stub, &["combine", b, s]);
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let t = text(&out);
    assert!(
        t.contains(
            "vps: only this one logs in: keeps ~/.ssh/config (~/.ssh/legacy: auth failure).\n"
        ),
        "{t}"
    );
    assert!(
        t.contains("nas: rustorm-maintained: 2 log in; keeps ~/.ssh/config"),
        "{t}"
    );
    assert!(
        t.ends_with("2 conflicts (2 resolved automatically, 0 need you).\n"),
        "{t}"
    );
    let merged = std::fs::read_to_string(&base).unwrap();
    assert!(merged.contains("Host printer\n"), "{merged}");
    assert!(base.with_file_name("config~").is_file());
    // Without probing the contradictions need you and nothing is written.
    std::fs::copy(fixture("combine-base"), &base).unwrap();
    let before = std::fs::read_to_string(&base).unwrap();
    let out = auto_run(&home, &stub, &["combine", b, s, "--no-probe"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        err(&out),
        "error: 2 conflicts need you; nothing written. Name them with --keep or --replace.\n  \
nas: need you: HostName differs; not probed\n  vps: need you: HostName and User differ; not probed\n"
    );
    assert_eq!(std::fs::read_to_string(&base).unwrap(), before);
    // A host you name wins and is not probed.
    let out = auto_run(
        &home,
        &stub,
        &[
            "combine",
            b,
            s,
            "--no-probe",
            "--keep",
            "vps",
            "--replace",
            "nas",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    assert!(std::fs::read_to_string(&base)
        .unwrap()
        .contains("nas.local"));
}

// TESTMASTER: id=auto-17 tier=? parallel=no
#[test]
fn auto_17_apply_retires_a_backup_named_copy_once_resolved() {
    let (home, stub) = auto_home();
    let out = auto_run(&home, &stub, &["reconcile", "--apply", "--no-probe"]);
    assert_eq!(out.status.code(), Some(1), "{}", err(&out));
    let t = text(&out);
    assert!(
        t.contains("~/.ssh/config.d/a.bak.20260628 retired to ~/.ssh/retired/a.bak.20260628.\n"),
        "{t}"
    );
    assert!(
        t.ends_with(
            "vps: need you: User differs; not probed.\n2 resolved automatically, 1 need you.\n"
        ),
        "{t}"
    );
    let ssh = home.at(".ssh");
    assert!(!ssh.join("config.d").join("a.bak.20260628").exists());
    assert_eq!(
        std::fs::read_to_string(ssh.join("retired").join("a.bak.20260628")).unwrap(),
        "Host web\n    HostName web.example.com\n",
        "the retired file is moved, never deleted"
    );
    // A second listing shows only what needs you.
    let out = auto_run(&home, &stub, &["reconcile", "--list"]);
    assert!(
        text(&out).starts_with("1 conflict, 0 identical, 0 orphans across 2 files\n"),
        "{}",
        text(&out)
    );
}

// ----- rpc (docs/cli.md D38, "rpc"): JSON lines on stdin and stdout -----

/// Runs `rustorm rpc` in `home` with `lines` on stdin; returns each output
/// line as JSON and the exit status.
fn rpc_session(home: &Home, ssh: Option<&Path>, lines: &[&str]) -> (Vec<serde_json::Value>, i32) {
    use std::io::Write;
    let mut cmd = home.cmd();
    if let Some(ssh) = ssh {
        cmd.env("RUSTORM_SSH", ssh);
    }
    let mut child = cmd
        .arg("rpc")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        let mut input = child.stdin.take().unwrap();
        for l in lines {
            writeln!(input, "{l}").unwrap();
        }
    }
    let out = child.wait_with_output().unwrap();
    let values = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
        .collect();
    (values, out.status.code().unwrap())
}

const HELLO: &str = r#"{"id":0,"method":"hello","params":{"protocol":1}}"#;

/// Two homes holding the same files: one for rpc, one for the commands.
fn twin_homes(files: &[(&str, &str)]) -> (Home, Home) {
    let mk = || {
        let h = Home::new();
        for (rel, text) in files {
            let p = h.at(".ssh").join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        h
    };
    (mk(), mk())
}

// TESTMASTER: id=tft-1 tier=? parallel=no
#[test]
fn rpc_tft_1_every_core_operation_answers_one_line_and_writes_the_cli_bytes() {
    let base = std::fs::read_to_string(fixture("sections")).unwrap();
    let (r, c) = twin_homes(&[("config", &base)]);
    let lines = [
        HELLO,
        r#"{"id":1,"method":"rows"}"#,
        r#"{"id":2,"method":"set","params":{"name":"vps","pairs":["User","deploy2","Port","2200"]}}"#,
        r#"{"id":3,"method":"unset","params":{"name":"vps","keys":["Port"]}}"#,
        r#"{"id":4,"method":"add","params":{"name":"newbox","uri":"admin@10.0.0.9:2201","options":["ForwardAgent=yes"]}}"#,
        r#"{"id":5,"method":"edit","params":{"name":"newbox","uri":"root@10.0.0.10"}}"#,
        r#"{"id":6,"method":"clone","params":{"name":"newbox","new_name":"newbox2"}}"#,
        r#"{"id":7,"method":"alias","params":{"name":"newbox2","aliases":["nb2"]}}"#,
        r#"{"id":8,"method":"unalias","params":{"aliases":["nb2"]}}"#,
        r#"{"id":9,"method":"add_section","params":{"name":"lab"}}"#,
        r#"{"id":10,"method":"move","params":{"name":"newbox2","section":"lab"}}"#,
        r#"{"id":11,"method":"rename_section","params":{"old":"lab","new":"bench"}}"#,
        r#"{"id":12,"method":"set","params":{"name":"newbox","pairs":["note","staging box"],"tags":["prod"]}}"#,
        r#"{"id":13,"method":"apply_settings","params":{"name":"newbox","changes":[{"key":"user","values":["ops"]}]}}"#,
        r#"{"id":14,"method":"delete","params":{"names":["newbox2"]}}"#,
        r#"{"id":15,"method":"sections"}"#,
        r#"{"id":16,"method":"show","params":{"names":["newbox"]}}"#,
        r#"{"id":17,"method":"settings","params":{"name":"newbox"}}"#,
        r#"{"id":18,"method":"check"}"#,
        r#"{"id":19,"method":"files"}"#,
        r#"{"id":20,"method":"dump"}"#,
    ];
    let (out, code) = rpc_session(&r, None, &lines);
    assert_eq!(code, 0);
    assert_eq!(out.len(), lines.len(), "one line per request: {out:?}");
    for (i, v) in out.iter().enumerate() {
        assert_eq!(v["id"], i, "{v}");
        assert!(v.get("result").is_some(), "{v}");
    }
    for args in [
        &["set", "vps", "User", "deploy2", "Port", "2200"][..],
        &["unset", "vps", "Port"],
        &[
            "add",
            "newbox",
            "admin@10.0.0.9:2201",
            "-o",
            "ForwardAgent=yes",
        ],
        &["edit", "newbox", "root@10.0.0.10"],
        &["clone", "newbox", "newbox2"],
        &["alias", "newbox2", "nb2"],
        &["unalias", "nb2"],
        &["add-section", "lab"],
        &["move", "newbox2", "--section", "lab"],
        &["rename-section", "lab", "bench"],
        &["set", "newbox", "note", "staging box", "--tag", "prod"],
        &["set", "newbox", "User", "ops"],
        &["delete", "newbox2"],
    ] {
        let o = c.run(args);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", err(&o));
    }
    assert_eq!(
        snapshot(&r),
        snapshot(&c),
        "rpc and the CLI wrote different bytes"
    );
    // Reads equal the core API's.
    let ws = rustorm_core::Workspace::load_with_home(r.at(".ssh/config"), Some(r.path())).unwrap();
    let names: Vec<String> = ws
        .list(&rustorm_core::Env {
            user: Some("travis".into()),
            home: None,
        })
        .into_iter()
        .map(|w| w.row.name)
        .collect();
    let rows = out[1]["result"].as_array().unwrap();
    assert_eq!(
        rows.len() + 1,
        names.len(),
        "rows ran before add, so one fewer"
    );
    assert_eq!(
        out[15]["result"],
        serde_json::to_value(ws.sections()).unwrap()
    );
    assert_eq!(out[20]["result"]["text"], ws.root().config.render());
    assert!(out[17]["result"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["key"] == "User" && r["value"] == "ops"));
    let list = text(&c.run(&["--json", "show", "newbox"]));
    assert!(list.contains("\"name\":\"newbox\""), "{list}");

    // save_text writes the editor buffer as the file, after a backup.
    let (out, _) = rpc_session(
        &r,
        None,
        &[
            HELLO,
            r#"{"id":1,"method":"save_text","params":{"file":"config","text":"Host only\n    HostName only\n"}}"#,
        ],
    );
    assert!(out[1].get("result").is_some(), "{}", out[1]);
    assert_eq!(ssh_text(&r, "config"), "Host only\n    HostName only\n");
    assert!(r.at(".ssh/config~").is_file());
}

// TESTMASTER: id=tft-1 tier=? parallel=no
#[test]
fn rpc_tft_1_reconcile_cleanup_and_combine_match_the_cli() {
    let (_stub_home, stub) = auto_home();
    let ssh_files = |h: &Home| {
        for (name, rel) in [
            ("reconcile-root", "config"),
            ("reconcile-cypress", "config.d/cypress"),
            ("reconcile-cypress-bak", "config.d/cypress.bak"),
        ] {
            let dest = h.at(".ssh").join(rel);
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::copy(fixture(name), dest).unwrap();
        }
    };
    let (r, c) = (Home::new(), Home::new());
    ssh_files(&r);
    ssh_files(&c);
    let (out, _) = rpc_session(
        &r,
        Some(&stub),
        &[
            HELLO,
            r#"{"id":1,"method":"reconcile","params":{"probe":true}}"#,
            r#"{"id":2,"method":"reconcile_apply","params":{"plan_id":1}}"#,
        ],
    );
    let plan_text = out
        .iter()
        .find(|v| v["id"] == 1 && v.get("result").is_some())
        .unwrap()["result"]["text"]
        .clone();
    let cli = auto_run(&c, &stub, &["reconcile"]);
    assert_eq!(plan_text, text(&cli));
    let o = auto_run(&c, &stub, &["reconcile", "--apply"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert!(
        out.last().unwrap().get("result").is_some(),
        "{}",
        out.last().unwrap()
    );
    assert_eq!(snapshot(&r), snapshot(&c), "reconcile --apply differs");

    // Cleanup without a probe, then apply.
    let (r, c) = (Home::new(), Home::new());
    for h in [&r, &c] {
        for (name, rel) in [
            ("cleanup-root", "config"),
            ("cleanup-vps", "config.d/vps"),
            ("cleanup-vps-bak", "config.d/vps.bak"),
        ] {
            let dest = h.at(".ssh").join(rel);
            std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
            std::fs::copy(fixture(name), dest).unwrap();
        }
    }
    let (out, _) = rpc_session(
        &r,
        Some(&stub),
        &[
            HELLO,
            r#"{"id":1,"method":"cleanup","params":{"probe":"auth"}}"#,
            r#"{"id":2,"method":"cleanup_apply","params":{"report_id":1}}"#,
        ],
    );
    let report = out
        .iter()
        .find(|v| v["id"] == 1 && v.get("result").is_some())
        .unwrap();
    assert_eq!(
        report["result"]["text"],
        text(&auto_run(&c, &stub, &["cleanup", "--auth"]))
    );
    assert!(
        out.iter().any(|v| v["id"] == 1 && v["event"] == "probe"),
        "no probe events"
    );
    let o = auto_run(&c, &stub, &["cleanup", "--auth", "--apply"]);
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert_eq!(snapshot(&r), snapshot(&c), "cleanup --apply differs");

    // Combine preview then commit.
    let (r, c) = (Home::new(), Home::new());
    for h in [&r, &c] {
        std::fs::copy(fixture("combine-base"), h.at(".ssh/config")).unwrap();
        std::fs::copy(fixture("combine-legacy"), h.at(".ssh/legacy")).unwrap();
    }
    let paths = |h: &Home| {
        (
            h.at(".ssh/config").display().to_string(),
            h.at(".ssh/legacy").display().to_string(),
        )
    };
    let preview = serde_json::json!({
        "id": 1,
        "method": "combine_preview",
        "params": {"inputs": paths(&r), "probe": true},
    })
    .to_string();
    let (out, _) = rpc_session(
        &r,
        Some(&stub),
        &[
            HELLO,
            &preview,
            r#"{"id":2,"method":"combine_commit","params":{"preview_id":1}}"#,
        ],
    );
    let commit = out.last().unwrap();
    assert!(commit.get("result").is_some(), "{commit}");
    let (b, s) = paths(&c);
    let o = auto_run(&c, &stub, &["combine", &b, &s]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(
        std::fs::read(r.at(".ssh/config")).unwrap(),
        std::fs::read(c.at(".ssh/config")).unwrap(),
        "combine differs"
    );
}

// TESTMASTER: id=tft-2 tier=? parallel=no
#[test]
fn rpc_tft_2_bad_lines_get_a_structured_error_and_the_server_keeps_serving() {
    let base = std::fs::read_to_string(fixture("set")).unwrap();
    let (r, _) = twin_homes(&[("config", &base)]);
    let before = snapshot(&r);
    let lines = [
        r#"{"id":1,"method":"rows"}"#,
        HELLO,
        "this is not json",
        r#"{"id":3}"#,
        r#"{"id":4,"method":"frobnicate"}"#,
        r#"{"id":5,"method":"set","params":{"name":"vps"}}"#,
        r#"{"id":6,"method":"set","params":{"name":7,"pairs":["User","x"]}}"#,
        r#"{"id":7,"method":"set","params":{"name":"nosuch","pairs":["User","x"]}}"#,
        r#"{"id":8,"method":"reconcile_apply","params":{"plan_id":99}}"#,
        r#"{"id":9,"method":"rows"}"#,
    ];
    let (out, code) = rpc_session(&r, None, &lines);
    assert_eq!(code, 0);
    assert_eq!(out.len(), lines.len(), "{out:?}");
    let kinds: Vec<&str> = out
        .iter()
        .map(|v| v["error"]["kind"].as_str().unwrap_or("ok"))
        .collect();
    assert_eq!(
        kinds,
        [
            "handshake",
            "ok",
            "parse",
            "parse",
            "unknown_method",
            "core",
            "params",
            "core",
            "params",
            "ok"
        ]
    );
    assert!(out[2]["id"].is_null());
    assert_eq!(out[7]["error"]["code"], 1);
    assert_eq!(out[7]["error"]["message"], "nosuch does not exist.");
    assert_eq!(out[5]["error"]["code"], 2);
    assert!(out[9]["result"].as_array().is_some());
    assert_eq!(snapshot(&r), before, "a refused request wrote something");
}

// TESTMASTER: id=tft-3 tier=? parallel=no
#[test]
fn rpc_tft_3_a_kill_mid_write_leaves_the_old_or_the_new_bytes() {
    use std::io::Write;
    // A large file makes each write take a while.
    let mut base = String::new();
    for i in 0..3000 {
        base.push_str(&format!(
            "Host h{i}\n    HostName 10.0.{}.{}\n    User u\n\n",
            i / 250,
            i % 250
        ));
    }
    let (r, _) = twin_homes(&[("config", &base)]);
    let config = r.at(".ssh/config");
    let a = base.replacen(
        "Host h0\n    HostName 10.0.0.0\n    User u\n",
        "Host h0\n    HostName 10.0.0.0\n    User a\n",
        1,
    );
    let b = base.replacen(
        "Host h0\n    HostName 10.0.0.0\n    User u\n",
        "Host h0\n    HostName 10.0.0.0\n    User b\n",
        1,
    );
    for delay in [5u64, 15, 30, 60, 90] {
        let mut child = r
            .cmd()
            .args(["--no-backup", "rpc"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{HELLO}").unwrap();
        for n in 0..400 {
            let user = if n % 2 == 0 { "a" } else { "b" };
            writeln!(
                input,
                r#"{{"id":{n},"method":"set","params":{{"name":"h0","pairs":["User","{user}"]}}}}"#
            )
            .unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(delay));
        child.kill().unwrap();
        child.wait().unwrap();
        drop(input);
        let now = std::fs::read_to_string(&config).unwrap();
        assert!(
            now == base || now == a || now == b,
            "a partial file after a kill at {delay} ms: {} bytes",
            now.len()
        );
    }
}

// TESTMASTER: id=tft-5 tier=? parallel=no
#[test]
fn rpc_tft_5_a_version_mismatch_is_one_line_and_a_nonzero_exit() {
    let (r, _) = twin_homes(&[("config", "Host a\n    HostName a\n")]);
    for hello in [
        r#"{"id":0,"method":"hello","params":{"protocol":2}}"#,
        r#"{"id":0,"method":"hello","params":{"protocol":1,"version":"0.0.0-other"}}"#,
    ] {
        let (out, code) = rpc_session(&r, None, &[hello, r#"{"id":1,"method":"rows"}"#]);
        assert_eq!(code, 2, "{out:?}");
        assert_eq!(out.len(), 1, "the server stops after the mismatch: {out:?}");
        assert_eq!(out[0]["error"]["kind"], "version");
        let msg = out[0]["error"]["message"].as_str().unwrap();
        assert!(
            !msg.contains('\n') && msg.contains("speaks rpc protocol 1"),
            "{msg}"
        );
    }
    let version = format!(
        r#"{{"id":0,"method":"hello","params":{{"protocol":1,"version":"{}"}}}}"#,
        env!("CARGO_PKG_VERSION")
    );
    let (out, code) = rpc_session(&r, None, &[&version]);
    assert_eq!(code, 0);
    assert_eq!(out[0]["result"]["protocol"], 1);
}

#[test]
fn rpc_probe_events_stream_and_cancel_stops_the_probe() {
    use std::io::{BufRead, BufReader, Write};
    let (home, stub) = auto_home();
    std::fs::write(home.at("slow"), "").unwrap();
    let before = ssh_state(&home);
    let mut child = home
        .cmd()
        .env("RUSTORM_SSH", &stub)
        .args(["rpc"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "{HELLO}").unwrap();
    writeln!(
        input,
        r#"{{"id":1,"method":"reconcile","params":{{"probe":true,"timeout":1}}}}"#
    )
    .unwrap();
    // Wait for a probe to start, then cancel.
    let log = home.at("ssh.log");
    let start = std::time::Instant::now();
    while !log.exists() && start.elapsed() < std::time::Duration::from_secs(10) {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    writeln!(
        input,
        r#"{{"id":2,"method":"cancel","params":{{"request":1}}}}"#
    )
    .unwrap();
    drop(input);
    let lines: Vec<serde_json::Value> = BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
        .collect();
    child.wait().unwrap();
    let reply = lines
        .iter()
        .find(|v| v["id"] == 1 && v.get("result").is_some())
        .unwrap();
    assert_eq!(reply["result"]["plan"]["cancelled"], true, "{reply}");
    assert!(lines
        .iter()
        .any(|v| v["id"] == 2 && v.get("result").is_some()));
    assert_eq!(ssh_state(&home), before);
}

/// edit-3: `rustorm editor NAME` resolves an alias to its primary name and
/// hands the terminal to `rustorm-tui --config <file> --edit <primary>`,
/// passing `--no-backup` through. `RUSTORM_TUI` names the TUI binary.
#[cfg(unix)]
#[test]
fn edit_3_editor_runs_the_tui_on_the_host() {
    use std::os::unix::fs::PermissionsExt;
    let home = Home::new();
    let config = home.file(
        "config",
        "Host vps box\n    HostName vps.example.com\n    User root\n",
    );
    let c = config.to_str().unwrap();
    let argv = home.at("argv");
    let stub = home.file(
        "fake-tui",
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}'\nexit 7\n",
            argv.display()
        ),
    );
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut cmd = home.cmd();
    cmd.env("RUSTORM_TUI", &stub)
        .args(["--no-backup", "-c", c, "editor", "box"]);
    let out = cmd.output().unwrap();
    // exec: the TUI's own exit status is rustorm's.
    assert_eq!(out.status.code(), Some(7), "{}", err(&out));
    assert_eq!(
        std::fs::read_to_string(&argv).unwrap(),
        format!("--config\n{c}\n--edit\nvps\n--no-backup\n")
    );
}

/// edit-4: an unknown NAME fails like `show` and never starts the TUI;
/// a missing TUI binary is exit 2 with the fix named.
#[test]
fn edit_4_editor_unknown_host_or_missing_tui() {
    let home = Home::new();
    let config = home.file("config", MOVE_FIXTURE);
    let c = config.to_str().unwrap();
    let mut cmd = home.cmd();
    cmd.env("RUSTORM_TUI", "/nonexistent/rustorm-tui")
        .args(["-c", c, "editor", "nope"]);
    let out = cmd.output().unwrap();
    assert_eq!(
        (out.status.code(), err(&out)),
        (Some(1), "error: nope does not exist.\n".into())
    );
    let mut cmd = home.cmd();
    cmd.env("RUSTORM_TUI", "/nonexistent/rustorm-tui")
        .args(["-c", c, "editor", "vps"]);
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        err(&out).starts_with("error: cannot start /nonexistent/rustorm-tui:"),
        "{}",
        err(&out)
    );
}

/// cmbsec-5: `--file-section FILE=SECTION` through the binary; the FILE
/// part may be another path to the same file, and a FILE that is not an
/// input, an empty section or a file named twice is exit 2.
#[test]
fn cmbsec_5_cli_file_section() {
    let home = Home::new();
    let a = home.file("df-austin", "Host p62\n    HostName 192.0.2.62\n");
    let e = home.file("df-evant", "Host e1\n    HostName e1.lan\n");
    let (a, e) = (a.to_str().unwrap(), e.to_str().unwrap());
    let mut cmd = home.cmd();
    let spec = format!("{e}=evant team");
    cmd.args(["combine", a, e, "--file-section", &spec, "--stdout"]);
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", err(&out));
    let t = text(&out);
    assert!(t.contains("section: evant team"), "{t}");
    let evant = t.find("Host e1").unwrap();
    let other = t.find("section: other").unwrap();
    assert!(evant < other && other < t.find("Host p62").unwrap(), "{t}");
    for (spec, msg) in [
        (
            "nope=x".to_string(),
            "error: --file-section nope=x: use FILE=SECTION with FILE one of the files.\n"
                .to_string(),
        ),
        (
            format!("{e}="),
            format!("error: --file-section {e}=: the section name is empty.\n"),
        ),
    ] {
        let mut cmd = home.cmd();
        cmd.args(["combine", a, e, "--file-section", &spec, "--stdout"]);
        let out = cmd.output().unwrap();
        assert_eq!((out.status.code(), err(&out)), (Some(2), msg));
    }
    let mut cmd = home.cmd();
    let (x, y) = (format!("{e}=one"), format!("{e}=two"));
    cmd.args(["combine", a, e, "--file-section", &x, "--file-section", &y]);
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(
        err(&out).contains("names") && err(&out).contains("twice"),
        "{}",
        err(&out)
    );
}
