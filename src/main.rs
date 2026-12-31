#[macro_use]
mod out;

mod audit;
mod ci;
mod commit;
mod config;
mod git;
mod lint;
mod merge;
mod queue;
mod rebase;
mod report;
mod review;
mod rule;
mod sections;
mod ship;
mod store;
mod tasks;
mod tokens;
mod upkeep;
mod util;
mod within;
mod writable;
mod wt;

use store::Repo;
use util::Res;

const TEMPLATE_TASKS: &str = include_str!("../templates/TASKS.md");
const TEMPLATE_CONFIG: &str = include_str!("../templates/5w.toml");

#[cfg(unix)]
unsafe extern "C" {
    fn signal(sig: i32, handler: usize) -> usize;
}

fn main() {
    // Rust ignores SIGPIPE, so `5w ready | head` panics on the closed pipe. A
    // command-line filter should just stop, as every Unix tool does.
    #[cfg(unix)]
    unsafe {
        signal(13, 0); // SIGPIPE, SIG_DFL
    }
    report::install_panic_hook();
    // Test-only: the panic hook has no other way to be exercised, since no
    // ordinary command should ever crash. Not documented, and setting it does
    // nothing but crash the process on purpose.
    if std::env::var_os("FIVEW_TEST_PANIC").is_some() {
        panic!("FIVEW_TEST_PANIC");
    }
    let argv: Vec<String> = std::env::args().collect();
    // Invoked through a symlink named `tasks`, `wt` or `ship`, behave as that
    // tool — so a repo can keep `bin/tasks` and friends as the spelling.
    let name = argv
        .first()
        .and_then(|a| std::path::Path::new(a).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut args: Vec<String> = argv.into_iter().skip(1).collect();
    match name.as_str() {
        "wt" => args.insert(0, "wt".into()),
        "ship" => args.insert(0, "ship".into()),
        _ => {}
    }
    let (args, no_color) = take_no_color(args);
    if no_color {
        util::NO_COLOR_FLAG.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // Recording a failure finds the repository where the caller stands: not
    // for a command the gate refuses, which must run no git at all.
    let reporting = args.first().is_some_and(|a| a == "report")
        || gated(&args).is_some_and(|c| commit::gate(c).is_err());
    if let Err(e) = dispatch(args.clone()) {
        // A refusal is one line, whatever is named in it.
        let e = out::line(&e);
        if !reporting {
            report::record_failure(&args, &e);
        }
        eprintln!("{}", util::Sty::stderr().refusal(&e));
        std::process::exit(1);
    }
}

/// `--no-color` is global: taken out wherever it stands as its own argument,
/// so every command accepts it, except where it is text — the value of a flag
/// that takes one (`--body`, `--expected`, `-m`/`--message`, and `ci`'s, whose
/// branch name is a stranger's), `reject`'s reason and `report`'s text once
/// they begin, and anything after `--`.
fn take_no_color(args: Vec<String>) -> (Vec<String>, bool) {
    let mut out: Vec<String> = Vec::with_capacity(args.len());
    let (mut found, mut text, mut value) = (false, false, false);
    for a in args {
        if text || value {
            value = false;
            out.push(a);
            continue;
        }
        if a == "--no-color" {
            found = true;
            continue;
        }
        text = a == "--"
            || match out.first().map(String::as_str) {
                Some("reject") => out.len() == 2,
                Some("report") => {
                    out.len() == 1
                        && !matches!(
                            a.as_str(),
                            "list" | "ls" | "show" | "rm" | "send" | "help" | "-h" | "--help"
                        )
                }
                _ => false,
            };
        value = matches!(a.as_str(), "--body" | "--expected" | "-m" | "--message")
            || out.first().is_some_and(|c| c == "ci") && ci::VALUED.contains(&a.as_str());
        out.push(a);
    }
    (out, found)
}

/// The help of a command that keeps its own, when `rest` asks for it: `help` or
/// a help flag first. A help flag later counts only where it is no value or
/// text: `ci --branch --help` judges a branch somebody named that, so `ci`
/// takes none later, and `audit` none right after `--since`.
fn own_help(cmd: &str, rest: &[String]) -> Option<&'static str> {
    let flag = |a: &String| a == "-h" || a == "--help";
    let first = rest.first()?;
    let later = rest.iter().any(flag);
    let (usage, later) = match cmd {
        "wt" => (wt::USAGE, later),
        "lint" => (lint::USAGE, later),
        "ci" => (ci::USAGE, false),
        "audit" => (
            audit::USAGE,
            rest.windows(2).any(|w| w[0] != "--since" && flag(&w[1])),
        ),
        "report" => (
            report::USAGE,
            later && matches!(first.as_str(), "list" | "ls" | "show" | "rm" | "send"),
        ),
        _ => return None,
    };
    (first == "help" || flag(first) || later).then_some(usage)
}

/// The command `args` name when it is one that runs only hardened (`commit::gate`).
fn gated(args: &[String]) -> Option<&'static str> {
    let word = |i: usize| args.get(i).map(String::as_str);
    match (word(0), word(1)) {
        (Some("commit"), _) => Some("5w commit"),
        (Some("wt"), Some("rebase")) => Some("5w wt rebase"),
        (Some("wt"), Some("merge")) => Some("5w wt merge"),
        (Some("wt"), Some("unstage")) => Some("5w wt unstage"),
        _ => None,
    }
}

fn dispatch(args: Vec<String>) -> Res<()> {
    let cmd = args.first().cloned().unwrap_or_else(|| "ready".into());
    let rest = if args.is_empty() { &[][..] } else { &args[1..] };
    if matches!(cmd.as_str(), "help" | "-h" | "--help") {
        print!("{}\n", tasks::USAGE);
        return Ok(());
    }
    if cmd == "--version" || cmd == "-V" {
        println!("{}", upkeep::own_version_line());
        return Ok(());
    }
    // A help flag where an argument belongs is a request for help. Without this
    // `add --help` would have made a task called "--help".
    if rest.first().is_some_and(|a| a == "-h" || a == "--help")
        && cmd != "wt"
        && cmd != "lint"
        && cmd != "ci"
        && cmd != "report"
        && cmd != "audit"
        && cmd != "commit"
    {
        print!(
            "{}\n",
            if cmd == "ship" {
                ship::USAGE.to_string()
            } else {
                tasks::command_usage(&cmd).unwrap_or_else(|| tasks::USAGE.to_string())
            }
        );
        return Ok(());
    }
    // The commands with help of their own, here so that no repository is needed.
    if let Some(usage) = own_help(&cmd, rest) {
        print!("{usage}\n");
        return Ok(());
    }
    if cmd == "report" {
        return report::run(rest);
    }
    // Neither needs the project: self-update is for when its pin refuses this binary.
    if cmd == "version" {
        return upkeep::version(rest);
    }
    if cmd == "self-update" {
        return upkeep::self_update(rest);
    }
    // The grant is no repository's; pending starts a 5w in each.
    if cmd == "grant" {
        return rule::grant(rest);
    }
    if cmd == "pending" && rest != ["--here"] {
        return rule::pending(rest);
    }
    // Help, or refused unless hardened, before any git runs where the caller stands.
    if cmd == "commit"
        && let Some(r) = commit::before_repo(rest)
    {
        return r;
    }
    if cmd == "wt"
        && let Some(c) = gated(&args)
    {
        commit::gate(c)?;
    }
    git::check_env()?;
    // `ci` judges pushes on a server: one whose trunk config broke must still
    // take the push that repairs it, and install the hook that does.
    // So must the pre-commit hook take the commit that repairs a checkout's.
    let repo = if cmd == "ci"
        || cmd == "lint"
        || (cmd == "hook" && rest.get(1).map(|s| s.as_str()) == Some("pre-receive"))
    {
        Repo::open_lenient()?
    } else if !matches!(
        cmd.as_str(),
        "init" | "lint" | "audit" | "hook" | "update-files" | "doctor"
    ) {
        // The queue and ship over a trunk that commits a broken config: its repair
        // is reviewed and landed like any change. Lint, doctor and the rest report it.
        Repo::open_for_repair()?
    } else {
        Repo::open()?
    };
    let res = run_command(&repo, &cmd, rest);
    if res.is_ok()
        && !matches!(cmd.as_str(), "ci" | "hook" | "lint")
        && let Some(e) = &repo.broken
    {
        eprintln!(
            "5w: {} on {} is broken ({e}); read as its last config that parses — {}",
            store::CONFIG_FILE,
            repo.trunk,
            store::repair_fix(repo.broken_name)
        );
    }
    res
}

fn run_command(repo: &Repo, cmd: &str, rest: &[String]) -> Res<()> {
    match cmd {
        "wt" => wt::run(repo, rest),
        "ship" => ship::run(repo, rest),
        "init" => match rest.iter().find(|a| a.starts_with("--")) {
            Some(f) => Err(tasks::unknown_flag(repo, "init", f)),
            None => {
                init(repo)?;
                if let Some(n) = upkeep::hook_missing(repo) {
                    println!("init: {n}");
                }
                Ok(())
            }
        },
        "lint" => lint::run(repo, rest),
        "audit" => audit::run(repo, rest),
        "ci" => ci::run(repo, rest),
        "hook" => lint::hook(repo, rest),
        "update-files" => upkeep::update_files(repo, rest),
        "commit" => commit::run(repo, rest),
        _ => tasks::run(repo, cmd, rest),
    }
}

/// Write the config and the queue if missing, and commit them on the trunk.
/// This one commit goes through `git commit`, deliberately: it is the only time
/// the tool creates files rather than editing a line.
fn init(repo: &Repo) -> Res<()> {
    let trunk = init_trunk(repo)?;
    // Commands find a trunk other than main through this, wherever the primary
    // worktree is checked out; `.5w.toml` alone is read only from main or the primary.
    if !repo.bare
        && trunk != "main"
        && git::config(&repo.primary, "5w.trunk").as_deref() != Some(trunk.as_str())
    {
        git::config_set(&repo.primary, "5w.trunk", &trunk)?;
        println!("init: git config 5w.trunk {}", util::shell_word(&trunk));
    }
    // A clone that does not fetch `refs/5w/*` reads every submitted task as
    // open, because a review lives on a ref and nothing else (`review`). Set it
    // before the early return below: a repository that adopted 5W before this
    // still needs it, and `init` is idempotent.
    for r in review::fetch_reviews(repo) {
        println!(
            "init: git config --add {} {}",
            util::shell_word(&format!("remote.{r}.fetch")),
            review::FETCH_REFSPEC
        );
    }
    let checkout = git::worktree_of(&repo.primary, &trunk)?;
    let p = checkout.as_ref().unwrap_or(&repo.primary);
    let mut created = Vec::new();
    let cfg = p.join(store::CONFIG_FILE);
    let tf = p.join(&repo.cfg.file);
    let proto = p.join("PROTOCOL.md");
    // Judged before anything is written: nothing goes through a symlink.
    util::refuse_linked_dirs(p, &repo.cfg.file)?;
    for f in [&cfg, &tf, &proto] {
        util::refuse_link(f)?;
    }
    // Refused before the files are there: a rerun would not commit them.
    git::refuse_planted()?;
    if checkout.is_some() && [&cfg, &tf, &proto].iter().any(|f| !f.exists()) {
        // The commit below moves the trunk, which another worktree's rebase may be
        // set to write (`--update-refs`).
        wt::refuse_busy(repo, &trunk, &["rebase"], "run init again")?;
    }
    if !cfg.exists() {
        util::write_file(
            &cfg,
            TEMPLATE_CONFIG
                .replace("{trunk}", &trunk)
                .replace("{version}", upkeep::VERSION),
        )?;
        created.push(store::CONFIG_FILE.to_string());
    }
    if !tf.exists() {
        util::write_file(&tf, TEMPLATE_TASKS)?;
        created.push(repo.cfg.file.clone());
    }
    if !proto.exists() {
        util::write_file(&proto, upkeep::protocol_text())?;
        created.push("PROTOCOL.md".to_string());
    }
    if created.is_empty() {
        println!(
            "init: {} and {} already exist",
            store::CONFIG_FILE,
            repo.cfg.file
        );
        return Ok(());
    }
    for c in &created {
        println!("init: wrote {c}");
    }
    if checkout.is_none() {
        println!("init: the primary worktree is not on {trunk}; commit these there yourself");
        return Ok(());
    }
    git::stage(p, &created)?;
    git::commit_paths(p, "chore(tasks): adopt 5W", &created)?;
    println!("init: committed on {trunk}");
    Ok(())
}

/// The trunk `init` writes: one named already (`.5w.toml`, `FIVEW_TRUNK`,
/// `5w.trunk`), else the branch the primary worktree has checked out, else what
/// `origin/HEAD` or `git-town.main-branch` names, else `main`. Those two count
/// only when the branch they name exists: a remote's rename leaves `origin/HEAD`
/// pointing at a pruned branch. A checked-out branch they contradict is a feature
/// branch, and the queue does not live there: refused, unless the trunk they name
/// is checked out elsewhere to commit on.
fn init_trunk(repo: &Repo) -> Res<String> {
    let named = repo.cfg.trunk.is_some()
        || std::env::var("FIVEW_TRUNK").is_ok_and(|s| !s.is_empty())
        || git::config(&repo.primary, "5w.trunk").is_some_and(|s| !s.is_empty());
    if named || repo.bare {
        return Ok(repo.trunk.clone());
    }
    let p = &repo.primary;
    let exists = |b: &String| {
        git::rev(p, &format!("refs/heads/{b}")).is_some()
            || git::rev(p, &format!("refs/remotes/origin/{b}")).is_some()
    };
    let origin = git::origin_head(p)
        .and_then(|r| r.strip_prefix("refs/remotes/origin/").map(String::from))
        .filter(|b| !b.is_empty() && exists(b))
        .map(|b| (b, "origin/HEAD"));
    let other = origin.or_else(|| {
        git::config(p, "git-town.main-branch")
            .filter(|b| !b.is_empty() && exists(b))
            .map(|b| (b, "git-town.main-branch"))
    });
    Ok(match (store::head_branch(p), other) {
        (Some(here), Some((there, _))) if here == there => here,
        (Some(here), Some((there, from))) => {
            if git::worktree_of(p, &there)?.is_none() {
                return Err(format!(
                    "{here} is not the trunk ({from} names {there}) — `git switch {}`, then `5w init`; or `git config 5w.trunk {}`",
                    util::shell_word(&there),
                    util::shell_word(&here)
                ));
            }
            there
        }
        (Some(here), None) => here,
        (None, Some((there, _))) => there,
        (None, None) => "main".into(),
    })
}
