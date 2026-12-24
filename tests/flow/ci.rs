//! ci: the forge-neutral checks, and the server that runs them.

use crate::common::*;

#[test]
fn pre_receive_accepts_the_protocol_and_rejects_the_rest() {
    pre_receive_checks_pushes_to("server.git");
}

#[test]
fn pre_receive_reads_the_quarantine_of_a_repository_whose_path_holds_a_colon() {
    // git C-quotes such a path in GIT_ALTERNATE_OBJECT_DIRECTORIES.
    pre_receive_checks_pushes_to("q:x/server.git");
}

#[test]
fn gate_trunk_lets_only_recorded_landings_of_reviewed_changes_onto_the_trunk() {
    let r = Repo::new("gate-trunk");
    let server = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    );
    r.ok(&server, &["hook", "install", "pre-receive"]);
    r.git(
        &r.main,
        &["remote", "add", "origin", server.to_str().unwrap()],
    );
    let push = |args: &[&str]| {
        let o = r.git_path(
            &r.main,
            &path_with_5w(),
            &[&["push", "-q", "origin"], args].concat(),
        );
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let code = |file: &str| {
        std::fs::write(r.main.join(file), "x\n").unwrap();
        r.git(&r.main, &["add", file]);
        r.git(&r.main, &["commit", "-qm", &format!("code {file}")]);
    };

    // History from before the gate, and the commit that enables it, pass as they are.
    r.git(&r.main, &["branch", "early"]);
    code("before.txt");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("gate_trunk = false"), "{cfg}");
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("gate_trunk = false", "gate_trunk = true"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let gate_on = r.git(&r.main, &["rev-parse", "HEAD"]);
    let (ok, err) = push(&["main"]);
    assert!(ok, "{err}");

    // Code pushed straight to the trunk is refused; so is turning the gate off.
    code("straight.txt");
    let (ok, err) = push(&["main"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "ungate"]);
    let (ok, err) = push(&["main"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    // A branch from before the gate that merged the trunk is still new to the trunk.
    r.git(&r.main, &["checkout", "-q", "early"]);
    code("early.txt");
    r.git(&r.main, &["merge", "-q", "--no-edit", "main"]);
    let (ok, err) = push(&["early:main"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
    r.git(&r.main, &["checkout", "-q", "main"]);

    // Two tasks shipped, one rebased and one squashed, pushed at once with their accepts.
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two"]);
    r.ok(&r.main, &["wt", "new", "f/one"]);
    r.commit_in(&r.wt("f/one"), "one.txt", "1\n");
    r.ok(&r.main, &["wt", "new", "f/two"]);
    let two = r.wt("f/two");
    r.commit_in(&two, "two.txt", "2\n");
    r.commit_in(&two, "two-more.txt", "2\n");
    // Pushed for review: the server has its reviewed commit.
    let (ok, err) = push(&["main"]);
    assert!(ok, "{err}");
    let (ok, err) = push(&["f/two"]);
    assert!(ok, "{err}");
    r.ok(&r.main, &["submit", "1", "f/one"]);
    r.ok(&r.main, &["submit", "2", "f/two"]);
    r.ok(&r.main, &["accept", "1", "2"]);
    let accepted = r.git(&r.main, &["rev-parse", "HEAD"]);
    let out = r.ok(&r.main, &["ship", "f/one", "--sync"]);
    assert!(out.contains("landing of #1 recorded"), "{out}");
    assert!(out.contains("refs/5w/reviewed/1"), "{out}");
    let out = r.ok(&r.main, &["ship", "f/two", "--sync", "--squash"]);
    assert!(out.contains("landing of #2 recorded"), "{out}");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    r.lint_history();

    // #1 was rebased and never pushed: the server cannot recompute its review.
    let (ok, err) = push(&["main"]);
    assert!(!ok && err.contains("refs/5w/reviewed/1"), "{err}");
    let reviewed = r
        .line(1)
        .split_whitespace()
        .find_map(|w| w.strip_prefix("reviewed:"))
        .unwrap()
        .to_string();
    let (ok, err) = push(&["main", &format!("{reviewed}:refs/5w/reviewed/1")]);
    assert!(ok, "{err}");

    // A record cannot reach back over landings the trunk already has: from before
    // both, "trunk + #1" is #1's change, and would cover taking #2 back out.
    let pushed = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(&r.main, &["rm", "-q", "two.txt", "two-more.txt"]);
    r.git(&r.main, &["commit", "-qm", "roll back two"]);
    let tip = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(
        &r.main,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!("chore(tasks): land #1\n\nLanded: {accepted}..{tip}"),
        ],
    );
    let (ok, err) = push(&["main"]);
    assert!(
        !ok && err.contains("already on main") && err.contains("no landing record covers"),
        "{err}"
    );
    r.git(&r.main, &["reset", "-q", "--hard", &pushed]);

    // A record naming an accepted task over code it did not accept covers nothing.
    let base = r.git(&r.main, &["rev-parse", "HEAD"]);
    code("forged.txt");
    let tip = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(
        &r.main,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!("chore(tasks): land #1\n\nLanded: {base}..{tip}"),
        ],
    );
    let (ok, err) = push(&["main"]);
    assert!(
        !ok && err.contains("land #1 covers nothing") && err.contains("no landing record covers"),
        "{err}"
    );
    r.git(&r.main, &["reset", "-q", "--hard", &base]);

    // A merge that adds nothing of its own passes when what it brings in is covered.
    r.ok(&r.main, &["add", "three"]);
    r.ok(&r.main, &["wt", "new", "f/three"]);
    r.commit_in(&r.wt("f/three"), "three.txt", "3\n");
    let (ok, err) = push(&["main"]);
    assert!(ok, "{err}");
    let (ok, err) = push(&["f/three"]);
    assert!(ok, "{err}");
    r.ok(&r.main, &["submit", "3", "f/three"]);
    r.ok(&r.main, &["accept", "3"]);
    let accepted3 = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.ok(&r.main, &["ship", "f/three", "--sync"]);
    let landed = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(&r.main, &["reset", "-q", "--hard", &accepted3]);
    r.ok(&r.main, &["add", "four"]);
    r.git(&r.main, &["merge", "-q", "--no-edit", &landed]);
    let (ok, err) = push(&["main"]);
    assert!(ok, "{err}");

    // Rewinding the trunk to before the gate, to push code on top, is refused.
    // A bare clone leaves receive.denyNonFastForwards unset: git itself allows the force push.
    let mut c = Command::new("git");
    c.args(["config", "receive.denyNonFastForwards"])
        .current_dir(&server);
    env(&mut c, &r.root);
    assert!(!c.output().unwrap().status.success());
    let server_main = r.git(&server, &["rev-parse", "main"]);
    let (ok, err) = push(&["-f", &format!("{gate_on}~1:main")]);
    assert!(
        !ok && err.contains("rewinding main is refused under gate_trunk"),
        "{err}"
    );
    assert_eq!(r.git(&server, &["rev-parse", "main"]), server_main);
    r.git(
        &r.main,
        &["checkout", "-qb", "rewound", &format!("{gate_on}~1")],
    );
    code("unreviewed.txt");
    let (ok, err) = push(&["-f", "rewound:main"]);
    assert!(!ok && err.contains("rewinding main is refused"), "{err}");
    assert_eq!(r.git(&server, &["rev-parse", "main"]), server_main);
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.ok(&r.main, &["add", "forward"]);
    let (ok, err) = push(&["main"]);
    assert!(ok, "{err}");

    // A branch that is a symbolic ref to the trunk moves the trunk: judged as the trunk.
    r.git(
        &server,
        &["symbolic-ref", "refs/heads/alias", "refs/heads/main"],
    );
    let server_main = r.git(&server, &["rev-parse", "main"]);
    code("aliased.txt");
    let (ok, err) = push(&["main:alias"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
    assert_eq!(r.git(&server, &["rev-parse", "main"]), server_main);
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // Deleting the trunk, to push an orphan history in its place, is refused; a branch is not.
    r.git(&server, &["config", "receive.denyDeleteCurrent", "false"]);
    let (ok, err) = push(&[":main"]);
    assert!(!ok && err.contains("refused under gate_trunk"), "{err}");
    assert!(
        !r.git(&server, &["rev-parse", "--verify", "main"])
            .is_empty()
    );
    let (ok, err) = push(&[":f/two"]);
    assert!(ok, "{err}");

    // A merge of an unreviewed branch brings code no record covers.
    r.git(&r.main, &["checkout", "-qb", "side"]);
    code("side.txt");
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.git(&r.main, &["merge", "-q", "--no-ff", "--no-edit", "side"]);
    let (ok, err) = push(&["main"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
}

#[test]
fn gate_trunk_holds_on_a_server_whose_trunk_is_not_main() {
    let r = Repo::new("gate-master");
    r.git(&r.main, &["branch", "-m", "main", "master"]);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let cfg = cfg
        .replace("trunk = \"main\"", "trunk = \"master\"")
        .replace("gate_trunk = false", "gate_trunk = true");
    assert!(cfg.contains("trunk = \"master\"") && cfg.contains("gate_trunk = true"));
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    );
    let out = r.ok(&server, &["hook", "install", "pre-receive"]);
    assert!(out.contains("5w.trunk = master"), "{out}");
    assert_eq!(r.git(&server, &["config", "5w.trunk"]), "master");
    r.git(
        &r.main,
        &["remote", "add", "origin", server.to_str().unwrap()],
    );
    let push = || {
        let o = r.git_path(
            &r.main,
            &path_with_5w(),
            &["push", "-q", "origin", "master"],
        );
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    std::fs::write(r.main.join("code.txt"), "x\n").unwrap();
    r.git(&r.main, &["add", "code.txt"]);
    r.git(&r.main, &["commit", "-qm", "code"]);
    let before = r.git(&server, &["rev-parse", "master"]);

    // Pinned by the hook install, or read from the server's HEAD: the gate holds.
    let (ok, err) = push();
    assert!(!ok && err.contains("no landing record covers"), "{err}");
    r.git(&server, &["config", "--unset", "5w.trunk"]);
    let (ok, err) = push();
    assert!(!ok && err.contains("no landing record covers"), "{err}");

    // A HEAD naming no branch here: refused, naming the setting, not waved through.
    r.git(&server, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    let (ok, err) = push();
    assert!(!ok && err.contains("git config 5w.trunk <name>"), "{err}");
    assert_eq!(r.git(&server, &["rev-parse", "master"]), before);
}

#[test]
fn a_committed_trunk_rename_does_not_ungate_the_trunk_a_server_pins() {
    let r = Repo::new("gate-pin");
    r.git(&r.main, &["branch", "-m", "main", "master"]);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let gated = cfg
        .replace("trunk = \"main\"", "trunk = \"master\"")
        .replace("gate_trunk = false", "gate_trunk = true");
    assert!(gated.contains("trunk = \"master\"") && gated.contains("gate_trunk = true"));
    std::fs::write(r.main.join(".5w.toml"), &gated).unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    );
    r.ok(&server, &["hook", "install", "pre-receive"]);
    r.git(
        &r.main,
        &["remote", "add", "origin", server.to_str().unwrap()],
    );
    let push = |args: &[&str]| {
        let o = r.git_path(
            &r.main,
            &path_with_5w(),
            &[&["push", "-q", "origin"], args].concat(),
        );
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let rename = |to: &str| {
        let renamed = gated.replace("trunk = \"master\"", &format!("trunk = \"{to}\""));
        std::fs::write(r.main.join(".5w.toml"), renamed).unwrap();
        r.git(&r.main, &["commit", "-qam", &format!("trunk is {to}")]);
    };

    // Unpinned, changing the committed trunk is a gated change like any code.
    r.git(&server, &["config", "--unset", "5w.trunk"]);
    rename("x");
    let (ok, err) = push(&["master"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");

    // Pinned, a push that would commit another trunk name is refused, naming both.
    r.git(&server, &["config", "5w.trunk", "master"]);
    let (ok, err) = push(&["master"]);
    assert!(
        !ok && err.contains("trunk = \"x\"") && err.contains("5w.trunk = master"),
        "{err}"
    );

    // Say the rename landed anyway (before the pin, or before this check) and a
    // branch x exists: the pin still names the trunk, and plain code stays gated.
    let hook = server.join("hooks/pre-receive");
    std::fs::rename(&hook, server.join("hook-off")).unwrap();
    r.git(&r.main, &["branch", "x"]);
    let (ok, err) = push(&["master", "x"]);
    assert!(ok, "{err}");
    std::fs::rename(server.join("hook-off"), &hook).unwrap();
    let before = r.git(&server, &["rev-parse", "master"]);
    std::fs::write(r.main.join("straight.txt"), "x\n").unwrap();
    r.git(&r.main, &["add", "straight.txt"]);
    r.git(&r.main, &["commit", "-qm", "code"]);
    let (ok, err) = push(&["master"]);
    assert!(!ok && err.contains("trunk = \"x\""), "{err}");
    assert!(err.contains("no landing record covers"), "{err}");
    assert_eq!(r.git(&server, &["rev-parse", "master"]), before);
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // Restoring the pinned name agrees with the pin: judged by the gate alone.
    rename("master");
    let (ok, err) = push(&["master"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
    assert!(!err.contains("5w.trunk = master"), "{err}");
}

#[test]
fn an_unpinned_gated_server_warns_and_refuses_a_trunk_rename() {
    let r = Repo::new("gate-nopin");
    r.git(&r.main, &["branch", "-m", "main", "master"]);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let gated = cfg
        .replace("trunk = \"main\"", "trunk = \"master\"")
        .replace("gate_trunk = false", "gate_trunk = true");
    assert!(gated.contains("trunk = \"master\"") && gated.contains("gate_trunk = true"));
    std::fs::write(r.main.join(".5w.toml"), &gated).unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    );
    r.ok(&server, &["hook", "install", "pre-receive"]);
    r.git(&server, &["config", "--unset", "5w.trunk"]);
    r.git(
        &r.main,
        &["remote", "add", "origin", server.to_str().unwrap()],
    );
    let push = |trunk_env: Option<&str>, args: &[&str]| {
        let mut c = Command::new("git");
        c.args([&["push", "-q", "origin"], args].concat())
            .current_dir(&r.main);
        env(&mut c, &r.root);
        if let Some(t) = trunk_env {
            c.env("FIVEW_TRUNK", t);
        }
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };

    // Every push to a gated server with no pin warns, naming the pin to set.
    r.git(&r.main, &["checkout", "-qb", "side"]);
    std::fs::write(r.main.join("side.txt"), "x\n").unwrap();
    r.git(&r.main, &["add", "side.txt"]);
    r.git(&r.main, &["commit", "-qm", "side"]);
    let (ok, err) = push(None, &["side"]);
    assert!(ok, "{err}");
    assert!(err.contains("`git config 5w.trunk master`"), "{err}");
    r.git(&r.main, &["checkout", "-q", "master"]);

    // A push to HEAD's branch that commits another trunk name is refused as a
    // rename, not only as an unlanded change: landed, it would ungate master.
    let before = r.git(&server, &["rev-parse", "master"]);
    let renamed = gated.replace("trunk = \"master\"", "trunk = \"x\"");
    std::fs::write(r.main.join(".5w.toml"), renamed).unwrap();
    r.git(&r.main, &["commit", "-qam", "trunk is x"]);
    let (ok, err) = push(None, &["master"]);
    assert!(
        !ok && err.contains("renames the trunk master to \"x\""),
        "{err}"
    );
    assert!(err.contains("`git config 5w.trunk x` first"), "{err}");
    assert_eq!(r.git(&server, &["rev-parse", "master"]), before);

    // A duplicate key is read as the config reads it, the last one winning.
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    let doubled = gated.replace("trunk = \"master\"", "trunk = \"master\"\ntrunk = \"x\"");
    std::fs::write(r.main.join(".5w.toml"), doubled).unwrap();
    r.git(&r.main, &["commit", "-qam", "trunk is x, twice"]);
    let (ok, err) = push(None, &["master"]);
    assert!(
        !ok && err.contains("renames the trunk master to \"x\""),
        "{err}"
    );
    assert_eq!(r.git(&server, &["rev-parse", "master"]), before);

    // Pinned by git config: no warning, and the #79 mismatch names git config.
    r.git(&server, &["config", "5w.trunk", "master"]);
    let (ok, err) = push(None, &["master"]);
    assert!(!ok && !err.contains("warning"), "{err}");
    assert!(
        err.contains("`git config 5w.trunk x` on the server"),
        "{err}"
    );

    // Pinned by FIVEW_TRUNK, which git config cannot outrank: the fix names it.
    r.git(&server, &["config", "--unset", "5w.trunk"]);
    let (ok, err) = push(Some("master"), &["master"]);
    assert!(!ok && !err.contains("warning"), "{err}");
    assert!(
        err.contains("FIVEW_TRUNK=master") && err.contains("or FIVEW_TRUNK=x on the server"),
        "{err}"
    );
    assert!(!err.contains("git config 5w.trunk"), "{err}");
    assert_eq!(r.git(&server, &["rev-parse", "master"]), before);
}

/// #201: a gated server takes the push that commits a doc path outside the
/// checkout, and a reviewed landing after it.
#[test]
fn a_gated_server_takes_a_config_citing_a_sibling_doc_and_a_reviewed_landing() {
    let r = Repo::new("gate-outside-doc");
    let server = server_of(&r);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let text = cfg
        .replace("gate_trunk = false", "gate_trunk = true")
        .replace("context = []", "context = [\"../shared/STYLE.md\"]");
    assert_ne!(text, cfg);
    std::fs::write(r.main.join(".5w.toml"), text).unwrap();
    r.git(
        &r.main,
        &["commit", "-qam", "gate the trunk, cite a sibling doc"],
    );
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");

    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "f/one"]);
    r.commit_in(&r.wt("f/one"), "one.txt", "1\n");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");
    let (ok, err) = push_to(&r, &["f/one"]);
    assert!(ok, "{err}");
    r.ok(&r.main, &["submit", "1", "f/one"]);
    r.ok(&r.main, &["accept", "1"]);
    let out = r.ok(&r.main, &["ship", "f/one", "--sync"]);
    assert!(out.contains("landing of #1 recorded"), "{out}");
    let reviewed = r
        .line(1)
        .split_whitespace()
        .find_map(|w| w.strip_prefix("reviewed:"))
        .unwrap()
        .to_string();
    let (ok, err) = push_to(&r, &["main", &format!("{reviewed}:refs/5w/reviewed/1")]);
    assert!(ok, "{err}");
    assert_eq!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "main"])
    );
}

#[test]
fn a_trunk_push_whose_config_does_not_parse_is_refused_naming_the_line() {
    let r = Repo::new("config-brick");
    let server = server_of(&r);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let before = r.git(&server, &["rev-parse", "main"]);
    let line = cfg.lines().position(|l| l == "[sections]").unwrap() + 2;

    // An unknown key: landed, every later push would fail to open the config.
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "trunk under sections"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(
        !ok && err.contains(&format!(".5w.toml line {line}: unknown key sections.trunk"))
            && err.contains("would refuse every push to main"),
        "{err}"
    );
    assert_eq!(r.git(&server, &["rev-parse", "main"]), before);

    // A branch may carry it: only the trunk's config is read.
    let (ok, err) = push_to(&r, &["main:side"]);
    assert!(ok, "{err}");

    // A requires newer than the server's 5w names upgrading it.
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    set_requires(&r, "99.0.0");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(
        !ok && err.contains("requires 5w 99.0.0")
            && err.contains("upgrade 5w on the server before pushing it"),
        "{err}"
    );
    assert_eq!(r.git(&server, &["rev-parse", "main"]), before);
}

#[test]
fn a_server_whose_trunk_config_broke_takes_only_the_push_that_repairs_it() {
    let r = Repo::new("config-bricked");
    let server = server_of(&r);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let hook = server.join("hooks/pre-receive");
    let unhooked = |f: &dyn Fn()| {
        std::fs::rename(&hook, server.join("hook-off")).unwrap();
        f();
        std::fs::rename(server.join("hook-off"), &hook).unwrap();
    };
    let commit = |file: &str, text: &str, msg: &str| {
        std::fs::write(r.main.join(file), text).unwrap();
        r.git(&r.main, &["add", file]);
        r.git(&r.main, &["commit", "-qm", msg]);
    };

    // The broken config lands with the hook off (or from before it).
    commit(
        ".5w.toml",
        &cfg.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n"),
        "break the config",
    );
    unhooked(&|| assert!(push_to(&r, &["main"]).0));
    let broken = r.git(&server, &["rev-parse", "main"]);

    // Any other push is refused, naming the fix.
    commit("code.txt", "x\n", "code");
    for to in ["main", "main:side"] {
        let (ok, err) = push_to(&r, &[to]);
        assert!(
            !ok && err.contains("unknown key sections.trunk")
                && err.contains("push a commit that fixes .5w.toml to main"),
            "{err}"
        );
    }
    assert_eq!(r.git(&server, &["rev-parse", "main"]), broken);

    // The repair is judged under the config it commits, and lands.
    commit(".5w.toml", &cfg, "repair the config");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");
    assert_eq!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "HEAD"])
    );
    commit("more.txt", "x\n", "more code");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");

    // A gated trunk stays gated while its config is broken: the repair needs a landing.
    let gated = cfg.replace("gate_trunk = false", "gate_trunk = true");
    commit(".5w.toml", &gated, "gate");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");
    commit(
        ".5w.toml",
        &gated.replace("gate_trunk = true", "gate_trunk = \"yes\""),
        "break the gate",
    );
    unhooked(&|| assert!(push_to(&r, &["main"]).0));
    commit(".5w.toml", &cfg, "repair and ungate");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    // Nor does a repair that names its code the queue: the trunk's names hold.
    let bogus = gated.clone() + "bogus = 1\n";
    commit(".5w.toml", &bogus, "break it again");
    unhooked(&|| assert!(push_to(&r, &["main"]).0));
    std::fs::write(r.main.join("evil.sh"), "rm -rf /\n").unwrap();
    commit(
        ".5w.toml",
        &gated
            .replace("file = \"TASKS.md\"", "file = \"evil.sh\"")
            .replace("archive = \"DONE.md\"", "archive = \".5w.toml\""),
        "repair, and call the code the queue",
    );
    let (ok, err) = push_to(&r, &["main"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");

    // A requires newer than the server's 5w names upgrading it.
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    unhooked(&|| {
        set_requires(&r, "99.0.0");
        assert!(push_to(&r, &["main"]).0);
    });
    commit("code2.txt", "x\n", "code");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(
        !ok && err.contains("requires 5w 99.0.0") && err.contains("upgrade 5w on the server"),
        "{err}"
    );
}

#[test]
fn a_server_cloned_after_the_trunk_config_broke_installs_the_hook_that_takes_the_repair() {
    // An unknown key, a syntax error, and a broken config naming a trunk HEAD does not:
    // the hook judges the trunk it pins, so the note names that one.
    for (name, how) in [
        ("installs-key", 0),
        ("installs-syntax", 1),
        ("installs-other-trunk", 2),
    ] {
        let r = Repo::new(name);
        let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
        let commit = |file: &str, text: &str, msg: &str| {
            std::fs::write(r.main.join(file), text).unwrap();
            r.git(&r.main, &["add", file]);
            r.git(&r.main, &["commit", "-qm", msg]);
        };
        let broken = match how {
            0 => cfg.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n"),
            1 => cfg.replace("title_max = 120", "title_max = = 1"),
            _ => cfg
                .replace("trunk = \"main\"", "trunk = \"develop\"")
                .replace("[sections]\n", "[sections]\nbogus = 1\n"),
        };
        assert_ne!(broken, cfg);
        commit(".5w.toml", &broken, "break the config");
        let server = r.root.join("server.git");
        r.git(
            &r.root,
            &[
                "clone",
                "-q",
                "--bare",
                r.main.to_str().unwrap(),
                server.to_str().unwrap(),
            ],
        );

        // A pre-commit install still refuses: the checkout can fix the file itself.
        r.fails(&r.main, &["hook", "install", "pre-commit"]);

        let out = r.ok(&server, &["hook", "install", "pre-receive"]);
        assert!(
            out.contains(".5w.toml on main is broken")
                && out.contains("accepts only a push to main that repairs it")
                && out.contains("hook: 5w.trunk = main")
                && out.contains("hook: installed"),
            "{out}"
        );
        assert_eq!(r.git(&server, &["config", "5w.trunk"]), "main");
        let again = r.ok(&server, &["hook", "install", "pre-receive"]);
        assert!(
            again.contains("accepts only a push to main that repairs it")
                && again.contains("already installed"),
            "{again}"
        );
        // A pin removed after the install comes back on re-install, and the note names it
        // rather than the trunk the broken config says.
        r.git(&server, &["config", "--unset", "5w.trunk"]);
        let again = r.ok(&server, &["hook", "install", "pre-receive"]);
        assert!(
            again.contains("hook: 5w.trunk = main")
                && again.contains(".5w.toml on main is broken")
                && again.contains("accepts only a push to main that repairs it")
                && !again.contains("develop")
                && again.contains("already installed"),
            "{again}"
        );
        assert_eq!(r.git(&server, &["config", "5w.trunk"]), "main");
        // An empty pin is no pin, as the store reads it: re-install pins it again.
        r.git(&server, &["config", "5w.trunk", ""]);
        let again = r.ok(&server, &["hook", "install", "pre-receive"]);
        assert!(
            again.contains("hook: 5w.trunk = main") && again.contains("already installed"),
            "{again}"
        );
        assert_eq!(r.git(&server, &["config", "5w.trunk"]), "main");
        // FIVEW_TRUNK outranks HEAD: the install pins and names the trunk it names.
        r.git(&server, &["branch", "release", "main"]);
        r.git(&server, &["config", "--unset", "5w.trunk"]);
        let mut c = Command::new(bin5w());
        c.args(["hook", "install", "pre-receive"])
            .current_dir(&server);
        env(&mut c, &r.root);
        let o = c.env("FIVEW_TRUNK", "release").output().unwrap();
        let again = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(
            o.status.success()
                && again.contains("hook: 5w.trunk = release")
                && again.contains(".5w.toml on release is broken")
                && again.contains("accepts only a push to release that repairs it")
                && !again.contains("= main")
                && !again.contains("to main"),
            "{again}"
        );
        assert_eq!(r.git(&server, &["config", "5w.trunk"]), "release");
        r.git(&server, &["config", "5w.trunk", "main"]);
        r.git(&server, &["branch", "-D", "release"]);
        r.git(
            &r.main,
            &["remote", "add", "origin", server.to_str().unwrap()],
        );

        commit("code.txt", "x\n", "code");
        let (ok, err) = push_to(&r, &["main"]);
        assert!(
            !ok && err.contains("push a commit that fixes .5w.toml to main"),
            "{err}"
        );
        r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
        commit(".5w.toml", &cfg, "repair the config");
        let (ok, err) = push_to(&r, &["main"]);
        assert!(ok, "{err}");
        assert_eq!(
            r.git(&server, &["rev-parse", "main"]),
            r.git(&r.main, &["rev-parse", "HEAD"])
        );
    }
}

#[test]
fn the_pre_commit_hook_takes_the_commit_that_repairs_a_broken_config() {
    let r = Repo::new("config-bricked-commit");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.ok(&r.main, &["hook", "install"]);
    r.ok(&r.main, &["add", "fix the config"]);
    r.ok(&r.main, &["wt", "new", "f/fix"]);
    let fix = r.wt("f/fix");
    let commit = |cwd: &Path, files: &[(&str, &str)], args: &[&str]| {
        for (f, text) in files {
            std::fs::write(cwd.join(f), text).unwrap();
            r.git(cwd, &["add", f]);
        }
        let mut c = Command::new("git");
        c.args([&["commit", "-qm", "wip"], args].concat())
            .current_dir(cwd);
        env(&mut c, &r.root);
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };

    // The break lands past the hook; plain code on it is refused, naming the fix.
    let broken = cfg.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n");
    assert!(commit(&r.main, &[(".5w.toml", &broken)], &["--no-verify"]).0);
    let (ok, err) = commit(&r.main, &[("code.txt", "x\n")], &[]);
    assert!(
        !ok && err.contains("unknown key sections.trunk")
            && err.contains("stage a .5w.toml that parses"),
        "{err}"
    );
    r.git(&r.main, &["rm", "-q", "--cached", "code.txt"]);

    // In the fix's worktree: a staged config that still does not parse is refused,
    r.git(&fix, &["merge", "-q", "--ff-only", "main"]);
    let (ok, err) = commit(
        &fix,
        &[(
            ".5w.toml",
            &cfg.replace("title_max = 120", "title_max = = 1"),
        )],
        &[],
    );
    assert!(!ok && err.contains("stage a .5w.toml that parses"), "{err}");
    // as is a repair that renames the queue,
    let (ok, err) = commit(
        &fix,
        &[(
            ".5w.toml",
            &cfg.replace("file = \"TASKS.md\"", "file = \"Q.md\""),
        )],
        &[],
    );
    assert!(!ok && err.contains("keeps file = \"TASKS.md\""), "{err}");
    // and one that edits the queue off the trunk: the protocol still holds.
    let tasks = std::fs::read_to_string(fix.join("TASKS.md")).unwrap();
    assert!(tasks.contains("- [ ] #1"), "{tasks}");
    let (ok, err) = commit(
        &fix,
        &[
            (".5w.toml", &cfg),
            ("TASKS.md", &tasks.replace("- [ ] #1", "- [x] #1")),
        ],
        &[],
    );
    assert!(!ok && err.contains("queue edits go on main"), "{err}");
    r.git(
        &fix,
        &["restore", "--staged", "--worktree", "--", "TASKS.md"],
    );

    // The repair alone passes the hook.
    let (ok, err) = commit(&fix, &[(".5w.toml", &cfg)], &[]);
    assert!(ok, "{err}");
    assert_eq!(r.git(&fix, &["show", "HEAD:.5w.toml"]), cfg.trim_end());
}

#[test]
fn the_pre_commit_hook_judges_a_queue_commit_under_the_committed_trunk_config() {
    let r = Repo::new("hook-committed-config");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let reviewed = cfg.replace("[lanes.agent]\n", "[lanes.agent]\nclose = \"review\"\n");
    assert_ne!(reviewed, cfg);
    r.ok(&r.main, &["hook", "install"]);
    r.commit_in(&r.main, ".5w.toml", &reviewed);
    r.ok(&r.main, &["add", "do it"]);
    let closed = r
        .tasks()
        .replace("- [ ] #1 do it", "- [x] #1 do it via:self");
    let commit = |files: &[&str]| {
        std::fs::write(r.main.join("TASKS.md"), &closed).unwrap();
        r.git(&r.main, &[&["add", "--"], files].concat());
        let mut c = Command::new("git");
        c.args(["commit", "-qm", "close #1"]).current_dir(&r.main);
        env(&mut c, &r.root);
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };

    // An uncommitted edit to the trunk's config does not let a close skip review,
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    let (ok, err) = commit(&["TASKS.md"]);
    assert!(!ok && err.contains("closes via:review"), "{err}");
    // nor does staging it with the close.
    let (ok, err) = commit(&["TASKS.md", ".5w.toml"]);
    assert!(!ok && err.contains("closes via:review"), "{err}");
    r.git(&r.main, &["reset", "-q", "--", "TASKS.md", ".5w.toml"]);
    r.git(&r.main, &["checkout", "--", "TASKS.md"]);

    // A branch commit changing the config is no queue edit: the hook takes it.
    r.ok(&r.main, &["wt", "new", "f/lane"]);
    r.commit_in(&r.wt("f/lane"), ".5w.toml", &cfg);

    // Committed on the trunk, the config judges the close.
    r.git(
        &r.main,
        &["commit", "-qm", "closes via:self", "--", ".5w.toml"],
    );
    let (ok, err) = commit(&["TASKS.md"]);
    assert!(ok, "{err}");
    r.lint_history();

    // A trunk config broken past the hook and fixed only in the checkout: a queue
    // commit is that repair, staged, as on a checkout that still reads broken.
    let broken = cfg.replace("title_max = 120", "title_max = = 1");
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(&r.main, &["commit", "-qam", "break", "--no-verify"]);
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    let row = r.tasks().replace("## Open\n", "## Open\n\n- [ ] #2 more\n");
    std::fs::write(r.main.join("TASKS.md"), &row).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let mut c = Command::new("git");
    c.args(["commit", "-qm", "add #2"]).current_dir(&r.main);
    env(&mut c, &r.root);
    let err = String::from_utf8_lossy(&c.output().unwrap().stderr).to_string();
    assert!(err.contains("stage a .5w.toml that parses"), "{err}");
    r.git(&r.main, &["add", ".5w.toml"]);
    r.git(&r.main, &["commit", "-qm", "repair and add #2"]);
}

#[test]
fn an_uncommitted_trunk_rename_does_not_move_the_config_the_hook_judges_by() {
    let r = Repo::new("hook-uncommitted-trunk");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let reviewed = cfg.replace("[lanes.agent]\n", "[lanes.agent]\nclose = \"review\"\n");
    assert_ne!(reviewed, cfg);
    r.ok(&r.main, &["hook", "install"]);
    r.commit_in(&r.main, ".5w.toml", &reviewed);
    r.ok(&r.main, &["add", "do it"]);
    // Another branch commits a config without the review.
    r.ok(&r.main, &["wt", "new", "f/other"]);
    r.commit_in(&r.wt("f/other"), ".5w.toml", &cfg);
    // The trunk checkout's copy renames the trunk to it, uncommitted.
    let renamed = reviewed.replace("trunk = \"main\"", "trunk = \"f/other\"");
    assert_ne!(renamed, reviewed);
    std::fs::write(r.main.join(".5w.toml"), &renamed).unwrap();
    let commit = |text: &str| {
        std::fs::write(r.main.join("TASKS.md"), text).unwrap();
        r.git(&r.main, &["add", "--", "TASKS.md"]);
        let mut c = Command::new("git");
        c.args(["commit", "-qm", "queue"]).current_dir(&r.main);
        env(&mut c, &r.root);
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };

    // A close still needs the review main commits,
    let closed = r
        .tasks()
        .replace("- [ ] #1 do it", "- [x] #1 do it via:self");
    let (ok, err) = commit(&closed);
    assert!(!ok && err.contains("closes via:review"), "{err}");
    r.git(&r.main, &["reset", "-q", "--", "TASKS.md"]);
    r.git(&r.main, &["checkout", "--", "TASKS.md"]);
    // and a queue edit on main is still on the trunk.
    let row = r.tasks().replace("## Open\n", "## Open\n\n- [ ] #2 more\n");
    let (ok, err) = commit(&row);
    assert!(ok, "{err}");

    // A lint of commits judges them by main's committed config too.
    std::fs::write(
        r.main.join("TASKS.md"),
        r.tasks()
            .replace("- [ ] #1 do it", "- [x] #1 do it via:self"),
    )
    .unwrap();
    r.git(
        &r.main,
        &["commit", "-qm", "close #1", "--no-verify", "--", "TASKS.md"],
    );
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(out.contains("closes via:review"), "{out}");
}

#[test]
fn queue_writes_and_lint_ranges_judge_under_the_committed_trunk_config() {
    let r = Repo::new("writes-committed-config");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let reviewed = cfg.replace("[lanes.agent]\n", "[lanes.agent]\nclose = \"review\"\n");
    assert_ne!(reviewed, cfg);
    r.commit_in(&r.main, ".5w.toml", &reviewed);
    r.ok(&r.main, &["add", "do it"]);
    r.ok(&r.main, &["add", "and this"]);
    // The review dropped only in the trunk checkout's copy.
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();

    // `done` closes by the lane the trunk commits,
    let err = r.refuses(&r.main, &["done", "1", "--self"]);
    assert!(err.contains("close with `5w done 1 --review`"), "{err}");
    assert!(r.line(1).starts_with("- [ ] #1"), "{}", r.line(1));

    // and a lint of commits judges them as the hook and ci do.
    let closed = r
        .tasks()
        .replace("- [ ] #2 and this", "- [x] #2 and this via:self");
    std::fs::write(r.main.join("TASKS.md"), &closed).unwrap();
    r.git(
        &r.main,
        &["commit", "-qm", "close #2", "--no-verify", "--", "TASKS.md"],
    );
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(out.contains("closes via:review"), "{out}");
    let root = r.git(&r.main, &["rev-list", "--max-parents=0", "main"]);
    let out = r.fails(&r.main, &["lint", &format!("{root}..main")]);
    assert!(out.contains("closes via:review"), "{out}");
    r.git(&r.main, &["reset", "-q", "--keep", "HEAD~1"]);

    // Committed, the edit is the trunk's: the close is its to make.
    r.git(
        &r.main,
        &["commit", "-qm", "closes via:self", "--", ".5w.toml"],
    );
    r.ok(&r.main, &["done", "1", "--self"]);
    assert!(r.line(1).contains("via:self"), "{}", r.line(1));
    r.lint_history();
}

#[test]
fn queue_writes_take_lanes_names_and_prefix_from_the_committed_trunk_config() {
    let r = Repo::new("writes-committed-names");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.ok(&r.main, &["add", "decide it", ">owner"]);
    r.ok(&r.main, &["add", "do it"]);
    let stdout = |args: &[&str]| {
        let o = r.cli(&r.main, args);
        assert!(o.status.success(), "{args:?}");
        (
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let note =
        ".5w.toml on main has uncommitted edits; 5w reads the committed one — commit it first";
    let (audit, err) = stdout(&["audit", "--json"]);
    assert!(!err.contains(note), "{err}");
    // The trunk checkout's copy renames what the queue is written by, uncommitted:
    // a new lane, a delegable owner lane, the default lane, the prefix, the
    // done section and the queue file.
    let edited = cfg
        .replace("file = \"TASKS.md\"", "file = \"QUEUE.md\"")
        .replace(
            "commit_prefix = \"chore(tasks)\"",
            "commit_prefix = \"queue\"",
        )
        .replace("default_lane = \"agent\"", "default_lane = \"owner\"")
        .replace("done = \"## Done\"", "done = \"## Closed\"")
        .replace(
            "[lanes.owner]\nkind = \"decision\"\n",
            "[lanes.owner]\nkind = \"agent\"\n\n[lanes.extra]\nkind = \"agent\"\n",
        );
    assert_eq!(edited.matches("QUEUE.md").count(), 1, "{edited}");
    assert!(edited.contains("\"queue\"") && edited.contains("## Closed"));
    assert!(edited.contains("[lanes.extra]") && edited.contains("\"owner\""));
    std::fs::write(r.main.join(".5w.toml"), &edited).unwrap();
    // Audit reads the history by the trunk's names, and says why,
    let (out, err) = stdout(&["audit", "--json"]);
    let noted = format!("\"notes\":[\"{note}\"]");
    assert_eq!(out, audit.replace("\"notes\":[]", &noted));
    assert_eq!(err, format!("5w: {note}\n"));
    // as doctor does, reading the checkout as it stands.
    let out = r.fails(&r.main, &["doctor"]);
    assert!(
        out.contains("no QUEUE.md on main: only the uncommitted .5w.toml names it (main commits TASKS.md) — commit .5w.toml on main with the queue renamed, or revert it")
            && !out.contains("note:"),
        "{out}"
    );

    // A lane only the checkout names is no lane to add or set: commit it first,
    let err = r.refuses(&r.main, &["add", "more", ">extra"]);
    assert!(
        err.contains("unknown lane >extra: only the uncommitted .5w.toml names it — commit .5w.toml on main first"),
        "{err}"
    );
    let err = r.refuses(&r.main, &["set", "2", "lane", "extra"]);
    assert!(err.contains("commit .5w.toml on main first"), "{err}");
    // and a lane the trunk makes the owner's is not delegated, the refusal noting why.
    let err = r.refuses(&r.main, &["delegate", "1"]);
    assert!(
        err.contains(">owner (decision)") && err.contains(&format!("(note: {note})")),
        "{err}"
    );

    // A write lands in the trunk's file, section and subject, on its default lane.
    let (_, err) = stdout(&["done", "2", "--self"]);
    assert_eq!(err, format!("5w: {note}\n"));
    assert!(!r.main.join("QUEUE.md").exists());
    assert!(r.line(2).contains("via:self"), "{}", r.line(2));
    let tasks = r.tasks();
    assert!(
        !tasks.contains("## Closed") && tasks.find("## Done") < tasks.find("] #2 "),
        "{tasks}"
    );
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%s", "main"]),
        "chore(tasks): close #2 via:self"
    );
    assert_eq!(
        std::fs::read_to_string(r.main.join(".5w.toml")).unwrap(),
        edited
    );
    // Reverted, the note is gone;
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    let (_, err) = stdout(&["ready"]);
    assert!(!err.contains("uncommitted"), "{err}");
    assert!(!r.ok(&r.main, &["doctor"]).contains("uncommitted"));
    // an edit committed on the trunk is the queue's to read, and needs none.
    let extra = cfg.replace(
        "[lanes.owner]\n",
        "[lanes.extra]\nkind = \"agent\"\n\n[lanes.owner]\n",
    );
    assert_ne!(extra, cfg);
    std::fs::write(r.main.join(".5w.toml"), &extra).unwrap();
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains(&format!("note: {note}")), "{out}");
    r.git(&r.main, &["commit", "-qm", "lane extra", "--", ".5w.toml"]);
    let (_, err) = stdout(&["add", "more", ">extra"]);
    assert!(!err.contains("uncommitted"), "{err}");
    assert!(!r.ok(&r.main, &["doctor"]).contains("uncommitted"));
    r.lint_history();
}

#[test]
fn ship_and_wt_prune_read_queue_names_and_gates_from_the_committed_trunk_config() {
    let r = Repo::new("ship-committed-config");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let required = cfg.replace("require_task = false", "require_task = true");
    assert_ne!(required, cfg);
    r.commit_in(&r.main, ".5w.toml", &required);
    r.ok(&r.main, &["add", "do it"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "x.txt", "x\n");
    r.ok(&r.wt("a/x"), &["submit", "1"]);
    r.ok(&r.main, &["wt", "new", "a/untasked"]);
    r.commit_in(&r.wt("a/untasked"), "u.txt", "u\n");
    r.ok(&r.main, &["wt", "new", "t/stray"]);
    // The trunk checkout's copy renames the queue file and drops require_task, uncommitted.
    let edited = required
        .replace("file = \"TASKS.md\"", "file = \"QUEUE.md\"")
        .replace("require_task = true", "require_task = false");
    assert!(edited.contains("QUEUE.md") && edited.contains("require_task = false"));
    std::fs::write(r.main.join(".5w.toml"), &edited).unwrap();
    let note = "(note: .5w.toml on main has uncommitted edits; 5w reads the committed one — commit it first)";

    // wt prune reads the queue the trunk commits: a/x is named there, t/stray is not,
    let o = r.cli(&r.main, &["wt", "prune"]);
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(o.status.success(), "{out}{err}");
    assert!(
        out.contains("remove t/stray") && !out.contains("a/x"),
        "{out}"
    );
    assert!(err.contains("uncommitted edits"), "{err}");
    // ship its review gate and require_task,
    let err = r.refuses(&r.main, &["ship", "a/untasked"]);
    assert!(
        err.contains("no task names branch:a/untasked and require_task is on")
            && err.contains(note),
        "{err}"
    );
    // A submitted row is what ship closes, so the gate is shown on an open one.
    r.ok(&r.main, &["reject", "1", "look again"]);
    let err = r.refuses(&r.main, &["ship", "a/x"]);
    assert!(
        err.contains("never submitted: #1 [ ]") && err.contains(note),
        "{err}"
    );
    // and doctor, reading the checkout, names the fix for the rename it cannot read by.
    let err = r.refuses(&r.main, &["doctor"]);
    assert!(
        err.contains("no QUEUE.md on main: only the uncommitted .5w.toml names it (main commits TASKS.md) — commit .5w.toml on main with the queue renamed, or revert it")
            && !err.contains("init"),
        "{err}"
    );

    // Reverted, both run as before, without the note.
    std::fs::write(r.main.join(".5w.toml"), &required).unwrap();
    let err = r.refuses(&r.main, &["ship", "a/untasked"]);
    assert!(!err.contains("note"), "{err}");
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(
        out.contains("t/stray") && !out.contains("uncommitted"),
        "{out}"
    );
}

#[test]
fn wt_commands_read_worktrees_settings_from_the_committed_trunk_config() {
    let r = Repo::new("wt-committed-config");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let committed = cfg.replace(
        "links_file = \".worktree-links\"",
        "root = \"../wt-committed\"\nlinks_file = \".links-committed\"",
    );
    assert_ne!(committed, cfg);
    r.commit_in(&r.main, ".gitignore", "artifact.txt\n");
    r.commit_in(&r.main, ".links-committed", "artifact.txt\n");
    r.commit_in(&r.main, ".5w.toml", &committed);
    std::fs::write(r.main.join("artifact.txt"), "a\n").unwrap();
    // The trunk checkout's copy moves the root and the links file, uncommitted.
    let edited = committed
        .replace("../wt-committed", "../wt-edited")
        .replace(".links-committed", ".links-edited");
    std::fs::write(r.main.join(".5w.toml"), &edited).unwrap();
    let run = |args: &[&str]| {
        let o = r.cli_with_relative_wt(&r.main, args);
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        );
        assert!(o.status.success(), "{args:?}: {out}{err}");
        assert!(err.contains("uncommitted edits"), "{args:?}: {err}");
        out
    };

    // wt new puts the worktree under the committed root and links by the committed file,
    let out = run(&["wt", "new", "a/x"]);
    let dir = r.root.join("wt-committed/a-x");
    assert!(dir.join("artifact.txt").symlink_metadata().is_ok(), "{out}");
    assert!(!r.root.join("wt-edited").exists(), "{out}");
    // wt ls and wt prune find it inside that root,
    let out = run(&["wt", "ls"]);
    assert!(out.contains("a/x"), "{out}");
    let out = run(&["wt", "prune"]);
    assert!(
        out.contains("remove a/x") && !out.contains("outside the worktree root"),
        "{out}"
    );
    // and wt rm unlinks what the committed links file names.
    let out = run(&["wt", "rm", "a/x"]);
    assert!(out.contains("unlinked 1 artifact"), "{out}");
    assert!(!dir.exists(), "{out}");
}

#[test]
fn the_uncommitted_config_note_prints_before_the_command_changes_anything() {
    let r = Repo::new("note-before-effects");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let committed = cfg.replace(
        "links_file = \".worktree-links\"",
        "links_file = \".worktree-links\"\ninstall = \"echo installing >&2\"",
    );
    assert_ne!(committed, cfg);
    r.commit_in(&r.main, ".5w.toml", &committed);
    r.ok(&r.main, &["add", "do it"]);
    // The trunk checkout's copy drops the install command, uncommitted.
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    let note =
        ".5w.toml on main has uncommitted edits; 5w reads the committed one — commit it first";
    let stderr = |args: &[&str]| {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr).to_string();
        assert!(o.status.success(), "{args:?}: {err}");
        assert_eq!(err.matches(note).count(), 1, "{args:?}: {err}");
        err
    };
    let before = |err: &str, what: &str| {
        let (n, w) = (err.find(note), err.find(what));
        assert!(w.is_some() && n < w, "{err}");
    };

    // wt new --install says so before it runs the committed install command,
    let err = stderr(&["wt", "new", "a/x", "--install"]);
    before(&err, "installing");
    // as wt install does,
    let dir = r.wt("a/x");
    let err = stderr(&["wt", "install", &dir.to_string_lossy()]);
    before(&err, "installing");
    // a refusal still says it on its one line,
    let err = r.refuses(&r.main, &["wt", "new", "a/x"]);
    assert!(
        err.contains("branch a/x already exists") && err.contains(&format!("(note: {note})")),
        "{err}"
    );
    // and a queue write says it once.
    stderr(&["done", "1", "--self"]);
}

#[test]
fn a_crlf_checkout_of_the_committed_config_is_no_uncommitted_edit() {
    let r = Repo::new("config-crlf");
    r.ok(&r.main, &["add", "do it"]);
    // git checks the config out with CRLF line ends, and calls it unchanged.
    r.git(&r.main, &["config", "core.autocrlf", "true"]);
    std::fs::remove_file(r.main.join(".5w.toml")).unwrap();
    r.git(&r.main, &["checkout", "--", ".5w.toml"]);
    let text = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(text.contains("\r\n"), "{text:?}");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");

    for args in [&["ready"][..], &["add", "more"], &["audit"]] {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            o.status.success() && !err.contains("uncommitted"),
            "{args:?}: {err}"
        );
    }
    let out = r.ok(&r.main, &["doctor"]);
    assert!(!out.contains("uncommitted"), "{out}");
}

#[test]
fn a_trunk_config_broken_past_parsing_is_read_as_the_last_one_that_parsed() {
    let r = Repo::new("config-syntax");
    let server = server_of(&r);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("title_max = 120"), "{cfg}");
    let hook = server.join("hooks/pre-receive");
    let unhooked = |msg: &str, text: &str| {
        std::fs::write(r.main.join(".5w.toml"), text).unwrap();
        r.git(&r.main, &["commit", "-qam", msg]);
        std::fs::rename(&hook, server.join("hook-off")).unwrap();
        assert!(push_to(&r, &["main"]).0);
        std::fs::rename(server.join("hook-off"), &hook).unwrap();
    };
    let broken = |text: &str| text.replace("title_max = 120", "title_max = = 1");

    // Ungated before the break: the repair is plain code, and lands.
    unhooked("break the syntax", &broken(&cfg));
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "repair"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");

    // Gated before the break: still gated, the repair needs a landing.
    let gated = cfg.replace("gate_trunk = false", "gate_trunk = true");
    std::fs::write(r.main.join(".5w.toml"), &gated).unwrap();
    r.git(&r.main, &["commit", "-qam", "gate"]);
    assert!(push_to(&r, &["main"]).0);
    unhooked("break the gated syntax", &broken(&gated));
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "repair and ungate"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(!ok && err.contains("no landing record covers"), "{err}");
}

#[test]
fn a_config_broken_after_the_trunk_deleted_it_is_read_as_the_last_one_before() {
    let r = Repo::new("config-deleted-then-broken");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("file = \"TASKS.md\"", "file = \"Q.md\"");
    assert!(cfg.contains("file = \"Q.md\"") && cfg.contains("title_max = 120"));
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["mv", "TASKS.md", "Q.md"]);
    r.git(&r.main, &["commit", "-qam", "queue elsewhere"]);
    // The config is deleted, then comes back broken past parsing.
    r.git(&r.main, &["rm", "-q", ".5w.toml"]);
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qm", "drop the config"],
    );
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("title_max = 120", "title_max = = 1"),
    )
    .unwrap();
    r.git(&r.main, &["add", ".5w.toml"]);
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qm", "break the config"],
    );

    // The deletion is not a config: the queue opens by the one before it.
    let out = r.ok(&r.main, &["add", "repair the config"]);
    assert!(out.contains(".5w.toml on main is broken"), "{out}");
    let queue = std::fs::read_to_string(r.main.join("Q.md")).unwrap();
    assert!(queue.contains("repair the config"), "{queue}");
    assert!(!r.main.join("TASKS.md").exists());
}

#[test]
fn a_landing_repairing_a_config_broken_past_parsing_is_told_by_the_trunks_queue_names() {
    let r = Repo::new("config-syntax-names");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let cfg = cfg
        .replace("file = \"TASKS.md\"", "file = \"QUEUE.md\"")
        .replace("archive = \"DONE.md\"", "archive = \"ARCH.md\"")
        .replace("gate_trunk = false", "gate_trunk = true");
    assert!(
        cfg.contains("QUEUE.md") && cfg.contains("ARCH.md") && cfg.contains("gate_trunk = true")
    );
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["mv", "TASKS.md", "QUEUE.md"]);
    r.git(&r.main, &["commit", "-qam", "queue elsewhere, gated"]);
    let server = server_of(&r);
    r.ok(&r.main, &["add", "fix the config"]);
    r.ok(&r.main, &["wt", "new", "f/fix"]);
    let fix = r.wt("f/fix");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");

    // The break lands with the hook off.
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("title_max = 120", "title_max = = 1"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "break the syntax"]);
    let hook = server.join("hooks/pre-receive");
    std::fs::rename(&hook, server.join("hook-off")).unwrap();
    assert!(push_to(&r, &["main"]).0);
    std::fs::rename(server.join("hook-off"), &hook).unwrap();

    // The fix is reviewed and landed as ship would: its record names QUEUE.md's row.
    r.git(&fix, &["merge", "-q", "--ff-only", "main"]);
    r.commit_in(&fix, ".5w.toml", &cfg);
    let reviewed = r.git(&fix, &["rev-parse", "HEAD"]);
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.ok(&r.main, &["submit", "1", "f/fix"]);
    r.ok(&r.main, &["accept", "1"]);
    r.git(&r.main, &["checkout", "--", ".5w.toml"]);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    let accepted = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(&r.main, &["cherry-pick", &reviewed]);
    let tip = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(
        &r.main,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!("chore(tasks): land #1\n\nLanded: {accepted}..{tip}"),
        ],
    );
    let (ok, err) = push_to(&r, &["main", &format!("{reviewed}:refs/5w/reviewed/1")]);
    assert!(ok, "{err}");
}

#[test]
fn a_gated_trunk_whose_config_broke_lands_its_repair_through_5w() {
    // A syntax error, and a key this 5w does not know.
    for (name, syntax) in [("repair-syntax", true), ("repair-key", false)] {
        let r = Repo::new(name);
        let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
            .unwrap()
            .replace("gate_trunk = false", "gate_trunk = true");
        std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
        r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
        let server = server_of(&r);
        // The note goes to stderr: what a command prints stays what it prints.
        let path = |b: &str| {
            let o = r.cli(&r.main, &["wt", "path", b]);
            PathBuf::from(String::from_utf8_lossy(&o.stdout).trim())
        };
        // A branch forked before the break still commits the good config.
        r.ok(&r.main, &["add", "early code"]);
        r.ok(&r.main, &["wt", "new", "f/early"]);
        r.commit_in(&path("f/early"), "early.txt", "x\n");
        // And a repair started before the break, whose edit conflicts with it.
        r.ok(&r.main, &["add", "early repair"]);
        r.ok(&r.main, &["wt", "new", "f/stale"]);
        let stale = if syntax {
            cfg.replace("title_max = 120", "title_max = 100")
        } else {
            cfg.replace("[sections]\n", "[sections]\n# repaired\n")
        };
        assert_ne!(stale, cfg);
        r.commit_in(&path("f/stale"), ".5w.toml", &stale);
        let broken = if syntax {
            cfg.replace("title_max = 120", "title_max = = 1")
        } else {
            cfg.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n")
        };
        assert_ne!(broken, cfg);
        std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
        r.git(&r.main, &["commit", "-qam", "break the config"]);
        let hook = server.join("hooks/pre-receive");
        std::fs::rename(&hook, server.join("hook-off")).unwrap();
        assert!(push_to(&r, &["main"]).0);
        std::fs::rename(server.join("hook-off"), &hook).unwrap();

        // The queue opens by the trunk's last config that reads, saying so.
        let out = r.ok(&r.main, &["add", "repair the config"]);
        assert!(
            out.contains(".5w.toml on main is broken")
                && out.contains("upgrade 5w, or ship the repair"),
            "{out}"
        );
        r.ok(&r.main, &["add", "plain code"]);
        r.ok(&r.main, &["add", "repair, and rename the queue"]);
        r.ok(&r.main, &["wt", "new", "f/fix"]);
        r.commit_in(&path("f/fix"), ".5w.toml", &cfg);
        r.ok(&r.main, &["wt", "new", "f/code"]);
        r.commit_in(&path("f/code"), "code.txt", "x\n");
        r.ok(&r.main, &["wt", "new", "f/rename"]);
        r.commit_in(
            &path("f/rename"),
            ".5w.toml",
            &cfg.replace("file = \"TASKS.md\"", "file = \"Q.md\""),
        );
        for (id, b) in [
            ("1", "f/early"),
            ("2", "f/stale"),
            ("3", "f/fix"),
            ("4", "f/code"),
            ("5", "f/rename"),
        ] {
            r.ok(&r.main, &["submit", id, b]);
        }
        r.ok(&r.main, &["accept", "1", "2", "3", "4", "5"]);
        // Lint still reports the broken config, and says nothing of the repair open.
        assert!(
            !r.fails(&r.main, &["lint"])
                .contains("last config that parses")
        );
        let out = r.ok(&path("f/early"), &["lint", "--staged"]);
        assert!(!out.contains("last config that parses"), "{out}");

        // Only the repair ships while the trunk's config is broken: judged by what
        // would land, so neither new code nor a branch from before the break does.
        let before = r.git(&r.main, &["rev-parse", "main"]);
        for b in ["f/code", "f/early"] {
            let err = r.refuses(&r.main, &["ship", b, "--sync"]);
            assert!(
                err.contains(".5w.toml on main is broken")
                    && err.contains("upgrade 5w, or ship the repair"),
                "{err}"
            );
        }
        // A repair whose merge conflicts lands nothing: rebasing it is the fix.
        let err = r.refuses(&r.main, &["ship", "f/stale", "--sync"]);
        assert!(
            err.contains(".5w.toml on main is broken")
                && err.contains("rebase it onto main")
                && !err.contains("ship the repair"),
            "{err}"
        );
        // A git without `merge-tree --write-tree` (before 2.38) conflicts nothing:
        // the clean repair is refused as before, not told to rebase.
        let real = Command::new("sh")
            .args(["-c", "command -v git"])
            .output()
            .unwrap();
        let real = String::from_utf8_lossy(&real.stdout).trim().to_string();
        let dir = r.root.join("old-git");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("git"),
            format!(
                "#!/bin/sh\n\
                 case \" $* \" in *\" merge-tree --write-tree \"*) echo usage >&2; exit 129;; esac\n\
                 exec {real} \"$@\"\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(
            dir.join("git"),
            std::os::unix::fs::PermissionsExt::from_mode(0o755),
        )
        .unwrap();
        let mut c = Command::new(bin5w());
        c.args(["ship", "f/fix", "--sync"]).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("PATH", format!("{}:{}", dir.display(), path_with_5w()));
        let err = refusal(&c.output().unwrap(), &["ship", "f/fix", "--sync"]);
        assert!(
            err.contains("upgrade 5w, or ship the repair") && !err.contains("rebase"),
            "{err}"
        );
        // Nor a repair that renames what the gate reads the queue by.
        let err = r.refuses(&r.main, &["ship", "f/rename", "--sync"]);
        assert!(
            err.contains("keeps file = \"TASKS.md\"; rename in a later commit"),
            "{err}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), before);
        // --accepted ships the repair first, and stops: the rest ships under it.
        // The gate still reads as on: the landing is recorded, and the server takes it.
        let out = r.ok(&r.main, &["ship", "--accepted", "--sync"]);
        assert!(
            out.contains("landing of #3 recorded")
                && out.contains("again ships the rest")
                && !out.contains("landing of #1")
                && !out.contains("landing of #2"),
            "{out}"
        );
        assert_eq!(r.git(&r.main, &["show", "main:.5w.toml"]), cfg.trim_end());
        let reviewed = r
            .line(3)
            .split_whitespace()
            .find_map(|w| w.strip_prefix("reviewed:"))
            .unwrap()
            .to_string();
        let (ok, err) = push_to(&r, &["main", &format!("{reviewed}:refs/5w/reviewed/3")]);
        assert!(ok, "{err}");
        assert_eq!(
            r.git(&server, &["rev-parse", "main"]),
            r.git(&r.main, &["rev-parse", "main"])
        );
        // Repaired, 5w opens as before and the rest ships normally.
        for (b, id) in [("f/early", 1), ("f/code", 4)] {
            let out = r.ok(&r.main, &["ship", b, "--sync"]);
            assert!(
                out.contains(&format!("landing of #{id} recorded")) && !out.contains("broken"),
                "{out}"
            );
        }
    }
}

#[test]
fn a_repair_after_two_renaming_breaks_is_landed_under_the_names_the_server_reads() {
    let r = Repo::new("config-two-breaks");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("gate_trunk = false", "gate_trunk = true");
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = server_of(&r);
    let hook = server.join("hooks/pre-receive");
    let unhooked = |msg: &str| {
        r.git(&r.main, &["commit", "-qam", msg]);
        std::fs::rename(&hook, server.join("hook-off")).unwrap();
        assert!(push_to(&r, &["main"]).0);
        std::fs::rename(server.join("hook-off"), &hook).unwrap();
    };
    // The names the gate reads from here on.
    let renamed = cfg
        .replace("file = \"TASKS.md\"", "file = \"QUEUE.md\"")
        .replace(
            "commit_prefix = \"chore(tasks)\"",
            "commit_prefix = \"chore(queue)\"",
        );
    assert!(renamed.contains("QUEUE.md") && renamed.contains("chore(queue)"));
    // First break: it parses, 5w rejects a key, and it renames the queue.
    let first = renamed.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n");
    assert_ne!(first, renamed);
    std::fs::write(r.main.join(".5w.toml"), &first).unwrap();
    r.git(&r.main, &["mv", "TASKS.md", "QUEUE.md"]);
    unhooked("break the config, rename the queue");
    // Second break: past parsing, so the rename it spells says nothing.
    let second = first
        .replace("QUEUE.md", "Q2.md")
        .replace("title_max = 120", "title_max = = 1");
    assert!(second.contains("Q2.md") && second.contains("= = 1"));
    std::fs::write(r.main.join(".5w.toml"), &second).unwrap();
    unhooked("break the syntax too");

    // The client reads the queue by the names the server does.
    r.ok(&r.main, &["add", "repair the config"]);
    let queue = std::fs::read_to_string(r.main.join("QUEUE.md")).unwrap();
    assert!(queue.contains("repair the config"), "{queue}");
    assert!(!r.main.join("TASKS.md").exists());
    r.ok(&r.main, &["wt", "new", "f/fix"]);
    // The broken-config note goes to stderr: the path is stdout.
    let o = r.cli(&r.main, &["wt", "path", "f/fix"]);
    let fix = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    r.commit_in(&fix, ".5w.toml", &renamed);
    r.ok(&r.main, &["submit", "1", "f/fix"]);
    r.ok(&r.main, &["accept", "1"]);
    let out = r.ok(&r.main, &["ship", "f/fix", "--sync"]);
    assert!(out.contains("landing of #1 recorded"), "{out}");
    let subject = r.git(&r.main, &["log", "-1", "--format=%s", "main"]);
    assert!(subject.starts_with("chore(queue): land #1"), "{subject}");
    let queue = std::fs::read_to_string(r.main.join("QUEUE.md")).unwrap();
    let reviewed = queue
        .lines()
        .find(|l| l.contains("] #1 "))
        .and_then(|l| {
            l.split_whitespace()
                .find_map(|w| w.strip_prefix("reviewed:"))
        })
        .unwrap_or_else(|| panic!("{queue}"))
        .to_string();
    let (ok, err) = push_to(&r, &["main", &format!("{reviewed}:refs/5w/reviewed/1")]);
    assert!(ok, "{err}");
    assert_eq!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "main"])
    );
}

#[test]
fn a_break_that_renames_the_queue_in_place_names_the_config_and_its_repair() {
    for gated in [true, false] {
        let r = Repo::new(&format!("config-rename-in-place-{gated}"));
        let mut cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
        if gated {
            cfg = cfg.replace("gate_trunk = false", "gate_trunk = true");
        } else {
            // The queue already moved, the way 5w reads a rename.
            cfg = cfg.replace("file = \"TASKS.md\"", "file = \"Q.md\"");
            r.git(&r.main, &["mv", "TASKS.md", "Q.md"]);
        }
        std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
        r.git(&r.main, &["commit", "-qam", "set up"]);
        let server = server_of(&r);
        r.ok(&r.main, &["hook", "install", "pre-commit"]);
        let hook = server.join("hooks/pre-receive");
        let unhooked = |msg: &str| {
            r.git(&r.main, &["commit", "--no-verify", "-qam", msg]);
            std::fs::rename(&hook, server.join("hook-off")).unwrap();
            assert!(push_to(&r, &["main"]).0);
            std::fs::rename(server.join("hook-off"), &hook).unwrap();
        };
        // One break renames the queue (gated) or drops its name (back to the
        // default), and the queue file stays where it was.
        let (old, new) = if gated {
            ("TASKS.md", "QUEUE.md")
        } else {
            ("Q.md", "TASKS.md")
        };
        let renamed = if gated {
            cfg.replace("file = \"TASKS.md\"", "file = \"QUEUE.md\"")
        } else {
            cfg.replace("file = \"Q.md\"\n", "")
        };
        assert_ne!(renamed, cfg);
        let broken = renamed.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n");
        std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
        unhooked("break the config, rename the queue in place");

        // The refusal names the broken config and the repair, not `init`.
        for cmd in [&["add", "repair the config"][..], &["ready"]] {
            let err = r.refuses(&r.main, cmd);
            assert!(
                err.contains(".5w.toml on main is broken")
                    && err.contains(&format!("names the queue {new}, not {old}"))
                    && err.contains(&format!("file = \"{old}\""))
                    && !err.contains("--no-verify")
                    && !err.contains("init"),
                "{err}"
            );
            // Past the server's hook is an admin's step, needed only under the gate.
            assert_eq!(err.contains("an admin"), gated, "{err}");
            assert_eq!(err.contains("past the server's hook"), gated, "{err}");
        }

        // The pre-commit hook takes the repair it names — the trunk's last accepted
        // names, the file the broken config names being absent — and no other name.
        let commit = |msg: &str| r.git_path(&r.main, &path_with_5w(), &["commit", "-qam", msg]);
        let elsewhere = cfg.replace(&format!("file = \"{old}\""), "file = \"ELSE.md\"");
        std::fs::write(r.main.join(".5w.toml"), &elsewhere).unwrap();
        let o = commit("rename the queue elsewhere");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(!o.status.success() && err.contains("keeps file"), "{err}");
        std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
        let o = commit("repair the config");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{err}");
        // The repair lands, and the queue opens again.
        if gated {
            // No landing can cover it: the server refuses it naming the admin's
            // step, not a ship.
            let (ok, err) = push_to(&r, &["main"]);
            assert!(
                !ok && err.contains(".5w.toml on main is broken")
                    && err.contains(&format!("names the queue {new}, not {old}"))
                    && err.contains("an admin")
                    && err.contains("past the server's hook")
                    && !err.contains("ship it from"),
                "{err}"
            );
            std::fs::rename(&hook, server.join("hook-off")).unwrap();
            assert!(push_to(&r, &["main"]).0);
            std::fs::rename(server.join("hook-off"), &hook).unwrap();
        } else {
            let (ok, err) = push_to(&r, &["main"]);
            assert!(ok, "{err}");
        }
        r.ok(&r.main, &["add", "after the repair"]);
    }
}

#[test]
fn a_break_that_renames_the_archive_in_place_refuses_rather_than_reading_it_empty() {
    let r = Repo::new("config-archive-in-place");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["hook", "install", "pre-commit"]);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    // One break renames the archive, and the archive file stays where it was.
    let broken = cfg
        .replace("archive = \"DONE.md\"", "archive = \"DONE2.md\"")
        .replace("[sections]\n", "[sections]\ntrunk = \"main\"\n");
    assert!(broken.contains("DONE2.md") && broken.contains("[sections]\ntrunk"));
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(
        &r.main,
        &[
            "commit",
            "--no-verify",
            "-qam",
            "break the config, rename the archive",
        ],
    );

    // Read as empty, #1 would drop out of every read, its id would be reused and
    // its accepted row would no longer authorise the branch.
    for cmd in [
        &["add", "second"][..],
        &["ready"],
        &["show", "1"],
        &["ship", "--accepted"],
    ] {
        let err = r.refuses(&r.main, cmd);
        assert!(
            err.contains(".5w.toml on main is broken")
                && err.contains("names the archive DONE2.md, not DONE.md")
                && err.contains("archive = \"DONE.md\"")
                && !err.contains("--no-verify"),
            "{cmd:?}: {err}"
        );
    }
    assert!(!r.tasks().contains("second"));
    // Ship's gate reads the archive too: a repair of the config that keeps the
    // broken names is refused before the gate reads it as empty.
    let good = broken.replace("[sections]\ntrunk = \"main\"\n", "[sections]\n");
    r.ok(&r.main, &["wt", "new", "r/fix"]);
    // The broken-config note goes to stderr: the path is stdout.
    let o = r.cli(&r.main, &["wt", "path", "r/fix"]);
    let fix = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
    r.commit_in(&fix, ".5w.toml", &good);
    let err = r.refuses(&r.main, &["ship", "r/fix"]);
    assert!(
        err.contains("names the archive DONE2.md, not DONE.md"),
        "{err}"
    );

    // The pre-commit hook takes the repair it names — the trunk's last accepted
    // names, the archive the broken config names being absent — and no other name.
    let commit = |msg: &str| r.git_path(&r.main, &path_with_5w(), &["commit", "-qam", msg]);
    let elsewhere = cfg.replace("archive = \"DONE.md\"", "archive = \"ELSE.md\"");
    std::fs::write(r.main.join(".5w.toml"), &elsewhere).unwrap();
    let o = commit("rename the archive elsewhere");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && err.contains("keeps archive"),
        "{err}"
    );
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    let o = commit("repair the config");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    // The repair opens the queue again, and ids stay taken.
    r.ok(&r.main, &["add", "second"]);
    assert!(r.tasks().contains("#2 second"));
    assert!(r.ok(&r.main, &["show", "1"]).contains("archived"));
}

#[test]
fn the_server_names_an_archive_renamed_in_place_not_the_task() {
    let r = Repo::new("config-archive-in-place-server");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("gate_trunk = false", "gate_trunk = true");
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = server_of(&r);
    // #1 accepted and archived, not shipped yet.
    r.ok(&r.main, &["add", "first"]);
    assert!(push_to(&r, &["main"]).0);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    let reviewed = r.git(&wt, &["rev-parse", "HEAD"]);
    r.ok(&r.main, &["submit", "1", "a/x"]);
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["archive"]);
    let (ok, err) = push_to(
        &r,
        &["main", "a/x", &format!("{reviewed}:refs/5w/reviewed/1")],
    );
    assert!(ok, "{err}");
    // One break renames the archive, and the archive file stays where it was; it
    // also moves the queue, which stays renamed, and renames the commit prefix.
    let broken = cfg
        .replace("archive = \"DONE.md\"", "archive = \"DONE2.md\"")
        .replace("file = \"TASKS.md\"", "file = \"Q.md\"")
        .replace(
            "commit_prefix = \"chore(tasks)\"",
            "commit_prefix = \"queue\"",
        )
        .replace("[sections]\n", "[sections]\ntrunk = \"main\"\n");
    assert!(broken.contains("DONE2.md") && broken.contains("[sections]\ntrunk"));
    assert!(broken.contains("Q.md") && broken.contains("\"queue\""));
    r.git(&r.main, &["mv", "TASKS.md", "Q.md"]);
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(
        &r.main,
        &["commit", "-qam", "break the config, rename the archive"],
    );
    let hook = server.join("hooks/pre-receive");
    std::fs::rename(&hook, server.join("hook-off")).unwrap();
    assert!(push_to(&r, &["main"]).0);
    std::fs::rename(server.join("hook-off"), &hook).unwrap();
    let blames_the_config = |out: &str| {
        out.contains(".5w.toml on main is broken")
            && out.contains("names the archive DONE2.md, not DONE.md")
            && out.contains("archive = \"DONE.md\", commit_prefix = \"chore(tasks)\"")
            && !out.contains("file = ")
            && out.contains("an admin")
            && !out.contains("not in the queue")
            && !out.contains("no task names it")
    };

    // The forge's check of the branch: #1's row is in the archive the break left.
    let o = r.cli(
        &r.main,
        &["ci", "--branch", "a/x", "--head", "a/x", "--trunk", "main"],
    );
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(!o.status.success() && blames_the_config(&out), "{out}");

    // A landing of #1, pushed with a config that parses: the record cannot be
    // judged, and is refused naming the config, not the task.
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "repair the config"]);
    let base = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(&r.main, &["cherry-pick", &reviewed]);
    let tip = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(
        &r.main,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            // The prefix the server reads is the broken config's.
            &format!("queue: land #1\n\nLanded: {base}..{tip}"),
        ],
    );
    let before = r.git(&server, &["rev-parse", "main"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(
        !ok && err.contains("land #1 covers nothing") && blames_the_config(&err),
        "{err}"
    );
    assert_eq!(r.git(&server, &["rev-parse", "main"]), before);
}

#[test]
fn a_ci_check_reads_the_queue_and_require_task_at_the_trunk_it_checks_against() {
    let r = Repo::new("ci-stale-trunk-config");
    // Once the queue was OLDQ.md, the archive OLD.md, and no task was required.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("file = \"TASKS.md\"") && cfg.contains("require_task = false"));
    r.git(&r.main, &["mv", "TASKS.md", "OLDQ.md"]);
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("file = \"TASKS.md\"", "file = \"OLDQ.md\"")
            .replace("archive = \"DONE.md\"", "archive = \"OLD.md\""),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "queue in OLDQ.md"]);
    let stale = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(&r.main, &["mv", "OLDQ.md", "TASKS.md"]);
    let required = cfg.replace("require_task = false", "require_task = true");
    std::fs::write(r.main.join(".5w.toml"), &required).unwrap();
    r.git(
        &r.main,
        &["commit", "-qam", "queue in TASKS.md, tasks required"],
    );
    let trunk = r.git(&r.main, &["rev-parse", "HEAD"]);
    // b/y is submitted, not accepted; c/z, which no task names, turns require_task off.
    r.ok(&r.main, &["add", "y", "branch:b/y"]);
    r.ok(&r.main, &["wt", "new", "b/y"]);
    r.commit_in(&r.wt("b/y"), "y.txt", "y\n");
    r.ok(&r.main, &["submit", "1", "b/y"]);
    r.git(&r.main, &["branch", "c/z", &trunk]);
    let side = r.root.join("side");
    r.git(
        &r.main,
        &["worktree", "add", "-q", side.to_str().unwrap(), "c/z"],
    );
    r.commit_in(&side, ".5w.toml", &cfg);
    let tip = r.git(&r.main, &["rev-parse", "HEAD"]);
    let forge = r.root.join("forge.git");
    let fp = forge.to_str().unwrap();
    r.git(
        &r.root,
        &["clone", "-q", "--bare", r.main.to_str().unwrap(), fp],
    );
    let clone = |name: &str, at: &str| {
        let dir = r.root.join(name);
        r.git(&r.root, &["clone", "-q", fp, dir.to_str().unwrap()]);
        r.git(&dir, &["checkout", "-q", "--detach", at]);
        dir
    };
    let refused = |dir: &Path, b: &str, trunk: &str| {
        let o = r.cli(
            dir,
            &[
                "ci",
                "--branch",
                b,
                "--head",
                &format!("origin/{b}"),
                "--trunk",
                trunk,
            ],
        );
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        assert!(!o.status.success(), "{b} at {trunk}: {out}");
        out
    };
    let unaccepted = |out: &str| out.contains("#1: not accepted yet");
    let unnamed = |out: &str| out.contains("c/z: no task names it, and require_task is on");

    // A persistent clone whose local main stayed at the old config: --trunk speaks.
    let ci = clone("ci", "origin/b/y");
    r.git(&ci, &["update-ref", "refs/heads/main", &stale]);
    let out = refused(&ci, "b/y", "origin/main");
    assert!(unaccepted(&out), "{out}");
    r.git(&ci, &["checkout", "-q", "--detach", "origin/c/z"]);
    let out = refused(&ci, "c/z", "origin/main");
    assert!(unnamed(&out), "{out}");

    // A clone with no main at all, checked against a sha: not the branch's own config.
    let bare = clone("ci-sha", "origin/c/z");
    for gone in [
        "refs/heads/main",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ] {
        r.git(&bare, &["update-ref", "-d", "--no-deref", gone]);
    }
    let out = refused(&bare, "c/z", &tip);
    assert!(unnamed(&out), "{out}");
    let out = refused(&bare, "b/y", &tip);
    assert!(unaccepted(&out), "{out}");

    // Accepted and archived, b/y passes: its row is read from the trunk's archive.
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["archive"]);
    r.git(&r.main, &["push", "-q", fp, "main"]);
    r.git(&ci, &["fetch", "-q", "origin"]);
    r.git(&ci, &["checkout", "-q", "--detach", "origin/b/y"]);
    let o = r.cli(
        &ci,
        &[
            "ci",
            "--branch",
            "b/y",
            "--head",
            "origin/b/y",
            "--trunk",
            "origin/main",
        ],
    );
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(
        o.status.success() && out.contains("#1 accepted at"),
        "{out}"
    );
}

#[test]
fn a_ci_check_against_a_trunk_ref_that_is_not_the_configured_trunk_refuses_naming_the_fix() {
    let r = Repo::new("ci-trunk-not-default");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"main\""));
    // The forge's default branch is develop, split off main before any task: its
    // config names main, and its queue has none of main's.
    r.git(&r.main, &["branch", "develop", "main"]);
    // A stack: s/b onto s/a, both accepted.
    r.ok(&r.main, &["add", "bottom", "branch:s/a"]);
    r.ok(&r.main, &["add", "top", "branch:s/b"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    r.commit_in(&r.wt("s/a"), "a", "a\n");
    r.ok(&r.main, &["submit", "1", "s/a"]);
    r.ok(&r.main, &["wt", "new", "s/b", "--from", "s/a"]);
    r.commit_in(&r.wt("s/b"), "b", "b\n");
    r.ok(&r.main, &["submit", "2", "s/b"]);
    r.ok(&r.main, &["accept", "1", "2"]);
    let tip = r.git(&r.main, &["rev-parse", "main"]);
    let forge = r.root.join("forge.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            forge.to_str().unwrap(),
        ],
    );
    let ci = r.root.join("ci");
    r.git(
        &r.root,
        &["clone", "-q", forge.to_str().unwrap(), ci.to_str().unwrap()],
    );
    r.git(&ci, &["checkout", "-q", "--detach", "origin/s/b"]);
    let check = |b: &str, base: &str, trunk: &str| {
        let o = r.cli(
            &ci,
            &[
                "ci",
                "--branch",
                b,
                "--base",
                base,
                "--head",
                &format!("origin/{b}"),
                "--trunk",
                trunk,
            ],
        );
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.success(), out)
    };

    // Against the trunk, the stack passes: each change request is its own branch's.
    for trunk in ["origin/main", "refs/remotes/origin/main", tip.as_str()] {
        let (ok, out) = check("s/a", "origin/main", trunk);
        assert!(ok, "s/a at {trunk}: {out}");
        let (ok, out) = check("s/b", "origin/s/a", trunk);
        assert!(ok, "s/b at {trunk}: {out}");
    }
    // Against develop, one line naming the fix, not a finding per task.
    for trunk in ["origin/develop", "refs/remotes/origin/develop"] {
        let (ok, out) = check("s/b", "origin/s/a", trunk);
        assert!(!ok, "{out}");
        assert_eq!(
            out,
            format!(
                "5w: ci: --trunk {trunk} is branch develop, but its .5w.toml names the trunk main — make main the forge's default branch, or pass --trunk for main\n"
            )
        );
    }
    r.git(&ci, &["branch", "develop", "origin/develop"]);
    assert!(
        r.fails(&ci, &["ci", "--branch", "s/b", "--trunk", "develop"])
            .contains("--trunk develop is branch develop, but its .5w.toml names the trunk main")
    );
}

#[test]
fn a_ci_check_refuses_a_queue_renamed_in_place_rather_than_reading_no_task() {
    let r = Repo::new("config-queue-in-place-ci");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("file = \"TASKS.md\"") && cfg.contains("require_task = false"));
    // #1 names a/x, submitted and not accepted.
    r.ok(&r.main, &["add", "first", "branch:a/x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "f", "1\n");
    r.ok(&r.main, &["submit", "1", "a/x"]);
    // One break renames the queue in place and names another trunk.
    let broken = cfg
        .replace("file = \"TASKS.md\"", "file = \"Q2.md\"")
        .replace("trunk = \"main\"", "trunk = \"x\"")
        + "bogus = 1\n";
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qam", "break the config"],
    );
    let forge = r.root.join("forge.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            forge.to_str().unwrap(),
        ],
    );
    let ci = ci_clone(&r, &forge, "ci");
    let run = |args: &[&str]| {
        let o = r.cli(
            &ci,
            &[&["ci", "--branch", "a/x", "--head", "origin/a/x"], args].concat(),
        );
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.success(), out)
    };
    let blames_the_config = |out: &str| {
        out.contains(".5w.toml on main is broken")
            && out.contains("names the queue Q2.md, not TASKS.md")
            && out.contains("file = \"TASKS.md\"")
            && !out.contains("unreviewed change")
            && !out.contains("no task names")
    };

    // Read empty, the queue would drop #1's row and pass a/x as unreviewed: refused
    // with the repair, the summary naming the trunk checked against, not x.
    let (ok, out) = run(&[]);
    assert!(!ok && blames_the_config(&out), "{out}");
    assert!(
        out.contains("a/x into main") && !out.contains("into x"),
        "{out}"
    );
    let (ok, out) = run(&["--trunk", "origin/main"]);
    assert!(!ok && blames_the_config(&out), "{out}");
    assert!(out.contains("a/x into origin/main"), "{out}");
}

#[test]
fn a_ci_note_over_a_broken_config_names_the_trunk_read_and_claims_only_a_real_repair() {
    let r = Repo::new("config-broken-note-ci");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"main\""));
    // a/x predates the break and leaves .5w.toml alone.
    r.ok(&r.main, &["add", "first", "branch:a/x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "f", "1\n");
    r.ok(&r.main, &["submit", "1", "a/x"]);
    // The break names another trunk.
    let broken = cfg.replace("trunk = \"main\"", "trunk = \"x\"") + "bogus = 1\n";
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qam", "break the config"],
    );
    // b/y, off the broken trunk, commits the fix.
    let side = r.root.join("side");
    r.git(
        &r.main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "b/y",
            side.to_str().unwrap(),
            "main",
        ],
    );
    std::fs::write(side.join(".5w.toml"), &cfg).unwrap();
    r.git(&side, &["commit", "--no-verify", "-qam", "fix the config"]);
    let forge = r.root.join("forge.git");
    let push = || {
        let _ = std::fs::remove_dir_all(&forge);
        r.git(
            &r.root,
            &[
                "clone",
                "-q",
                "--bare",
                r.main.to_str().unwrap(),
                forge.to_str().unwrap(),
            ],
        );
    };
    push();
    let run = |ci: &Path, b: &str| {
        let head = format!("origin/{b}");
        let o = r.cli(ci, &["ci", "--branch", b, "--head", &head]);
        (
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    };

    // The note names the trunk the config was read from, not the one it names.
    let ci = ci_clone(&r, &forge, "ci");
    let (_, err) = run(&ci, "a/x");
    assert!(
        err.contains("main's .5w.toml is unreadable") && !err.contains("x's .5w.toml"),
        "{err}"
    );
    // A change request that leaves .5w.toml alone is no repair.
    assert!(!err.contains("repairs it"), "{err}");
    // One that commits a config is.
    let (_, err) = run(&ci, "b/y");
    assert!(
        err.contains("main's .5w.toml is unreadable; this change request repairs it"),
        "{err}"
    );

    // A queue linked on that trunk is named on it, not on x.
    link_queue(&r);
    push();
    let ci = ci_clone(&r, &forge, "ci-link");
    let (out, err) = run(&ci, "a/x");
    let text = format!("{out}{err}");
    assert!(text.contains("TASKS.md is a symlink on main"), "{text}");
    assert!(!text.contains("symlink on x"), "{text}");
}

#[test]
fn a_push_repairing_a_broken_config_that_renames_the_trunk_is_judged_onto_the_trunk_read() {
    let r = Repo::new("config-broken-rename-push");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"main\""));
    r.git(&r.main, &["branch", "a/x"]);
    // The break names another trunk; b/y, off it, commits the fix.
    let broken = cfg.replace("trunk = \"main\"", "trunk = \"x\"") + "bogus = 1\n";
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qam", "break the config"],
    );
    r.git(&r.main, &["branch", "b/y"]);
    r.git(&r.main, &["branch", "c/z"]);
    let side = r.root.join("side");
    r.git(
        &r.main,
        &["worktree", "add", "-q", side.to_str().unwrap(), "b/y"],
    );
    std::fs::write(side.join(".5w.toml"), &cfg).unwrap();
    r.git(&side, &["commit", "--no-verify", "-qam", "fix the config"]);
    r.git(&side, &["checkout", "-q", "c/z"]);
    r.commit_in(&side, "code.txt", "x\n");
    let forge = r.root.join("forge.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            forge.to_str().unwrap(),
        ],
    );
    let ci = ci_clone(&r, &forge, "ci");
    let push = |to: &str, b: &str| {
        r.cli(
            &ci,
            &[
                "ci",
                "--ref",
                to,
                "--base",
                "origin/main",
                "--head",
                &format!("origin/{b}"),
            ],
        )
    };

    // The repair pushed onto the trunk the config was read from is judged, and passes.
    let o = push("refs/heads/main", "b/y");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        o.status.success() && err.contains("main's .5w.toml is unreadable; this push repairs it"),
        "{err}"
    );
    // Plain code onto it is refused, naming that trunk, not the one the break names.
    let o = push("refs/heads/main", "c/z");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success()
            && err.contains("main's .5w.toml is unreadable")
            && err.contains("push a commit that fixes .5w.toml to main")
            && !err.contains("to x"),
        "{err}"
    );
    // The repair pushed to the name the break gives is no trunk push: refused.
    let o = push("refs/heads/x", "b/y");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && err.contains("push a commit that fixes .5w.toml to main"),
        "{err}"
    );
    // A change request of plain code names that trunk too.
    let o = r.cli(&ci, &["ci", "--branch", "c/z", "--head", "origin/c/z"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success()
            && err.contains("fix .5w.toml on c/z, or push a commit that fixes it to main"),
        "{err}"
    );

    // Judged as a push onto that trunk, the repair of a gated trunk needs a landing.
    let gated = broken.replace("gate_trunk = false", "gate_trunk = true");
    assert_ne!(gated, broken);
    std::fs::write(r.main.join(".5w.toml"), &gated).unwrap();
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qam", "gate, still broken"],
    );
    r.git(&r.main, &["branch", "d/w"]);
    r.git(&side, &["checkout", "-q", "d/w"]);
    std::fs::write(side.join(".5w.toml"), &cfg).unwrap();
    r.git(
        &side,
        &["commit", "--no-verify", "-qam", "repair and ungate"],
    );
    let fp = forge.to_str().unwrap();
    r.git(&r.main, &["push", "-q", fp, "main", "d/w"]);
    r.git(
        &ci,
        &[
            "fetch",
            "-q",
            "origin",
            "+main:main",
            "d/w:refs/remotes/origin/d/w",
        ],
    );
    let o = push("refs/heads/main", "d/w");
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success()
            && err.contains("this push repairs it")
            && err.contains("no landing record covers"),
        "{err}"
    );
}

#[test]
fn a_ci_clone_reads_an_archive_renamed_in_place_at_the_trunk_it_checks_against() {
    let r = Repo::new("config-archive-in-place-ci");
    // The archive was once OLD.md: a clone whose main stayed there reads that name.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("archive = \"DONE.md\"") && cfg.contains("trunk = \"main\""));
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("archive = \"DONE.md\"", "archive = \"OLD.md\""),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "archive to OLD.md"]);
    let stale = r.git(&r.main, &["rev-parse", "HEAD"]);
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "archive to DONE.md"]);
    // #1 accepted and archived.
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&r.main, &["submit", "1", "a/x"]);
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["archive"]);
    // One break renames the archive in place and names another trunk.
    let broken = cfg
        .replace("archive = \"DONE.md\"", "archive = \"DONE2.md\"")
        .replace("trunk = \"main\"", "trunk = \"x\"")
        + "bogus = 1\n";
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qam", "break the config"],
    );
    let forge = r.root.join("forge.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            forge.to_str().unwrap(),
        ],
    );
    let ci = ci_clone(&r, &forge, "ci");
    let run = |args: &[&str]| {
        let o = r.cli(
            &ci,
            &[&["ci", "--branch", "a/x", "--head", "origin/a/x"], args].concat(),
        );
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.success(), out)
    };
    let blames_the_config = |out: &str| {
        out.contains(".5w.toml on main is broken")
            && out.contains("names the archive DONE2.md, not DONE.md")
            && out.contains("archive = \"DONE.md\"")
            && !out.contains("unreviewed change")
            && !out.contains("no task names it")
    };

    // The names are main's, which the clone guessed: read at main, whether or not
    // --trunk names it, and not at the trunk x its broken config names.
    for args in [&[][..], &["--trunk", "origin/main"]] {
        let (ok, out) = run(args);
        assert!(!ok && blames_the_config(&out), "{args:?}: {out}");
    }
    // A stale local main, from before the break, does not speak for --trunk.
    r.git(&ci, &["update-ref", "refs/heads/main", &stale]);
    let (ok, out) = run(&["--trunk", "origin/main"]);
    assert!(!ok && blames_the_config(&out), "{out}");
}

#[test]
fn a_break_mixing_a_moved_queue_and_an_archive_renamed_in_place_names_each_repair() {
    // The queue moved with its file or renamed in place; the archive renamed in
    // place, or renamed with no archive file under either name.
    for (moved, archived) in [(true, true), (false, true), (false, false)] {
        let r = Repo::new(&format!("config-mixed-rename-{moved}-{archived}"));
        r.ok(&r.main, &["add", "first"]);
        r.ok(&r.main, &["wt", "new", "a/x"]);
        let wt = r.wt("a/x");
        r.commit_in(&wt, "f", "1\n");
        r.ok(&wt, &["submit", "1"]);
        r.ok(&r.main, &["accept", "1"]);
        if archived {
            r.ok(&r.main, &["archive"]);
        }
        assert_eq!(r.main.join("DONE.md").exists(), archived);
        let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
            .unwrap()
            .replace("gate_trunk = false", "gate_trunk = true");
        std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
        r.git(&r.main, &["commit", "-qam", "gate"]);
        let server = server_of(&r);
        r.ok(&r.main, &["hook", "install", "pre-commit"]);
        let hook = server.join("hooks/pre-receive");
        let past_hook = || {
            std::fs::rename(&hook, server.join("hook-off")).unwrap();
            assert!(push_to(&r, &["main"]).0);
            std::fs::rename(server.join("hook-off"), &hook).unwrap();
        };
        // One break renames the queue, the archive and the commit prefix.
        if moved {
            r.git(&r.main, &["mv", "TASKS.md", "Q.md"]);
        }
        let named = |file: &str, archive: &str, prefix: &str| {
            cfg.replace("file = \"TASKS.md\"", &format!("file = \"{file}\""))
                .replace("archive = \"DONE.md\"", &format!("archive = \"{archive}\""))
                .replace(
                    "commit_prefix = \"chore(tasks)\"",
                    &format!("commit_prefix = \"{prefix}\""),
                )
        };
        let broken = named("Q.md", "DONE2.md", "queue")
            .replace("[sections]\n", "[sections]\ntrunk = \"main\"\n");
        assert!(broken.contains("[sections]\ntrunk") && broken.contains("DONE2.md"));
        std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
        r.git(
            &r.main,
            &["commit", "--no-verify", "-qam", "break the config"],
        );
        past_hook();

        // The refusal names every name renamed in place and the commit prefix, and
        // no name whose file moved or that names no file.
        let file = if moved { "Q.md" } else { "TASKS.md" };
        let archive = if archived { "DONE.md" } else { "DONE2.md" };
        let prefix = "chore(tasks)";
        let names = |err: &str| {
            err.contains(&format!("commit_prefix = \"{prefix}\""))
                && err.contains("file = \"TASKS.md\"") != moved
                && err.contains("archive = \"DONE.md\"") == archived
                && err.contains("names the queue Q.md, not TASKS.md") != moved
                && err.contains("names the archive DONE2.md, not DONE.md") == (moved && archived)
                && err.contains("and the archive DONE2.md, not DONE.md") == (!moved && archived)
        };
        let err = r.refuses(&r.main, &["ready"]);
        assert!(names(&err) && err.contains("an admin"), "{err}");

        // The pre-commit hook takes exactly that repair: any other name is refused.
        // One giving back only some of the names to restore (#117) is refused by the
        // hook and by ship naming them all, not told to keep the broken ones.
        let commit = |text: &str, msg: &str| {
            std::fs::write(r.main.join(".5w.toml"), text).unwrap();
            r.git_path(&r.main, &path_with_5w(), &["commit", "-qam", msg])
        };
        let other = |n: &str, a: &str, b: &str| if n == a { b.to_string() } else { a.to_string() };
        let wrong = [
            (
                named(&other(file, "Q.md", "TASKS.md"), archive, prefix),
                format!("keeps file = \"{file}\""),
                !moved,
            ),
            (
                named(file, &other(archive, "DONE.md", "DONE2.md"), prefix),
                format!("keeps archive = \"{archive}\""),
                archived,
            ),
            (
                named(file, archive, "queue"),
                format!("keeps commit_prefix = \"{prefix}\""),
                true,
            ),
        ];
        for (i, (text, want, partial)) in wrong.iter().enumerate() {
            let o = commit(text, "a wrong repair");
            let err = String::from_utf8_lossy(&o.stderr);
            let named_fix = match partial {
                true => names(&err) && err.contains("an admin") && !err.contains("later commit"),
                false => err.contains(want),
            };
            assert!(!o.status.success() && named_fix, "{text}\n{err}");
            if !partial {
                continue;
            }
            let branch = format!("f/partial-{i}");
            r.git(
                &r.main,
                &["commit", "--no-verify", "-qam", "a partial repair"],
            );
            r.git(&r.main, &["branch", &branch]);
            r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
            let before = r.git(&r.main, &["rev-parse", "main"]);
            let err = r.refuses(&r.main, &["ship", &branch, "--sync"]);
            assert!(
                names(&err)
                    && err.contains("past the server's hook")
                    && !err.contains("later commit"),
                "{text}\n{err}"
            );
            assert_eq!(r.git(&r.main, &["rev-parse", "main"]), before);
        }
        let o = commit(&named(file, archive, prefix), "repair the config");
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

        // Ship refuses that repair on a branch too, naming the admin's push rather
        // than a rename in a later commit: no landing covers it.
        r.git(&r.main, &["branch", "f/restore"]);
        r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
        let before = r.git(&r.main, &["rev-parse", "main"]);
        let err = r.refuses(&r.main, &["ship", "f/restore", "--sync"]);
        assert!(
            names(&err) && err.contains("past the server's hook") && !err.contains("later commit"),
            "{err}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), before);
        r.git(&r.main, &["reset", "-q", "--hard", "f/restore"]);

        // The server refuses it naming the same names, pushed by an admin past its hook.
        let (ok, err) = push_to(&r, &["main"]);
        assert!(
            !ok && names(&err) && err.contains("past the server's hook"),
            "{err}"
        );
        past_hook();
        r.ok(&r.main, &["add", "second"]);
        let shown = r.ok(&r.main, &["show", "1"]);
        assert_eq!(shown.contains("archived"), archived, "{shown}");
    }
}

#[test]
fn a_broken_config_naming_a_trunk_an_unpinned_server_lacks_names_the_pin() {
    let r = Repo::new("config-bricked-x");
    let server = server_of(&r);
    r.git(&server, &["config", "--unset", "5w.trunk"]);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let hook = server.join("hooks/pre-receive");
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("trunk = \"main\"", "trunk = \"x\"") + "bogus = 1\n",
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "break the config, trunk x"]);
    std::fs::rename(&hook, server.join("hook-off")).unwrap();
    assert!(push_to(&r, &["main"]).0);
    std::fs::rename(server.join("hook-off"), &hook).unwrap();

    // No branch x: the fix is pinning the trunk the server has, not a push to x.
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "repair"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(
        !ok && err.contains("`git config 5w.trunk main`") && !err.contains("to x"),
        "{err}"
    );
    r.git(&server, &["config", "5w.trunk", "main"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");
}

#[test]
fn a_change_request_repairing_a_broken_trunk_config_passes_its_branch_check() {
    let r = Repo::new("config-bricked-pr");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("require_task = false", "require_task = true");
    assert!(cfg.contains("require_task = true") && cfg.contains("file = \"TASKS.md\""));
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "require a task"]);
    r.ok(&r.main, &["add", "fix the config", "branch:a/x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let fix = r.wt("a/x");
    let broken = cfg.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n");
    std::fs::write(r.main.join(".5w.toml"), &broken).unwrap();
    r.git(&r.main, &["commit", "-qam", "break the config"]);
    r.git(&fix, &["merge", "-q", "--ff-only", "main"]);
    r.commit_in(&fix, ".5w.toml", &cfg);
    // Two more change requests off the broken trunk: plain code, and a repair that
    // renames the queue and drops require_task to edit the queue unseen.
    r.git(&r.main, &["branch", "b/y"]);
    r.git(&r.main, &["branch", "c/z"]);
    let side = r.root.join("side");
    r.git(
        &r.main,
        &["worktree", "add", "-q", side.to_str().unwrap(), "b/y"],
    );
    r.commit_in(&side, "code.txt", "x\n");
    r.git(&side, &["checkout", "-q", "c/z"]);
    let tasks = std::fs::read_to_string(side.join("TASKS.md")).unwrap();
    assert!(tasks.contains("- [ ] #1"), "{tasks}");
    std::fs::write(side.join("TASKS.md"), tasks.replace("- [ ] #1", "- [x] #1")).unwrap();
    std::fs::write(
        side.join(".5w.toml"),
        cfg.replace("file = \"TASKS.md\"", "file = \"Q.md\"")
            .replace("require_task = true", "require_task = false"),
    )
    .unwrap();
    r.git(
        &side,
        &["commit", "-qam", "repair, and call the queue Q.md"],
    );

    let forge = r.root.join("forge.git");
    let fp = forge.to_str().unwrap();
    r.git(
        &r.root,
        &["clone", "-q", "--bare", r.main.to_str().unwrap(), fp],
    );
    let ci = ci_clone(&r, &forge, "ci");
    let run = |b: &str| {
        let o = r.cli(
            &ci,
            &["ci", "--branch", b, "--head", &format!("origin/{b}")],
        );
        let out = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.success(), out)
    };

    // The repair is judged, not refused: its task is not accepted yet.
    let (ok, out) = run("a/x");
    assert!(!ok && out.contains("not accepted yet"), "{out}");
    // Plain code is refused in one line, naming the fix.
    let err = r.refuses(&ci, &["ci", "--branch", "b/y", "--head", "origin/b/y"]);
    assert!(
        err.contains("unknown key sections.trunk")
            && err.contains("fix .5w.toml on b/y, or push a commit that fixes it to main"),
        "{err}"
    );
    // So is an event: it would commit to a trunk no 5w can read.
    let err = r.refuses(&ci, &["ci", "--event", "submit", "--branch", "a/x"]);
    assert!(err.contains("unknown key sections.trunk"), "{err}");
    // A repair renaming the queue is told by the trunk's names and require_task.
    let (ok, out) = run("c/z");
    assert!(
        !ok && out.contains("queue edits go on main")
            && out.contains("c/z: no task names it, and require_task is on"),
        "{out}"
    );

    // Accepted (the queue commit written as a working 5w would), the repair passes.
    std::fs::write(r.main.join(".5w.toml"), &cfg).unwrap();
    r.ok(&r.main, &["submit", "1", "a/x"]);
    r.ok(&r.main, &["accept", "1"]);
    r.git(&r.main, &["checkout", "--", ".5w.toml"]);
    assert_eq!(
        r.git(&r.main, &["show", "main:.5w.toml"]).trim(),
        broken.trim()
    );
    r.git(&r.main, &["push", "-q", fp, "main"]);
    r.git(&ci, &["fetch", "-q", "origin", "+main:main"]);
    let (ok, out) = run("a/x");
    assert!(ok && out.contains("#1 accepted at"), "{out}");
}

#[test]
fn an_unresolvable_head_under_a_broken_trunk_config_is_named_not_the_config() {
    let r = Repo::new("config-bricked-head");
    r.git(&r.main, &["branch", "a/x"]);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("[sections]\n", "[sections]\ntrunk = \"main\"\n"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "break the config"]);
    let forge = r.root.join("forge.git");
    let fp = forge.to_str().unwrap();
    r.git(
        &r.root,
        &["clone", "-q", "--bare", r.main.to_str().unwrap(), fp],
    );
    let ci = ci_clone(&r, &forge, "ci");
    // A change request and a trunk push alike: the tip that is not there is the fix.
    for args in [
        &["ci", "--branch", "a/x", "--head", "origin/nope"][..],
        &["ci", "--ref", "refs/heads/main", "--head", "origin/nope"][..],
    ] {
        let err = r.refuses(&ci, args);
        assert!(
            err.contains("--head origin/nope is not a commit") && !err.contains(".5w.toml"),
            "{err}"
        );
    }
}

#[test]
fn gate_trunk_given_twice_reads_as_the_last() {
    let r = Repo::new("gate-twice");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let gate = |r: &Repo, cfg: &str| {
        std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
        r.git(&r.main, &["commit", "-qam", "gate twice"]);
        let base = r.git(&r.main, &["rev-parse", "HEAD"]);
        r.commit_in(&r.main, "code.txt", "x\n");
        let o = r.cli(
            &r.main,
            &[
                "ci",
                "--base",
                &base,
                "--head",
                "main",
                "--ref",
                "refs/heads/main",
            ],
        );
        r.git(&r.main, &["reset", "-q", "--hard", "HEAD~2"]);
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    // On, then off: off, as `ship` and every other reader of the config sees it.
    let (ok, out) = gate(
        &r,
        &cfg.replace(
            "gate_trunk = false",
            "gate_trunk = true\ngate_trunk = false",
        ),
    );
    assert!(ok, "{out}");
    let (ok, out) = gate(
        &r,
        &cfg.replace(
            "gate_trunk = false",
            "gate_trunk = false\ngate_trunk = true",
        ),
    );
    assert!(!ok && out.contains("no landing record covers"), "{out}");
}

#[test]
fn gate_trunk_refuses_a_landing_that_put_the_reviewed_hunk_in_an_identical_copy() {
    let r = Repo::new("gate-twins");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("gate_trunk = false", "gate_trunk = true"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    r.commit_in(&r.main, "g", TWIN_BLOCKS);
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    r.commit_in(&r.wt("f/a"), "g", &twin_blocks_with(0, "check()"));
    r.ok(&r.main, &["submit", "1", "f/a"]);
    r.ok(&r.main, &["accept", "1"]);
    let accepted = r.git(&r.main, &["rev-parse", "HEAD"]);
    let gate = |r: &Repo| {
        r.cli(
            &r.main,
            &[
                "ci",
                "--base",
                &accepted,
                "--head",
                "main",
                "--ref",
                "refs/heads/main",
            ],
        )
    };

    // A record over the reviewed hunk, landed in the other copy.
    r.commit_in(&r.main, "g", &twin_blocks_with(1, "check()"));
    let tip = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(
        &r.main,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            &format!("chore(tasks): land #1\n\nLanded: {accepted}..{tip}"),
        ],
    );
    let o = gate(&r);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && err.contains("land #1 covers nothing"),
        "{err}"
    );

    // Where it was reviewed, as ship lands it: covered.
    r.git(&r.main, &["reset", "-q", "--hard", &accepted]);
    let out = r.ok(&r.main, &["ship", "f/a", "--sync"]);
    assert!(out.contains("landing of #1 recorded"), "{out}");
    let o = gate(&r);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn a_new_server_takes_the_trunk_before_a_branch_that_holds_its_queue_commits() {
    // A branch is judged against the server's trunk before the push, and git can
    // still refuse a trunk creation after pre-receive (an update hook): pushed
    // together into an empty server, the trunk's queue commits read as the branch's.
    let r = Repo::new("prereceive-new-server");
    r.ok(&r.main, &["add", "one"]);
    r.git(&r.main, &["checkout", "-qb", "f/b"]);
    let server = r.root.join("server.git");
    r.git(
        &r.root,
        &[
            "init",
            "-q",
            "--bare",
            "-b",
            "main",
            server.to_str().unwrap(),
        ],
    );
    r.ok(&server, &["hook", "install", "pre-receive"]);
    r.git(
        &r.main,
        &["remote", "add", "origin", server.to_str().unwrap()],
    );
    let push = |args: &[&str]| {
        let o = r.git_path(
            &r.main,
            &path_with_5w(),
            &[&["push", "-q", "origin"], args].concat(),
        );
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    let (ok, err) = push(&["main", "f/b"]);
    assert!(!ok && err.contains("queue edits go on main"), "{err}");
    assert!(
        err.contains("on a new server push main first, then this branch"),
        "{err}"
    );
    let (ok, err) = push(&["main"]);
    assert!(ok, "{err}");
    let (ok, err) = push(&["f/b"]);
    assert!(ok, "{err}");
}

#[test]
fn pre_receive_does_not_let_a_branch_land_on_a_trunk_update_git_refuses() {
    // git runs pre-receive before its own per-ref checks, and a push that is not
    // atomic applies the refs that pass: judged against the pushed trunk, a branch
    // that merged it would land its queue commits while the trunk update is refused.
    for refuse in ["deny-non-fast-forward", "update-hook"] {
        let r = Repo::new("prereceive-refused-trunk");
        r.ok(&r.main, &["add", "one"]);
        let server = r.root.join("server.git");
        r.git(
            &r.root,
            &[
                "clone",
                "-q",
                "--bare",
                r.main.to_str().unwrap(),
                server.to_str().unwrap(),
            ],
        );
        r.ok(&server, &["hook", "install", "pre-receive"]);
        r.git(
            &r.main,
            &["remote", "add", "origin", server.to_str().unwrap()],
        );
        let mut update = "+main";
        if refuse == "deny-non-fast-forward" {
            r.git(&server, &["config", "receive.denyNonFastForwards", "true"]);
            // Rewrite main's history: the server's main is no ancestor of the new one.
            r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
            r.ok(&r.main, &["add", "uno"]);
        } else {
            let hook = server.join("hooks/update");
            std::fs::write(
                &hook,
                "#!/bin/sh\n[ \"$1\" = refs/heads/main ] && exit 1\nexit 0\n",
            )
            .unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            update = "main";
        }
        r.ok(&r.main, &["add", "two"]);
        r.git(&r.main, &["checkout", "-qb", "f/b"]);
        let out = r.git_path(
            &r.main,
            &path_with_5w(),
            &["push", "-q", "origin", update, "f/b"],
        );
        assert!(!out.status.success(), "{refuse}");
        assert!(
            r.git(&server, &["branch", "--list", "f/b"]).is_empty(),
            "{refuse}: f/b landed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn object_directories_outside_a_push_quarantine_are_not_inherited() {
    // Only receive-pack's quarantine — a directory in the repository's own object
    // store, which git names as the alternate — keeps GIT_OBJECT_DIRECTORY.
    let r = Repo::new("quarantine");
    r.ok(&r.main, &["add", "one"]);
    let stray = r.root.join("stray-objects");
    let elsewhere = r.root.join("elsewhere");
    std::fs::create_dir_all(&stray).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    let mut c = Command::new(bin5w());
    c.args(["lint", "HEAD"]).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("GIT_OBJECT_DIRECTORY", &stray)
        .env("GIT_QUARANTINE_PATH", &stray)
        .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", &elsewhere);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn pre_receive_takes_sha256_zeros_as_a_new_or_deleted_ref() {
    // SHA-256 names are 64 hex digits: a create or delete carries 64 zeros, not 40.
    let r = Repo::new("prereceive-sha256");
    let src = r.root.join("sha256");
    std::fs::create_dir_all(&src).unwrap();
    r.git(
        &src,
        &["init", "-q", "-b", "main", "--object-format=sha256"],
    );
    std::fs::write(src.join("README"), "hi\n").unwrap();
    r.git(&src, &["add", "README"]);
    r.git(&src, &["commit", "-qm", "init"]);
    r.ok(&src, &["init"]);
    let server = r.root.join("server256.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            src.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    );
    r.ok(&server, &["hook", "install", "pre-receive"]);
    r.git(&src, &["remote", "add", "origin", server.to_str().unwrap()]);
    let push = |args: &[&str]| {
        let out = r.git_path(
            &src,
            &path_with_5w(),
            &[&["push", "-q", "origin"], args].concat(),
        );
        assert!(
            out.status.success(),
            "push {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };

    // A new branch (old sha all zeros), then its deletion (new sha all zeros).
    r.git(&src, &["checkout", "-qb", "f/a"]);
    std::fs::write(src.join("code"), "x\n").unwrap();
    r.git(&src, &["add", "code"]);
    r.git(&src, &["commit", "-qm", "code"]);
    push(&["f/a"]);
    push(&[":f/a"]);
}

#[test]
fn ci_refuses_a_revision_that_is_not_a_commit_in_one_line() {
    let r = Repo::new("ci-revs");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["add", "y"]);
    // `^HEAD` resolves to `^<sha>`: as --head it once checked nothing and passed.
    for rev in ["^HEAD", "nope", "HEAD~1..HEAD"] {
        assert_eq!(
            r.fails(&r.main, &["ci", "--head", rev]),
            format!("5w: ci: --head {rev} is not a commit — pass a branch, tag or sha\n"),
            "{rev}"
        );
        assert_eq!(
            r.fails(&r.main, &["ci", "--base", rev]),
            format!(
                "5w: ci: --base {rev} is not a commit — pass a branch, tag or sha, with full history fetched\n"
            ),
            "{rev}"
        );
        // A bad --trunk once read an empty queue: with require_task off, an unreviewed pass.
        assert_eq!(
            r.fails(&r.main, &["ci", "--branch", "x", "--trunk", rev]),
            format!("5w: ci: --trunk {rev} is not a commit — pass a branch, tag or sha\n"),
            "{rev}"
        );
    }
    // Plain shas and a new ref's all-zeros base still resolve.
    let (head, prev) = (
        r.git(&r.main, &["rev-parse", "HEAD"]),
        r.git(&r.main, &["rev-parse", "HEAD~1"]),
    );
    let push = ["--ref", "refs/heads/main", "--head", &head];
    let out = r.ok(&r.main, &[&["ci", "--base", &prev][..], &push].concat());
    assert!(out.contains("1 commit(s)"), "{out}");
    r.ok(
        &r.main,
        &[&["ci", "--base", &"0".repeat(40)][..], &push].concat(),
    );
}

#[test]
fn ci_push_of_a_branch_that_merged_the_trunk_judges_only_its_own_commits() {
    let r = Repo::new("ci-merged-trunk");
    r.ok(&r.main, &["add", "x"]);
    r.git(&r.main, &["branch", "f/a"]);
    let old = r.git(&r.main, &["rev-parse", "f/a"]);
    r.ok(&r.main, &["add", "y"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.git(&r.main, &["checkout", "-q", "f/a"]);
    std::fs::write(r.main.join("code"), "x\n").unwrap();
    r.git(&r.main, &["add", "code"]);
    r.git(&r.main, &["commit", "-qm", "code"]);
    r.git(&r.main, &["merge", "-q", "--no-edit", "main"]);
    let push = |r: &Repo| {
        r.cli(
            &r.main,
            &[
                "ci",
                "--base",
                &old,
                "--head",
                "f/a",
                "--ref",
                "refs/heads/f/a",
            ],
        )
    };
    let o = push(&r);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(String::from_utf8_lossy(&o.stdout).contains("2 commit(s)"));

    hand_edit(&r, "- [ ] #2 y", "- [ ] #2 y sneaked");
    r.git(&r.main, &["commit", "-qm", "queue on a branch"]);
    let o = push(&r);
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(err.matches("queue edits go on main").count(), 1, "{err}");
}

#[test]
fn ci_plain_range_judges_every_commit_the_trunk_holds_too() {
    // No --ref or --branch: no branch to set the trunk's commits apart from.
    let r = Repo::new("ci-plain-range");
    r.ok(&r.main, &["add", "x"]);
    let old = r.git(&r.main, &["rev-parse", "HEAD"]);
    std::fs::write(r.main.join("code"), "x\n").unwrap();
    r.git(&r.main, &["add", "code"]);
    r.git(&r.main, &["commit", "-qm", "code"]);
    let o = r.cli(&r.main, &["ci", "--base", &old, "--head", "main"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        "5w ci: 1 commit(s), range: ok\n"
    );
    r.ok(&r.main, &["add", "y"]);
    let o = r.cli(&r.main, &["ci", "--base", &old, "--head", "main"]);
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("queue edits go on main"));
}

#[test]
fn ci_branch_mode_is_the_ship_check() {
    let r = Repo::new("cibranch");
    r.ok(&r.main, &["add", "x", "branch:a/x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    let base = r.git(&r.main, &["merge-base", "main", "a/x"]);
    let ci = |r: &Repo| {
        r.cli(
            &r.main,
            &["ci", "--base", &base, "--head", "a/x", "--branch", "a/x"],
        )
    };
    let text = |o: Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };

    let o = ci(&r);
    assert!(!o.status.success());
    assert!(text(o).contains("not accepted yet"));

    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    let o = ci(&r);
    assert!(o.status.success(), "{}", text(o));
    let o = r.cli(
        &r.main,
        &["ci", "--head", "a/x", "--branch", "a/x", "--trunk", "main"],
    );
    assert!(o.status.success(), "{}", text(o));

    // Rebased onto the moved trunk: still the reviewed change.
    r.git(&wt, &["rebase", "-q", "main"]);
    let o = r.cli(&r.main, &["ci", "--head", "a/x", "--branch", "a/x"]);
    assert!(o.status.success(), "{}", text(o));

    r.commit_in(&wt, "f", "sneaky\n");
    let o = r.cli(&r.main, &["ci", "--head", "a/x", "--branch", "a/x"]);
    assert!(!o.status.success());
    assert!(text(o).contains("not the change accepted"));
}

#[test]
fn ci_branch_mode_flags_a_queue_symlinked_on_the_trunk() {
    let r = Repo::new("cibranch-link");
    r.ok(&r.main, &["add", "x", "branch:a/x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "f", "1\n");
    link_queue(&r);
    let o = r.cli(&r.main, &["ci", "--head", "a/x", "--branch", "a/x"]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(!o.status.success(), "{text}");
    assert!(text.contains("TASKS.md is a symlink on main"), "{text}");
    assert!(!text.contains("no task names"), "{text}");
}

#[test]
fn ci_refuses_a_shallow_clone_rather_than_misjudge_it() {
    let r = Repo::new("cishallow");
    r.ok(&r.main, &["add", "x", "branch:a/x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.commit_in(&wt, "g", "2\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    let forge = r.root.join("forge.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            forge.to_str().unwrap(),
        ],
    );
    let check = ["ci", "--branch", "a/x", "--head", "origin/a/x"];
    let full = ci_clone(&r, &forge, "ci");
    r.ok(&full, &check);

    // A CI's default checkout: one commit deep, so the branch's tip reads as a root
    // commit adding every file. Refused naming the fix, never judged.
    let shallow = r.root.join("ci-shallow");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--depth",
            "1",
            "--no-single-branch",
            &format!("file://{}", forge.display()),
            shallow.to_str().unwrap(),
        ],
    );
    r.git(&shallow, &["checkout", "-q", "--detach", "origin/a/x"]);
    let err = r.refuses(&shallow, &check);
    assert!(
        err.contains("shallow") && err.contains("fetch-depth: 0"),
        "{err}"
    );
    let push = ["ci", "--ref", "refs/heads/a/x", "--head", "origin/a/x"];
    assert!(r.refuses(&shallow, &push).contains("shallow"));

    // Full history fetched, the same clone passes.
    r.git(&shallow, &["fetch", "-q", "--unshallow", "origin"]);
    r.ok(&shallow, &check);
}

#[test]
fn ci_events_submit_and_accept_a_change_request() {
    let r = Repo::new("cievents");
    r.ok(&r.main, &["add", "x", "branch:a/x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    let forge = r.root.join("forge.git");
    let fp = forge.to_str().unwrap();
    r.git(
        &r.root,
        &["clone", "-q", "--bare", r.main.to_str().unwrap(), fp],
    );
    let ci = ci_clone(&r, &forge, "ci");
    let tip = |d: &Path, rev: &str| r.git(d, &["rev-parse", rev]);
    let row = |d: &Path| {
        r.git(d, &["show", "main:TASKS.md"])
            .lines()
            .find(|l| l.contains("] #1 "))
            .unwrap()
            .to_string()
    };
    let submit = ["ci", "--event", "submit", "--branch", "a/x"];

    // The trunk only as origin's: an event has nowhere to commit, and says how to fix it.
    r.git(&ci, &["branch", "-qD", "main"]);
    assert!(
        r.refuses(&ci, &submit)
            .contains("`git fetch origin +main:main` first")
    );
    r.git(&ci, &["fetch", "-q", "origin", "+main:main"]);
    let b = ci_clone(&r, &forge, "ci-b");

    let head = tip(&ci, "origin/a/x");
    let before = tip(&ci, "main");
    let out = r.ok(&ci, &submit);
    assert!(out.contains("#1 submitted — a/x at"), "{out}");
    // The submit is the review ref: the trunk and its row are untouched, and
    // the job pushes the ref as it would push the trunk.
    assert_eq!(tip(&ci, "main"), before);
    assert!(row(&ci).starts_with("- [ ] #1"), "{}", row(&ci));
    assert!(
        r.git(&ci, &["log", "-1", "--format=%B", "refs/5w/review/1"])
            .contains(&format!("At: {head}"))
    );
    assert!(out.contains("git push origin refs/5w/review/1"), "{out}");
    // A re-run is a no-op, not an error, and moves nothing.
    let ref_before = tip(&ci, "refs/5w/review/1");
    assert!(r.ok(&ci, &submit).contains("#1 already submitted at"));
    assert_eq!(tip(&ci, "refs/5w/review/1"), ref_before);
    // The event says nothing of who did the work: a submit by whoever knows does.
    assert!(!out.contains("agent:"), "{out}");
    let c = ci_clone(&r, &forge, "ci-c");
    r.git(&c, &["branch", "-q", "a/x", "origin/a/x"]);
    r.ok(&c, &submit);
    let event = |rev: &str| r.git(&c, &["log", "-1", "--format=%B", rev]);
    assert!(!event("refs/5w/review/1").contains("Agent:"));
    let filled = r.ok(&c, &["submit", "1", "--agent", "g"]);
    assert!(filled.contains(" · agent:g\n"), "{filled}");
    assert!(event("refs/5w/review/1").contains("\nAgent: g"));
    r.git(&ci, &["push", "-q", "origin", "refs/5w/review/1"]);

    // A second job raced it: its push is refused, since its own event chains
    // onto nothing; it re-fetches and re-runs, a no-op.
    let mut c = Command::new(bin5w());
    c.args(submit).current_dir(&b);
    env(&mut c, &r.root);
    assert!(
        c.env("GIT_COMMITTER_DATE", "2001-01-01T00:00:00Z")
            .status()
            .unwrap()
            .success()
    );
    let mut c = Command::new("git");
    c.args(["push", "-q", "origin", "refs/5w/review/1"])
        .current_dir(&b);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    assert!(!o.status.success(), "the racing push must not fast-forward");
    r.git(&b, &["fetch", "-q", "origin"]);
    assert!(r.ok(&b, &submit).contains("already submitted"));

    // Rejected; the job re-run at the rejected head does not resubmit it.
    r.ok(&ci, &["reject", "1", "no"]);
    let out = r.ok(&ci, &submit);
    assert!(out.contains("#1 was rejected at"), "{out}");
    assert!(row(&ci).starts_with("- [ ] #1"));
    assert!(r.ok(&ci, &["show", "1"]).contains("no"));
    // Nor where a shallow fetch left out the submit it answered (#261).
    r.git(&ci, &["push", "-q", "origin", "refs/5w/review/1"]);
    let cut = ci_clone(&r, &forge, "ci-cut");
    r.git(&cut, &["update-ref", "-d", "refs/5w/review/1"]);
    let url = format!("file://{fp}");
    let one = "+refs/5w/review/1:refs/5w/review/1";
    r.git(&cut, &["fetch", "-q", "--depth", "1", &url, one]);
    let was = tip(&cut, "refs/5w/review/1");
    let err = r.refuses(&cut, &submit);
    assert!(
        err.contains("#1 was rejected, and this shallow clone"),
        "{err}"
    );
    assert_eq!(tip(&cut, "refs/5w/review/1"), was);
    // A new commit on the change request submits it again.
    r.commit_in(&wt, "f", "2\n");
    r.git(&r.main, &["push", "-q", fp, "a/x"]);
    r.git(&ci, &["fetch", "-q", "origin"]);
    let old = head;
    let head = tip(&ci, "origin/a/x");
    assert!(r.ok(&ci, &submit).contains("#1 submitted"));

    // Approved at a commit the change request has moved past: refused.
    assert!(
        r.refuses(
            &ci,
            &["ci", "--event", "accept", "--branch", "a/x", "--at", &old]
        )
        .contains("the review approved")
    );
    let out = r.ok(
        &ci,
        &["ci", "--event", "accept", "--branch", "a/x", "--at", &head],
    );
    assert!(
        out.contains(&format!("#1 accepted at {}", &head[..12])),
        "{out}"
    );
    assert!(row(&ci).starts_with("- [x] #1") && row(&ci).contains("via:review"));
    let before = tip(&ci, "main");
    assert!(
        r.ok(
            &ci,
            &["ci", "--event", "accept", "--branch", "a/x", "--at", &head]
        )
        .contains("#1 already accepted at")
    );
    assert_eq!(tip(&ci, "main"), before);
    // The change request's check now passes, and every event commit passes lint.
    r.ok(&ci, &["ci", "--branch", "a/x", "--head", &head]);
    let root = r.git(&ci, &["rev-list", "--max-parents=0", "main"]);
    r.ok(&ci, &["lint", &format!("{root}..main")]);
}

#[test]
fn ci_events_refuse_in_one_line() {
    let r = Repo::new("cievrefuse");
    r.ok(&r.main, &["add", "x", "branch:a/x"]);
    r.ok(&r.main, &["add", "y", "branch:a/x"]);
    r.ok(&r.main, &["add", "z", "branch:b/z"]);
    r.ok(&r.main, &["add", "w"]);
    r.git(&r.main, &["branch", "a/x"]);
    r.git(&r.main, &["branch", "b/z"]);
    // git will not make it, but a ref can be planted.
    r.git(&r.main, &["update-ref", "refs/heads/--dash", "HEAD"]);
    let sha = r.git(&r.main, &["rev-parse", "HEAD"]);
    for (args, want) in [
        (
            &[
                "ci", "--event", "submit", "--branch", "--dash", "--task", "4",
            ][..],
            "not a valid branch name",
        ),
        (
            &["ci", "--event", "merge", "--branch", "a/x"][..],
            "--event is submit or accept",
        ),
        (&["ci", "--event", "submit"][..], "needs --branch"),
        (
            &["ci", "--event", "submit", "--branch", "a/x"][..],
            "#1, #2 name a/x — pass --task",
        ),
        (
            &["ci", "--event", "submit", "--branch", "b/z", "--at", "HEAD"][..],
            "goes with --event accept",
        ),
        (
            &["ci", "--event", "accept", "--branch", "b/z"][..],
            "needs --at",
        ),
        (
            &[
                "ci", "--event", "submit", "--branch", "b/z", "--base", "HEAD",
            ][..],
            "not --base",
        ),
        (&["ci", "--at", "HEAD"][..], "go with --event"),
        (
            &["ci", "--event", "submit", "--branch", "main"][..],
            "not a task branch",
        ),
        (
            &["ci", "--event", "submit", "--branch", "c/y", "--task", "1"][..],
            "#1 names branch a/x, not c/y",
        ),
        (
            &["ci", "--event", "submit", "--branch", "b/z", "--task", "4"][..],
            "#3 already names b/z, not #4 — drop --task",
        ),
        (
            &["ci", "--event", "accept", "--branch", "b/z", "--at", &sha][..],
            "#3 is not submitted",
        ),
    ] {
        assert!(r.refuses(&r.main, args).contains(want), "{args:?}");
    }
    // A branch no task names: nothing to do, not a failure.
    r.git(&r.main, &["branch", "c/free"]);
    let out = r.ok(&r.main, &["ci", "--event", "submit", "--branch", "c/free"]);
    assert!(
        out.contains("no task names c/free — nothing to submit"),
        "{out}"
    );
    r.lint_history();
}

#[test]
fn lane_kinds_set_behaviour_whatever_the_lane_is_called() {
    let r = Repo::new("kinds");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace(
            "[lanes.manual]\nkind = \"manual\"",
            "[lanes.game]\nkind = \"manual\"\nsection = \"## In-game capture\"",
        );
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "game is a manual lane here"]);
    r.ok(&r.main, &["add", "capture the menu", "lane:game"]);
    assert!(
        r.tasks()
            .contains("## In-game capture\n\n- [ ] #1 capture the menu >game")
    );
    assert!(
        r.fails(&r.main, &["delegate", "1"])
            .contains(">game (manual)")
    );
    assert!(r.ok(&r.main, &["levels"]).contains(">game (manual) 1"));
    assert!(
        r.ok(&r.main, &["show", "1", "--json"])
            .contains("\"kind\":\"manual\"")
    );
    // Submitting a manual row warns: nothing can check who did it.
    r.git(&r.main, &["branch", "capture/menu"]);
    let o = r.cli(&r.main, &["submit", "1", "capture/menu"]);
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("only a person, by hand, can have done this")
    );
    // A decision lane closes --decided; restricted is delegable.
    r.ok(&r.main, &["add", "decide", "lane:owner"]);
    assert!(
        r.fails(&r.main, &["done", "2", "--self"])
            .contains("--decided")
    );
    r.ok(&r.main, &["add", "deploy", "lane:restricted"]);
    assert!(
        r.ok(&r.main, &["delegate", "3"])
            .contains("needs access an agent may not have")
    );
}

// --- report: feedback about 5W itself -------------------------------------------------

#[test]
fn a_report_carries_the_last_failure_and_sends_nothing_by_itself() {
    let r = Repo::new("report");
    r.ok(&r.main, &["add", "x"]);
    let refused = r.fails(&r.main, &["accept", "1"]);
    assert!(refused.contains("never submitted"));

    let out = r.ok(
        &r.main,
        &[
            "report",
            "accept refused a task I had just submitted",
            "--expected",
            "it accepts",
        ],
    );
    assert!(
        out.contains("saved report 1") && out.contains("nothing was sent"),
        "{out}"
    );
    let shown = r.ok(&r.main, &["report", "show", "1"]);
    assert!(
        shown.starts_with("# accept refused a task I had just submitted\n"),
        "{shown}"
    );
    assert!(shown.contains("## Expected\n\nit accepts"));
    assert!(
        shown.contains("5w accept 1") && shown.contains("never submitted"),
        "last failure attached:\n{shown}"
    );
    assert!(shown.contains(&format!("- 5w {}", env!("CARGO_PKG_VERSION"))));
    assert!(
        r.ok(&r.main, &["report", "list"])
            .contains("1 accept refused")
    );

    // The report command's own failure does not replace the recorded one.
    r.fails(&r.main, &["report", "show", "9"]);
    r.ok(&r.main, &["report", "second", "--no-last"]);
    assert!(
        !r.ok(&r.main, &["report", "show", "2"])
            .contains("Last failure")
    );

    let url = r.ok(&r.main, &["report", "send", "1", "--print"]);
    assert!(url.starts_with("https://github.com/mmmeon/5W/issues/new?labels=report&title=accept%20refused%20a%20task"), "{url}");
    assert!(url.contains("%23%23%20What%20happened"), "{url}");
    let mut c = Command::new(bin5w());
    c.args(["report", "send", "1", "--print"])
        .current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("FIVEW_ISSUES", "someone/fork");
    let o = c.output().unwrap();
    assert!(
        String::from_utf8_lossy(&o.stdout)
            .starts_with("https://github.com/someone/fork/issues/new?")
    );

    // Reports live under .git, never in the working tree.
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    r.ok(&r.main, &["report", "rm", "2"]);
    assert!(!r.ok(&r.main, &["report", "list"]).contains("second"));
}
