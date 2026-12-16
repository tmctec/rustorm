//! Synthetic homes: an ssh config spread over an Include tree, the same
//! bytes for the same size and seed.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{ensure, Context, Result};
use sha2::{Digest, Sha256};

/// The seed every published result uses.
pub const SEED: u64 = 20_260_915;

/// splitmix64: a fixed sequence on every platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len() as u64) as usize]
    }
}

const ENVS: [&str; 4] = ["prod", "stage", "dev", "lab"];
const ROLES: [&str; 8] = [
    "web", "db", "cache", "queue", "build", "mail", "proxy", "store",
];
const USERS: [&str; 4] = ["deploy", "admin", "ops", "root"];
const SITES: [&str; 4] = ["north", "south", "east", "west"];

/// Included files for a config of `hosts` definitions.
fn file_count(hosts: usize) -> usize {
    match hosts {
        0..=499 => 4,
        500..=4_999 => 8,
        _ => 16,
    }
}

/// One host definition. `copy` varies the address, so the second
/// definition of a name contradicts the first.
fn host(out: &mut String, i: usize, seed: u64, copy: bool) {
    let mut r = Rng(seed ^ (i as u64).wrapping_mul(0x1000_0001));
    let (env, role, site) = (r.pick(&ENVS), r.pick(&ROLES), r.pick(&SITES));
    let name = format!("{env}-{role}-{i:05}");
    if r.below(3) == 0 {
        let _ = writeln!(out, "# note: {role} node in the {site} rack");
        let _ = writeln!(out, "# tags: {env}, {role}");
    }
    let alias = if r.below(5) == 0 {
        format!(" {role}{i}")
    } else {
        String::new()
    };
    let _ = writeln!(out, "Host {name}{alias}");
    // 198.18.0.0/15 is reserved for benchmarks (RFC 2544).
    let third = (i / 250) % 250;
    let net = if copy { 19 } else { 18 };
    let _ = writeln!(out, "    HostName 198.{net}.{third}.{}", i % 250 + 1);
    if r.below(4) != 0 {
        let _ = writeln!(out, "    User {}", r.pick(&USERS));
    }
    if r.below(4) == 0 {
        let _ = writeln!(out, "    Port {}", 2200 + r.below(100));
    }
    if r.below(3) == 0 {
        let _ = writeln!(out, "    IdentityFile ~/.ssh/id_{env}");
    }
    if r.below(8) == 0 {
        let _ = writeln!(out, "    ProxyJump jump-{site}");
    }
    out.push('\n');
}

/// Writes a home holding `.ssh/config` with `hosts` host definitions into
/// `home`, which must not exist. One definition in twenty repeats a host
/// of another file with another address.
pub fn generate(home: &Path, hosts: usize, seed: u64) -> Result<()> {
    ensure!(hosts >= 20, "a fixture needs at least 20 hosts");
    ensure!(!home.exists(), "{} exists", home.display());
    let ssh = home.join(".ssh");
    fs::create_dir_all(ssh.join("config.d/sites"))?;
    let files = file_count(hosts);
    let copies = hosts / 20;
    let originals = hosts - copies;
    let mut texts = vec![String::new(); files];
    for (f, text) in texts.iter_mut().enumerate() {
        let (from, to) = (originals * f / files, originals * (f + 1) / files);
        let half = from + (to - from) / 2;
        for (part, range) in [("core", from..half), ("edge", half..to)] {
            let section = format!("{} {part} {f:02}", SITES[f % SITES.len()]);
            text.push_str(&rustorm_core::banner::banner_text(&section));
            text.push('\n');
            for i in range {
                host(text, i, seed, false);
            }
        }
    }
    for c in 0..copies {
        let i = originals * c / copies;
        let home_file = (0..files)
            .find(|f| i < originals * (f + 1) / files)
            .unwrap_or(files - 1);
        host(&mut texts[(home_file + 1) % files], i, seed, true);
    }
    // The last half of the files sit one Include deeper.
    let direct = files / 2;
    for (f, mut text) in texts.into_iter().enumerate() {
        let rel = if f < direct {
            format!("config.d/{f:02}.conf")
        } else {
            format!("config.d/sites/{f:02}.conf")
        };
        if f == 0 {
            text.insert_str(0, "Include ~/.ssh/config.d/sites/*.conf\n\n");
        }
        fs::write(ssh.join(rel), text)?;
    }
    fs::write(
        ssh.join("config"),
        "# Synthetic hosts for the rustorm benchmark.\n\
         Include ~/.ssh/config.d/*.conf\n\n\
         Host *\n    ServerAliveInterval 60\n",
    )?;
    Ok(())
}

/// Every file under `home`, sorted, with paths relative to it.
pub fn files(home: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) -> Result<()> {
        for e in fs::read_dir(dir).with_context(|| dir.display().to_string())? {
            let path = e?.path();
            if path.is_dir() {
                walk(&path, root, out)?;
            } else {
                out.push((path.strip_prefix(root)?.to_path_buf(), fs::read(&path)?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(home, home, &mut out)?;
    out.sort();
    Ok(out)
}

/// SHA-256 over the `.ssh` tree's paths and bytes. Files macOS adds
/// elsewhere in a home do not count.
pub fn digest(home: &Path) -> Result<String> {
    let mut sha = Sha256::new();
    for (path, bytes) in files(&home.join(".ssh"))? {
        let path = path.to_string_lossy();
        sha.update((path.len() as u64).to_le_bytes());
        sha.update(path.as_bytes());
        sha.update((bytes.len() as u64).to_le_bytes());
        sha.update(&bytes);
    }
    Ok(sha.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
