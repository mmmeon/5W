//! The command line itself: flags, refusal shape, help and how 5w is invoked.

use crate::common::*;

#[test]
fn a_flag_a_command_does_not_take_is_refused() {
    let r = Repo::new("flags");
    // A lane's close word is configuration: the flag `done` takes comes from it.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace(
            "[lanes.owner]\nkind = \"decision\"",
            "[lanes.owner]\nkind = \"decision\"\nclose = \"signed-off\"",
        );
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "owner closes signed-off"]);
    r.ok(&r.main, &["add", "x", "--body", "--x text"]);
    r.ok(&r.main, &["add", "y", "lane:owner"]);
    r.ok(&r.main, &["add", "z"]);
    let before = r.git(&r.main, &["rev-parse", "HEAD"]);
    for (args, cmd) in [
        (&["ready", "--bogus"][..], "ready"),
        (&["ready", "@x", "--jsn"], "ready"),
        (&["next", "--bogus"], "next"),
        (&["ls", "--bogus"], "ls"),
        (&["blocked", "--bogus"], "blocked"),
        (&["all", "--bogus"], "all"),
        (&["show", "1", "--ids"], "show"),
        (&["review", "--bogus"], "review"),
        (&["delegate", "1", "--bogus"], "delegate"),
        (&["branch", "1", "--bogus"], "branch"),
        (&["doctor", "--bogus"], "doctor"),
        (&["levels", "--bogus"], "levels"),
        (&["archive", "--bogus"], "archive"),
        (&["open", "1", "--bogus"], "open"),
        (&["split", "--bogus"], "split"),
        (&["add", "w", "--bogus"], "add"),
        (&["accept", "1", "--bogus"], "accept"),
        (&["done", "3", "--self", "--bogus"], "done"),
        (&["done", "2", "--signed-off", "--bogus"], "done"),
    ] {
        let out = r.fails(&r.main, args);
        let flag = args.iter().rev().find(|a| a.starts_with("--")).unwrap();
        assert_eq!(
            out,
            format!("5w: unknown flag {flag} for {cmd} (5w {cmd} --help)\n"),
            "{args:?}"
        );
    }
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), before);
    // Every documented flag still works.
    for args in [
        &["ready", "--json", "--ids", "--limit", "1", "--full"][..],
        &["next", "--json"],
        &["ls", "--ids", "--limit", "1"],
        &["list", "--full"],
        &["blocked", "--json"],
        &["all", "--ids", "--full"],
        &["show", "1", "--json"],
        &["review", "--checklist"],
        &["review", "--json", "--full"],
        &["review", "--ids"],
        &["split", "--all"],
    ] {
        r.ok(&r.main, args);
    }
    assert!(r.tasks().contains("\n  --x text\n"), "{}", r.tasks());
    r.ok(&r.main, &["done", "2", "--signed-off", "ok"]);
    assert!(r.line(2).contains("via:signed-off"), "{}", r.line(2));
    r.ok(&r.main, &["done", "3", "--self"]);
    r.ok(&r.main, &["open", "3"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["reject", "1", "--x reason", "--and-more"]);
    let shown = r.ok(&r.main, &["show", "1"]);
    assert!(shown.contains("--x reason --and-more"), "{shown}");
    r.ok(&r.main, &["accept", "1", "--force", "--at", "a/x"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["levels"]);
    r.ok(&r.main, &["doctor"]);
}

#[test]
fn a_flag_wt_report_init_lint_ship_ci_or_update_files_does_not_take_is_refused() {
    let r = Repo::new("unknown-flag-tools");
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.ok(&r.main, &["report", "something odd"]);
    let before = r.git(&r.main, &["rev-parse", "HEAD"]);
    for (args, cmd) in [
        (&["wt", "ls", "--bogus"][..], "wt ls"),
        (&["wt", "setup", "--bogus"], "wt setup"),
        (&["wt", "path", "a/x", "--bogus"], "wt path"),
        (&["wt", "link", "--bogus"], "wt link"),
        (&["wt", "install", "--bogus"], "wt install"),
        (&["wt", "discard-copy", "--bogus"], "wt discard-copy"),
        (&["wt", "new", "b/y", "--bogus"], "wt new"),
        (&["wt", "add", "a/x", "--bogus"], "wt add"),
        (&["wt", "rm", "a/x", "--bogus"], "wt rm"),
        (&["wt", "prune", "--yes", "--bogus"], "wt prune"),
        (&["report", "list", "--bogus"], "report list"),
        (&["report", "show", "1", "--bogus"], "report show"),
        (&["report", "rm", "1", "--bogus"], "report rm"),
        (&["report", "send", "1", "--bogus"], "report send"),
        (&["init", "--bogus"], "init"),
        (&["lint", "--bogus"], "lint"),
        (&["lint", "HEAD", "--bogus"], "lint"),
        (&["ship", "a/x", "--bogus"], "ship"),
        (&["ci", "--bogus"], "ci"),
        (&["update-files", "--bogus"], "update-files"),
    ] {
        let out = r.refuses(&r.main, args);
        assert_eq!(
            out,
            format!("5w: unknown flag --bogus for {cmd} (5w {cmd} --help)\n"),
            "{args:?}"
        );
        // The help each refusal names exists.
        let help = &[&args[..args.len() - 1], &["--help"]].concat();
        assert!(r.ok(&r.main, help).contains("usage:"), "{help:?}");
    }
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), before);
    assert!(r.wt("a/x").exists());
    assert!(!r.ok(&r.main, &["report", "list"]).contains("(no reports)"));
    // Every documented flag still works.
    for args in [
        &["wt", "ls"][..],
        &["wt", "setup"],
        &["wt", "new", "b/y", "--from", "a/x"],
        &["report", "send", "1", "--print"],
        &["init"],
        &["lint", "--staged"],
        &["lint", "HEAD"],
    ] {
        r.ok(&r.main, args);
    }
}

#[test]
fn a_refusal_prints_an_argument_escaped_on_one_line() {
    let r = Repo::new("escaped-argument");
    let err = r.refuses(
        &r.main,
        &["wt", "new", "x\n\x1b[2K\x1b[1A\u{9b}2K\u{202e}y"],
    );
    assert_eq!(
        err,
        "5w: not a valid branch name: x\\n\\x1b[2K\\x1b[1A\\x9b2K\\u{202e}y\n"
    );
    // A backslash and what is only not ASCII read as they are.
    let err = r.refuses(&r.main, &["wt", "new", r"é a\b"]);
    assert_eq!(err, "5w: not a valid branch name: é a\\b\n");
}

#[test]
fn a_refusal_that_once_appended_a_usage_block_is_one_line() {
    let r = Repo::new("one-line-refusals");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.git(&wt, &["checkout", "-q", "--detach"]);
    let before = r.git(&r.main, &["rev-parse", "HEAD"]);
    for (cwd, args, want) in [
        (
            &r.main,
            &["ship", "-x"][..],
            "unknown flag -x for ship (5w ship --help)",
        ),
        (
            &wt,
            &["ship"],
            "not on a branch: name the one to ship (5w ship --help)",
        ),
        (
            &r.main,
            &["ci", "-x"],
            "unknown flag -x for ci (5w ci --help)",
        ),
        (
            &r.main,
            &["ci", "extra"],
            "ci takes only flags, not \"extra\" (5w ci --help)",
        ),
        (
            &r.main,
            &["update-files", "extra"],
            "update-files takes only --pin and --force, not \"extra\" (5w update-files --help)",
        ),
        (
            &r.main,
            &["add", "-x", "y"],
            "text first, not a flag: -x (5w add --help)",
        ),
    ] {
        assert_eq!(r.refuses(cwd, args), format!("5w: {want}\n"), "{args:?}");
    }
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), before);
}

#[test]
fn lint_refuses_a_dash_flag_or_a_second_argument_in_one_line() {
    let r = Repo::new("lint-args");
    r.ok(&r.main, &["add", "x"]);
    let flag = "5w: unknown flag -x for lint (5w lint --help)\n";
    let usage = "5w: lint takes one of --staged | <rev> | <from>..<to> (5w lint --help)\n";
    for (args, want) in [
        (&["lint", "-x"][..], flag),
        (&["lint", "HEAD", "-x"], flag),
        (&["lint", "HEAD", "--staged"], usage),
        (&["lint", "--staged", "HEAD"], usage),
        (&["lint", "HEAD", "extra"], usage),
        (&["lint", "HEAD~1..HEAD", "HEAD"], usage),
    ] {
        assert_eq!(r.fails(&r.main, args), want, "{args:?}");
    }
    for args in [
        &["lint"][..],
        &["lint", "--staged"],
        &["lint", "HEAD"],
        &["lint", "HEAD~1..HEAD"],
        &["lint", "help"],
        &["lint", "--help"],
        &["lint", "-h"],
    ] {
        r.ok(&r.main, args);
    }
}

#[test]
fn lint_refuses_a_revision_that_is_not_a_commit_in_one_line() {
    let r = Repo::new("lint-revs");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["add", "y"]);
    // `^HEAD` resolves to `^<sha>`, which lint once took for a commit on a branch.
    for arg in [
        "^HEAD",
        "nope",
        "^HEAD~1..HEAD",
        "HEAD~1..^HEAD",
        "HEAD..nope",
        "^HEAD...",
    ] {
        let want =
            format!("5w: lint: {arg} is not a commit or a <from>..<to> range (5w lint --help)\n");
        assert_eq!(r.fails(&r.main, &["lint", arg]), want, "{arg}");
    }
    for arg in ["HEAD~1", "HEAD~1..", "..HEAD", "HEAD~1...HEAD"] {
        r.ok(&r.main, &["lint", arg]);
    }
}

#[test]
fn no_color_is_global_but_never_eats_text() {
    let r = Repo::new("nocolor");
    // Before, after or among a command's arguments, on every tool.
    r.ok(&r.main, &["--no-color", "add", "x", "--body", "--no-color"]);
    r.ok(&r.main, &["add", "y", "--no-color", "@a"]);
    assert!(r.tasks().contains("\n  --no-color\n"), "{}", r.tasks());
    assert!(r.line(2).contains("@a"), "{}", r.line(2));
    for args in [
        &["ready", "--no-color"][..],
        &["--no-color", "ready", "--json"],
        &["show", "--no-color", "1"],
        &["doctor", "--no-color"],
        &["wt", "--no-color", "ls"],
        &["report", "list", "--no-color"],
    ] {
        r.ok(&r.main, args);
    }
    r.ok(&r.main, &["wt", "new", "a/x", "--no-color"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "--no-color", "1"]);
    // A reason is text once it begins.
    r.ok(
        &r.main,
        &["reject", "--no-color", "1", "fails", "--no-color"],
    );
    let shown = r.ok(&r.main, &["show", "--no-color", "1"]);
    assert!(shown.contains("fails --no-color"), "{shown}");
}

#[test]
fn a_subcommand_help_prints_only_that_command() {
    let r = Repo::new("subhelp");
    let full = r.ok(&r.main, &["--help"]);
    for (cmd, want) in [
        ("add", "usage: 5w add <text> [fields]"),
        ("submit", "usage: 5w submit <id> [branch]"),
        ("accept", "usage: 5w accept <id>... [--at <rev>] [--force]"),
        ("reject", "usage: 5w reject <id> <reason>"),
        ("show", "usage: 5w show <id> [--json]"),
        ("ready", "usage: 5w ready [filters] [out]"),
        ("levels", "usage: 5w blocked | levels | all"),
        ("reopen", "usage: 5w open <id>"),
        (
            "hook",
            "usage: 5w hook install | uninstall [pre-commit | pre-receive]",
        ),
        ("doctor", "usage: 5w doctor"),
    ] {
        let o = r.cli(&r.main, &[cmd, "--help"]);
        assert!(o.status.success(), "{cmd} --help failed");
        let out = String::from_utf8_lossy(&o.stdout);
        assert!(out.starts_with(want), "{cmd} -h:\n{out}");
        assert!(
            out.lines().count() <= 3,
            "{cmd} -h is the whole listing:\n{out}"
        );
        assert!(o.stderr.is_empty());
    }
    let ready = r.ok(&r.main, &["ready", "-h"]);
    assert!(ready.contains("\nfilters ") && ready.contains("\nout "));
    assert!(r.ok(&r.main, &["show", "-h"]).contains("\nids "));
    // Commands with their own usage keep it; one USAGE does not list, the full listing.
    assert!(
        r.ok(&r.main, &["ship", "--help"])
            .contains("usage: 5w ship")
    );
    assert!(r.ok(&r.main, &["wt", "--help"]).contains("wt"));
    // The full listing names every wt subcommand the binary dispatches.
    assert!(
        full.contains("wt <new|add|ls|path|rm|prune|link|install|setup|discard-copy>"),
        "{full}"
    );
    assert_eq!(r.ok(&r.main, &["branch", "--help"]), full);
    // The full listing links the README on the web; a command's help does not.
    assert!(
        full.contains(&format!("docs     {}#readme", env!("CARGO_PKG_REPOSITORY"))),
        "{full}"
    );
    assert!(!r.ok(&r.main, &["ready", "-h"]).contains("docs "));
    assert!(!r.ok(&r.main, &["show", "-h"]).contains("http"));
    // One example invocation under the usage line; a command's help does not repeat it.
    assert!(
        full.starts_with("usage: 5w <command> [args]\nexample  5w ready level:1\n"),
        "{full}"
    );
    assert!(!r.ok(&r.main, &["ready", "-h"]).contains("example"));
}

#[test]
fn set_and_show_help_say_what_the_body_is() {
    let r = Repo::new("helpshape");
    let set = r.ok(&r.main, &["set", "--help"]);
    for want in ["body - reads stdin", "--clear", "other fields: - clears"] {
        assert!(set.contains(want), "{set}");
    }
    let show = r.ok(&r.main, &["show", "--help"]);
    assert!(
        show.contains("body, needs, unmet are arrays (body: one string per line)"),
        "{show}"
    );
}

#[test]
fn symlinked_as_tasks_wt_ship() {
    let r = Repo::new("argv0");
    let bin = r.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(bin5w(), bin.join("wt")).unwrap();
    let mut c = Command::new(bin.join("wt"));
    c.args(["new", "x/y"]).current_dir(&r.main);
    env(&mut c, &r.root);
    assert!(c.output().unwrap().status.success());
    assert!(r.git(&r.main, &["branch", "--list", "x/y"]).contains("x/y"));
}

#[test]
fn every_command_prints_its_help_outside_a_repository() {
    let r = Repo::new("helpoutside");
    let out = r.root.join("nowhere");
    std::fs::create_dir(&out).unwrap();
    for cmd in [
        "add", "set", "submit", "ship", "commit", "doctor", "audit", "lint", "ci", "wt", "report",
    ] {
        for flag in ["--help", "-h"] {
            let o = r.cli(&out, &[cmd, flag]);
            assert!(o.status.success(), "{cmd} {flag}: {o:?}");
            assert!(o.stderr.is_empty(), "{cmd} {flag}: {o:?}");
            assert_eq!(o.stdout, r.cli(&r.main, &[cmd, flag]).stdout, "{cmd}");
        }
    }
    // The ones with subcommands or flags of their own, after those too.
    for args in [
        &["wt", "rm", "--help"][..],
        &["report", "show", "--help"],
        &["wt", "help"],
        &["lint", "help"],
        &["audit", "--json", "--help"],
        &["audit", "--full", "-h"],
    ] {
        assert!(r.ok(&out, args).contains(args[0]), "{args:?}");
    }
    // `--since` takes a value, so what follows it is that value.
    let err = r.refuses(&r.main, &["audit", "--since", "--help"]);
    assert!(err.contains("--since --help: not a commit"), "{err}");
}

/// A pull request's author picks its branch's name, and CI hands it to `ci`: one
/// called like a help flag is judged, not answered with the usage and a pass.
#[test]
fn ci_judges_a_branch_named_like_a_help_flag() {
    let r = Repo::new("cihelp");
    let base = r.git(&r.main, &["rev-parse", "main"]);
    r.git(&r.main, &["checkout", "-q", "-b", "c/x"]);
    let edited = format!("{}- [ ] #9 mine\n", r.tasks());
    r.commit_in(&r.main, "TASKS.md", &edited);
    r.git(&r.main, &["checkout", "-q", "main"]);
    for name in ["c/x", "--help", "-h", "help", "--no-color"] {
        let args = ["ci", "--base", &base, "--head", "c/x", "--branch", name];
        let err = String::from_utf8_lossy(&r.cli(&r.main, &args).stderr).to_string();
        assert!(!r.cli(&r.main, &args).status.success(), "{name} passed");
        assert!(err.contains("queue edits go on main"), "{name}: {err}");
        // Judged as that branch, not as a range nobody named.
        assert!(!err.contains("finding(s) — range"), "{name}: {err}");
    }
    let err = r.refuses(&r.main, &["ci", "--head", "c/x", "--branch"]);
    assert!(err.contains("--branch needs a value"), "{err}");
    // A name standing where a flag belongs, as after an unquoted empty `$B`, is
    // refused, not answered with the usage and a pass: after `--base`, which does
    // not take `--branch` as its value, and after a whole `--head`.
    for name in ["help", "--help", "-h"] {
        let args = ["ci", "--head", "c/x", "--base", "--branch", name];
        let err = r.refuses(&r.main, &args);
        assert!(err.contains("(5w ci --help)"), "{name}: {err}");
        let err = r.refuses(&r.main, &["ci", "--head", "c/x", name]);
        assert!(!err.contains("usage"), "{name}: {err}");
    }
    // Two of them empty: `--branch` would take `--trunk`, a branch no task names.
    let args = [
        "ci", "--base", &base, "--head", "main", "--branch", "--trunk",
    ];
    let err = r.refuses(&r.main, &args);
    assert!(err.contains("--branch needs a value"), "{err}");
}

#[test]
fn a_malformed_set_names_its_help_and_what_a_dash_does() {
    let r = Repo::new("setusage");
    for args in [&["set"][..], &["set", "1"], &["set", "1", "--help"]] {
        let err = refusal(&r.cli(&r.main, args), args);
        assert!(
            err.contains("(5w set --help)") && err.contains("- reads stdin for body"),
            "{err}"
        );
    }
}

/// The usage block is read by agents, so it has to say what the commands do.
/// `accept` takes several ids in one commit (#126) and `submit`/`reject` write
/// `refs/5w/review/<id>` and commit nothing (#133) — help that says otherwise
/// teaches the habit the queue's commit count is trying to lose.
#[test]
fn the_usage_block_matches_what_the_write_commands_actually_commit() {
    let r = Repo::new("usagetruth");
    let help = r.ok(&r.main, &["help"]);
    assert!(
        !help.contains("one commit each"),
        "help still promises a commit per id: {help}"
    );
    assert!(
        !help.contains("stopping at a refusal"),
        "help says 'stopping at a refusal' but a refusal accepts none: {help}"
    );

    // Several accepts: one commit, as the line now says.
    for t in ["one", "two"] {
        r.ok(&r.main, &["add", t]);
    }
    let before = r.git(&r.main, &["rev-list", "--count", "HEAD"]);
    r.ok(&r.main, &["accept", "1", "2", "--force"]);
    let after = r.git(&r.main, &["rev-list", "--count", "HEAD"]);
    let made: i32 = after.parse::<i32>().unwrap() - before.parse::<i32>().unwrap();
    assert_eq!(made, 1, "accept 1 2 made {made} commits");
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%s"]),
        "chore(tasks): accept #1, accept #2"
    );

    // A submit commits nothing to the trunk, so the line must not claim it does.
    r.ok(&r.main, &["add", "three"]);
    r.ok(&r.main, &["wt", "new", "a/3"]);
    r.commit_in(&r.wt("a/3"), "f3", "x\n");
    let before = r.git(&r.main, &["rev-list", "--count", "HEAD"]);
    r.ok(&r.main, &["submit", "3", "a/3"]);
    r.ok(&r.main, &["reject", "3", "not yet"]);
    assert_eq!(
        r.git(&r.main, &["rev-list", "--count", "HEAD"]),
        before,
        "submit or reject committed to the trunk"
    );

    // A refusal among several ids accepts none.
    r.ok(&r.main, &["add", "four"]);
    let before = r.git(&r.main, &["rev-list", "--count", "HEAD"]);
    r.fails(&r.main, &["accept", "4", "99", "--force"]);
    let after = r.git(&r.main, &["rev-list", "--count", "HEAD"]);
    assert_eq!(
        before, after,
        "accept with a refusal made a commit, but should make none"
    );
    let status = r.ok(&r.main, &["show", "4", "--json"]);
    assert!(
        status.contains("\"state\":\"open\""),
        "valid id was rejected: {status}"
    );
}
