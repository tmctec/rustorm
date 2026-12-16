# rustorm user guide

rustorm manages the hosts in your `~/.ssh/config` from the command line, a terminal UI, or a desktop window. Every tool edits the same file, keeps your comments and formatting, and writes a backup before each change.

## Install

From the repository root:

```
make prereqs        # installs the Rust and Go toolchains if missing
make install        # builds and symlinks the four programs into ~/.local/bin
```

`make install-production` copies optimized binaries instead of symlinks. `make uninstall` removes all four.

## The four programs

| Program | What it is | Start it with |
|---|---|---|
| `rustorm` | Command-line tool, one host operation per call | `rustorm list` |
| `rustorm-tui` | Full-screen terminal UI | `rustorm-tui` |
| `rustorm-gui` | Desktop window | `rustorm-gui` |
| `rustorm-gpui` | The same desktop window, with smoother scrolling and filtering on a config of a thousand hosts or more | `rustorm-gpui` |

All four read `~/.ssh/config` by default. `--config FILE` or the `RUSTORM_CONFIG` environment variable points them at another file; the flag wins when both are set.

## Command line

`docs/cli.md` is the complete reference. The everyday commands:

```
rustorm add vps root@vps.example.com:2222     # new host from a connection URI
rustorm list                                  # every host, sorted, with user@hostname:port
rustorm search 'example\.com'                 # regex over names, aliases, keys and values
rustorm set vps User deploy Port 22           # change keys without restating the URI
rustorm set vps location "Austin DC" --tag prod   # a note, location or tag, kept as a comment
rustorm show vps --filter hostname --just-value   # one value, ready for a script
rustorm editor vps                            # open vps in the terminal editor
rustorm list --where tags=prod --format csv   # pick hosts by any key, print csv, json or yaml
rustorm clone rails01 rails02                 # copy a host; HostName follows the new name
rustorm move vps --section work               # put a host in a section
rustorm add-section lab                       # create an empty section
rustorm combine ~/.ssh/config ~/.ssh/config.d/cypress   # merge a second file into your config
rustorm delete vps                            # remove a host
rustorm check                                 # report unknown keys, missing files, duplicates
rustorm cleanup                               # find duplicate hosts and test which definition works
rustorm reconcile                             # settle hosts that two files define
rustorm includes                              # the files your Include lines load
```

`rustorm --help` lists every command; `rustorm <command> --help` shows its options. Add `--json` before a read command (`rustorm --json list`) for machine-readable output.

Shell completion: `rustorm completion zsh > ~/.zfunc/_rustorm` (also `bash`, `fish`, `powershell`).

## Sections

A section groups hosts under a banner comment in the config file; ssh ignores the banner. Use `--section NAME` on `add`, `edit`, `clone` or `move`. The first section you create also creates a catch-all section named `other` for every host not yet under a banner. Hosts inside a section stay in alphabetical order, the catch-all stays last, and `rustorm rename-section other personal` renames it while keeping that role. `rustorm sections` lists them with host counts. `rustorm add-section lab` creates an empty section (`--before work` places it in front of `work`); on a file with no sections it also creates the catch-all.

## Notes, locations and tags

ssh_config has no field for a note, so rustorm keeps them as comments directly above the host, where ssh ignores them and any editor shows them:

```
# note: Primary build box
# location: Austin DC, rack 4
# privateKeyLocation: keepassxc
# tags: prod, db
Host buildbox
    HostName 10.0.4.12
```

The five keys are `note` (as many lines as you like), `location`, `privateKeyLocation` (where the key lives, never the key itself), `other` and `tags` (a comma-separated list). Set them like any other key — `rustorm set buildbox note "Reboot after 18:00" location "Austin DC"` — and add or drop tags with `--tag prod` and `--untag prod`. `unset buildbox note` removes them. `search` matches them and prints the matching line under the host; the terminal UI shows them in the status line and both UIs edit them in the settings form's Notes & location group. Full rules: `docs/cli.md`, Host metadata.

## Reading one value, or a table

`show`, `list` and `search` can print exactly the keys you ask for, in the format a script wants:

```
rustorm show D72 --filter hostname --just-value            # 10.7.112.72
rustorm show D72 --filter Host,hostname,user --format yaml
rustorm list --section "df austin" --filter Host,hostname --format csv
rustorm list --where tags=prod --where location~Austin --filter Host,tags
rustorm show --where tags=db,cache --filter hostname --just-value   # every db or cache host
```

`--filter` names the keys (ssh keywords, the metadata keys, and `Host`, `section`, `file`); the output holds only those, so leave `Host` out to drop the name. `--where KEY=VALUE` keeps matching hosts (`!=` negates, `~` takes a regular expression, a comma lists alternatives, repeating the flag requires all), and `--section` picks a section. `--format` is `txt`, `json`, `csv` or `yaml` (`yml`); `--json` is `--format json`. A key a host does not set prints empty and the command exits 4 so a script notices; `--allow-missing` makes that 0. Details: `docs/cli.md`, Reading output.

## Combining config files

Three commands deal with hosts spread over several files. Pick by what you want to end up with:

| You want to | Use |
|---|---|
| Fold one or more files into another, physically, so one file holds every host | `rustorm combine`, or Combine in the terminal UI (`M`) and the desktop app (**Combine…**) |
| Keep the files, and settle each host that two of them define | `rustorm reconcile`, or Conflicts (`C`, **Conflicts…**) |
| Find every kind of duplicate and see which definition actually connects | `rustorm cleanup`, or Cleanup (`X`, **Cleanup…**) |

You never need to merge files just to see them together: when your config has an `Include` line, every command already treats the main config and the files it loads as one set (see Included files).

`rustorm combine FILE FILE...` merges two or more ssh config files into the first one. Hosts from the later files are added to the first: a host under a section joins the section of the same name, creating it if needed; a host without a section joins the catch-all; `Host *` settings the first file lacks are added and the ones it already has are kept, with a line telling you which. Comments, `Include` and `Match` lines all survive.

```
rustorm combine ~/.ssh/config ~/.ssh/config.d/cypress          # write the result to ~/.ssh/config
rustorm combine a.conf b.conf -o merged.conf                   # write it somewhere else
rustorm combine a.conf b.conf --stdout                         # print it, write nothing
rustorm combine a.conf b.conf --on-conflict keep               # every name in both files: keep a.conf's
rustorm combine a.conf b.conf --on-conflict replace            # ...or take b.conf's
rustorm combine a.conf b.conf --keep nas --replace vps         # decide these two hosts yourself
rustorm combine a.conf b.conf --on-conflict fail               # list every conflict, write nothing
rustorm combine ~/.ssh/config ~/.ssh/config.d/old --retire     # then move config.d/old out of the Include wildcard
rustorm combine df-austin df-evant --file-section df-evant=evant  # put every df-evant host in section evant
```

A host name that appears in two files is a conflict. `combine` resolves what it can by itself (see How duplicates resolve) and prints one line per host with the reason. If any host still needs you, it names the host and writes nothing. `--keep HOST` and `--replace HOST` decide one conflict each and win over every other rule. The file that gets written is backed up first, like every other change. If your config has an `Include` line that still loads one of the files you merged, `combine` warns you; `--retire` instead moves each such file to `~/.ssh/retired/` after the write, so ssh stops loading it. A merged file no `Include` loads stays where it is.

The terminal UI (`M`) and the desktop app (**Combine…**) walk through the same merge: pick the base file and the files to fold in, choose where the result goes, look at a preview of the merged file, settle the conflicts that need you, and write. Both take a section name per file, and show each conflict side by side with the differences highlighted, so you can take each changed line from either file or both. Nothing is written until every conflict is decided, and cancelling leaves every file as it was.

## Included files

If your config has an `Include` line, rustorm follows it the way ssh does and treats the main config plus every file it loads as one set. `Include` takes absolute paths, `~/` paths or paths relative to `~/.ssh`, and wildcards such as `config.d/*`; included files may hold `Include` lines of their own. Every command sees every host, so `list`, `search` and `check` cover all files, and `list` and `sections` print a heading per file. A config without `Include` works exactly as described above.

Changes go to the right file without you naming it:

- Editing, renaming, deleting or aliasing a host writes the file that holds the host.
- `--section NAME` on `add`, `clone` or `move` writes the file that holds that section. A section held by no file is created in the main config.
- `add` without `--section` writes the main config.
- `-f, --file NAME` chooses a file yourself, by the file name of a loaded file (`--file cypress`) or a path. It works on `add`, `edit`, `clone`, `move`, `set`, `unset`, `delete`, `alias`, `unalias`, `add-section`, `rename-section`, `delete-all` and `dump`.

When more than one file is loaded, every message names the file it wrote. A section name held by two files is refused until you say which with `--file`. A host defined in two files is edited in the first file ssh reads, with a warning naming the other.

```
rustorm includes                                        # every file the Include lines load, with host counts
rustorm add db2 postgres@10.10.158.44 --section "data foundry"   # goes to the file holding that section
rustorm set cypressPro-ext Port 22                      # goes to the file holding cypressPro-ext
rustorm add-section evant --file df-evant               # creates the section in that file
rustorm dump --file cypress                             # print one included file
```

### How duplicates resolve

When a host is defined more than once, `reconcile`, `cleanup` and `combine` pick the definition to keep in this order:

1. **Identical.** The definitions say the same thing; one stays.
2. **Metadata only.** They differ only in notes, location or tags; the one with metadata stays.
3. **Superset.** One holds every setting of the others and more; it stays.
4. **Login test.** The settings contradict each other, so rustorm logs in with ssh to each definition and keeps one that works. It never asks for a password. If several work, it prefers the one you annotated, then the one outside a backup file, then the one in the newer file. Notes and tags from every definition are kept.

A host is left for you only when no login works or the test is off. `--no-probe` turns the login test off, and `--timeout SECS` bounds each login (5 seconds by default). `cleanup` tests with a TCP connection instead, unless you give `--auth`. What you choose yourself always wins.

### Cleaning up backups and duplicate hosts

A wildcard `Include` loads every file in its directory, backups and old copies included, so ssh may be reading a host from a file you forgot about. `rustorm reconcile` sorts that out host by host. For each host defined in two files it compares the first one ssh reads (the **live** definition) with the later one (the **copy**): if they match apart from comments and spacing they are **identical**; otherwise they **conflict** (a different note, location or tag counts as a difference). On its own it prints the plan, one line and a reason per host, and changes nothing. `--apply` writes the plan.

```
rustorm reconcile --list                                # what conflicts, what is identical, a diff for each conflict
rustorm reconcile                                       # the plan: what resolves automatically, and what needs you
rustorm reconcile --apply                               # write every automatic resolution, with backups
rustorm reconcile --review                              # ask about each host that needs you, side by side
rustorm reconcile old --drop-identical                  # remove the copies in `old` that match the live definition
rustorm reconcile old --take-copy P62 --all-live        # P62 takes the copy's settings; every other conflict keeps the live one
rustorm reconcile old --add printer --retire            # keep the host only `old` defines, then retire `old`
```

Naming a file (`old`) limits the work to the copies in it and also shows its **orphans**, hosts no other file defines: `--add` moves one into your main config, `--keep-live` leaves it out. Once every host in the file is decided, `--retire` moves the file to `~/.ssh/retired/`, out of the `Include` wildcard; nothing is ever deleted, and every file written is backed up first. `--apply` also retires a backup file, such as `old.bak`, once no host is left in it. The terminal UI (`C`) and the desktop app (**Conflicts…** in the sidebar) do the same with the two definitions shown side by side.

### Finding duplicates and testing which one works

`rustorm cleanup` (also `rustorm dedupe`) finds three kinds of duplicate:

- **same name**: a host defined in two files. ssh reads the first; the later one is a copy.
- **dead**: a host defined twice in the same file. ssh never reads the second block.
- **same target**: two different names that reach the same `user@hostname:port`.

It then tests each definition on its own, the copy that ssh never reads included, and reports `works`, `refused`, `dns failure`, `timeout`, `unreachable` or `auth failure` beside it, with a recommendation. Identical, metadata-only and superset copies follow How duplicates resolve. Where the settings contradict and only one definition works, it recommends that one; `--auth` decides the rest by login. A dead block is dropped when ssh reads nothing from it. A host where nothing works is left for you (`rustorm reconcile --review` shows the definitions side by side).

```
rustorm cleanup                          # every duplicate, each definition tested with a TCP connect
rustorm cleanup --auth                   # test with a real ssh login instead (no password prompts)
rustorm cleanup --no-probe               # list the duplicates without touching the network
rustorm cleanup old                      # only the copies in config.d/old
rustorm cleanup --apply                  # apply every recommendation, with a backup
rustorm cleanup --fold proof-twin        # make proof-twin an extra name of the host it duplicates
```

`cleanup` changes nothing unless you give `--apply` or `--fold`. The default test only opens a TCP connection to the host's port and sends nothing. A host reached through `ProxyJump` or `ProxyCommand` needs `--auth`, which runs `ssh -o BatchMode=yes <host> true` against that one definition. `--timeout SECS` bounds each test (5 seconds by default). `--fold` refuses when the two hosts' settings or notes differ. On a terminal, `cleanup` asks about each finding in turn. The terminal UI (`X`) and the desktop app (**Cleanup…**) list the same findings and run the tests in the background, so the results appear one by one.

`rustorm check` also reports a host defined in two files (ssh uses the first), an `Include` that loads a file that looks like a backup (`.bak`, `.orig`, `~`), an `Include` placed inside `Host *` (rustorm treats it as global), and an included file it cannot read. Each file written is backed up beside it first. When a wildcard in an `Include` would match that backup, rustorm names it `.<file>~` instead (`~/.ssh/config.d/.cypress~`) so neither ssh nor rustorm ever loads a backup as a config.

## Terminal UI

`rustorm-tui` opens a screen with a section list on the left, the host table in the middle and a status line at the bottom. Press `?` at any time for the key overlay. The essentials:

| Key | Action |
|---|---|
| `↑` `↓` or `j` `k` | Move the selection; the editor below follows, with the selected host's `Host` line at its top |
| `Tab` / `Shift-Tab` | Cycle focus between sections, table and editor |
| `1` … `7` | Sort by section, host, user, hostname, port, proxy, jump; press again to reverse; `0` restores file order |
| `/` | Filter every column; `f` then a column number filters one column; `x` clears filters |
| `Enter` on a section | Show only that section |
| `Enter` on a host | Open its settings: every keyword it can set, grouped, saved in one write |
| `a` `e` `d` `c` `m` | Add, quick-edit (URI, identity, section), delete (with confirmation), clone, move or rename the selected host |
| `R` on a section | Rename the section |
| `n` | Create an empty section |
| `F` | Focus the file list (shown when the config includes other files); the editor shows the highlighted file, and `Enter` moves into it |
| `C` | Open Conflicts (when the config includes other files): the hosts defined in two files, what resolves automatically and what needs you, side by side; keep the live one, take the copy, or go key by key, drop identical copies, retire a backup |
| `M` | Open Combine: pick a base file and the files to fold in, preview the result, `k` keep or `r` replace each conflict that needs you, `R` retire the merged files, `Enter` write |
| `X` | Open Cleanup: every duplicate host; `p` tests each definition (`P` with an ssh login), `a` applies the highlighted recommendation, `A` all of them, `f` folds a same-target pair |
| `S` / `T` | In Conflicts, Combine and Cleanup: stop the login tests, or turn them on or off |
| `o` | Open the editor at the selected host, in the file that holds it |
| `Ctrl-S` / `Ctrl-R` | In the editor: save, or discard and reload |
| `Esc` | Cancel a form or prompt, or leave the editor |
| `q` | Quit; asks first if the editor has unsaved edits, listing every unsaved file |

**Settings form.** `Enter` on a host shows the keywords it sets, in seven groups: Notes & location (the note, location, privateKeyLocation, other and tags comments), Connection, Authentication, Forwarding, Proxy, Multiplexing and Advanced. `Ctrl-T` shows every keyword. To add one, go to the `Add setting` row at the bottom and start typing its name — `hostk` offers `HostKeyAlias` — then `Tab` to its value. Yes/no and fixed-choice keys such as `Compression` or `ControlMaster` change with `Space` or the arrow keys, including back to not set. Other keys are typed. `Ctrl-U` clears one. Values your `Host *` block supplies show dimmed. `Enter` checks each value (a port must be a number, `StrictHostKeyChecking` one of its documented words) and saves every change at once with a backup; `Esc` cancels.

Every table column sorts and filters, including proxy (`ProxyCommand`) and jump (`ProxyJump`). Hosts without the sorted key sort last. Filters combine: a section filter and a user filter together show only hosts matching both. The `/` filter also matches a host's note, location and tags, and the status line shows them for the selected host. With included files the table gains a file column and the editor keeps one buffer per file; `Ctrl-S` saves only the file shown. Full key list: `docs/tui.md`.

## Desktop window

`rustorm-gui` and `rustorm-gpui` have the same features and the same shortcuts; pick either. `rustorm-gpui` stays smooth on a config of a thousand hosts or more, where `rustorm-gui` slows down. Each opens a window with the sections in a sidebar, a Hosts tab and an Editor tab.

- Click a column header to sort; click again to reverse. The filter box above each column narrows the rows, and filters combine.
- Select a row, or move with `↑` `↓`, to edit it in the detail panel: name, connection URI, identity file and section. Clearing the identity file removes it from the host. Save writes the file; Delete asks first. The Editor tab follows the selection, opening on the selected host's `Host` line.
- **All settings** in the detail panel shows the keywords the host sets, grouped the same way as the terminal UI; switch to **All** for every keyword, or type a name into **Add setting** and press Tab. Yes/no and fixed-choice keys are drop-downs, other keys are text fields, repeatable keys like `LocalForward` get a field per value, and a bad value is flagged under its field. The Notes & location group edits the host's note, location and tags; tags show as chips with × to remove and a ▾ menu of the tags in use. **Save settings** writes every change at once.
- A host's location, tags and notes also show under the Edit host heading, and the filter box above the table matches them.
- Add opens the same form empty. Clone and Move to section act on the selected host.
- New section… under the sidebar creates an empty section; on a file without sections it also creates the catch-all. With a section selected, Rename section… renames it, or merges it into a section that already has the new name.
- **Combine…** (File > Combine Files…) merges two or more files: choose the base and the files to fold in, preview the result, settle each conflict that needs you (Keep, Replace, or ◀ + ▶ per change), tick **Retire merged files** if you want them moved out of the `Include` wildcard, and click **Write**. **Cleanup…** (Edit > Clean Up Duplicates…) lists every duplicate host; **Probe** tests each definition in the background, then **Apply**, **Apply all** or **Fold** acts on the results. Both are disabled while the editor has unsaved text. **Conflicts…**, **Combine…** and **Cleanup…** log in to the hosts whose settings contradict as they open; **Stop** ends that, and **Probe with ssh** turns it on or off until you quit.
- With included files the sidebar lists every file with its host count, the table gains a file column, and the editor has a file selector; Save writes only the selected file. Show in Editor on a host opens its file at its `Host` line. Quitting with several unsaved files lists them in one dialog with Save All.
- Shortcuts: `Cmd-S` (or `Ctrl-S`) save, `Cmd-N` add, `Cmd-F` focus the filter, `Cmd-E` open the editor, `Cmd-1` / `Cmd-2` switch tabs, `Delete` remove the selected host, `Esc` cancel.

## The embedded editor

While you type a keyword at the start of a line the editor suggests the rest in dim text; Space accepts it and fills in the usual value, selected so you can type over it (`por` Space gives `Port 22`). In a comment the same works for the metadata keys: `# lo` Space gives `# location: `. Ctrl-Space on a `yes`/`no` or fixed-choice value swaps it.

Both UIs include an editor for the raw config file with syntax highlighting: comments, section banners, `Host` lines, keys, values, and `ProxyCommand` and `ProxyJump` in their own colors. Saving writes through the same engine as the CLI, so a backup is made, untouched lines stay byte for byte, and sections are re-sorted. An edit that would break the file, such as a `Host` line with no name, is refused with its line number. If the file changed on disk while you were editing, the UI reloads it before applying your change; if the same host changed on both sides it asks which version to keep. Quitting with unsaved edits asks whether to save or discard. With included files the editor holds one buffer per file and saves them one at a time, each with its own backup.

## Files

| File | Purpose |
|---|---|
| `~/.ssh/config` | The only place host data lives. Created with mode 0600 if missing. |
| `~/.ssh/config~` | Backup written before every change. `--no-backup` skips it. |
| Files named by `Include` lines | Read and written as part of the config; each is backed up beside itself before a change, as `.<file>~` when an `Include` wildcard would otherwise load the backup. |
| `~/.ssh/retired/` | Files `reconcile --retire` and `combine --retire` move out of the `Include` wildcard. rustorm never deletes them. |
| `~/.config/rustorm/config.toml` (Linux), `~/Library/Application Support/rustorm/config.toml` (macOS), `%AppData%\rustorm\config.toml` (Windows) | Optional command aliases and defaults for the CLI. |

Errors go to standard error prefixed `error:`. Exit codes: 0 success, 1 the operation was refused (host missing, name taken, invalid input), 2 usage error, 3 the config file could not be read or written.
