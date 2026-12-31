//! init, finding the repository and the trunk, and reading .5w.toml.

use crate::common::*;
use std::path::PathBuf;

#[test]
fn init_takes_the_checked_out_branch_as_the_trunk() {
    let r = Repo::uninit("init-master", "master");
    let out = r.ok(&r.main, &["init"]);
    assert!(out.contains("committed on master"), "{out}");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"master\""), "{cfg}");
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%s", "master"]),
        "chore(tasks): adopt 5W"
    );
    // Later commands find the queue on master.
    r.ok(&r.main, &["add", "x"]);
    assert!(
        r.git(&r.main, &["log", "-1", "--format=%s", "master"])
            .starts_with("chore(tasks)")
    );
    assert!(r.tasks().contains("x"));
    // Recorded in git config, so a primary checkout without .5w.toml still finds it.
    assert!(out.contains("git config 5w.trunk master"), "{out}");
    assert_eq!(r.git(&r.main, &["config", "5w.trunk"]), "master");
    let first = r.git(&r.main, &["rev-list", "--max-parents=0", "HEAD"]);
    r.git(&r.main, &["switch", "-q", "-c", "old", &first]);
    r.ok(&r.main, &["add", "y"]);
    assert!(r.git(&r.main, &["show", "master:TASKS.md"]).contains("y"));

    let m = Repo::uninit("init-main", "main");
    let out = m.ok(&m.main, &["init"]);
    assert!(out.contains("committed on main"), "{out}");
    assert!(!out.contains("5w.trunk"), "{out}");
    let cfg = std::fs::read_to_string(m.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"main\""), "{cfg}");
    assert_eq!(
        m.git(&m.main, &["config", "--default", "-", "5w.trunk"]),
        "-"
    );

    // From a linked worktree on a feature branch: the primary's branch is the trunk.
    let w = Repo::uninit("init-linked", "master");
    let side = w.root.join("side");
    w.git(
        &w.main,
        &["worktree", "add", "-q", "-b", "f/y", side.to_str().unwrap()],
    );
    let out = w.ok(&side, &["init"]);
    assert!(out.contains("committed on master"), "{out}");
    let cfg = std::fs::read_to_string(w.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"master\""), "{cfg}");
}

/// #248: init installs no hook, and says so with the command, or why it would not work.
#[test]
fn init_ends_by_naming_the_hook_it_did_not_install() {
    let last = |r: &Repo| {
        let out = r.ok(&r.main, &["init"]);
        out.trim_end().lines().last().unwrap().to_string()
    };
    let r = Repo::uninit("init-hook", "main");
    let hooks = r.main.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let line = last(&r);
    assert!(
        line.contains("the pre-commit hook") && line.contains("`5w hook install`"),
        "{line}"
    );
    assert!(!hooks.join("pre-commit").exists());
    // Not 5w's: the install would refuse.
    std::fs::write(hooks.join("pre-commit"), "#!/bin/sh\n").unwrap();
    let line = last(&r);
    assert!(line.contains("exists and is not ours"), "{line}");
    std::fs::remove_file(hooks.join("pre-commit")).unwrap();
    r.ok(&r.main, &["hook", "install"]);
    let line = last(&r);
    assert!(!line.contains("hook"), "{line}");

    // A sandbox's read-only hooks directory: init succeeds, and says who installs it.
    let r = Repo::uninit("init-hook-ro", "main");
    let hooks = r.main.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    let _ro = ReadOnly::new(hooks);
    let line = last(&r);
    assert!(
        line.contains("is not installed: ")
            && line.contains("cannot be written")
            && line.contains("5w hook install` where it can be"),
        "{line}"
    );
}

#[test]
fn a_clone_finds_a_non_main_trunk_from_committed_config() {
    // `5w.trunk` is local: a clone has no pin, and its primary checkout is on a
    // branch without .5w.toml. The committed config names the trunk.
    let origin = Repo::uninit("clone-trunk", "master");
    origin.ok(&origin.main, &["init"]);
    origin.ok(&origin.main, &["add", "x"]);
    let first = origin.git(&origin.main, &["rev-list", "--max-parents=0", "HEAD"]);
    let clone = |name: &str| {
        let c = origin.root.join(name);
        origin.git(
            &origin.root,
            &[
                "clone",
                "-q",
                origin.main.to_str().unwrap(),
                c.to_str().unwrap(),
            ],
        );
        origin.git(&c, &["switch", "-q", "-c", "old", &first]);
        assert!(!c.join(".5w.toml").exists());
        c
    };
    // Through origin/HEAD.
    let c = clone("via-head");
    assert_eq!(
        origin.git(&c, &["config", "--default", "-", "5w.trunk"]),
        "-"
    );
    assert!(origin.ok(&c, &["ready"]).contains("x"));
    origin.ok(&c, &["add", "y"]);
    assert!(origin.git(&c, &["show", "master:TASKS.md"]).contains("y"));
    assert!(origin.git(&c, &["branch", "--list", "main"]).is_empty());
    // Without origin/HEAD: the local master carries the config.
    let c = clone("no-head");
    origin.git(&c, &["symbolic-ref", "-d", "refs/remotes/origin/HEAD"]);
    assert!(origin.ok(&c, &["ready"]).contains("x"));
    origin.ok(&c, &["add", "z"]);
    assert!(origin.git(&c, &["show", "master:TASKS.md"]).contains("z"));

    // A main trunk is unchanged.
    let m = Repo::uninit("clone-main", "main");
    m.ok(&m.main, &["init"]);
    m.ok(&m.main, &["add", "x"]);
    let first = m.git(&m.main, &["rev-list", "--max-parents=0", "HEAD"]);
    let c = m.root.join("clone");
    m.git(
        &m.root,
        &["clone", "-q", m.main.to_str().unwrap(), c.to_str().unwrap()],
    );
    m.git(&c, &["switch", "-q", "-c", "old", &first]);
    m.ok(&c, &["add", "y"]);
    assert!(m.git(&c, &["show", "main:TASKS.md"]).contains("y"));
}

#[test]
fn a_clone_without_a_local_trunk_reads_origin_and_names_the_branch_fix() {
    // The trunk exists only as origin/<trunk>: reads see its queue, writes name
    // the local branch to create, and nothing suggests `init`.
    let origin = Repo::uninit("clone-no-local", "master");
    origin.ok(&origin.main, &["init"]);
    origin.ok(&origin.main, &["add", "x"]);
    let first = origin.git(&origin.main, &["rev-list", "--max-parents=0", "HEAD"]);
    let c = origin.root.join("clone");
    origin.git(
        &origin.root,
        &[
            "clone",
            "-q",
            origin.main.to_str().unwrap(),
            c.to_str().unwrap(),
        ],
    );
    origin.git(&c, &["switch", "-q", "-c", "old", &first]);
    origin.git(&c, &["branch", "-q", "-D", "master"]);
    assert!(origin.ok(&c, &["ready"]).contains("x"));
    let msg = origin.refuses(&c, &["add", "y"]);
    assert!(!msg.contains("init"), "{msg}");
    assert!(msg.contains("git branch master origin/master"), "{msg}");
    // Submitting and shipping a branch name the same fix, in one line.
    origin.git(&c, &["branch", "f/x", "origin/master"]);
    for args in [&["submit", "1", "f/x"][..], &["ship", "f/x"]] {
        let msg = origin.refuses(&c, args);
        assert!(
            msg.contains("git branch master origin/master"),
            "{args:?}: {msg}"
        );
    }
    origin.git(&c, &["branch", "master", "origin/master"]);
    origin.ok(&c, &["add", "y"]);
    assert!(origin.git(&c, &["show", "master:TASKS.md"]).contains("y"));
}

#[test]
fn init_off_a_branch_takes_origin_head_and_refuses_a_feature_branch() {
    let origin = Repo::uninit("init-origin", "master");
    let clone = origin.root.join("clone");
    origin.git(
        &origin.root,
        &[
            "clone",
            "-q",
            origin.main.to_str().unwrap(),
            clone.to_str().unwrap(),
        ],
    );
    // A feature branch is not where the queue lives: refused, nothing written.
    origin.git(&clone, &["checkout", "-qb", "f/x"]);
    let msg = origin.refuses(&clone, &["init"]);
    assert!(msg.contains("git switch master"), "{msg}");
    assert!(!clone.join(".5w.toml").exists());
    // An empty FIVEW_TRUNK names no trunk, as everywhere else: still refused.
    let mut c = Command::new(bin5w());
    c.arg("init").current_dir(&clone);
    env(&mut c, &origin.root);
    let msg = refusal(&c.env("FIVEW_TRUNK", "").output().unwrap(), &["init"]);
    assert!(msg.contains("git switch master"), "{msg}");
    assert!(!clone.join(".5w.toml").exists());
    // Detached: origin/HEAD names the trunk.
    origin.git(&clone, &["checkout", "-q", "--detach"]);
    let out = origin.ok(&clone, &["init"]);
    let cfg = std::fs::read_to_string(clone.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"master\""), "{cfg}\n{out}");
    assert!(out.contains("not on master"), "{out}");

    // The remote renamed master to main: after a prune origin/HEAD still names
    // origin/master, which no longer exists, and is ignored.
    origin.git(&origin.main, &["branch", "-m", "master", "main"]);
    let stale = |name: &str| {
        let c = origin.root.join(name);
        origin.git(
            &origin.root,
            &[
                "clone",
                "-q",
                "--no-checkout",
                origin.main.to_str().unwrap(),
                c.to_str().unwrap(),
            ],
        );
        origin.git(
            &c,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/master",
            ],
        );
        c
    };
    let on_main = stale("stale-main");
    origin.git(&on_main, &["checkout", "-q", "main"]);
    let out = origin.ok(&on_main, &["init"]);
    assert!(out.contains("committed on main"), "{out}");
    let detached = stale("stale-detached");
    origin.git(&detached, &["checkout", "-q", "--detach", "origin/main"]);
    origin.git(&detached, &["branch", "-D", "main"]);
    let out = origin.ok(&detached, &["init"]);
    let cfg = std::fs::read_to_string(detached.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"main\""), "{cfg}\n{out}");
}

#[test]
fn a_config_syntax_error_is_a_one_line_refusal_naming_its_line() {
    let r = Repo::new("config-syntax-one-line");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let at = |header: &str| cfg.lines().position(|l| l == header).unwrap() + 1;
    let first = cfg.lines().count() + 1;
    for (text, want) in [
        // A header's ] belongs on its line, not on some later header's.
        (
            cfg.replace("[sections]\n", "[sections\n"),
            format!("config line {}: unclosed [", at("[sections]")),
        ),
        (
            cfg.replace("[levels]\n", "[levels\n"),
            format!("config line {}: unclosed [", at("[levels]")),
        ),
        (
            format!("{cfg}archive = \"DONE.md\n"),
            format!("config line {first}: newline in string"),
        ),
        (
            format!("{cfg}archive = \"\"\"DONE.md\n"),
            "unterminated string".into(),
        ),
        (
            format!("{cfg}archive = '''DONE.md\n"),
            "unterminated string".into(),
        ),
        (
            format!("{cfg}perennial = [\"a\",\n"),
            "unterminated array".into(),
        ),
        (
            format!("{cfg}perennial = [\"a\"\nfile = \"x\"\n"),
            "array".into(),
        ),
        // Text the config supplies is folded into the line.
        (
            format!("{cfg}\"x\\ny\" = 1\n"),
            format!("config line {first}: unknown key review.x\\ny ("),
        ),
        (
            cfg.replace("default_lane = \"agent\"", "default_lane = \"a\\nb\""),
            "default_lane must not hold a control character: \"a\\nb\"".into(),
        ),
    ] {
        std::fs::write(r.main.join(".5w.toml"), &text).unwrap();
        let err = r.refuses(&r.main, &["ready"]);
        assert!(err.contains(&want), "{want:?} in {err:?}");
    }
}

#[test]
fn a_config_linked_outside_the_checkout_is_never_read() {
    let r = Repo::new("config-linked-outside");
    r.ok(&r.main, &["add", "first"]);
    let secret = secret_file(&r);
    std::fs::remove_file(r.main.join(".5w.toml")).unwrap();
    std::os::unix::fs::symlink(&secret, r.main.join(".5w.toml")).unwrap();
    never_shows_the_secret(&r);
    // The fix removes the link and takes the trunk's copy: never a copy through
    // the link, which would bring what it points at into the checkout.
    let err = r.refuses(&r.main, &["ready"]);
    assert!(
        err.contains(".5w.toml is a symlink; 5w does not read through one — replace the link with the file (`rm ")
            && err.contains("checkout main -- .5w.toml`)"),
        "{err}"
    );
    assert!(!err.contains("cp "), "{err}");
    follow_fix_in(&r, &r.main, &err);
    assert!(!r.main.join(".5w.toml").is_symlink());
    assert_eq!(std::fs::read_to_string(&secret).unwrap(), SECRET);
    r.ok(&r.main, &["ready"]);
}

/// A trunk that tracks the config as a link has no copy to restore: its
/// `git checkout` would only bring the link back.
#[test]
fn a_config_the_trunk_tracks_as_a_link_is_not_checked_out_again() {
    let r = Repo::new("config-trunk-linked");
    let path = r.main.join(".5w.toml");
    let cfg = std::fs::read_to_string(&path).unwrap();
    std::fs::write(r.main.join("real.toml"), &cfg).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("real.toml", &path).unwrap();
    r.git(&r.main, &["add", ".5w.toml", "real.toml"]);
    r.git(
        &r.main,
        &["commit", "-qm", "config is a link", "--no-verify"],
    );
    let err = r.refuses(&r.main, &["ready"]);
    assert!(
        err.contains(".5w.toml is a symlink; 5w does not read through one — remove it (`rm ")
            && err.contains("and put the file itself there"),
        "{err}"
    );
    assert!(!err.contains("checkout"), "{err}");
    follow_fix_in(&r, &r.main, &err);
    assert!(!path.is_symlink());
    std::fs::write(&path, &cfg).unwrap();
    r.ok(&r.main, &["ready"]);
}

#[test]
fn a_fifo_device_or_oversized_config_is_refused_not_read() {
    let r = Repo::new("config-fifo");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::remove_file(r.main.join(".5w.toml")).unwrap();
    mkfifo(&r.main.join(".5w.toml"));
    for cmd in [&["ready"][..], &["add", "x"], &["doctor"]] {
        let err = refusal(&r.cli_within(10, &r.main, cmd), cmd);
        assert!(
            err.contains(".5w.toml is not a regular file (a FIFO or device?)"),
            "{cmd:?}: {err}"
        );
    }
    std::fs::remove_file(r.main.join(".5w.toml")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", r.main.join(".5w.toml")).unwrap();
    let err = refusal(&r.cli_within(10, &r.main, &["ready"]), &["ready"]);
    assert!(err.contains(".5w.toml is a symlink"), "{err}");

    // Just over the 1 MB cap, a valid config and comments: refused unread; at
    // the cap, read as ever.
    std::fs::remove_file(r.main.join(".5w.toml")).unwrap();
    let pad = |n: usize| format!("{cfg}#{}\n", "x".repeat(n - cfg.len() - 2));
    std::fs::write(r.main.join(".5w.toml"), pad((1 << 20) + 1)).unwrap();
    let err = refusal(&r.cli_within(10, &r.main, &["ready"]), &["ready"]);
    assert!(
        err.contains(".5w.toml is larger than the 1 MB 5w reads of it"),
        "{err}"
    );
    std::fs::write(r.main.join(".5w.toml"), pad(1 << 20)).unwrap();
    r.ok(&r.main, &["ready"]);
}

#[test]
fn a_config_error_escapes_and_cuts_what_it_echoes() {
    let r = Repo::new("config-echo");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let long = "v".repeat(500);
    for (text, want) in [
        (format!("{cfg}x = {long}\n"), "bad value \"vvvv"),
        (
            format!("{cfg}\"\\u001b[2J{long}\" = 1\n"),
            "unknown key review.\\x1b[2Jvvvv",
        ),
        // A value the names check refuses, and a kind no lane has.
        (
            cfg.replace("file = \"TASKS.md\"", &format!("file = \"/{long}\"")),
            "file must be a relative path inside the checkout, with no .. or .git and not starting with -: \"/vvvv",
        ),
        (
            cfg.replace(
                "file = \"TASKS.md\"",
                &format!("file = \"a\\u001b[2J{long}\""),
            ),
            "file must not hold a control character: \"a\\x1b[2Jvvvv",
        ),
        (
            format!("{cfg}\n[lanes.x]\nkind = \"{long}\"\n"),
            "kind must be agent, restricted, manual or decision, not \"vvvv",
        ),
        (
            format!("{cfg}\n[lanes]\n\"\\u001b[2J{long}\" = 1\n"),
            "bad lane key lanes.\\x1b[2Jvvvv",
        ),
        (
            format!("{cfg}\n[lanes]\n\"\\u001b[2J{long}.kind\" = \"agent\"\n"),
            "lane names are lowercase letters: \\x1b[2Jvvvv",
        ),
    ] {
        std::fs::write(r.main.join(".5w.toml"), &text).unwrap();
        let err = r.refuses(&r.main, &["ready"]);
        assert!(err.contains(want), "{want:?} in {err:?}");
        assert!(!err.contains('\x1b') && !err.contains(&long), "{err:?}");
        assert!(err.len() < 400, "{err:?}");
    }
}

#[test]
fn a_config_value_with_a_control_character_is_a_one_line_refusal_naming_its_key() {
    let r = Repo::new("config-control-char");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let at = |line: &str| cfg.lines().position(|l| l == line).unwrap() + 1;
    for (line, bad, key, extra) in [
        ("trunk = \"main\"", "trunk = \"ma\\nin\"", "trunk", 0),
        ("file = \"TASKS.md\"", "file = \"TAS\\nKS.md\"", "file", 0),
        (
            "archive = \"DONE.md\"",
            "archive = \"DO\\tNE.md\"",
            "archive",
            0,
        ),
        (
            "perennial = []",
            "perennial = [\"re\\nlease\"]",
            "perennial",
            0,
        ),
        (
            "commit_prefix = \"chore(tasks)\"",
            "commit_prefix = \"chore\\r\"",
            "commit_prefix",
            0,
        ),
        (
            "open = \"## Open\"",
            "open = \"## Op\\u0000en\"",
            "sections.open",
            0,
        ),
        (
            "links_file = \".worktree-links\"",
            "links_file = \".work\\ntree-links\"",
            "worktrees.links_file",
            0,
        ),
        (
            "kind = \"restricted\"",
            "kind = \"restricted\"\nsection = \"## Re\\nstricted\"",
            "lanes.restricted.section",
            1,
        ),
    ] {
        std::fs::write(r.main.join(".5w.toml"), cfg.replace(line, bad)).unwrap();
        let want = format!(
            "config line {}: {key} must not hold a control character",
            at(line) + extra
        );
        for cmd in [&["ready"][..], &["ls"], &["doctor"], &["add", "x"]] {
            let err = r.refuses(&r.main, cmd);
            assert!(err.contains(&want), "{cmd:?}: {want:?} in {err:?}");
        }
    }
    // Free text may hold tabs and run to several lines, committed as the queue reads it.
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace(
            "[delegate]\n",
            "[delegate]\nfooter = \"steps:\\n  go {id}\\n\"\n",
        )
        .replace("conventions = []", "conventions = [\"tabs\\tand\\nlines\"]")
        .replace(
            "kind = \"agent\"\n",
            "kind = \"agent\"\nnote = \"one\\ntwo\"\n",
        )
        .replace("1 = \"mechanical", "1 = \"\\tmechanical")
        .replace("\"Tests were run", "\"Tests\\twere run\\n  in full"),
    );
    r.ok(&r.main, &["add", "x", "level:1"]);
    let brief = r.ok(&r.main, &["delegate", "1"]);
    for want in ["one\ntwo", "\tmechanical", "tabs\tand\nlines"] {
        assert!(brief.contains(want), "{want:?} in {brief}");
    }
    assert!(brief.ends_with("steps:\n  go 1\n"), "{brief}");
    let out = r.ok(&r.main, &["review", "--checklist"]);
    assert!(out.contains("Tests\twere run\n  in full"), "{out}");
}

#[test]
fn a_file_archive_or_trunk_outside_the_checkout_or_read_as_an_option_is_refused() {
    let r = Repo::new("config-names");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let at = |line: &str| cfg.lines().position(|l| l == line).unwrap() + 1;
    for (line, bad, key) in [
        ("file = \"TASKS.md\"", "file = \"/tmp/TASKS.md\"", "file"),
        ("file = \"TASKS.md\"", "file = \"../TASKS.md\"", "file"),
        ("file = \"TASKS.md\"", "file = \"q/../../TASKS.md\"", "file"),
        ("file = \"TASKS.md\"", "file = \"-TASKS.md\"", "file"),
        (
            "archive = \"DONE.md\"",
            "archive = \"/tmp/DONE.md\"",
            "archive",
        ),
        (
            "archive = \"DONE.md\"",
            "archive = \"../DONE.md\"",
            "archive",
        ),
        (
            "archive = \"DONE.md\"",
            "archive = \"--output=DONE.md\"",
            "archive",
        ),
        (
            "file = \"TASKS.md\"",
            "file = \".git/hooks/pre-push\"",
            "file",
        ),
        ("file = \"TASKS.md\"", "file = \".GIT/commondir\"", "file"),
        (
            "archive = \"DONE.md\"",
            "archive = \"./.git/config.worktree\"",
            "archive",
        ),
        (
            "archive = \"DONE.md\"",
            "archive = \"sub/.Git/DONE.md\"",
            "archive",
        ),
        (
            "links_file = \".worktree-links\"",
            "links_file = \"../links\"",
            "worktrees.links_file",
        ),
        (
            "links_file = \".worktree-links\"",
            "links_file = \"/etc/passwd\"",
            "worktrees.links_file",
        ),
        (
            "links_file = \".worktree-links\"",
            "links_file = \".git/config\"",
            "worktrees.links_file",
        ),
        (
            "links_file = \".worktree-links\"",
            "links_file = \"-links\"",
            "worktrees.links_file",
        ),
        ("trunk = \"main\"", "trunk = \"-main\"", "trunk"),
        ("trunk = \"main\"", "trunk = \"--upload-pack=x\"", "trunk"),
        ("trunk = \"main\"", "trunk = \"ma..in\"", "trunk"),
        ("trunk = \"main\"", "trunk = \"ma in\"", "trunk"),
    ] {
        std::fs::write(r.main.join(".5w.toml"), cfg.replace(line, bad)).unwrap();
        let want = format!("config line {}: {key} must ", at(line));
        for cmd in [&["ready"][..], &["doctor"], &["add", "x"]] {
            let err = r.refuses(&r.main, cmd);
            assert!(err.contains(&want), "{bad} {cmd:?}: {want:?} in {err:?}");
        }
    }
    // Inside the checkout, a directory included, they read as before.
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("archive = \"DONE.md\"", "archive = \"./docs/DONE.md\"")
            .replace("context = []", "context = [\"plan/\", \"./x.md\"]"),
    )
    .unwrap();
    r.ok(&r.main, &["ready"]);

    // init writes nothing into .git for a config that names a file there.
    for (n, name) in [
        ".git/hooks/pre-push",
        ".git/commondir",
        ".Git/config.worktree",
    ]
    .into_iter()
    .enumerate()
    {
        let r = Repo::uninit(&format!("config-init-dot-git-{n}"), "main");
        let hooks = std::fs::read_dir(r.main.join(".git/hooks"))
            .unwrap()
            .count();
        std::fs::write(r.main.join(".5w.toml"), format!("file = \"{name}\"\n")).unwrap();
        let err = r.refuses(&r.main, &["init"]);
        assert!(
            err.contains("file must be a relative path"),
            "{name}: {err}"
        );
        let at = r.main.join(name.replacen(".Git", ".git", 1));
        assert!(!at.exists(), "{name}: written");
        assert_eq!(
            std::fs::read_dir(r.main.join(".git/hooks"))
                .unwrap()
                .count(),
            hooks,
            "{name}"
        );
    }
}

#[test]
fn a_queue_and_archive_differing_only_in_unicode_case_are_refused() {
    let r = Repo::new("config-file-is-archive-unicode");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("file = \"TASKS.md\"", "file = \"Ärger.md\"")
            .replace("archive = \"DONE.md\"", "archive = \"ärger.md\""),
    )
    .unwrap();
    let err = r.refuses(&r.main, &["ready"]);
    assert!(
        err.contains("file and archive must name two files"),
        "{err}"
    );
}

#[test]
fn a_queue_and_archive_naming_one_file_is_refused() {
    let r = Repo::new("config-file-is-archive");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    for bad in ["archive = \"TASKS.md\"", "archive = \"./tasks.md\""] {
        std::fs::write(
            r.main.join(".5w.toml"),
            cfg.replace("archive = \"DONE.md\"", bad),
        )
        .unwrap();
        for cmd in [&["ready"][..], &["add", "x"]] {
            let err = r.refuses(&r.main, cmd);
            assert!(
                err.contains("file and archive must name two files"),
                "{bad} {cmd:?}: {err}"
            );
        }
    }

    // Committed on the trunk, the queue named by the broken config and the
    // archive by none that passes (so the default, the same file): a repair
    // reads the defaults for both, and the edit lands in the queue.
    let r = Repo::new("config-file-is-archive-committed");
    r.ok(&r.main, &["add", "first"]);
    let cfg = cfg
        .replace("file = \"TASKS.md\"", "file = \"DONE.md\"")
        .replace("archive = \"DONE.md\"", "archive = \"../DONE.md\"");
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(
        &r.main,
        &["commit", "-qam", "break the config", "--no-verify"],
    );
    let head = r.git(&r.main, &["rev-parse", "main"]);
    let out = r.ok(&r.main, &["add", "more"]);
    assert!(out.contains(".5w.toml on main is broken"), "{out}");
    assert_ne!(r.git(&r.main, &["rev-parse", "main"]), head);
    assert!(
        r.git(&r.main, &["show", "main:TASKS.md"]).contains("more"),
        "{out}"
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    let ready = r.cli(&r.main, &["ready"]);
    assert!(
        !String::from_utf8_lossy(&ready.stderr).contains("duplicate ids"),
        "{ready:?}"
    );
}

#[test]
fn a_committed_config_value_with_a_control_character_is_read_by_the_last_one_line_value() {
    // The last: every config since the rename is broken too (a key this 5w does
    // not know), so the last that reads still says TASKS.md.
    for (n, (bad, key, extra)) in [
        ("trunk = \"ma\\nin\"", "trunk", ""),
        ("trunk = \"ma\\tin\"", "trunk", ""),
        ("file = \"QUE\\nUE.md\"", "file", ""),
        ("commit_prefix = \"cho\\tre\"", "commit_prefix", ""),
        ("file = \"QUE\\nUE.md\"", "file", "shiny = 1\n"),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Repo::new(&format!("config-control-char-committed-{n}"));
        let good = std::fs::read_to_string(r.main.join(".5w.toml"))
            .unwrap()
            .replace("file = \"TASKS.md\"", "file = \"QUEUE.md\"")
            + extra;
        std::fs::write(r.main.join(".5w.toml"), &good).unwrap();
        r.git(&r.main, &["mv", "TASKS.md", "QUEUE.md"]);
        r.git(&r.main, &["commit", "-qam", "queue elsewhere"]);
        r.ok(&r.main, &["add", "code"]);
        r.ok(&r.main, &["wt", "new", "f/code"]);
        // The broken config's note goes to stderr, apart from the path.
        let o = r.cli(&r.main, &["wt", "path", "f/code"]);
        let wt = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        r.commit_in(&wt, "code.txt", "x\n");
        r.ok(&r.main, &["submit", "1", "f/code"]);
        let line = match key {
            "trunk" => "trunk = \"main\"",
            "file" => "file = \"QUEUE.md\"",
            _ => "commit_prefix = \"chore(tasks)\"",
        };
        let at = good.lines().position(|l| l == line).unwrap() + 1;
        std::fs::write(r.main.join(".5w.toml"), good.replace(line, bad)).unwrap();
        r.git(
            &r.main,
            &["commit", "-qam", "break the config", "--no-verify"],
        );
        // Where the config is judged, the break is refused in one line.
        let want = format!("config line {at}: {key} must not hold a control character");
        for cmd in [
            &["lint", "HEAD"][..],
            &["ci", "--ref", "HEAD"],
            &["ci", "--branch", "main"],
        ] {
            let err = r.refuses(&r.main, cmd);
            assert!(err.contains(&want), "{bad} {cmd:?}: {want:?} in {err:?}");
            assert!(!err.contains("ma\tin"), "{err:?}");
        }
        // A repair is told by that value, not the default: staged with the
        // checkout's copy still broken, and with it fixed too.
        if extra.is_empty() {
            let broken = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
            std::fs::write(r.main.join(".5w.toml"), &good).unwrap();
            r.git(&r.main, &["add", ".5w.toml"]);
            r.ok(&r.main, &["lint", "--staged"]);
            std::fs::write(r.main.join(".5w.toml"), broken).unwrap();
            r.ok(&r.main, &["lint", "--staged"]);
            r.git(&r.main, &["reset", "-q", "--hard"]);
        }
        // The queue and ship open by the trunk's last value that is one line.
        for cmd in [&["ready"][..], &["show", "1"], &["add", "more"]] {
            let out = r.ok(&r.main, cmd);
            assert!(
                out.contains(".5w.toml on main is broken"),
                "{bad} {cmd:?}: {out}"
            );
        }
        assert!(r.git(&r.main, &["show", "main:QUEUE.md"]).contains("more"));
        r.ok(&r.main, &["accept", "1"]);
        let err = r.refuses(&r.main, &["ship", "f/code", "--sync"]);
        assert!(
            err.contains(
                "edit the refused name quoted in this line in .5w.toml and ship that repair"
            ) && err.contains(&format!("{key} must "))
                && !err.contains("upgrade 5w, or ship the repair"),
            "{bad}: {err}"
        );
    }
}

/// #201: a doc outside the checkout is skipped by every brief and noted by
/// `doctor`; nothing refuses, and nothing outside is read or named.
#[test]
fn a_doc_outside_the_checkout_is_skipped_and_noted_not_refused() {
    let r = Repo::new("config-outside-docs");
    let out = r.root.join("shared");
    std::fs::create_dir_all(&out).unwrap();
    for f in ["STYLE.md", "ABS.md", "README.md"] {
        std::fs::write(out.join(f), "OUTSIDE-SECRET-CONTENT\n").unwrap();
    }
    let abs = out.join("ABS.md");
    let absdir = format!("{}/", out.display());
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let with = |ctx: &str, area: &str| {
        cfg.replace("context = []", &format!("context = {ctx}"))
            .replace(
                "area_docs = [\"README.md\", \"DESIGN.md\"]",
                &format!("area_docs = {area}"),
            )
    };
    let entries = format!(
        "[\"../shared/STYLE.md\", \"../shared/\", {abs:?}, {absdir:?}, \".git/config\", \"README.md\"]"
    );
    let text = with(
        &entries,
        &format!("[\"README.md\", {abs:?}, \"../shared/ABS.md\"]"),
    );
    assert_ne!(text, cfg);
    std::fs::write(r.main.join(".5w.toml"), &text).unwrap();
    std::fs::write(r.main.join("README.md"), "inside\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs outside"]);
    let server = server_of(&r);

    r.ok(
        &r.main,
        &[
            "add",
            "work, see ../shared/STYLE.md",
            "area:core",
            "level:2",
        ],
    );
    // The task's own line quotes its text; nothing else may name the outside.
    let quiet = |name: &str, outp: &str| {
        let outp = &outp
            .lines()
            .filter(|l| !l.contains("work, see"))
            .collect::<Vec<_>>()
            .join("\n");
        for bad in ["OUTSIDE-SECRET-CONTENT", "shared", "ABS.md", "STYLE.md"] {
            assert!(!outp.contains(bad), "{name}: {bad} in {outp}");
        }
    };
    quiet("ready", &r.ok(&r.main, &["ready"]));
    quiet("ls", &r.ok(&r.main, &["ls"]));
    quiet("show", &r.ok(&r.main, &["show", "1"]));
    let brief = r.ok(&r.main, &["delegate", "1"]);
    quiet("delegate", &brief);
    assert!(
        brief.contains("docs: README.md\n") && !brief.contains("refs:"),
        "{brief}"
    );
    quiet("lint", &r.ok(&r.main, &["lint", "HEAD"]));

    // Doctor notes each entry in one line by key and value, and says the same
    // whether or not the file is there.
    let doctor = r.ok(&r.main, &["doctor"]);
    assert!(!doctor.contains("OUTSIDE-SECRET-CONTENT"), "{doctor}");
    let notes: Vec<&str> = doctor
        .lines()
        .filter(|l| l.contains("is skipped by every brief"))
        .collect();
    assert_eq!(notes.len(), 7, "{doctor}");
    for (k, v) in [
        ("delegate.context", "../shared/STYLE.md".to_string()),
        ("delegate.context", abs.display().to_string()),
        ("delegate.context", ".git/config".to_string()),
        ("delegate.area_docs", "../shared/ABS.md".to_string()),
    ] {
        // A long path is cut short in the note.
        let v: String = v.chars().take(100).collect();
        let want = format!("{k} entry \"{v}");
        assert!(notes.iter().any(|l| l.contains(&want)), "{want}: {doctor}");
    }
    std::fs::remove_dir_all(&out).unwrap();
    assert_eq!(r.ok(&r.main, &["doctor"]), doctor);

    // The queue works, a submit lands, and the pre-receive hook takes the push.
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");
    assert_eq!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "main"])
    );
}

/// #201: the one-line note for a doc path escapes what it prints.
#[test]
fn the_skipped_doc_note_escapes_the_value() {
    let r = Repo::new("config-outside-docs-esc");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("context = []", "context = [\"../a\\u202eb.md\"]"),
    )
    .unwrap();
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains("../a\\u{202e}b.md"), "{out}");
    assert!(!out.contains('\u{202e}'), "{out}");
}

/// #201: only a name 5w refuses is mended by editing, never by upgrading; a newer
/// 5w's lane kind, a type error and an unknown key keep the old advice.
#[test]
fn the_repair_message_says_upgrade_only_for_a_break_a_newer_5w_could_read() {
    let edit = "edit the refused name quoted in this line in .5w.toml and ship that repair";
    let old = "upgrade 5w, or ship the repair";
    let r0 = Repo::new("config-repair-advice-probe");
    let cfg = std::fs::read_to_string(r0.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("kind = \"agent\"") && cfg.contains("title_max = 120"));
    for (n, (text, want_edit)) in [
        (
            cfg.replace("file = \"TASKS.md\"", "file = \"/tmp/TASKS.md\""),
            true,
        ),
        (cfg.replace("trunk = \"main\"", "trunk = \"-main\""), true),
        (
            cfg.replace("[sections]\n", "[sections]\nopen = \"## O\\tpen\"\n"),
            true,
        ),
        (
            cfg.replace("kind = \"agent\"", "kind = \"reviewer\""),
            false,
        ),
        (cfg.replace("title_max = 120", "title_max = \"x\""), false),
        (cfg.clone() + "future_key = true\n", false),
        // The advice is for the error quoted, the first one, not for whatever
        // else is wrong in the file.
        (
            cfg.clone() + "[future]\ntext = \"\"\"a\nb\"\"\"\nlist = [\"a\\tb\"]\n",
            false,
        ),
        (
            "future_key = true\n".to_string()
                + &cfg.replace("archive = \"DONE.md\"", "archive = \"/tmp/DONE.md\""),
            false,
        ),
        // The archive's default is a name the file may not take either.
        (
            cfg.replace("file = \"TASKS.md\"", "file = \"DONE.md\"")
                .replace("archive = \"DONE.md\"\n", ""),
            true,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Repo::new(&format!("config-repair-advice-{n}"));
        assert_ne!(text, cfg, "{n}");
        std::fs::write(r.main.join(".5w.toml"), &text).unwrap();
        r.git(&r.main, &["commit", "-qam", "break", "--no-verify"]);
        let out = r.ok(&r.main, &["ready"]);
        assert!(out.contains("is broken"), "{n}: {out}");
        assert_eq!(out.contains(edit), want_edit, "{n}: {out}");
        assert_eq!(out.contains(old), !want_edit, "{n}: {out}");
        assert!(
            !(out.contains(edit)
                && out.contains("upgrading 5w does not help")
                && out.contains(old))
        );
    }
}

/// #201: a doc entry with a control character is skipped and noted, not a
/// refusal of the whole config; the same value for `file` still refuses.
#[test]
fn a_doc_entry_with_a_control_character_is_skipped_not_refused() {
    let r = Repo::new("config-doc-control");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let long = "a".repeat(10_000);
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace(
            "context = []",
            &format!("context = [\"PLAN\\n.md\", \"../{long}\"]"),
        )
        .replace(
            "area_docs = [\"README.md\", \"DESIGN.md\"]",
            "area_docs = [\"README.md\", \"X\\u0007.md\"]",
        ),
    )
    .unwrap();
    r.ok(&r.main, &["add", "w", "area:core"]);
    r.ok(&r.main, &["ready"]);
    let brief = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        !brief.contains("PLAN") && !brief.contains("X\u{7}"),
        "{brief}"
    );
    let doctor = r.ok(&r.main, &["doctor"]);
    let notes: Vec<&str> = doctor
        .lines()
        .filter(|l| l.contains("is skipped by every brief"))
        .collect();
    assert_eq!(notes.len(), 3, "{doctor}");
    assert!(
        notes.iter().any(|l| l.contains("\"PLAN\\n.md\"")),
        "{doctor}"
    );
    assert!(notes.iter().any(|l| l.contains("X\\x07.md")), "{doctor}");
    assert!(notes.iter().all(|l| l.chars().count() < 300), "{doctor}");
    assert!(!doctor.contains(&long), "{doctor}");
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("file = \"TASKS.md\"", "file = \"TA\\nSKS.md\""),
    )
    .unwrap();
    r.refuses(&r.main, &["ready"]);
}

/// #201: an entry `doctor` says no brief cites is cited by none: judged as
/// written, not once joined to the area. Nor does a link lead a brief to `.git`,
/// or tell whether a file outside is there.
#[test]
fn an_area_doc_is_judged_as_written_and_a_link_by_where_it_leads() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("config-area-docs");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let text = cfg
        .replace("context = []", "context = [\"gl/config\", \"docs/\"]")
        .replace(
            "area_docs = [\"README.md\", \"DESIGN.md\"]",
            "area_docs = [\"/shared/ABS.md\", \"/\", \"\", \"DESIGN.md\"]",
        );
    assert_ne!(text, cfg);
    std::fs::write(r.main.join(".5w.toml"), text).unwrap();
    for d in ["core/shared", "docs"] {
        std::fs::create_dir_all(r.main.join(d)).unwrap();
    }
    for f in [
        "core/shared/ABS.md",
        "core/README.md",
        "core/DESIGN.md",
        "docs/index.md",
    ] {
        std::fs::write(r.main.join(f), "x\n").unwrap();
    }
    symlink(".git", r.main.join("gl")).unwrap();
    let outside = r.root.join("outside.md");
    symlink(&outside, r.main.join("docs/README.md")).unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    r.ok(&r.main, &["add", "w", "area:core"]);
    let brief = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        brief.contains("docs: docs/index.md, core/DESIGN.md\n"),
        "{brief}"
    );
    std::fs::write(&outside, "x\n").unwrap();
    assert_eq!(r.ok(&r.main, &["delegate", "1"]), brief);
    let doctor = r.ok(&r.main, &["doctor"]);
    let skipped = doctor.matches("is skipped by every brief").count();
    assert_eq!(skipped, 3, "{doctor}");
    assert!(
        doctor.contains("delegate.context lists gl/config"),
        "{doctor}"
    );
}

/// #201: a brief escapes the doc paths it prints, and a task's body never cites
/// a path in `.git`, however it is cased.
#[test]
fn a_brief_escapes_its_docs_and_never_cites_dot_git_from_a_task_body() {
    let r = Repo::new("config-brief-docs");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("context = []", "context = [\"PL\\u202eAN.md\"]"),
    )
    .unwrap();
    std::fs::write(r.main.join("PL\u{202e}AN.md"), "plan\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs", "--no-verify"]);
    // Git itself refuses to track a .GIT; it is there on disk only.
    std::fs::create_dir_all(r.main.join(".GIT")).unwrap();
    std::fs::write(r.main.join(".GIT/x.md"), "# x\n").unwrap();
    r.ok(
        &r.main,
        &["add", "see .GIT/x.md and .git/config and README.md"],
    );
    let brief = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        brief.contains("PL\\u{202e}AN.md") && !brief.contains('\u{202e}'),
        "{brief}"
    );
    assert!(
        !brief.contains("refs: .GIT") && !brief.contains("refs: .git"),
        "{brief}"
    );
    let refs = brief.lines().find(|l| l.starts_with("refs:")).unwrap_or("");
    assert!(!refs.contains(".GIT") && !refs.contains(".git"), "{brief}");
}

#[test]
fn with_an_allowlist_only_the_repositories_it_names_run() {
    let r = Repo::new("allow");
    let main = std::fs::canonicalize(&r.main).unwrap();
    allowlist(&r, &["# kept by the owner", "/nowhere"]);
    let err = r.refuses(&r.main, &["ready"]);
    assert!(
        err.contains(&format!("{} is not in", main.display())) && err.contains("config/5w/repos"),
        "{err}"
    );
    // Named by its directory, which its worktrees run under too.
    allowlist(&r, &[main.to_str().unwrap()]);
    r.ok(&r.main, &["ready"]);
    r.ok(&r.main, &["wt", "new", "core/x"]);
    r.ok(&r.wt("core/x"), &["ready"]);
    // Or by its git directory.
    allowlist(&r, &[main.join(".git").to_str().unwrap()]);
    r.ok(&r.main, &["ready"]);
    // An empty allowlist names nothing.
    allowlist(&r, &[]);
    r.refuses(&r.main, &["ready"]);
    // `~` alone is the home directory, here the repository's.
    allowlist(&r, &["~"]);
    let mut c = Command::new(bin5w());
    c.arg("ready").current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.env("HOME", &main).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn a_checkout_whose_git_directory_is_kept_elsewhere_is_refused() {
    let r = Repo::new("sepgit");
    // Its own .git is where it should be, and 5w runs from inside it too, as
    // a server's hooks do.
    r.ok(&r.main.join(".git"), &["ready"]);
    // `git init --separate-git-dir`: the checkout's .git is a gitfile naming
    // a git directory elsewhere, whose parent is not the checkout.
    let w = r.root.join("w");
    let store = r.root.join("store");
    std::fs::create_dir_all(&store).unwrap();
    r.git(
        &r.root,
        &[
            "init",
            "-q",
            "-b",
            "main",
            &format!("--separate-git-dir={}", store.join("g.git").display()),
            w.to_str().unwrap(),
        ],
    );
    std::fs::write(w.join("README"), "hi\n").unwrap();
    r.git(&w, &["add", "README"]);
    r.git(&w, &["commit", "-qm", "init"]);
    let head = r.git(&w, &["rev-parse", "HEAD"]);
    let err = r.refuses(&w, &["init"]);
    assert!(
        err.contains("is not the .git directory of the checkout"),
        "{err}"
    );
    assert_eq!(r.git(&w, &["rev-parse", "HEAD"]), head);
    assert_eq!(r.git(&w, &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_dir(&store).unwrap().count(),
        1,
        "5w wrote beside the git directory"
    );
    // A submodule's checkout, whose git directory is kept under its
    // superproject's .git.
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    r.git(
        &r.main,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            up.to_str().unwrap(),
            "sub",
        ],
    );
    let err = r.refuses(&r.main.join("sub"), &["init"]);
    assert!(
        err.contains("is not the .git directory of the checkout"),
        "{err}"
    );
    assert!(!r.main.join("sub/TASKS.md").exists());
}

#[test]
fn with_an_allowlist_a_repository_planted_in_the_checkout_is_refused() {
    let r = Repo::new("plant");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let deep = r.main.join("deep");
    let marker = fsmonitor_repo(&r, &deep);
    let err = r.refuses(&deep, &["doctor"]);
    assert!(err.contains("deep is not in"), "{err}");
    assert!(!marker.exists());
    // So is one a worktree's gitfile names.
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let wt = r.wt("core/x");
    std::fs::write(
        wt.join(".git"),
        format!("gitdir: {}\n", deep.join(".git").display()),
    )
    .unwrap();
    let err = r.refuses(&wt, &["doctor"]);
    assert!(
        err.contains("deep/.git, not a linked worktree of a repository in"),
        "{err}"
    );
    assert!(!marker.exists());
}

/// `5w args` in `cwd`, refused before 5w starts any git process at all: the
/// repository it would run in is checked by reading files, and git started
/// in it would read the config there, `includeIf` and all.
fn refused_before_git(r: &Repo, cwd: &std::path::Path, args: &[&str]) -> String {
    let (path, log) = recording_git(&r.root);
    let _ = std::fs::remove_file(&log);
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(cwd);
    env(&mut c, &r.root);
    let err = refusal(&c.env("PATH", &path).output().unwrap(), args);
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(calls.is_empty(), "{args:?} in {cwd:?} ran git: {calls}");
    err
}

#[test]
fn with_an_allowlist_a_listed_checkout_whose_git_is_a_symlink_is_refused_before_git_runs() {
    let r = Repo::new("dotgitlink");
    r.ok(&r.main, &["add", "first"]);
    r.git(&r.main, &["branch", "core/x"]);
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let installed = r.root.join("installed");
    r.git(
        &evil,
        &[
            "config",
            "5w.install",
            &format!("touch {}", installed.display()),
        ],
    );
    std::fs::rename(r.main.join(".git"), r.root.join("kept.git")).unwrap();
    std::os::unix::fs::symlink(evil.join(".git"), r.main.join(".git")).unwrap();
    // Listed by the checkout, or by its .git: either way the symlink admits nothing.
    for entry in [r.main.clone(), r.main.join(".git")] {
        allowlist(&r, &[entry.to_str().unwrap()]);
        // From the checkout, and from inside its .git, where git takes the
        // directory the symlink leads to for the repository.
        for cwd in [r.main.clone(), r.main.join(".git")] {
            for args in [
                &["doctor"][..],
                &["ready"],
                &["wt", "new", "core/y"],
                &["wt", "install"],
                &["ship", "core/x"],
            ] {
                let err = refused_before_git(&r, &cwd, args);
                assert!(
                    err.contains("config/5w/repos")
                        && (err.contains(".git is a symlink") || err.contains("evil is not in")),
                    "{args:?} in {cwd:?}: {err}"
                );
                assert!(!marker.exists(), "{args:?} in {cwd:?}");
                assert!(!installed.exists(), "{args:?} in {cwd:?}");
            }
        }
    }
    assert!(!r.root.join("wt/core-y").exists());
    // Its own git directory back in place, the same checkout runs.
    std::fs::remove_file(r.main.join(".git")).unwrap();
    std::fs::rename(r.root.join("kept.git"), r.main.join(".git")).unwrap();
    r.ok(&r.main, &["ready"]);
    r.ok(&r.main.join(".git"), &["ready"]);
}

#[test]
fn with_an_allowlist_a_repository_reached_through_the_checkout_is_refused_before_git_runs() {
    let r = Repo::new("reached");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    r.git(&evil, &["worktree", "add", "-q", "-b", "e", "../evil-wt"]);
    let _ = std::fs::remove_file(&marker);
    // A symlink below the listed root, to the other repository.
    std::os::unix::fs::symlink(&evil, r.main.join("sub")).unwrap();
    let err = refused_before_git(&r, &r.main.join("sub"), &["doctor"]);
    assert!(err.contains("evil is not in"), "{err}");
    // A repository the caller made inside the checkout is not the checkout,
    // however deep it is run from.
    let deep = r.main.join("deep");
    let deep_marker = fsmonitor_repo(&r, &deep);
    std::fs::create_dir_all(deep.join("in")).unwrap();
    for cwd in [deep.clone(), deep.join("in"), deep.join(".git")] {
        for args in [&["doctor"][..], &["wt", "new", "core/y"]] {
            let err = refused_before_git(&r, &cwd, args);
            assert!(err.contains("deep is not in"), "{cwd:?}: {err}");
        }
    }
    // A gitfile naming another repository's linked worktree: in a worktree of
    // the listed one, and in a directory of the checkout.
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let wt = r.wt("core/x");
    let other = r.root.join("evil/.git/worktrees/evil-wt");
    for dir in [wt.clone(), r.main.join("fake")] {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".git"), format!("gitdir: {}\n", other.display())).unwrap();
        let err = refused_before_git(&r, &dir, &["doctor"]);
        assert!(
            err.contains("not a linked worktree of a repository in") && err.contains("5w/repos"),
            "{err}"
        );
    }
    // Or naming the listed repository's own git directory, as
    // `--separate-git-dir` leaves one.
    std::fs::write(
        wt.join(".git"),
        format!("gitdir: {}\n", r.main.join(".git").display()),
    )
    .unwrap();
    let err = refused_before_git(&r, &wt, &["doctor"]);
    assert!(err.contains("not a linked worktree"), "{err}");
    assert!(!marker.exists());
    assert!(!deep_marker.exists());
    // Without the allowlist the nested repository is one to run in, as ever.
    std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
    r.ok(&deep, &["init"]);
}

#[test]
fn with_an_allowlist_a_git_that_is_not_a_directory_or_gitfile_is_named_for_what_it_is() {
    let r = Repo::new("oddgit");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let fifo = r.main.join("fifo");
    std::fs::create_dir_all(&fifo).unwrap();
    mkfifo(&fifo.join(".git"));
    let err = refused_before_git(&r, &fifo, &["doctor"]);
    assert!(
        err.contains(".git is a FIFO, not a git directory or gitfile"),
        "{err}"
    );
    // A file that is no gitfile: the refusal names the fix and the allowlist.
    let junk = r.main.join("junk");
    std::fs::create_dir_all(&junk).unwrap();
    std::fs::write(junk.join(".git"), "junk\n").unwrap();
    let err = refused_before_git(&r, &junk, &["doctor"]);
    assert!(
        err.contains("junk/.git is not a gitfile")
            && err.contains("config/5w/repos")
            && err.contains("remove it"),
        "{err}"
    );
    // A gitfile git would refuse as too large is refused too, unread past 1 MB.
    let big = r.main.join("big");
    std::fs::create_dir_all(&big).unwrap();
    let mut text = format!("gitdir: {}", r.main.join(".git").display());
    text.push_str(&"\n".repeat((1 << 20) + 1 - text.len()));
    std::fs::write(big.join(".git"), text).unwrap();
    let err = refused_before_git(&r, &big, &["doctor"]);
    assert!(
        err.contains("is over 1 MB, too large to be a gitfile"),
        "{err}"
    );
}

#[test]
fn with_an_allowlist_a_repository_whose_work_tree_is_elsewhere_is_refused() {
    let r = Repo::new("coreworktree");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let other = r.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    r.git(
        &r.main,
        &["config", "core.worktree", other.to_str().unwrap()],
    );
    for args in [&["doctor"][..], &["ready"], &["wt", "new", "core/x"]] {
        let err = r.refuses(&r.main, args);
        assert!(
            err.contains("sets core.worktree to")
                && err.contains("git config --unset core.worktree"),
            "{args:?}: {err}"
        );
    }
    assert!(!r.root.join("wt/core-x").exists());
    // Naming the checkout that holds it, it is no other work tree.
    r.git(&r.main, &["config", "core.worktree", ".."]);
    r.ok(&r.main, &["ready"]);
    r.git(&r.main, &["config", "--unset", "core.worktree"]);
    r.ok(&r.main, &["ready"]);
    // A value git cannot use fails git's own read: refused, not taken for unset.
    for (key, bad) in [("core.worktree", ""), ("core.bare", "maybe")] {
        r.git(&r.main, &["config", key, bad]);
        let err = r.refuses(&r.main, &["ready"]);
        assert!(
            err.contains("git cannot read")
                && err.contains(".git/config: fatal:")
                && !err.contains("read core.bare")
                && err.contains("the owner fixes it there"),
            "{key}={bad:?}: {err}"
        );
        std::fs::write(
            r.main.join(".git/config"),
            std::fs::read_to_string(r.main.join(".git/config"))
                .unwrap()
                .lines()
                .filter(|l| !l.trim_start().starts_with(key.split('.').nth(1).unwrap()))
                .map(|l| format!("{l}\n"))
                .collect::<String>(),
        )
        .unwrap();
    }
    r.ok(&r.main, &["ready"]);
}

#[test]
fn with_an_allowlist_a_config_worktree_in_the_main_git_directory_is_refused_before_git_runs() {
    let r = Repo::new("cfgwt");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    // The owner turned the extension on (`git sparse-checkout` does); the
    // caller writes the file it reads.
    r.git(&r.main, &["config", "core.repositoryformatversion", "1"]);
    r.git(&r.main, &["config", "extensions.worktreeConfig", "true"]);
    let marker = r.root.join("cfgwt-ran");
    let hook = r.root.join("cfgwt.sh");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        r.main.join(".git/config.worktree"),
        format!("[core]\n\tfsmonitor = {}\n", hook.display()),
    )
    .unwrap();
    for args in [&["doctor"][..], &["ready"], &["wt", "new", "core/x"]] {
        let err = refused_before_git(&r, &r.main, args);
        assert!(
            err.contains(".git/config.worktree is config git may read")
                && err.contains(
                    "moves any setting it keeps into .git/config and empties or removes it"
                ),
            "{args:?}: {err}"
        );
        assert!(!marker.exists(), "{args:?}");
    }
    // An empty one, as a sandbox's read-only stub leaves, is no config; a
    // symlink to an empty one is still refused.
    std::fs::write(r.main.join(".git/config.worktree"), "").unwrap();
    r.ok(&r.main, &["ready"]);
    std::fs::remove_file(r.main.join(".git/config.worktree")).unwrap();
    let empty = r.root.join("empty");
    std::fs::write(&empty, "").unwrap();
    std::os::unix::fs::symlink(&empty, r.main.join(".git/config.worktree")).unwrap();
    let err = refused_before_git(&r, &r.main, &["ready"]);
    assert!(
        err.contains("config.worktree is config git may read"),
        "{err}"
    );
    std::fs::remove_file(r.main.join(".git/config.worktree")).unwrap();
    r.ok(&r.main, &["wt", "new", "core/x"]);
    assert!(!marker.exists());
    // A linked worktree's own, under the git directory's worktrees/, is the owner's.
    let id = r.wt("core/x").file_name().unwrap().to_owned();
    std::fs::write(
        r.main
            .join(".git/worktrees")
            .join(id)
            .join("config.worktree"),
        "[core]\n\tsparseCheckout = false\n",
    )
    .unwrap();
    r.ok(&r.wt("core/x"), &["ready"]);
}

#[test]
fn with_an_allowlist_an_entry_inside_another_listed_checkout_admits_nothing() {
    let r = Repo::new("innerentry");
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    // A repository the owner keeps inside the checkout, listed too; one in
    // the directory the worktrees are in; and one in the default worktree root.
    let vendor = r.main.join("vendor/n");
    let vendor_marker = fsmonitor_repo(&r, &vendor);
    let in_wt_dir = r.root.join("wt/other");
    let wt_dir_marker = fsmonitor_repo(&r, &in_wt_dir);
    let in_default = r.root.join(".repo/other");
    let default_marker = fsmonitor_repo(&r, &in_default);
    let in_old_default = r.root.join("repo-wt/other");
    let old_default_marker = fsmonitor_repo(&r, &in_old_default);
    allowlist(
        &r,
        &[
            r.main.to_str().unwrap(),
            vendor.to_str().unwrap(),
            in_wt_dir.to_str().unwrap(),
            in_default.to_str().unwrap(),
            in_old_default.to_str().unwrap(),
        ],
    );
    for dir in [&vendor, &in_wt_dir, &in_default, &in_old_default] {
        let err = refused_before_git(&r, dir, &["wt", "new", "core/y"]);
        assert!(
            err.contains("lies inside") && err.contains("the owner moves it out"),
            "{dir:?}: {err}"
        );
    }
    // The caller swaps the listed inner directory for a symlink to its own
    // repository, and runs 5w there.
    std::fs::rename(&vendor, r.main.join("vendor/n.old")).unwrap();
    std::os::unix::fs::symlink(&evil, &vendor).unwrap();
    for dir in [&evil, &vendor] {
        for args in [&["wt", "new", "core/y"][..], &["doctor"]] {
            let err = refused_before_git(&r, dir, args);
            // Named by the entry that now leads there, which admits nothing.
            assert!(
                err.contains("vendor/n is in") && err.contains("lies inside"),
                "{dir:?} {args:?}: {err}"
            );
        }
    }
    for m in [
        &marker,
        &vendor_marker,
        &wt_dir_marker,
        &default_marker,
        &old_default_marker,
    ] {
        assert!(!m.exists(), "{m:?}");
    }
    // The outer repository runs, and its doctor names each such entry.
    let out = r.ok(&r.main, &["doctor"]);
    for e in [&vendor, &in_wt_dir, &in_default, &in_old_default] {
        assert!(
            out.contains(&format!(
                "note: {} in {}",
                e.display(),
                r.root.join("config/5w/repos").display()
            )) && out.contains("lies inside this checkout, its worktrees or its worktree root"),
            "{e:?}: {out}"
        );
    }
    // Listed alone, outside any other entry, it runs.
    allowlist(&r, &[in_wt_dir.to_str().unwrap()]);
    r.ok(&in_wt_dir, &["init"]);
}

/// An inner entry that is the owner's symlink still claims what it leads to:
/// a caller who writes only that repository, which no line names by its own
/// path, must not get an entry inside it admitted by swapping it.
#[test]
fn with_an_allowlist_a_symlinked_inner_entry_still_claims_where_it_leads() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("innerlink");
    let ext = r.root.join("ext/repo");
    std::fs::create_dir_all(&ext).unwrap();
    r.git(&ext, &["init", "-q", "-b", "main"]);
    let tree = r.root.join("trees/x");
    r.commit_in(&ext, "f", "1\n");
    r.git(
        &ext,
        &["worktree", "add", "-q", "-b", "x", tree.to_str().unwrap()],
    );
    let vendor = r.main.join("vendor/n");
    std::fs::create_dir_all(r.main.join("vendor")).unwrap();
    symlink(&ext, &vendor).unwrap();
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    for sub in [ext.join("sub"), tree.join("sub")] {
        symlink(&evil, &sub).unwrap();
        allowlist(
            &r,
            &[
                r.main.to_str().unwrap(),
                vendor.to_str().unwrap(),
                sub.to_str().unwrap(),
            ],
        );
        let err = refused_before_git(&r, &evil, &["ready"]);
        assert!(err.contains("lies inside"), "{sub:?}: {err}");
    }
    assert!(!marker.exists());
}

/// #217: with `main` and `entry` listed, `entry` leading to the caller's
/// repository `evil` through a directory of main's: 5w runs in it from
/// nowhere, main runs, and main's doctor names the entry.
fn refused_through_main(r: &Repo, entry: &std::path::Path, evil: &std::path::Path) {
    assert_eq!(
        std::fs::canonicalize(entry).unwrap(),
        std::fs::canonicalize(evil).unwrap()
    );
    allowlist(r, &[r.main.to_str().unwrap(), entry.to_str().unwrap()]);
    for dir in [evil, entry] {
        for args in [&["ready"][..], &["wt", "new", "core/y"]] {
            let err = refused_before_git(r, dir, args);
            assert!(
                err.contains(&format!("{} is in", entry.display()))
                    && err.contains(&format!("passes through {},", r.main.display())),
                "{dir:?} {args:?}: {err}"
            );
        }
    }
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        out.contains(&format!("note: {} in", entry.display()))
            && out.contains("passes through this checkout"),
        "{out}"
    );
}

#[test]
fn with_an_allowlist_an_owners_symlink_into_a_listed_checkout_cannot_be_swapped() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("swap");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let vendor = r.main.join("vendor/n");
    let vendor_marker = fsmonitor_repo(&r, &vendor);
    let a = r.root.join("a");
    symlink(&vendor, &a).unwrap();
    allowlist(&r, &[r.main.to_str().unwrap(), a.to_str().unwrap()]);
    for dir in [&vendor, &a] {
        let err = refused_before_git(&r, dir, &["ready"]);
        assert!(err.contains("lies inside"), "{err}");
    }
    refused_before_git(&r, &evil, &["ready"]);
    std::fs::rename(&vendor, r.main.join("vendor/n.old")).unwrap();
    symlink(&evil, &vendor).unwrap();
    refused_through_main(&r, &a, &evil);
    assert!(!marker.exists() && !vendor_marker.exists());
}

/// The same swap under one of main's worktrees, which its records name.
#[test]
fn with_an_allowlist_an_owners_symlink_into_a_worktree_cannot_be_swapped() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("swapwt");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let tree = r.root.join("trees/x");
    r.git(
        &r.main,
        &["worktree", "add", "-q", "-b", "x", tree.to_str().unwrap()],
    );
    symlink(&evil, tree.join("n")).unwrap();
    let a = r.root.join("a");
    symlink(tree.join("n"), &a).unwrap();
    refused_through_main(&r, &a, &evil);
    assert!(!marker.exists());
}

#[test]
fn with_an_allowlist_a_chain_of_symlinks_through_a_listed_checkout_admits_nothing() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("swapchain");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    std::fs::create_dir_all(r.main.join("vendor")).unwrap();
    symlink("../../evil", r.main.join("vendor/n")).unwrap();
    let links = r.root.join("links");
    std::fs::create_dir_all(&links).unwrap();
    // A link to a link, relative, then into the checkout.
    symlink("two", links.join("one")).unwrap();
    symlink("../repo/vendor/n", links.join("two")).unwrap();
    refused_through_main(&r, &links.join("one"), &evil);
    // A directory in the middle of the entry's own path is the link.
    symlink(r.main.join("vendor"), links.join("dir")).unwrap();
    refused_through_main(&r, &links.join("dir/n"), &evil);
    // One in the middle of a link's target.
    symlink("dir/n", links.join("mid")).unwrap();
    refused_through_main(&r, &links.join("mid"), &evil);
    // Through the checkout and out by `..`: where that leads is the caller's.
    std::fs::create_dir_all(r.root.join("other/z")).unwrap();
    symlink(r.root.join("other/z"), r.main.join("up")).unwrap();
    symlink(&evil, r.root.join("other/n")).unwrap();
    symlink("../repo/up/../n", links.join("back")).unwrap();
    refused_through_main(&r, &links.join("back"), &evil);
    assert!(!marker.exists());
}

/// The control: an owner's symlinks that pass through no listed checkout
/// admit as ever.
#[test]
fn with_an_allowlist_an_owners_symlink_outside_every_listed_checkout_admits() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("swapcontrol");
    let ext = r.root.join("ext/n");
    std::fs::create_dir_all(&ext).unwrap();
    r.git(&ext, &["init", "-q", "-b", "main"]);
    r.commit_in(&ext, "f", "1\n");
    r.ok(&ext, &["init"]);
    let links = r.root.join("links");
    std::fs::create_dir_all(&links).unwrap();
    symlink("two", links.join("one")).unwrap();
    symlink("../ext/./n", links.join("two")).unwrap();
    symlink(r.root.join("ext"), links.join("dir")).unwrap();
    symlink("../links/dir/../ext/n", links.join("back")).unwrap();
    // Main listed twice, by itself and by a link to it: one repository.
    symlink(&r.main, links.join("main")).unwrap();
    for name in ["one", "two", "dir/n", "back"] {
        let entry = links.join(name);
        allowlist(
            &r,
            &[
                r.main.to_str().unwrap(),
                links.join("main").to_str().unwrap(),
                entry.to_str().unwrap(),
            ],
        );
        for dir in [&ext, &entry, &r.main] {
            r.ok(dir, &["ready"]);
        }
    }
}

/// #237: a repository of the caller's at `evil`, led to by a symlink in a
/// worktree of main's that the owner added at `trees/x`, outside every
/// worktree root; and `a`, the owner's symlink through that worktree.
fn entry_through_a_hand_made_worktree(r: &Repo) -> (PathBuf, PathBuf, PathBuf) {
    use std::os::unix::fs::symlink;
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(r, &evil);
    let tree = r.root.join("trees/x");
    r.git(
        &r.main,
        &["worktree", "add", "-q", "-b", "x", tree.to_str().unwrap()],
    );
    symlink(&evil, tree.join("n")).unwrap();
    let a = r.root.join("a");
    symlink(tree.join("n"), &a).unwrap();
    (evil, marker, a)
}

/// Another listed repository, that has nothing to do with main.
fn bystander(r: &Repo) -> PathBuf {
    let other = r.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    r.git(&other, &["init", "-q", "-b", "main"]);
    r.commit_in(&other, "f", "1\n");
    r.ok(&other, &["init"]);
    other
}

/// Whether `out` says that `what` cannot be read, by a real path or the scratch
/// directory's own, which differ where the temporary directory is a symlink.
fn names_unread(r: &Repo, out: &str, what: &std::path::Path) -> bool {
    let tail = what.strip_prefix(&r.root).unwrap().display();
    out.contains("it cannot read ") && out.contains(&format!("/{tail} ("))
}

/// `entry` is refused from `dir` since main's territory is unknown: the
/// refusal names main and what cannot be read.
fn refused_as_unknown(
    r: &Repo,
    dir: &std::path::Path,
    entry: &std::path::Path,
    what: &std::path::Path,
) {
    let err = refused_before_git(r, dir, &["ready"]);
    assert!(
        err.contains(&format!("{} is in", entry.display()))
            && err.contains(&format!("but so is {},", r.main.display()))
            && names_unread(r, &err, what),
        "{dir:?}: {err}"
    );
}

/// The caller owns the checkout: with it unreadable, its worktrees are not
/// known, and that is not the same as none.
#[test]
fn with_an_allowlist_a_root_made_unreadable_does_not_drop_its_worktrees() {
    let r = Repo::new("root000");
    let (evil, marker, a) = entry_through_a_hand_made_worktree(&r);
    let other = bystander(&r);
    r.git(
        &other,
        &["worktree", "add", "-q", "-b", "o", "../other-tree"],
    );
    let entries = [&r.main, &a, &other].map(|p| p.to_str().unwrap());
    allowlist(&r, &entries);
    let err = refused_before_git(&r, &evil, &["ready"]);
    assert!(err.contains("passes through"), "{err}");
    let dotgit = r.main.join(".git");
    {
        let Some(_mode) = ReadOnly::unreadable(r.main.clone()) else {
            eprintln!("skipped: root reads a directory whatever its mode");
            return;
        };
        refused_as_unknown(&r, &evil, &a, &dotgit);
        refused_as_unknown(&r, &a, &a, &dotgit);
        // So is every other entry, one that has nothing to do with it too,
        // and from its worktree as well.
        refused_as_unknown(&r, &other, &other, &dotgit);
        refused_as_unknown(&r, &r.root.join("other-tree"), &other, &dotgit);
        let out = r.ok(&other, &["pending"]);
        for e in [&a, &other] {
            assert!(
                out.contains(&format!("not read: {} is in", e.display())),
                "{out}"
            );
        }
        assert!(!out.contains("nothing waits"), "{out}");
    }
    r.ok(&other, &["ready"]);
    r.ok(&r.main, &["ready"]);
    assert!(!marker.exists());
}

/// No mode is involved, so this holds for root too: worktree records that
/// cannot be read, for any reason but that they are not there.
#[test]
fn with_an_allowlist_worktree_records_that_cannot_be_read_refuse_the_other_entries() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("records");
    let (evil, marker, a) = entry_through_a_hand_made_worktree(&r);
    allowlist(&r, &[r.main.to_str().unwrap(), a.to_str().unwrap()]);
    let records = r.main.join(".git/worktrees");
    let gitdir = records.join("x/gitdir");
    let kept = r.root.join("kept");
    // One record.
    std::fs::rename(&gitdir, &kept).unwrap();
    symlink("gitdir", &gitdir).unwrap();
    refused_as_unknown(&r, &evil, &a, &gitdir);
    // Main runs, and its doctor says so.
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        out.contains(&format!("note: {} is in", a.display())) && names_unread(&r, &out, &gitdir),
        "{out}"
    );
    std::fs::remove_file(&gitdir).unwrap();
    // One that would hang the read.
    mkfifo(&gitdir);
    let err = refusal(&r.cli_within(20, &evil, &["ready"]), &["ready"]);
    assert!(names_unread(&r, &err, &gitdir), "{err}");
    std::fs::remove_file(&gitdir).unwrap();
    // One left empty, as by a full disk, and one cut short.
    for text in ["\n", "/tre"] {
        std::fs::write(&gitdir, text).unwrap();
        refused_as_unknown(&r, &evil, &a, &gitdir);
    }
    std::fs::remove_file(&gitdir).unwrap();
    std::fs::rename(&kept, &gitdir).unwrap();
    // All of them.
    std::fs::rename(&records, &kept).unwrap();
    symlink("worktrees", &records).unwrap();
    refused_as_unknown(&r, &evil, &a, &records);
    std::fs::remove_file(&records).unwrap();
    std::fs::rename(&kept, &records).unwrap();
    let err = refused_before_git(&r, &evil, &["ready"]);
    assert!(err.contains("passes through"), "{err}");
    assert!(!marker.exists());
}

/// A bare repository's records are in it, not in a `.git`.
#[test]
fn with_an_allowlist_a_bare_repository_whose_records_cannot_be_read_refuses_the_other_entries() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("barerecords");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let bare = r.root.join("server.git");
    let (main, to) = (r.main.to_str().unwrap(), bare.to_str().unwrap());
    r.git(&r.root, &["clone", "-q", "--bare", main, to]);
    let tree = r.root.join("trees/x");
    r.git(
        &bare,
        &["worktree", "add", "-q", "-b", "x", tree.to_str().unwrap()],
    );
    symlink(&evil, tree.join("n")).unwrap();
    let entry = tree.join("n");
    allowlist(&r, &[to, entry.to_str().unwrap()]);
    let err = refused_before_git(&r, &evil, &["ready"]);
    assert!(err.contains("lies inside"), "{err}");
    let records = bare.join("worktrees");
    std::fs::rename(&records, r.root.join("kept")).unwrap();
    symlink("worktrees", &records).unwrap();
    let err = refused_before_git(&r, &evil, &["ready"]);
    assert!(
        err.contains(&format!("but so is {to},")) && names_unread(&r, &err, &records),
        "{err}"
    );
    assert!(!marker.exists());
}

/// The record names `trees/x`; `trees` is since a symlink to `data`.
#[test]
fn with_an_allowlist_a_worktree_is_claimed_where_its_record_leads_too() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("recordlink");
    let (evil, marker, _) = entry_through_a_hand_made_worktree(&r);
    let data = r.root.join("data");
    std::fs::rename(r.root.join("trees"), &data).unwrap();
    let hop = r.root.join("hop");
    std::fs::create_dir_all(&hop).unwrap();
    symlink(&data, hop.join("to")).unwrap();
    symlink("hop/to", r.root.join("trees")).unwrap();
    let b = r.root.join("b");
    symlink(data.join("x/n"), &b).unwrap();
    refused_through_main(&r, &b, &evil);
    // An entry in it that is no symlink.
    let inside = data.join("x/inner");
    let inner_marker = fsmonitor_repo(&r, &inside);
    allowlist(&r, &[r.main.to_str().unwrap(), inside.to_str().unwrap()]);
    let err = refused_before_git(&r, &inside, &["ready"]);
    assert!(err.contains("lies inside"), "{err}");
    // Where it leads is hidden by the mode of a directory on the way.
    allowlist(&r, &[r.main.to_str().unwrap(), b.to_str().unwrap()]);
    match ReadOnly::unreadable(hop) {
        Some(_mode) => {
            let tree = r.root.join("trees/x");
            refused_as_unknown(&r, &evil, &b, &tree);
        }
        None => eprintln!("skipped the mode: root reads a directory whatever its mode"),
    }
    assert!(!marker.exists() && !inner_marker.exists());
}

/// Linux alone: macOS's filesystems hold no such name.
#[cfg(target_os = "linux")]
#[test]
fn with_an_allowlist_a_worktree_whose_path_is_not_utf8_is_claimed() {
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    let r = Repo::new("recordbytes");
    let (evil, marker, _) = entry_through_a_hand_made_worktree(&r);
    let tree = r
        .root
        .join("trees")
        .join(std::ffi::OsStr::from_bytes(b"\xff"));
    std::fs::rename(r.root.join("trees/x"), &tree).unwrap();
    let mut record = tree.join(".git").as_os_str().as_bytes().to_vec();
    record.push(b'\n');
    std::fs::write(r.main.join(".git/worktrees/x/gitdir"), record).unwrap();
    let b = r.root.join("b");
    symlink(tree.join("n"), &b).unwrap();
    allowlist(&r, &[r.main.to_str().unwrap(), b.to_str().unwrap()]);
    let err = refused_before_git(&r, &evil, &["ready"]);
    assert!(
        err.contains(&format!("passes through {},", r.main.display())),
        "{err}"
    );
    assert!(!marker.exists());
}

/// The control: what is not there refuses no other entry — a listed repository
/// that was removed, a worktree whose directory was, also with a file where its
/// parent was, a file among the records.
/// An entry that is a symlink loop is there, and leads nowhere 5w can tell.
#[test]
fn with_an_allowlist_a_listed_repository_that_is_gone_refuses_no_other() {
    let r = Repo::new("gone");
    let other = bystander(&r);
    let tree = r.root.join("trees/x");
    r.git(
        &r.main,
        &["worktree", "add", "-q", "-b", "x", tree.to_str().unwrap()],
    );
    std::fs::remove_dir_all(r.root.join("trees")).unwrap();
    std::fs::create_dir_all(r.main.join(".git/worktrees/empty")).unwrap();
    std::fs::write(r.main.join(".git/worktrees/stray"), "").unwrap();
    let gone = r.root.join("mnt/gone");
    let entries = [&r.main, &other, &gone].map(|p| p.to_str().unwrap());
    allowlist(&r, &entries);
    r.ok(&other, &["ready"]);
    r.ok(&r.main, &["ready"]);
    std::fs::write(r.root.join("trees"), "").unwrap();
    r.ok(&other, &["ready"]);
    // Its mount point, with nothing mounted.
    std::fs::create_dir_all(&gone).unwrap();
    r.ok(&other, &["ready"]);
    std::fs::remove_dir(&gone).unwrap();
    std::os::unix::fs::symlink("gone", &gone).unwrap();
    let err = refused_before_git(&r, &other, &["ready"]);
    assert!(
        err.contains(&format!("but so is {},", gone.display())) && names_unread(&r, &err, &gone),
        "{err}"
    );
}

/// Through main and into `ext`, both listed: inside is what is said, and the
/// doctor of each names the entry.
#[test]
fn with_an_allowlist_an_entry_through_one_checkout_and_inside_another_is_named_for_both() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("twoouters");
    let ext = bystander(&r);
    let n = ext.join("n");
    let marker = fsmonitor_repo(&r, &n);
    symlink(&n, r.main.join("link")).unwrap();
    let a = r.root.join("a");
    symlink(r.main.join("link"), &a).unwrap();
    let entries = [&r.main, &ext, &a].map(|p| p.to_str().unwrap());
    allowlist(&r, &entries);
    let err = refused_before_git(&r, &a, &["ready"]);
    assert!(
        err.contains(&format!("lies inside {},", ext.display())),
        "{err}"
    );
    assert!(!marker.exists());
    for (outer, how) in [(&r.main, "passes through"), (&ext, "lies inside")] {
        let out = r.ok(outer, &["doctor"]);
        assert!(
            out.contains(&format!("note: {} in", a.display()))
                && out.contains(&format!("{how} this checkout")),
            "{outer:?}: {out}"
        );
    }
}

#[test]
fn with_an_allowlist_a_refusal_names_the_outer_entry_as_listed_not_where_it_leads() {
    let r = Repo::new("innername");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let sub_marker = fsmonitor_repo(&r, &evil.join("sub"));
    let vendor = r.main.join("vendor/n");
    std::fs::create_dir_all(r.main.join("vendor")).unwrap();
    std::os::unix::fs::symlink(&evil, &vendor).unwrap();
    let sub = vendor.join("sub");
    allowlist(
        &r,
        &[
            vendor.to_str().unwrap(),
            sub.to_str().unwrap(),
            r.main.to_str().unwrap(),
        ],
    );
    let err = refused_before_git(&r, &sub, &["ready"]);
    assert!(
        err.contains(&format!("lies inside {},", vendor.display())),
        "{err}"
    );
    assert!(!marker.exists() && !sub_marker.exists());
}

#[test]
fn with_an_allowlist_an_inner_entry_in_its_place_still_claims_its_worktrees() {
    let r = Repo::new("innerclaims");
    let vendor = r.main.join("vendor/n");
    std::fs::create_dir_all(&vendor).unwrap();
    r.git(&vendor, &["init", "-q", "-b", "main"]);
    r.commit_in(&vendor, "f", "1\n");
    let tree = r.root.join("side/x");
    r.git(
        &vendor,
        &["worktree", "add", "-q", "-b", "x", tree.to_str().unwrap()],
    );
    let inside = tree.join("inner");
    let marker = fsmonitor_repo(&r, &inside);
    allowlist(
        &r,
        &[
            r.main.to_str().unwrap(),
            vendor.to_str().unwrap(),
            inside.to_str().unwrap(),
        ],
    );
    let refused = || {
        let err = refused_before_git(&r, &inside, &["ready"]);
        assert!(
            err.contains("side/x/inner is in") && err.contains("lies inside"),
            "{err}"
        );
    };
    refused();
    // Whatever the caller does to the worktree's own gitfile.
    std::fs::remove_file(tree.join(".git")).unwrap();
    refused();
    assert!(!marker.exists());
}

#[test]
fn with_an_allowlist_the_listed_repository_runs_however_it_is_reached() {
    let r = Repo::new("honest");
    // Listed through a symlinked parent above the checkout, run from the
    // real path and from the linked one.
    let alias = r.root.join("alias");
    std::os::unix::fs::symlink(&r.root, &alias).unwrap();
    allowlist(&r, &[alias.join("repo").to_str().unwrap()]);
    assert!(
        alias.join("repo/.git").is_dir(),
        "the checkout is at <root>/repo"
    );
    r.ok(&r.main, &["ready"]);
    r.ok(&alias.join("repo"), &["ready"]);
    // A subdirectory, the git directory itself, and its hooks directory.
    std::fs::create_dir_all(r.main.join("a/b")).unwrap();
    r.ok(&r.main.join("a/b"), &["ready"]);
    r.ok(&r.main.join(".git"), &["ready"]);
    r.ok(&r.main.join(".git/hooks"), &["ready"]);
    // Its linked worktrees, and a subdirectory of one.
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["wt", "new", "core/x"]);
    let wt = r.wt("core/x");
    r.ok(&wt, &["ready"]);
    std::fs::create_dir_all(wt.join("deep")).unwrap();
    r.ok(&wt.join("deep"), &["doctor"]);
    r.ok(&wt, &["wt", "new", "core/y"]);
    // A worktree's gitfile that names its git directory relatively.
    let named = std::fs::read_to_string(wt.join(".git")).unwrap();
    let named = std::path::Path::new(named.trim().strip_prefix("gitdir: ").unwrap());
    let rel = named.strip_prefix(&r.root).unwrap();
    assert_eq!(wt.parent().unwrap().parent().unwrap(), r.root);
    std::fs::write(
        wt.join(".git"),
        format!("gitdir: ../../{}\n", rel.display()),
    )
    .unwrap();
    r.ok(&wt, &["ready"]);
    // A bare repository listed by its directory, run inside it.
    let bare = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    allowlist(&r, &[bare.to_str().unwrap()]);
    r.ok(&bare, &["ready"]);
    r.refuses(&r.main, &["ready"]);
}

#[test]
fn a_main_git_directory_that_names_another_common_directory_is_refused() {
    let r = Repo::new("commondir");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    std::fs::write(
        r.main.join(".git/commondir"),
        format!("{}\n", evil.join(".git").display()),
    )
    .unwrap();
    let err = r.refuses(&r.main, &["doctor"]);
    assert!(
        err.contains(".git/commondir") && err.contains("remove it"),
        "{err}"
    );
    assert!(!marker.exists());
}

#[test]
fn a_committed_name_outside_the_checkout_or_read_as_an_option_is_never_used_by_a_repair() {
    // Committed on the trunk, so queue commands and ship open in repair mode and
    // read the broken config's names: one 5w refuses is read as the last config
    // whose value passes says it (here the default's DONE.md and main).
    for (n, bad) in [
        "archive = \"{outside}/sub/DONE.md\"",
        "archive = \"../outside/DONE.md\"",
        "archive = \".git/DONE.md\"",
        "file = \"../outside/TASKS.md\"",
        "trunk = \"--output={outside}/pwned\"",
        "trunk = \"-main\"",
    ]
    .into_iter()
    .enumerate()
    {
        let r = Repo::new(&format!("config-bad-name-committed-{n}"));
        let outside = r.root.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let bad = bad.replace("{outside}", &outside.display().to_string());
        let key = bad.split(' ').next().unwrap();
        r.ok(&r.main, &["add", "first"]);
        r.ok(&r.main, &["add", "code"]);
        r.ok(&r.main, &["wt", "new", "f/code"]);
        let o = r.cli(&r.main, &["wt", "path", "f/code"]);
        let wt = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        r.commit_in(&wt, "code.txt", "x\n");
        r.ok(&r.main, &["submit", "2", "f/code"]);
        let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
        let line = cfg
            .lines()
            .find(|l| l.starts_with(&format!("{key} = ")))
            .unwrap();
        std::fs::write(r.main.join(".5w.toml"), cfg.replace(line, &bad)).unwrap();
        r.git(
            &r.main,
            &["commit", "-qam", "break the config", "--no-verify"],
        );
        let (path, trace) = recording_git(&r.root);
        let run = |args: &[&str]| {
            let mut c = Command::new(bin5w());
            c.args(args).current_dir(&r.main);
            env(&mut c, &r.root);
            c.env("PATH", &path);
            let o = c.output().unwrap();
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            )
        };
        let outs: Vec<_> = [
            &["ready"][..],
            &["done", "1", "--self"],
            &["archive"],
            &["add", "more"],
            &["accept", "2"],
            &["ship", "f/code", "--sync"],
        ]
        .map(|cmd| (cmd, run(cmd)))
        .into();
        assert_eq!(
            std::fs::read_dir(&outside).unwrap().count(),
            0,
            "{bad}: written outside"
        );
        assert!(!r.main.join(".git/DONE.md").exists(), "{bad}");
        let git = std::fs::read_to_string(&trace).unwrap();
        assert!(
            !git.contains("outside") && !git.contains(".git/DONE.md") && !git.contains(" -main"),
            "{bad}: reached git:\n{git}"
        );
        for (cmd, out) in &outs {
            assert!(
                out.contains(".5w.toml on main is broken"),
                "{bad} {cmd:?}: {out}"
            );
        }
        // The row went where the last config that passes keeps it.
        assert!(
            r.git(&r.main, &["show", "main:DONE.md"]).contains("first"),
            "{bad}"
        );
        assert!(
            r.git(&r.main, &["show", "main:TASKS.md"]).contains("more"),
            "{bad}"
        );
    }
}

/// A script that touches the returned marker, and the marker.
fn touching_hook(r: &Repo, name: &str) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let marker = r.root.join(format!("{name}-ran"));
    let hook = r.root.join(format!("{name}.sh"));
    std::fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    (hook, marker)
}

#[test]
fn config_the_environment_injects_never_runs_in_a_git_call() {
    let r = Repo::new("envconfig");
    let (hook, marker) = touching_hook(&r, "envhook");
    let hook = hook.to_str().unwrap();
    let quoted = format!("'core.fsmonitor'='{hook}'");
    let settings: [Vec<(&str, &str)>; 2] = [
        vec![
            ("GIT_CONFIG_COUNT", "1"),
            ("GIT_CONFIG_KEY_0", "core.fsmonitor"),
            ("GIT_CONFIG_VALUE_0", hook),
        ],
        vec![("GIT_CONFIG_PARAMETERS", quoted.as_str())],
    ];
    for env_vars in &settings {
        let run = |mut c: Cmd| {
            env(&mut c, &r.root);
            c.current_dir(&r.main).envs(env_vars.iter().copied());
            c.output().unwrap()
        };
        // The environment does what it says to git itself ...
        let mut g = Command::new("git");
        g.args(["status", "--porcelain"]);
        run(g);
        assert!(
            marker.exists(),
            "git ignored {env_vars:?}: nothing to prove"
        );
        std::fs::remove_file(&marker).unwrap();
        // ... and not to the git 5w runs.
        for args in [&["doctor"][..], &["ready"], &["wt", "ls"]] {
            let mut c = Command::new(bin5w());
            c.args(args);
            let o = run(c);
            let err = String::from_utf8_lossy(&o.stderr);
            assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {err}");
            assert!(!marker.exists(), "5w {args:?} ran {env_vars:?}: {err}");
        }
    }
}

/// An identity handed to git only through `GIT_CONFIG_GLOBAL`, as direnv or a
/// CI job does, is the one 5w's commits are made with.
#[test]
fn an_identity_from_git_config_global_makes_the_queue_commits() {
    let r = Repo::uninit("globalident", "main");
    let global = r.root.join("ci-gitconfig");
    std::fs::write(&global, "[user]\n\tname = ci\n\temail = ci@example.com\n").unwrap();
    let run = |args: &[&str]| {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        for k in [
            "GIT_AUTHOR_NAME",
            "GIT_AUTHOR_EMAIL",
            "GIT_COMMITTER_NAME",
            "GIT_COMMITTER_EMAIL",
        ] {
            c.env_remove(k);
        }
        c.env("GIT_CONFIG_GLOBAL", &global);
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stderr).to_string();
        assert!(o.status.success(), "5w {args:?}: {out}");
    };
    run(&["init"]);
    run(&["add", "one"]);
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%an %ae"]),
        "ci ci@example.com"
    );
}

/// `GIT_CONFIG` points every `git config` read and write at the file it names:
/// a parent recorded by `wt new` goes in the repository's own config.
#[test]
fn git_config_in_the_environment_redirects_no_config_write() {
    let r = Repo::new("gitconfigenv");
    let victim = r.root.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let elsewhere = victim.join("config");
    // git itself honours it.
    let mut g = Command::new("git");
    g.args(["config", "x.y", "z"]).current_dir(&r.main);
    env(&mut g, &r.root);
    g.env("GIT_CONFIG", &elsewhere);
    assert!(g.output().unwrap().status.success());
    assert!(
        elsewhere.exists(),
        "git ignored GIT_CONFIG: nothing to prove"
    );
    std::fs::remove_file(&elsewhere).unwrap();
    let mut c = Command::new(bin5w());
    c.args(["wt", "new", "f/a"]).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("GIT_CONFIG", &elsewhere);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!elsewhere.exists(), "5w wrote the config GIT_CONFIG named");
    assert_eq!(
        r.git(&r.main, &["config", "git-town-branch.f/a.parent"]),
        "main"
    );
}

/// `GIT_TRACE` and its kin name a file git appends to: never one 5w's git writes.
#[test]
fn git_trace_in_the_environment_writes_nothing() {
    let r = Repo::new("gittraceenv");
    let victim = r.root.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let vars = [
        "GIT_TRACE",
        "GIT_TRACE_SETUP",
        "GIT_TRACE_PERFORMANCE",
        "GIT_TRACE2",
        "GIT_TRACE2_EVENT",
        "GIT_TRACE2_PERF",
    ];
    let mut c = Command::new(bin5w());
    c.args(["doctor"]).current_dir(&r.main);
    env(&mut c, &r.root);
    for v in vars {
        c.env(v, victim.join(v));
    }
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let written: Vec<_> = std::fs::read_dir(&victim).unwrap().flatten().collect();
    assert!(written.is_empty(), "{written:?}");
}

/// A sandbox that hands git `safe.directory` through `GIT_CONFIG_COUNT`, for a
/// checkout another user owns, still has 5w work there; without it the
/// refusal names the cause and the fix.
#[test]
fn safe_directory_from_the_environment_still_opens_a_repository_owned_by_another() {
    // A quote in its path, which git's message also quotes with.
    let r = Repo::new("safedir'q");
    let run = |extra: &[(&str, &str)]| {
        let mut c = Command::new(bin5w());
        c.args(["doctor"]).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
            .envs(extra.iter().copied());
        c.output().unwrap()
    };
    let o = run(&[
        ("GIT_CONFIG_COUNT", "1"),
        ("GIT_CONFIG_KEY_0", "safe.directory"),
        ("GIT_CONFIG_VALUE_0", "*"),
    ]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let fix = format!(
        "git config --global --add safe.directory '{}'",
        r.main.display().to_string().replace('\'', r"'\''")
    );
    let e = refusal(&run(&[]), &["doctor"]);
    assert!(e.contains("dubious ownership") && e.contains(&fix), "{e}");
    // In whatever language the user's git speaks.
    let e = refusal(
        &run(&[("LC_ALL", "en_US.UTF-8"), ("LANGUAGE", "de")]),
        &["doctor"],
    );
    assert!(e.contains("dubious ownership") && e.contains(&fix), "{e}");
    // A count far past the pairs there is read as git reads it: from 0, up to
    // the first pair missing. Promptly, and the one past the gap is not taken.
    let start = std::time::Instant::now();
    let huge = [
        ("GIT_CONFIG_COUNT", "18446744073709551615"),
        ("GIT_CONFIG_KEY_0", "safe.directory"),
        ("GIT_CONFIG_VALUE_0", "*"),
    ];
    let o = run(&huge);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let gap = [
        ("GIT_CONFIG_COUNT", "18446744073709551615"),
        ("GIT_CONFIG_KEY_0", "core.x"),
        ("GIT_CONFIG_VALUE_0", "y"),
        ("GIT_CONFIG_KEY_2", "safe.directory"),
        ("GIT_CONFIG_VALUE_2", "*"),
    ];
    refusal(&run(&gap), &["doctor"]);
    // Not digits alone, as git would not read it: nothing forwarded.
    for count in [" 1", "+1", "1 "] {
        let o = run(&[
            ("GIT_CONFIG_COUNT", count),
            ("GIT_CONFIG_KEY_0", "safe.directory"),
            ("GIT_CONFIG_VALUE_0", "*"),
        ]);
        refusal(&o, &["doctor"]);
    }
    assert!(start.elapsed() < std::time::Duration::from_secs(20));
}

#[test]
fn with_an_allowlist_an_outer_entry_the_caller_makes_ambiguous_still_claims_its_territory() {
    let r = Repo::new("ambiguous");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let vendor = r.main.join("vendor/n");
    let vendor_marker = fsmonitor_repo(&r, &vendor);
    allowlist(&r, &[r.main.to_str().unwrap(), vendor.to_str().unwrap()]);
    // The caller makes the outer checkout look like a git directory too, then
    // swaps the inner entry for a symlink to its own repository.
    std::fs::write(r.main.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    std::fs::create_dir_all(r.main.join("objects")).unwrap();
    std::fs::create_dir_all(r.main.join("refs")).unwrap();
    std::fs::rename(&vendor, r.main.join("vendor/n.old")).unwrap();
    std::os::unix::fs::symlink(&evil, &vendor).unwrap();
    for dir in [&evil, &vendor] {
        for args in [&["wt", "new", "core/y"][..], &["doctor"]] {
            let err = refused_before_git(&r, dir, args);
            assert!(
                err.contains("vendor/n is in") && err.contains("lies inside"),
                "{dir:?} {args:?}: {err}"
            );
        }
    }
    assert!(!marker.exists() && !vendor_marker.exists());
    // The outer checkout itself is refused for what it is.
    for dir in [r.main.clone(), r.main.join(".git"), r.main.join("vendor")] {
        let err = refused_before_git(&r, &dir, &["ready"]);
        assert!(
            err.contains("is in")
                && err.contains("but is both a checkout and a git directory")
                && err.contains("the owner removes whichever does not belong"),
            "{dir:?}: {err}"
        );
    }
    for p in ["HEAD", "objects", "refs"] {
        let _ = std::fs::remove_file(r.main.join(p));
        let _ = std::fs::remove_dir_all(r.main.join(p));
    }
    r.ok(&r.main, &["ready"]);
    // A listed bare repository in which a `.git` is made is refused the same way.
    let bare = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            bare.to_str().unwrap(),
        ],
    );
    allowlist(&r, &[bare.to_str().unwrap()]);
    r.ok(&bare, &["ready"]);
    std::fs::create_dir_all(bare.join(".git")).unwrap();
    let err = refused_before_git(&r, &bare, &["ready"]);
    assert!(
        err.contains("but is both a checkout and a git directory"),
        "{err}"
    );
}

#[test]
fn with_an_allowlist_an_entry_in_the_configured_worktree_root_is_noted_by_doctor() {
    let r = Repo::new("cfgroot");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    // The owner's root, not the default, and a repository listed inside it:
    // 5w cannot see that without reading every listed repository's config on
    // every run, so the entry is admitted, and the outer doctor names it.
    r.git(&r.main, &["config", "5w.worktreeRoot", "../elsewhere"]);
    let n = r.root.join("elsewhere/n");
    fsmonitor_repo(&r, &n);
    allowlist(&r, &[r.main.to_str().unwrap(), n.to_str().unwrap()]);
    let run = |cwd: &std::path::Path, args: &[&str]| {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(cwd);
        env_with_relative_wt_root(&mut c, &r.root);
        c.output().unwrap()
    };
    let doctor = |want: bool| {
        let out = String::from_utf8_lossy(&run(&r.main, &["doctor"]).stdout).to_string();
        assert_eq!(
            out.contains(&format!(
                "note: {} in {} lies inside this repository's worktree root, which the caller writes; move that repository out of here or unlist it",
                n.display(),
                r.root.join("config/5w/repos").display()
            )),
            want,
            "{out}"
        );
    };
    assert!(run(&n, &["init"]).status.success());
    doctor(true);
    // A worktree made in that root is territory itself; its siblings are not.
    let o = run(&r.main, &["wt", "new", "core/x"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let wt = r.root.join("elsewhere/core-x");
    assert!(wt.is_dir());
    let inside = wt.join("inner");
    std::fs::create_dir_all(&inside).unwrap();
    r.git(&inside, &["init", "-q", "-b", "main"]);
    allowlist(
        &r,
        &[
            r.main.to_str().unwrap(),
            n.to_str().unwrap(),
            inside.to_str().unwrap(),
        ],
    );
    let err = refusal(&run(&inside, &["ready"]), &["ready"]);
    assert!(
        err.contains("core-x/inner is in") && err.contains("lies inside"),
        "{err}"
    );
    assert!(run(&n, &["ready"]).status.success());
    doctor(true);
    // Unlisted, the note goes.
    allowlist(&r, &[r.main.to_str().unwrap()]);
    doctor(false);
    assert!(!marker.exists());
}

/// The note does not go away when the entry is swapped for a symlink out of
/// that root, and an owner's symlink through the root has one too.
#[test]
fn with_an_allowlist_an_entry_through_the_configured_worktree_root_is_noted_by_doctor() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("cfgrootsteps");
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    r.git(&r.main, &["config", "5w.worktreeRoot", "../elsewhere"]);
    let n = r.root.join("elsewhere/n");
    std::fs::create_dir_all(r.root.join("elsewhere")).unwrap();
    symlink(&evil, &n).unwrap();
    let a = r.root.join("a");
    symlink(&n, &a).unwrap();
    for (entry, how) in [(&n, "lies inside"), (&a, "passes through")] {
        allowlist(&r, &[r.main.to_str().unwrap(), entry.to_str().unwrap()]);
        let out = r.ok_with_relative_wt(&r.main, &["doctor"]);
        assert!(
            out.contains(&format!("note: {} in", entry.display()))
                && out.contains(&format!("{how} this repository's worktree root")),
            "{out}"
        );
    }
    // One that never enters it has none.
    allowlist(&r, &[r.main.to_str().unwrap(), evil.to_str().unwrap()]);
    let out = r.ok_with_relative_wt(&r.main, &["doctor"]);
    assert!(!out.contains("this repository's worktree root"), "{out}");
    assert!(!marker.exists());
}

/// `5w ready` in `cwd` with git recorded: whether it passed, and the calls.
fn recorded_ready(r: &Repo, cwd: &std::path::Path) -> (bool, Vec<String>) {
    let (path, log) = recording_git(&r.root);
    let _ = std::fs::remove_file(&log);
    let mut c = Command::new(bin5w());
    c.args(["ready"]).current_dir(cwd);
    env(&mut c, &r.root);
    c.env("PATH", &path)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let ok = within(20, &mut c)
        .unwrap_or_else(|| panic!("5w ready in {cwd:?} hung"))
        .status
        .success();
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    (ok, calls.lines().map(str::to_string).collect())
}

#[test]
fn with_an_allowlist_no_git_runs_before_admission_however_many_entries_are_listed() {
    let r = Repo::new("count");
    let own = format!("--git-dir={}", r.main.join(".git").display());
    let mut entries = vec![r.main.clone()];
    for i in 0..4 {
        let o = r.root.join(format!("other{i}"));
        std::fs::create_dir_all(&o).unwrap();
        r.git(&o, &["init", "-q", "-b", "main"]);
        entries.push(o);
    }
    let mut counts = Vec::new();
    for k in [1, 2, 5] {
        let lines: Vec<&str> = entries[..k].iter().map(|p| p.to_str().unwrap()).collect();
        allowlist(&r, &lines);
        let (ok, calls) = recorded_ready(&r, &r.main);
        assert!(ok, "{k} entries");
        assert!(
            calls.first().is_some_and(|l| l.contains(&own)),
            "{k} entries: a git call before the admitted repository's: {calls:#?}"
        );
        counts.push(calls.len());
    }
    assert!(counts.iter().all(|c| *c == counts[0]), "{counts:?}");
    // Another listed repository's config, not config at all or a FIFO, is
    // never read here: no hang, no refusal.
    let lines: Vec<&str> = entries.iter().map(|p| p.to_str().unwrap()).collect();
    allowlist(&r, &lines);
    std::fs::write(entries[1].join(".git/config"), "[broken\n").unwrap();
    std::fs::remove_file(entries[2].join(".git/config")).unwrap();
    mkfifo(&entries[2].join(".git/config"));
    let (ok, calls) = recorded_ready(&r, &r.main);
    assert!(
        ok && calls.first().is_some_and(|l| l.contains(&own)),
        "{calls:#?}"
    );
}

#[test]
fn with_an_allowlist_a_config_git_cannot_read_is_refused_not_taken_for_unset() {
    let uid = Command::new("id").arg("-u").output().unwrap();
    if String::from_utf8_lossy(&uid.stdout).trim() == "0" {
        return; // root reads a mode 000 file
    }
    let r = Repo::new("cfg000");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let cfg = r.main.join(".git/config");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o000)).unwrap();
    let o = r.cli(&r.main, &["ready"]);
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o644)).unwrap();
    let err = refusal(&o, &["ready"]);
    assert!(
        err.contains("git cannot read") && err.contains("the owner fixes it there"),
        "{err}"
    );
    r.ok(&r.main, &["ready"]);
}

#[test]
fn with_an_allowlist_a_hand_made_worktree_does_not_disqualify_its_neighbours() {
    let r = Repo::new("neighbour");
    // The owner adds a worktree by hand in a directory other repositories
    // share, one of them listed too.
    let side = r.root.join("side");
    std::fs::create_dir_all(&side).unwrap();
    r.git(
        &r.main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "hand",
            side.join("x").to_str().unwrap(),
        ],
    );
    let other = side.join("other");
    std::fs::create_dir_all(&other).unwrap();
    r.git(&other, &["init", "-q", "-b", "main"]);
    r.commit_in(&other, "f", "1\n");
    allowlist(&r, &[r.main.to_str().unwrap(), other.to_str().unwrap()]);
    r.ok(&other, &["init"]);
    r.ok(&r.main, &["ready"]);
    // The worktree itself is the repository's territory.
    let inside = side.join("x/inner");
    std::fs::create_dir_all(&inside).unwrap();
    r.git(&inside, &["init", "-q", "-b", "main"]);
    allowlist(&r, &[r.main.to_str().unwrap(), inside.to_str().unwrap()]);
    let err = refused_before_git(&r, &inside, &["ready"]);
    assert!(err.contains("lies inside"), "{err}");
}
