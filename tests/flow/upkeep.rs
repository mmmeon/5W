//! Staying current: update-files, doctor's notes and self-update.

use crate::common::*;

#[test]
fn a_project_requiring_a_newer_5w_is_refused_clearly() {
    let r = Repo::new("requires");
    // init pins the version that wrote it.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(
        cfg.contains(&format!("requires = \"{}\"", env!("CARGO_PKG_VERSION"))),
        "{cfg}"
    );
    r.ok(&r.main, &["doctor"]);

    set_requires(&r, "99.0.0");
    let out = r.refuses(&r.main, &["ready"]);
    assert!(
        out.contains("requires 5w 99.0.0 or later") && out.contains("releases/tag/v99.0.0"),
        "{out}"
    );
    // A newer key alongside does not mask the pin.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap() + "future_key = true\n";
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "future"]);
    assert!(r.fails(&r.main, &["ready"]).contains("requires 5w 99.0.0"));
    // Nothing that does not need the project is blocked.
    r.ok(&r.main, &["--version"]);
}

#[test]
fn a_requires_given_twice_reads_as_the_last_for_the_check_and_update_files_pin() {
    let r = Repo::new("requires-twice");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let pin = |v: &str| format!("requires = \"{v}\"");
    // init's pin first, a newer one last: the last is the pin, as the config stores it.
    let init = pin(env!("CARGO_PKG_VERSION"));
    let twice = |v: &str| {
        cfg.replacen(
            "gate_trunk = false",
            &format!("gate_trunk = false\n{}", pin(v)),
            1,
        )
    };
    std::fs::write(r.main.join(".5w.toml"), twice("99.0.0")).unwrap();
    r.git(&r.main, &["commit", "-qam", "pin twice"]);
    assert!(r.fails(&r.main, &["ready"]).contains("requires 5w 99.0.0"));

    // --pin rewrites the last and drops the other.
    std::fs::write(r.main.join(".5w.toml"), twice("0.0.9")).unwrap();
    r.git(&r.main, &["commit", "-qam", "older pin last"]);
    assert!(r.ok(&r.main, &["doctor"]).contains(&pin("0.0.9")));
    r.ok(&r.main, &["update-files", "--pin"]);
    let now = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let pins: Vec<&str> = now.lines().filter(|l| l.starts_with("requires")).collect();
    assert_eq!(pins, [init.as_str()], "{now}");
    assert_eq!(
        now,
        twice(env!("CARGO_PKG_VERSION")).replacen(&format!("{init}\n"), "", 1)
    );
    r.git(&r.main, &["commit", "-qam", "repin"]);
    assert!(!r.ok(&r.main, &["doctor"]).contains("requires ="));
}

#[test]
fn an_unknown_key_says_a_newer_5w_may_know_it() {
    let r = Repo::new("unknownkey");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap() + "future_key = true\n";
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "future"]);
    assert!(
        r.fails(&r.main, &["doctor"])
            .contains("a newer one may know it")
    );
    // The queue reads the trunk's last config that parses, and says why.
    let out = r.ok(&r.main, &["ready"]);
    assert!(
        out.contains("is broken")
            && out.contains("a newer one may know it")
            && out.contains("upgrade 5w, or ship the repair"),
        "{out}"
    );
}

#[test]
fn doctor_finds_stale_installed_files_and_update_files_refreshes_them() {
    let r = Repo::new("stale");
    r.ok(&r.main, &["hook", "install"]);
    let proto = std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap();
    assert!(proto.starts_with(&format!(
        "<!-- 5w {} protocol -->",
        env!("CARGO_PKG_VERSION")
    )));
    assert!(!r.ok(&r.main, &["doctor"]).contains("note: PROTOCOL.md"));

    // As if an older 5w had installed both.
    let old = proto
        .replacen(env!("CARGO_PKG_VERSION"), "0.0.9", 1)
        .replace("## Commits", "## Commit rules");
    std::fs::write(r.main.join("PROTOCOL.md"), old).unwrap();
    r.git(&r.main, &["commit", "-qam", "old protocol"]);
    let hook = r.main.join(".git/hooks/pre-commit");
    let h = std::fs::read_to_string(&hook)
        .unwrap()
        .replace(env!("CARGO_PKG_VERSION"), "0.0.9");
    std::fs::write(&hook, h).unwrap();
    set_requires(&r, "0.0.9");

    let doc = r.ok(&r.main, &["doctor"]);
    assert!(doc.contains("PROTOCOL.md is from 0.0.9"), "{doc}");
    assert!(doc.contains("pre-commit hook is from an older 5w"), "{doc}");
    assert!(doc.contains("requires = \"0.0.9\""), "{doc}");

    let up = r.ok(&r.main, &["update-files", "--pin"]);
    assert!(
        up.contains("updated PROTOCOL.md")
            && up.contains("updated pre-commit hook")
            && up.contains("requires"),
        "{up}"
    );
    // Left for review, not committed.
    let status = r.git(&r.main, &["status", "--porcelain"]);
    assert!(
        status.contains("PROTOCOL.md") && status.contains(".5w.toml"),
        "{status}"
    );
    r.git(&r.main, &["commit", "-qam", "update 5w files"]);
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(
        !doc.contains("note: PROTOCOL")
            && !doc.contains("hook is from")
            && !doc.contains("requires ="),
        "{doc}"
    );
    assert!(r.ok(&r.main, &["update-files"]).contains("up to date"));
}

/// A sandbox may mount `.git/hooks` read-only. `update-files` then refuses before it
/// writes PROTOCOL.md or the pin, rather than stop at the hook with those rewritten.
#[test]
fn update_files_refuses_before_writing_when_a_stale_hook_is_read_only() {
    let r = Repo::new("rohooks");
    r.ok(&r.main, &["hook", "install"]);
    let proto = std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap();
    let old = proto.replacen(env!("CARGO_PKG_VERSION"), "0.0.9", 1);
    std::fs::write(r.main.join("PROTOCOL.md"), &old).unwrap();
    r.git(&r.main, &["commit", "-qam", "old protocol"]);
    let hook = r.main.join(".git/hooks/pre-commit");
    let h = std::fs::read_to_string(&hook)
        .unwrap()
        .replace(env!("CARGO_PKG_VERSION"), "0.0.9");
    std::fs::write(&hook, &h).unwrap();
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();

    let ro = (
        ReadOnly::new(hook.clone()),
        ReadOnly::new(hook.parent().unwrap().into()),
    );
    let err = r.refuses(&r.main, &["update-files", "--pin"]);
    assert!(
        err.contains("pre-commit")
            && err.contains(" && 5w update-files --pin` where it can be")
            && err.contains("`cd "),
        "{err}"
    );
    assert_eq!(
        std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap(),
        old
    );
    assert_eq!(
        std::fs::read_to_string(r.main.join(".5w.toml")).unwrap(),
        cfg
    );
    // An up-to-date hook needs no write, so a read-only one does not refuse.
    drop(ro);
    r.ok(&r.main, &["update-files"]);
    let _ro = (
        ReadOnly::new(hook.clone()),
        ReadOnly::new(hook.parent().unwrap().into()),
    );
    r.ok(&r.main, &["update-files"]);
}

/// A refspec the config would not take is said, in the one line `wt new` uses for
/// a parent it could not record, and the run is not called up to date.
#[test]
fn update_files_says_which_refspec_a_read_only_config_did_not_take() {
    let r = Repo::new("rorefspec");
    r.git(&r.main, &["remote", "add", "origin", "/nowhere"]);
    std::fs::create_dir(r.main.join(".git/config.lock")).unwrap();
    let out = r.ok(&r.main, &["update-files"]);
    std::fs::remove_dir(r.main.join(".git/config.lock")).unwrap();
    assert!(
        out.contains(
            "remote.origin.fetch not recorded: .git/config could not be written; run `cd "
        ) && out.contains(" && 5w update-files` where it can be"),
        "{out}"
    );
    assert!(!out.contains("up to date"), "{out}");
    let out = r.ok(&r.main, &["update-files"]);
    assert!(out.contains("updated remote.origin.fetch"), "{out}");
}

/// #249: where the config cannot be written, a note whose fix is a git config command
/// says that the owner runs it; elsewhere it names the command alone.
#[test]
fn doctor_says_who_runs_a_git_config_fix_where_the_config_is_read_only() {
    let r = Repo::new("roconfigfix");
    r.git(&r.main, &["remote", "add", "origin", "/nowhere"]);
    // s/c on top of s/b, both recorded on the trunk.
    r.ok(&r.main, &["wt", "new", "s/b"]);
    r.commit_in(&r.wt("s/b"), "f", "1\n");
    r.ok(&r.main, &["wt", "new", "s/c"]);
    r.git(&r.wt("s/c"), &["reset", "-q", "--hard", "s/b"]);
    r.commit_in(&r.wt("s/c"), "g", "1\n");
    let fixes = ["reads open here — ", "records main as its parent — "]
        .into_iter()
        .zip([
            "`git config --add remote.origin.fetch \"+refs/5w/*:refs/5w/*\"`",
            "`git config git-town-branch.s/c.parent s/b`",
        ]);
    let check = |before: &str, after: &str| {
        let doc = r.ok(&r.main, &["doctor"]);
        for (note, cmd) in fixes.clone() {
            let want = format!("{note}{before}{cmd}{after}\n");
            assert!(doc.contains(&want), "{want}{doc}");
        }
    };
    check("", "");
    let lock = r.main.join(".git/config.lock");
    std::fs::create_dir(&lock).unwrap();
    check(
        "the owner runs ",
        " outside the sandbox (.git/config cannot be written here)",
    );
    std::fs::remove_dir(&lock).unwrap();
    // Another git's lock is soon gone: the command is as good as ever.
    std::fs::write(&lock, "").unwrap();
    check("", "");
    // A sandbox's placeholder, seen from outside it.
    let _ro = ReadOnly::new(lock);
    check("run ", " once no sandboxed session runs in this repository");
}

/// A stale hook in a `core.hooksPath` shared read-only from outside the
/// repository cannot be written from anywhere a caller can go: it is left with
/// a note, and PROTOCOL.md and the pin are refreshed all the same.
#[test]
fn update_files_leaves_a_stale_hook_in_a_shared_read_only_hooks_path_with_a_note() {
    let r = Repo::new("sharedhooks");
    let shared = r.root.join("shared-hooks");
    std::fs::create_dir_all(&shared).unwrap();
    r.git(
        &r.main,
        &["config", "core.hooksPath", shared.to_str().unwrap()],
    );
    r.ok(&r.main, &["hook", "install"]);
    r.ok(&r.main, &["hook", "install", "pre-receive"]);
    let hook = shared.join("pre-commit");
    let h = std::fs::read_to_string(&hook)
        .unwrap()
        .replace(env!("CARGO_PKG_VERSION"), "0.0.9");
    std::fs::write(&hook, &h).unwrap();
    let recv = shared.join("pre-receive");
    let hr = std::fs::read_to_string(&recv)
        .unwrap()
        .replace(env!("CARGO_PKG_VERSION"), "0.0.9");
    std::fs::write(&recv, &hr).unwrap();
    let proto = std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap();
    let old = proto.replacen(env!("CARGO_PKG_VERSION"), "0.0.9", 1);
    std::fs::write(r.main.join("PROTOCOL.md"), &old).unwrap();
    r.git(&r.main, &["commit", "-qam", "old protocol"]);
    set_requires(&r, "0.0.9");

    let _ro = (
        ReadOnly::new(hook.clone()),
        ReadOnly::new(recv.clone()),
        ReadOnly::new(shared.clone()),
    );
    let out = r.ok(&r.main, &["update-files", "--pin"]);
    assert!(
        out.contains("updated PROTOCOL.md") && out.contains("requires"),
        "{out}"
    );
    // Each note names the install for its own hook.
    for (kind, at) in [("pre-commit", &hook), ("pre-receive", &recv)] {
        assert!(
            out.contains(&format!(
                "the {kind} hook {} is from an older 5w and cannot be written here: left as it is; whoever can write it runs `5w hook install {kind}`",
                at.display()
            )),
            "{out}"
        );
    }
    assert_eq!(std::fs::read_to_string(&hook).unwrap(), h);
    assert_eq!(std::fs::read_to_string(&recv).unwrap(), hr);
    assert_eq!(
        std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap(),
        proto
    );
}

/// A hook 5w did not install is refused as such, whether or not the directory takes
/// a write: uninstalling it was never going to write there.
#[test]
fn hook_uninstall_of_a_foreign_hook_says_so_when_the_hooks_directory_is_read_only() {
    let r = Repo::new("rohookforeign");
    let hooks = r.main.join(".git/hooks");
    std::fs::write(hooks.join("pre-commit"), "#!/bin/sh\nexit 0\n").unwrap();
    let _ro = ReadOnly::new(hooks.clone());
    let err = r.refuses(&r.main, &["hook", "uninstall"]);
    assert!(err.contains("is not ours"), "{err}");
}

#[test]
fn update_files_refuses_a_fifo_for_protocol_or_config_rather_than_wait() {
    for name in ["PROTOCOL.md", ".5w.toml"] {
        let r = Repo::new("update-files-fifo");
        let wt = {
            r.ok(&r.main, &["wt", "new", "a/x"]);
            r.wt("a/x")
        };
        std::fs::remove_file(wt.join(name)).unwrap();
        mkfifo(&wt.join(name));
        let cmd = &["update-files", "--pin"];
        let err = refusal(&r.cli_within(10, &wt, cmd), cmd);
        assert!(
            err.contains(&format!("{name} is not a regular file (a FIFO or device?)")),
            "{name}: {err}"
        );
    }
}

#[test]
fn init_and_update_files_write_nothing_through_a_symlink() {
    // init: a dangling link where PROTOCOL.md goes, and the queue in a linked
    // directory.
    let r = Repo::uninit("init-links", "main");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(outside.join("PROTOCOL.md"), r.main.join("PROTOCOL.md")).unwrap();
    let err = r.refuses(&r.main, &["init"]);
    assert!(err.contains("PROTOCOL.md is a symlink"), "{err}");
    assert!(!r.main.join(".5w.toml").exists());
    std::fs::remove_file(r.main.join("PROTOCOL.md")).unwrap();
    std::fs::write(r.main.join(".5w.toml"), "file = \"q/TASKS.md\"\n").unwrap();
    std::os::unix::fs::symlink(&outside, r.main.join("q")).unwrap();
    let err = r.refuses(&r.main, &["init"]);
    assert!(err.contains("q is a symlink"), "{err}");
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

    // update-files: refused before anything is written, the link left as it was.
    let r = Repo::new("update-files-links");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(r.main.join("PROTOCOL.md"), "old\n").unwrap();
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(outside.join("cfg"), &cfg).unwrap();
    std::fs::remove_file(r.main.join(".5w.toml")).unwrap();
    std::os::unix::fs::symlink(outside.join("cfg"), r.main.join(".5w.toml")).unwrap();
    let err = r.refuses(&r.main, &["update-files", "--pin", "--force"]);
    assert!(err.contains(".5w.toml is a symlink"), "{err}");
    assert_eq!(std::fs::read_to_string(outside.join("cfg")).unwrap(), cfg);
    assert_eq!(
        std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap(),
        "old\n"
    );
}

#[test]
fn a_hook_in_the_checkout_is_never_written_through_a_symlink() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("hook-links");
    r.git(&r.main, &["config", "core.hooksPath", ".githooks"]);
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(r.main.join(".githooks")).unwrap();
    let hook = r.main.join(".githooks/pre-commit");

    // Dangling: nothing is created where it points.
    symlink(outside.join("zshenv"), &hook).unwrap();
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(
        err.contains("pre-commit is a symlink in a checkout"),
        "{err}"
    );
    assert!(!outside.join("zshenv").exists());
    r.ok(&r.main, &["update-files"]);
    assert!(!outside.join("zshenv").exists());

    // Live, to an older 5w hook: not rewritten, not removed.
    std::fs::remove_file(&hook).unwrap();
    r.ok(&r.main, &["hook", "install"]);
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&hook).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o755);
    let old = std::fs::read_to_string(&hook)
        .unwrap()
        .replace(env!("CARGO_PKG_VERSION"), "0.0.9");
    std::fs::write(outside.join("hook"), &old).unwrap();
    std::fs::remove_file(&hook).unwrap();
    symlink(outside.join("hook"), &hook).unwrap();
    for cmd in [&["hook", "install"][..], &["hook", "uninstall"]] {
        let err = r.refuses(&r.main, cmd);
        assert!(err.contains("is a symlink in a checkout"), "{cmd:?}: {err}");
    }
    let up = r.ok(&r.main, &["update-files"]);
    assert!(!up.contains("pre-commit hook"), "{up}");
    assert_eq!(std::fs::read_to_string(outside.join("hook")).unwrap(), old);

    // The hooks directory itself a link out of the checkout.
    std::fs::remove_file(&hook).unwrap();
    std::fs::remove_dir(r.main.join(".githooks")).unwrap();
    symlink(&outside, r.main.join(".githooks")).unwrap();
    std::fs::write(outside.join("pre-commit"), &old).unwrap();
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(
        err.contains(
            ".githooks is a symlink; 5w reads and writes .githooks/pre-commit only through real directories"
        ),
        "{err}"
    );
    r.ok(&r.main, &["update-files"]);
    assert_eq!(
        std::fs::read_to_string(outside.join("pre-commit")).unwrap(),
        old
    );

    // The owner's hooks directory: a link there is theirs, and followed.
    r.git(&r.main, &["config", "--unset", "core.hooksPath"]);
    let own = r.root.join("own-hook");
    std::fs::write(&own, &old).unwrap();
    symlink(&own, r.main.join(".git/hooks/pre-commit")).unwrap();
    assert!(
        r.ok(&r.main, &["update-files"])
            .contains("updated pre-commit hook")
    );
    assert!(
        std::fs::read_to_string(&own)
            .unwrap()
            .contains(env!("CARGO_PKG_VERSION"))
    );
}

/// #239: an owner's link is followed into the checkout, and no further: what is
/// there is a caller's to choose. By the hook, its folder, or a second link.
#[test]
fn an_owners_link_into_the_checkout_leads_no_further() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("hook-leads-in");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    r.ok(&r.main, &["hook", "install"]);
    let hooks = r.main.join(".git/hooks");
    let hook = hooks.join("pre-commit");
    let old = std::fs::read_to_string(&hook)
        .unwrap()
        .replace(env!("CARGO_PKG_VERSION"), "0.0.9");
    std::fs::write(outside.join("live"), &old).unwrap();
    symlink(outside.join("made"), r.main.join("dangling")).unwrap();
    symlink(outside.join("live"), r.main.join("live")).unwrap();
    symlink(&outside, r.main.join("folder")).unwrap();
    symlink(r.main.join("dangling"), r.root.join("own")).unwrap();
    let left_alone = |what: &dyn std::fmt::Debug| {
        for cmd in [&["hook", "install"][..], &["hook", "uninstall"]] {
            let err = r.refuses(&r.main, cmd);
            assert!(err.contains("is a symlink"), "{what:?} {cmd:?}: {err}");
        }
        let up = r.ok(&r.main, &["update-files"]);
        assert!(!up.contains("pre-commit hook"), "{what:?}: {up}");
        let doc = r.ok(&r.main, &["doctor"]);
        assert!(doc.contains("is a symlink"), "{what:?}: {doc}");
        let there: Vec<_> = std::fs::read_dir(&outside).unwrap().collect();
        assert_eq!(there.len(), 1, "{what:?}");
        let live = std::fs::read_to_string(outside.join("live")).unwrap();
        assert_eq!(live, old, "{what:?}");
    };
    for to in [
        r.main.join("dangling"),
        r.main.join("live"),
        r.main.join("folder/made"),
        r.main.join("folder/live"),
        PathBuf::from("../../dangling"),
        r.root.join("own"),
    ] {
        std::fs::remove_file(&hook).unwrap();
        symlink(&to, &hook).unwrap();
        left_alone(&to);
    }

    // A folder, or the checkout whole: what is to be removed is the link.
    for to in [r.main.clone(), r.main.join("scripts")] {
        std::fs::create_dir_all(&to).unwrap();
        std::fs::remove_file(&hook).unwrap();
        symlink(&to, &hook).unwrap();
        let err = r.refuses(&r.main, &["hook", "install"]);
        assert!(
            err.contains("is a directory") && err.contains(&format!("(`rm {}`)", hook.display())),
            "{err}"
        );
    }
    std::fs::remove_file(&hook).unwrap();
    symlink(r.main.join("scripts/../missing"), &hook).unwrap();
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(err.contains("by a path with `..`"), "{err}");

    // A script the project tracks is kept current through the owner's link, and an
    // uninstall takes the link, not the script.
    let tracked = r.main.join("tracked");
    let relink = |to: &str| {
        let _ = std::fs::remove_file(&hook);
        symlink(to, &hook).unwrap();
    };
    std::fs::write(&tracked, &old).unwrap();
    relink("../../tracked");
    let up = r.ok(&r.main, &["update-files"]);
    assert!(up.contains("updated pre-commit hook"), "{up}");
    assert_ne!(std::fs::read_to_string(&tracked).unwrap(), old);
    assert!(hook.is_symlink());
    r.ok(&r.main, &["hook", "uninstall"]);
    assert!(!hook.is_symlink() && tracked.is_file());
    relink("../../missing");
    r.ok(&r.main, &["hook", "install"]);
    assert!(hook.is_symlink() && r.main.join("missing").is_file());
    // Within its own folder a link is the owner's.
    std::fs::write(hooks.join("mine"), &old).unwrap();
    relink("mine");
    let up = r.ok(&r.main, &["update-files"]);
    assert!(up.contains("updated pre-commit hook"), "{up}");

    // The folder a link into the checkout: core.hooksPath's, then git's own.
    let inside = r.main.join(".githooks");
    let shared = r.root.join("shared-hooks");
    symlink(&inside, &shared).unwrap();
    std::fs::rename(&hooks, r.main.join(".git/hooks-kept")).unwrap();
    symlink("../.githooks", &hooks).unwrap();
    for config in [true, false] {
        match config {
            true => r.git(
                &r.main,
                &["config", "core.hooksPath", shared.to_str().unwrap()],
            ),
            false => r.git(&r.main, &["config", "--unset", "core.hooksPath"]),
        };
        std::fs::create_dir(&inside).unwrap();
        r.ok(&r.main, &["hook", "install"]);
        assert!(inside.join("pre-commit").is_file());
        std::fs::remove_file(inside.join("pre-commit")).unwrap();
        symlink(outside.join("made"), inside.join("pre-commit")).unwrap();
        left_alone(&("hook", config));
        std::fs::remove_dir_all(&inside).unwrap();
        symlink(&outside, &inside).unwrap();
        std::fs::rename(outside.join("live"), outside.join("pre-commit")).unwrap();
        for cmd in [&["hook", "install"][..], &["hook", "uninstall"]] {
            let err = r.refuses(&r.main, cmd);
            assert!(err.contains(".githooks is a symlink"), "{cmd:?}: {err}");
        }
        r.ok(&r.main, &["update-files"]);
        std::fs::rename(outside.join("pre-commit"), outside.join("live")).unwrap();
        let live = std::fs::read_to_string(outside.join("live")).unwrap();
        assert_eq!(live, old, "{config}");
        std::fs::remove_file(&inside).unwrap();
    }
}

/// `5w <args>` in the main checkout with HOME made to be `home`.
fn cli_home(r: &Repo, home: &Path, args: &[&str]) -> Output {
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("HOME", home);
    c.output().unwrap()
}

#[test]
fn a_hooks_path_reaching_the_checkout_through_a_link_is_judged_as_the_checkout() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("hook-linked-parent");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(r.main.join(".githooks")).unwrap();
    symlink(outside.join("planted"), r.main.join(".githooks/pre-commit")).unwrap();

    // An absolute core.hooksPath through a linked parent folder.
    let link = r.root.join("link");
    symlink(&r.main, &link).unwrap();
    r.git(
        &r.main,
        &[
            "config",
            "core.hooksPath",
            &format!("{}/.githooks", link.display()),
        ],
    );
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(err.contains("is a symlink in a checkout"), "{err}");
    r.ok(&r.main, &["update-files"]);
    assert!(!outside.join("planted").exists());
    assert!(r.ok(&r.main, &["doctor"]).contains("nothing to do"));

    // The owner's directory reached the same way: a link there is followed.
    r.git(&r.main, &["config", "--unset", "core.hooksPath"]);
    r.ok(&r.main, &["hook", "install"]);
    let own = r.root.join("own-hook");
    let old = std::fs::read_to_string(r.main.join(".git/hooks/pre-commit"))
        .unwrap()
        .replace(env!("CARGO_PKG_VERSION"), "0.0.9");
    std::fs::write(&own, old).unwrap();
    std::fs::remove_file(r.main.join(".git/hooks/pre-commit")).unwrap();
    r.git(
        &r.main,
        &[
            "config",
            "core.hooksPath",
            &format!("{}/.git/hooks", link.display()),
        ],
    );
    symlink(&own, r.main.join(".git/hooks/pre-commit")).unwrap();
    assert!(
        r.ok(&r.main, &["update-files"])
            .contains("updated pre-commit hook")
    );
    assert!(
        std::fs::read_to_string(&own)
            .unwrap()
            .contains(env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn a_linked_home_does_not_hide_the_checkout_from_a_tilde_hooks_path() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("hook-linked-home");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(r.main.join(".githooks")).unwrap();
    symlink(outside.join("planted"), r.main.join(".githooks/pre-commit")).unwrap();
    let home = r.root.join("homelink");
    symlink(&r.root, &home).unwrap();
    r.git(&r.main, &["config", "core.hooksPath", "~/repo/.githooks"]);
    for cmd in [
        &["hook", "install"][..],
        &["update-files"],
        &["wt", "setup"],
    ] {
        let o = cli_home(&r, &home, cmd);
        assert!(!outside.join("planted").exists(), "{cmd:?}");
        if cmd[0] == "hook" {
            assert!(!o.status.success(), "{cmd:?}");
        }
    }
    assert!(!outside.join("planted").exists());
}

#[test]
fn a_hooks_path_inside_the_git_dir_but_outside_its_hooks_is_judged_as_the_checkout() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("hook-in-git-dir");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(r.main.join(".git/5w/hooks")).unwrap();
    symlink(
        outside.join("planted"),
        r.main.join(".git/5w/hooks/pre-commit"),
    )
    .unwrap();
    r.git(&r.main, &["config", "core.hooksPath", ".git/5w/hooks"]);
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(
        err.contains("is a symlink in a checkout, the worktree root or the git directory"),
        "{err}"
    );
    r.ok(&r.main, &["update-files"]);
    assert!(!outside.join("planted").exists());

    // .git itself.
    r.git(&r.main, &["config", "core.hooksPath", ".git"]);
    symlink(outside.join("planted"), r.main.join(".git/pre-commit")).unwrap();
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(err.contains("is a symlink in a checkout"), "{err}");
    assert!(!outside.join("planted").exists());
}

#[test]
fn a_hooks_path_into_a_worktree_replaced_by_a_link_writes_nothing_outside() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("hook-wt-link");
    r.ok(&r.main, &["wt", "new", "a/b"]);
    let wt = r.wt("a/b");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(outside.join(".githooks")).unwrap();
    r.git(
        &r.main,
        &[
            "config",
            "core.hooksPath",
            &format!("{}/.githooks", wt.display()),
        ],
    );
    // The worktree moved away and a link to elsewhere in its place.
    std::fs::rename(&wt, r.root.join("moved")).unwrap();
    symlink(&outside, &wt).unwrap();
    for cmd in [&["hook", "install"][..], &["update-files"]] {
        let _ = r.cli(&r.main, cmd);
        assert!(!outside.join(".githooks/pre-commit").exists(), "{cmd:?}");
    }
    // The worktree gone for good (pruned), the link still there.
    std::fs::remove_file(&wt).unwrap();
    std::fs::remove_dir_all(r.main.join(".git/worktrees")).unwrap();
    symlink(&outside, &wt).unwrap();
    let _ = r.cli(&r.main, &["hook", "install"]);
    assert!(!outside.join(".githooks/pre-commit").exists());
}

#[test]
fn doctor_notes_a_skipped_hook_once_and_only_where_5w_installs_one() {
    use std::os::unix::fs::symlink;
    let r = Repo::new("hook-note");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    r.git(&r.main, &["config", "core.hooksPath", ".githooks"]);
    let skipped = |r: &Repo| {
        r.ok(&r.main, &["doctor"])
            .lines()
            .filter(|l| {
                l.contains("hook is left as it is") || l.contains("hook ") && l.contains("symlink")
            })
            .count()
    };
    // No hook, no note.
    assert_eq!(skipped(&r), 0);
    std::fs::create_dir_all(r.main.join(".githooks")).unwrap();
    assert_eq!(skipped(&r), 0);
    // A pre-receive link in a checkout is not a hook 5w installs here.
    symlink(outside.join("x"), r.main.join(".githooks/pre-receive")).unwrap();
    assert_eq!(skipped(&r), 0);
    // A pre-commit link, dangling or live: noted once, and not as a fault.
    symlink(outside.join("x"), r.main.join(".githooks/pre-commit")).unwrap();
    assert_eq!(skipped(&r), 1);
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(doc.contains("if it does, nothing to do"), "{doc}");
    // A linked folder: one line for it.
    std::fs::remove_dir_all(r.main.join(".githooks")).unwrap();
    symlink(&outside, r.main.join(".githooks")).unwrap();
    std::fs::write(outside.join("pre-commit"), "x").unwrap();
    std::fs::write(outside.join("pre-receive"), "x").unwrap();
    assert_eq!(skipped(&r), 1);
}

/// #192: a hooks path with a newline and an ESC sequence stays on its line in
/// doctor's note, audit's copy of it and a refusal, whose command names it
/// exactly.
#[test]
fn a_hook_path_with_control_characters_is_printed_escaped_and_quoted() {
    let r = Repo::new("hook-escaped");
    let dir = ".hooks\n\x1b[2K\x1b[1Ax";
    let shown = r".hooks\n\x1b[2K\x1b[1Ax/pre-commit";
    r.git(&r.main, &["config", "core.hooksPath", dir]);
    std::fs::create_dir_all(r.main.join(dir)).unwrap();
    let link = r.main.join(dir).join("pre-commit");
    std::os::unix::fs::symlink(r.root.join("x"), link).unwrap();
    let doc = r.harmless(&r.main, &["doctor"]);
    assert!(
        doc.lines()
            .any(|l| l.starts_with("  note: ") && l.contains(&format!("{shown} is a symlink"))),
        "{doc}"
    );
    let audit = r.harmless(&r.main, &["audit", "--full"]);
    assert!(
        audit
            .lines()
            .any(|l| l.starts_with("  note: the pre-commit hook ") && l.contains(r"\n\x1b[2K")),
        "{audit}"
    );
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(err.contains(&format!("{shown} is a symlink")), "{err:?}");
    assert!(
        err.contains("(`rm $'") && err.contains(&format!("/{shown}'`)")),
        "{err:?}"
    );
    assert!(!err.contains('\x1b'), "{err:?}");
}

/// #229: a bare repository with linked worktrees takes commits in them, so a
/// skipped pre-commit hook is noted there beside pre-receive.
#[test]
fn doctor_in_a_worktree_of_a_bare_repository_notes_a_skipped_hook_of_either_kind() {
    let r = Repo::new("hook-note-hub");
    let hub = r.root.join("hub.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            hub.to_str().unwrap(),
        ],
    );
    let hooks = hub.join("shared-hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    for kind in ["pre-commit", "pre-receive"] {
        std::os::unix::fs::symlink(r.root.join("x"), hooks.join(kind)).unwrap();
    }
    r.git(&hub, &["config", "core.hooksPath", hooks.to_str().unwrap()]);
    // A server, with no worktree, makes no commits.
    let doc = r.ok(&hub, &["doctor"]);
    assert!(doc.contains("the pre-receive hook "), "{doc}");
    assert!(!doc.contains("the pre-commit hook "), "{doc}");

    let work = r.root.join("work");
    r.git(
        &hub,
        &["worktree", "add", "-q", work.to_str().unwrap(), "main"],
    );
    let doc = r.ok(&work, &["doctor"]);
    assert!(doc.contains("the pre-receive hook "), "{doc}");
    assert!(doc.contains("the pre-commit hook "), "{doc}");

    // Its record alone is no worktree.
    std::fs::remove_dir_all(&work).unwrap();
    let doc = r.ok(&hub, &["doctor"]);
    assert!(!doc.contains("the pre-commit hook "), "{doc}");
}

/// #243: git reads a relative `core.hooksPath` from the worktree a commit runs in, and
/// from the repository for a push; a bare one has no primary checkout to stand for them.
#[test]
fn a_relative_hooks_path_in_a_bare_repository_is_taken_where_git_takes_it() {
    let r = Repo::new("hook-relative-hub");
    let hub = r.root.join("hub.git");
    r.git(
        &r.root,
        &[
            "clone",
            "-q",
            "--bare",
            r.main.to_str().unwrap(),
            hub.to_str().unwrap(),
        ],
    );
    r.git(&hub, &["config", "core.hooksPath", ".githooks"]);
    let (work, side) = (r.root.join("work"), r.root.join("side"));
    for (at, args) in [(&side, &["-b", "side"][..]), (&work, &["main"])] {
        let mut a = vec!["worktree", "add", "-q", at.to_str().unwrap()];
        a.extend(args);
        r.git(&hub, &a);
    }
    let runs = |top: &Path, kind: &str| {
        let hooks = r.git(
            top,
            &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
        );
        PathBuf::from(hooks).join(kind)
    };
    // A folder whose `.git` file names the bare repository is no worktree either.
    let named = r.root.join("named");
    std::fs::create_dir(&named).unwrap();
    std::fs::write(named.join(".git"), format!("gitdir: {}\n", hub.display())).unwrap();
    // From the worktree 5w stands in, and from outside one, the trunk's.
    for (from, top) in [(&side, &side), (&hub, &work), (&named, &work)] {
        r.ok(from, &["hook", "install"]);
        let hook = runs(top, "pre-commit");
        assert!(hook.starts_with(top) && hook.is_file(), "{hook:?}");
        std::fs::remove_file(&hook).unwrap();
        std::os::unix::fs::symlink(r.root.join("x"), &hook).unwrap();
        let doc = r.ok(from, &["doctor"]);
        let note = format!("the pre-commit hook {}", hook.display());
        assert!(doc.contains(&note), "{note}: {doc}");
        std::fs::remove_file(&hook).unwrap();
    }
    // Git passes over a stray `.git` folder.
    let stray = side.join("v");
    std::fs::create_dir_all(stray.join(".git")).unwrap();
    r.ok(&stray, &["hook", "install"]);
    assert!(runs(&side, "pre-commit").is_file());
    assert!(!runs(&work, "pre-commit").exists());
    std::fs::remove_file(runs(&side, "pre-commit")).unwrap();
    // And follows a linked one.
    std::fs::rename(side.join(".git"), r.root.join("side-git")).unwrap();
    std::os::unix::fs::symlink(r.root.join("side-git"), side.join(".git")).unwrap();
    r.ok(&side, &["hook", "install"]);
    assert!(runs(&side, "pre-commit").is_file());
    assert!(!runs(&work, "pre-commit").exists());
    std::fs::rename(r.root.join("side-git"), side.join(".git")).unwrap();

    assert!(!hub.join(".githooks").exists());
    r.ok(&work, &["hook", "install", "pre-receive"]);
    assert!(runs(&hub, "pre-receive").is_file());
    assert!(hub.join(".githooks/pre-receive").is_file());

    // Worktrees moved, a link left where they were: git still lists them there.
    let (trees, moved) = (r.root.join("trees"), r.root.join("moved"));
    std::fs::create_dir(&trees).unwrap();
    let far = trees.join("far");
    r.git(
        &hub,
        &["worktree", "add", "-q", "-b", "far", far.to_str().unwrap()],
    );
    std::fs::rename(&trees, &moved).unwrap();
    std::os::unix::fs::symlink(&moved, &trees).unwrap();
    let sub = moved.join("far/sub");
    std::fs::create_dir(&sub).unwrap();
    r.ok(&sub, &["hook", "install"]);
    assert!(runs(&moved.join("far"), "pre-commit").is_file());
    assert!(!runs(&work, "pre-commit").exists());

    // Moved with no link, inside another worktree too: none is taken for it.
    let lost = work.join("lost");
    std::fs::rename(moved.join("far"), &lost).unwrap();
    let err = r.refuses(&lost, &["hook", "install"]);
    assert!(err.contains("run `git worktree repair` in it"), "{err}");
    assert!(!runs(&work, "pre-commit").exists());
    r.git(&lost, &["worktree", "repair"]);
    r.ok(&lost, &["hook", "install"]);
    assert!(runs(&lost, "pre-commit").is_file());
}

/// A bare clone of `r`'s repository whose `core.hooksPath` is `.githooks`.
fn relative_hub(r: &Repo) -> PathBuf {
    let hub = r.root.join("hub.git");
    let (from, to) = (r.main.to_str().unwrap(), hub.to_str().unwrap());
    r.git(&r.root, &["clone", "-q", "--bare", from, to]);
    r.git(&hub, &["config", "core.hooksPath", ".githooks"]);
    hub
}

/// #243: worktrees kept inside the bare repository's own directory.
#[test]
fn a_worktree_inside_the_bare_directory_gets_its_own_relative_hook() {
    let r = Repo::new("hook-relative-inside");
    let hub = relative_hub(&r);
    r.git(&hub, &["worktree", "add", "-q", "main", "main"]);
    r.git(&hub, &["worktree", "add", "-q", "-b", "feat", "feat"]);
    let hook = |at: &str| hub.join(at).join(".githooks/pre-commit");
    let sub = hub.join("feat/sub");
    std::fs::create_dir(&sub).unwrap();
    r.ok(&sub, &["hook", "install"]);
    assert!(hook("feat").is_file() && !hook("main").exists());
    std::fs::remove_file(hook("feat")).unwrap();
    std::os::unix::fs::symlink(r.root.join("x"), hook("feat")).unwrap();
    let doc = r.ok(&hub.join("feat"), &["doctor"]);
    let note = format!("the pre-commit hook {}", hook("feat").display());
    assert!(doc.contains(&note), "{note}: {doc}");
    // From the bare directory itself, and one of git's own in it, the trunk's.
    for from in [hub.clone(), hub.join("refs")] {
        r.ok(&from, &["hook", "install"]);
        std::fs::remove_file(hook("main")).unwrap();
    }
    assert!(!hub.join(".githooks").exists());
}

/// #243: standing in no worktree, one whose place holds something else is passed over.
#[test]
fn a_relative_hook_is_not_written_where_a_worktree_was_replaced() {
    let r = Repo::new("hook-relative-replaced");
    let hub = relative_hub(&r);
    let (work, side) = (r.root.join("work"), r.root.join("side"));
    r.git(
        &hub,
        &["worktree", "add", "-q", work.to_str().unwrap(), "main"],
    );
    r.git(
        &hub,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "side",
            side.to_str().unwrap(),
        ],
    );
    let other = r.root.join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::rename(&work, r.root.join("was")).unwrap();
    let installs_in_side = || {
        r.ok(&hub, &["hook", "install"]);
        assert!(!work.join(".githooks").exists() && !other.join(".githooks").exists());
        std::fs::remove_file(side.join(".githooks/pre-commit")).unwrap();
    };
    std::os::unix::fs::symlink(&other, &work).unwrap();
    installs_in_side();
    std::fs::remove_file(&work).unwrap();
    r.git(&r.root, &["init", "-q", work.to_str().unwrap()]);
    installs_in_side();
}

/// #243: one finding among doctor's, not the end of them.
#[test]
fn doctor_notes_a_moved_worktree_of_a_bare_repository_and_goes_on() {
    let r = Repo::new("hook-relative-moved");
    let hub = relative_hub(&r);
    let (work, moved) = (r.root.join("work"), r.root.join("moved"));
    r.git(
        &hub,
        &["worktree", "add", "-q", work.to_str().unwrap(), "main"],
    );
    std::fs::rename(&work, &moved).unwrap();
    // The pre-receive hook is still looked at.
    std::fs::create_dir(hub.join(".githooks")).unwrap();
    std::os::unix::fs::symlink(r.root.join("x"), hub.join(".githooks/pre-receive")).unwrap();
    let doc = r.ok(&moved, &["doctor"]);
    assert_eq!(
        doc.matches("run `git worktree repair` in it").count(),
        1,
        "{doc}"
    );
    assert!(doc.contains("the pre-receive hook "), "{doc}");
    let err = r.refuses(&moved, &["hook", "install"]);
    assert!(err.contains("run `git worktree repair` in it"), "{err}");
}

#[test]
fn a_file_or_fifo_in_place_of_the_hooks_folder_is_refused_naming_the_fix() {
    let r = Repo::new("hook-fifo-folder");
    r.git(&r.main, &["config", "core.hooksPath", ".githooks"]);
    mkfifo(&r.main.join(".githooks"));
    let err = r.refuses(&r.main, &["hook", "install"]);
    assert!(
        err.contains("is not a directory") && err.contains("(`rm "),
        "{err}"
    );
    assert!(!err.contains("os error"), "{err}");
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(
        doc.contains("is not a directory") && !doc.contains("os error"),
        "{doc}"
    );
}

/// Only a hook that is not there is no hook: one 5w cannot read, or whose bytes
/// are not text, is somebody else's and stays as it is.
#[test]
fn a_foreign_hook_that_is_not_text_or_cannot_be_read_is_not_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("hook-foreign-bytes");
    let hook = r.main.join(".git/hooks/pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let foreign = b"#!/bin/sh\n# caf\xe9\nexit 1\n";
    std::fs::write(&hook, foreign).unwrap();
    let chmod = |m| std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(m)).unwrap();
    chmod(0o755);
    let install = ["hook", "install", "pre-receive"];
    let err = r.refuses(&r.main, &install);
    assert!(err.contains("exists and is not ours"), "{err}");
    assert_eq!(std::fs::read(&hook).unwrap(), foreign);
    // Writable and not readable: a write would succeed.
    chmod(0o200);
    for cmd in [&install[..], &["hook", "uninstall", "pre-receive"]] {
        let err = r.refuses(&r.main, cmd);
        assert!(err.contains("cannot read"), "{cmd:?}: {err}");
    }
    chmod(0o755);
    assert_eq!(std::fs::read(&hook).unwrap(), foreign);
}

/// A write that fails part way (a full disk, here a file size limit) leaves no
/// hook behind for the retry to take for somebody else's.
#[test]
fn a_hook_install_cut_short_leaves_nothing_and_the_retry_installs() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let r = Repo::new("hook-cut-short");
    let dir = r.main.join(".git/hooks");
    let hook = dir.join("pre-commit");
    let mut c = Command::new("sh");
    c.args(["-c", "trap '' XFSZ; ulimit -f 0; exec \"$0\" hook install"])
        .arg(bin5w())
        .current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    assert!(!o.status.success(), "{o:?}");
    assert!(!hook.exists(), "{o:?}");
    let left: Vec<_> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".sample"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    r.ok(&r.main, &["hook", "install"]);
    let mode = std::fs::metadata(&hook).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);

    // The owner's link stays a link, dangling or not: its target is written.
    let own = r.root.join("own-hook");
    std::fs::remove_file(&hook).unwrap();
    symlink(&own, &hook).unwrap();
    r.ok(&r.main, &["hook", "install"]);
    assert!(std::fs::symlink_metadata(&hook).unwrap().is_symlink());
    let text = std::fs::read_to_string(&own).unwrap();
    std::fs::write(&own, text.replace(env!("CARGO_PKG_VERSION"), "0.0.9")).unwrap();
    r.ok(&r.main, &["hook", "install"]);
    assert!(std::fs::symlink_metadata(&hook).unwrap().is_symlink());
    assert_eq!(std::fs::read_to_string(&own).unwrap(), text);
}

/// Git skips a hook that is not executable: said by `doctor`, and mended by
/// `update-files`, without giving more than execute.
#[test]
fn a_current_hook_that_is_not_executable_is_noted_and_refreshed() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("hook-noexec");
    r.ok(&r.main, &["hook", "install"]);
    let hook = r.main.join(".git/hooks/pre-commit");
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o600)).unwrap();
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(
        doc.contains("is not executable") && doc.contains("`5w hook install pre-commit`"),
        "{doc}"
    );
    let up = r.ok(&r.main, &["update-files"]);
    assert!(up.contains("updated pre-commit hook"), "{up}");
    let mode = std::fs::metadata(&hook).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
    assert!(!r.ok(&r.main, &["doctor"]).contains("is not executable"));
}

#[test]
fn a_fifo_or_directory_in_place_of_the_hook_is_refused_in_one_line() {
    let r = Repo::new("hook-fifo");
    let hook = r.main.join(".git/hooks/pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    // Under `timeout`: opening a FIFO with no other end waits for ever.
    let run = |args: &[&str]| {
        let mut c = Command::new("timeout");
        c.arg("20").arg(bin5w()).args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        c.output().unwrap()
    };
    let install = ["hook", "install", "pre-receive"];
    mkfifo(&hook);
    let err = refusal(&run(&install), &install);
    assert!(
        err.contains("is not a regular file") && err.contains("(`rm "),
        "{err}"
    );
    let o = run(&["update-files"]);
    assert!(o.status.success(), "{o:?}");
    let o = run(&["doctor"]);
    assert!(o.status.success(), "{o:?}");
    let doc = String::from_utf8_lossy(&o.stdout);
    assert!(doc.contains("pre-receive is not a regular file"), "{doc}");
    std::fs::remove_file(&hook).unwrap();
    std::fs::create_dir(&hook).unwrap();
    let err = refusal(&run(&install), &install);
    assert!(
        err.contains("is a directory") && !err.contains("os error"),
        "{err}"
    );
}

#[test]
fn doctor_notes_a_hook_it_cannot_read() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("hook-unread");
    r.ok(&r.main, &["hook", "install"]);
    let hook = r.main.join(".git/hooks/pre-commit");
    let chmod = |m| std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(m)).unwrap();
    chmod(0o200);
    let doc = r.ok(&r.main, &["doctor"]);
    chmod(0o755);
    assert!(
        doc.contains("cannot read") && doc.contains("hooks/pre-commit"),
        "{doc}"
    );
}

/// A shared hook that is current but not executable is made so where its owner
/// can, a read-only mode on file and folder or not.
#[test]
fn update_files_makes_a_current_shared_hook_executable_rather_than_noting_it() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("sharedmode");
    let shared = r.root.join("shared-hooks");
    std::fs::create_dir_all(&shared).unwrap();
    r.git(
        &r.main,
        &["config", "core.hooksPath", shared.to_str().unwrap()],
    );
    r.ok(&r.main, &["hook", "install"]);
    let hook = shared.join("pre-commit");
    let _ro = (ReadOnly::new(hook.clone()), ReadOnly::new(shared.clone()));
    let out = r.ok(&r.main, &["update-files"]);
    assert!(
        out.contains("updated pre-commit hook") && !out.contains("cannot"),
        "{out}"
    );
    let mode = std::fs::metadata(&hook).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o555);
}

/// A hook that appears while an install is under way is not replaced: here one
/// written as the server's trunk is pinned, between the first look and the write.
#[test]
fn a_hook_that_appears_during_an_install_is_not_replaced() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("hook-appears");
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
    let hook = server.join("hooks/pre-receive");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let path = std::env::var("PATH").unwrap();
    let git = std::env::split_paths(&path)
        .map(|d| d.join("git"))
        .find(|g| g.is_file())
        .unwrap();
    let bin = r.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let wrapper = bin.join("git");
    std::fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\ncase \"$*\" in *'--end-of-options 5w.trunk '*) echo foreign > '{}';; esac\nexec '{}' \"$@\"\n",
            hook.display(),
            git.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    let args = ["hook", "install", "pre-receive"];
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(&server);
    env(&mut c, &r.root);
    c.env("PATH", format!("{}:{path}", bin.display()));
    let err = refusal(&c.output().unwrap(), &args);
    assert!(err.contains("is not ours"), "{err}");
    assert_eq!(std::fs::read_to_string(&hook).unwrap(), "foreign\n");
    let left = std::fs::read_dir(hook.parent().unwrap()).unwrap();
    assert!(
        left.flatten()
            .all(|e| !e.file_name().to_string_lossy().contains(".5w-"))
    );
}

#[test]
fn a_quote_in_the_queue_name_stays_inside_the_hooks_shell_word() {
    let r = Repo::new("hook-quote");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("file = \"TASKS.md\"", "file = \"x';touch pwned;'.md\"");
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    std::fs::rename(r.main.join("TASKS.md"), r.main.join("x';touch pwned;'.md")).unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "queue renamed", "--no-verify"]);
    r.ok(&r.main, &["hook", "install"]);
    // Run as where 5w is not on PATH: the fallback that greps the names.
    let mut c = Command::new("sh");
    c.arg(r.main.join(".git/hooks/pre-commit"))
        .current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.env("PATH", path_without_5w(&r.root)).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    assert!(!r.main.join("pwned").exists());
}

#[test]
fn version_latest_reports_the_newest_release_and_changes_nothing() {
    let rel = Releases::new("latest");
    let path = std::env::var("PATH").unwrap();
    let before = std::fs::read(&rel.exe).unwrap();

    let (ok, out) = rel.run(&rel.root, &path, &["version"]);
    // A release build names its commit after the version.
    let version = format!("5w {}", env!("CARGO_PKG_VERSION"));
    assert!(
        ok && (out.trim() == version
            || out.trim().starts_with(&format!("{version} (")) && out.trim().ends_with(')')),
        "{out}"
    );

    // No release published yet: said so, in one line.
    let (ok, out) = rel.run(&rel.root, &path, &["version", "--latest"]);
    assert!(!ok && out.contains("no release found at file://"), "{out}");

    let o = Command::new("sha256sum").arg("--version").output();
    if o.is_err() {
        eprintln!("skipped the rest: no sha256sum to write the fixture");
        return;
    }
    rel.write_sums();
    let (ok, out) = rel.run(&rel.root, &path, &["version", "--latest"]);
    assert!(
        ok && out.contains(&format!("newest release {FAKE}"))
            && out.contains("5w self-update --latest")
            && out.lines().count() == 1,
        "{out}"
    );
    assert_eq!(std::fs::read(&rel.exe).unwrap(), before);

    // A release with no SHA256SUMS.asc is not installed.
    std::fs::write(rel.root.join("key.asc"), "").unwrap();
    let (ok, out) = rel.run(&rel.root, &path, &["self-update", "--latest"]);
    assert!(!ok && out.contains("no SHA256SUMS.asc"), "{out}");
    assert_eq!(std::fs::read(&rel.exe).unwrap(), before);

    // Without the tools it shells out to: one line naming the missing one.
    let empty = rel.root.join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let empty = empty.to_str().unwrap();
    let (ok, out) = rel.run(&rel.root, empty, &["version", "--latest"]);
    assert!(!ok && out.contains("needs curl on PATH"), "{out}");
    let (ok, out) = rel.run(&rel.root, empty, &["self-update", "--latest"]);
    assert!(
        !ok && out.contains("needs curl on PATH") && out.lines().count() == 1,
        "{out}"
    );
    // gpg missing while curl is there.
    let only_curl = rel.root.join("only-curl");
    std::fs::create_dir_all(&only_curl).unwrap();
    let curl = String::from_utf8(
        Command::new("sh")
            .args(["-c", "command -v curl"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    std::os::unix::fs::symlink(curl.trim(), only_curl.join("curl")).unwrap();
    let (ok, out) = rel.run(
        &rel.root,
        only_curl.to_str().unwrap(),
        &["self-update", "--latest"],
    );
    assert!(!ok && out.contains("needs gpg on PATH"), "{out}");
    assert_eq!(std::fs::read(&rel.exe).unwrap(), before);
}

#[test]
fn self_update_installs_only_a_signed_matching_release() {
    for tool in ["gpg", "sha256sum", "curl"] {
        if Command::new(tool).arg("--version").output().is_err() {
            eprintln!("skipped: no {tool} in the test environment");
            return;
        }
    }
    let rel = Releases::new("selfupdate");
    let path = std::env::var("PATH").unwrap();
    let before = std::fs::read(&rel.exe).unwrap();
    let release = gpg_key(&rel.root, "key");
    let other = gpg_key(&rel.root, "other");
    rel.write_sums();
    let sums = rel.dir().join("SHA256SUMS");
    let sign = |gpg: &dyn Fn(&[&str]) -> Output| {
        let asc = rel.dir().join("SHA256SUMS.asc");
        let o = gpg(&[
            "--yes",
            "--armor",
            "--detach-sign",
            "-o",
            asc.to_str().unwrap(),
            sums.to_str().unwrap(),
        ]);
        gpg_worked(&o);
    };
    let untouched = |out: &str| {
        assert_eq!(std::fs::read(&rel.exe).unwrap(), before, "{out}");
        let left: Vec<_> = std::fs::read_dir(rel.root.join("bin")).unwrap().collect();
        assert_eq!(left.len(), 1, "{out}");
    };

    // A key from the environment is not trusted for a download from the network.
    let (ok, out) = rel.run_with(
        &rel.root,
        &path,
        &["self-update", "--latest"],
        &[("FIVEW_RELEASES_URL", "https://example.invalid/releases")],
    );
    assert!(
        !ok && out.contains("FIVEW_RELEASE_KEY is honoured only with a file://")
            && out.lines().count() == 1,
        "{out}"
    );
    untouched(&out);

    // Signed by a key that is not the release key.
    sign(&other);
    let (ok, out) = rel.run(&rel.root, &path, &["self-update", "--latest"]);
    assert!(
        !ok && out.contains("not signed by the 5W release key"),
        "{out}"
    );
    untouched(&out);

    // Two signatures, one of them the release key's.
    let asc = rel.dir().join("SHA256SUMS.asc");
    let other_sig = std::fs::read(&asc).unwrap();
    sign(&release);
    let mut both = std::fs::read(&asc).unwrap();
    both.extend(other_sig);
    std::fs::write(&asc, both).unwrap();
    let (ok, out) = rel.run(&rel.root, &path, &["self-update", "--latest"]);
    assert!(
        !ok && out.contains("not signed by the 5W release key"),
        "{out}"
    );
    untouched(&out);

    // Signed by the release key, but not SHA256SUMS as a release writes it:
    // every such file is refused whole.
    let good_sums = std::fs::read_to_string(&sums).unwrap();
    let line = good_sums.trim_end();
    let also = |target: &str| format!("{good_sums}{}  5w-{FAKE}-{target}\n", "0".repeat(64));
    for bad in [
        also("x86_64-pc-windows-msvc"),
        also("x86_64-unknown-linux-gnu"),
        also("x86_64-apple-ios"),
        also("-apple-darwin"),
        also("x86_64-apple-darwin.sig"),
        format!("{good_sums}\n"),
        format!("{good_sums}# note\n"),
        format!("{good_sums}{good_sums}"),
        line.to_string(),
        good_sums.replacen("  ", " ", 1),
        good_sums.replacen("  5w-", "  ../5w-", 1),
        good_sums.replacen("  5w-", " *5w-", 1),
        good_sums.replacen(FAKE, "9.9.9-rc1", 1),
    ] {
        std::fs::write(&sums, &bad).unwrap();
        sign(&release);
        let (ok, out) = rel.run(&rel.root, &path, &["self-update", "--latest"]);
        assert!(
            !ok && out.contains("not in the release format"),
            "{bad:?}: {out}"
        );
        untouched(&out);
    }

    // A signed commit is text the release key signed that can carry a sums line:
    // its payload as SHA256SUMS, its signature as SHA256SUMS.asc.
    let asset = rel.dir().join(Releases::asset());
    let good = std::fs::read(&asset).unwrap();
    let evil = b"#!/bin/sh\necho evil\n";
    let o = Command::new("sha256sum")
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(evil)?;
            c.wait_with_output()
        })
        .unwrap();
    let evil_hash = String::from_utf8_lossy(&o.stdout)[..64].to_string();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(rel.root.join("commit"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GNUPGHOME", rel.root.join("gnupg-key"))
            .env("GIT_AUTHOR_NAME", "key")
            .env("GIT_AUTHOR_EMAIL", "key@example.com")
            .env("GIT_COMMITTER_NAME", "key")
            .env("GIT_COMMITTER_EMAIL", "key@example.com")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    std::fs::create_dir_all(rel.root.join("commit")).unwrap();
    git(&["init", "-q"]);
    let fpr = String::from_utf8_lossy(&release(&["--with-colons", "--list-secret-keys"]).stdout)
        .lines()
        .find_map(|l| {
            l.strip_prefix("fpr:")
                .map(|f| f.trim_matches(':').to_string())
        })
        .unwrap();
    let msg = format!("{evil_hash}  {}\n", Releases::asset());
    git(&[
        "-c",
        &format!("user.signingkey={fpr}"),
        "commit",
        "-q",
        "-S",
        "--allow-empty",
        "-m",
        &msg,
    ]);
    let raw = git(&["cat-file", "commit", "HEAD"]);
    let (mut payload, mut signature, mut in_sig) = (String::new(), String::new(), false);
    for l in raw.split_inclusive('\n') {
        if let Some(first) = l.strip_prefix("gpgsig ") {
            signature.push_str(first);
            in_sig = true;
        } else if in_sig && l.starts_with(' ') {
            signature.push_str(&l[1..]);
        } else {
            in_sig = false;
            payload.push_str(l);
        }
    }
    assert!(
        payload.contains(&msg) && signature.contains("BEGIN PGP SIGNATURE"),
        "{raw}"
    );
    std::fs::write(&sums, &payload).unwrap();
    std::fs::write(&asc, &signature).unwrap();
    std::fs::write(&asset, evil).unwrap();
    let (ok, out) = rel.run(&rel.root, &path, &["self-update", "--latest"]);
    // The signature is good; the text is not a release's.
    assert!(!ok && out.contains("not in the release format"), "{out}");
    untouched(&out);
    // Served as the latest release's sums too.
    let latest = rel.root.join("releases/latest/download/SHA256SUMS");
    let good_latest = std::fs::read(&latest).unwrap();
    std::fs::write(&latest, &payload).unwrap();
    let (ok, out) = rel.run(&rel.root, &path, &["version", "--latest"]);
    assert!(!ok && out.contains("is not a 5w SHA256SUMS"), "{out}");
    std::fs::write(&latest, good_latest).unwrap();
    std::fs::write(&asset, &good).unwrap();
    // From here on the release lists binaries for the other systems too.
    let other_system = match cfg!(target_os = "macos") {
        true => "unknown-linux-musl",
        false => "apple-darwin",
    };
    let others = format!(
        "{good_sums}{}",
        [std::env::consts::ARCH, "riscv64"]
            .map(|a| format!("{}  5w-{FAKE}-{a}-{other_system}\n", "0".repeat(64)))
            .concat()
    );
    std::fs::write(&sums, &others).unwrap();
    std::fs::write(&latest, &others).unwrap();
    let (ok, out) = rel.run(&rel.root, &path, &["version", "--latest"]);
    assert!(
        ok && out.contains(&format!("newest release {FAKE}")),
        "{out}"
    );

    // Signed, but the binary is not the one the sums name.
    sign(&release);
    std::fs::write(&asset, evil).unwrap();
    let (ok, out) = rel.run(&rel.root, &path, &["self-update", "--latest"]);
    assert!(!ok && out.contains("does not match SHA256SUMS"), "{out}");
    untouched(&out);

    // No binary for this system.
    std::fs::remove_file(&asset).unwrap();
    let (ok, out) = rel.run(&rel.root, &path, &["self-update", "--latest"]);
    let none = format!("has no {}; nothing installed", Releases::asset());
    assert!(
        !ok && out.contains(&none) && out.contains("by hand"),
        "{out}"
    );
    untouched(&out);
    std::fs::write(&asset, good).unwrap();

    // A pin given twice is the last, as the config reads it.
    let r = Repo::new("selfupdate-pin-twice");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        format!("requires = \"{FAKE}\"\n{cfg}"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "pin twice"]);
    let (ok, out) = rel.run(&r.main, &path, &["self-update"]);
    assert!(ok && out.contains("satisfies requires"), "{out}");
    untouched(&out);

    // By default, the version the project pins — even one this binary refuses.
    let r = Repo::new("selfupdate-pin");
    set_requires(&r, FAKE);
    let (ok, out) = rel.run(&r.main, &path, &["ready"]);
    assert!(!ok && out.contains(&format!("requires 5w {FAKE}")), "{out}");
    let (ok, out) = rel.run(&r.main, &path, &["self-update"]);
    assert!(
        ok && out.contains(&format!("5w {} → {FAKE}", env!("CARGO_PKG_VERSION"))),
        "{out}"
    );
    let o = Command::new(&rel.exe).arg("--version").output().unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        format!("5w {FAKE}")
    );
    assert_eq!(std::fs::read_dir(rel.root.join("bin")).unwrap().count(), 1);
}

#[test]
fn queue_commits_are_signed_when_the_repository_signs() {
    if Command::new("gpg").arg("--version").output().is_err() {
        eprintln!("skipped: no gpg");
        return;
    }
    let r = Repo::new("signed");
    let home = r.root.join("gnupg");
    std::fs::create_dir_all(&home).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    let gpg = |args: &[&str]| {
        Command::new("gpg")
            .env("GNUPGHOME", &home)
            .args(["--batch", "--pinentry-mode", "loopback", "--passphrase", ""])
            .args(args)
            .output()
            .unwrap()
    };
    gpg_worked(&gpg(&[
        "--quick-generate-key",
        "t <t@example.com>",
        "ed25519",
        "sign",
        "never",
    ]));
    let fpr = String::from_utf8_lossy(&gpg(&["--with-colons", "--list-secret-keys"]).stdout)
        .lines()
        .find_map(|l| {
            l.strip_prefix("fpr:")
                .map(|f| f.trim_matches(':').to_string())
        })
        .unwrap();
    r.git(&r.main, &["config", "commit.gpgsign", "true"]);
    r.git(&r.main, &["config", "user.signingkey", &fpr]);

    let mut c = Command::new(bin5w());
    c.args(["add", "signed row"]).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("GNUPGHOME", &home);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let mut v = Command::new("git");
    v.args(["log", "-1", "--format=%G? %GF"])
        .current_dir(&r.main);
    env(&mut v, &r.root);
    v.env("GNUPGHOME", &home);
    let shown = String::from_utf8_lossy(&v.output().unwrap().stdout)
        .trim()
        .to_string();
    assert!(shown.ends_with(&fpr) && !shown.starts_with('N'), "{shown}");
}

#[test]
fn worktree_paths_are_normalized() {
    let r = Repo::new("wt-paths");
    r.ok(&r.main, &["add", "test task"]);

    // Configure the worktree root to use a relative path to trigger the normalization issue
    let config_path = r.main.join(".5w.toml");
    let mut config = std::fs::read_to_string(&config_path).unwrap();
    config = config.replace(
        "[worktrees]",
        "[worktrees]\nroot = \"../wt-rel\"\ninstall = \"true\"",
    );
    r.commit_in(&r.main, ".5w.toml", &config);

    // Create a new worktree using the relative path configuration; --install prints its directory
    let output = r.ok_with_relative_wt(&r.main, &["wt", "new", "feature/test", "--install"]);
    assert!(output.contains("(in "), "{output}");

    // Verify the output path is normalized (no .. components)
    assert!(
        !output.contains(".."),
        "wt new output should not contain .. components, got:\n{}",
        output
    );

    // Also verify wt path returns normalized paths
    let path_output = r.ok_with_relative_wt(&r.main, &["wt", "path", "feature/test"]);
    assert!(
        !path_output.trim().contains(".."),
        "wt path output should not contain .. components, got: {}",
        path_output
    );

    // Refusals naming a directory under the root print it clean too
    std::fs::create_dir_all(r.root.join("wt-rel/feature-fresh")).unwrap();
    std::fs::create_dir_all(r.root.join("wt-rel/feature-taken")).unwrap();
    r.git(&r.main, &["branch", "feature/taken"]);
    for args in [
        &["wt", "new", "feature/fresh"][..],
        &["wt", "add", "feature/taken"][..],
    ] {
        let o = r.cli_with_relative_wt(&r.main, args);
        let out = String::from_utf8_lossy(&o.stderr).to_string();
        assert!(!o.status.success() && out.contains("exists"), "{out}");
        assert!(!out.contains(".."), "{args:?}: {out}");
    }
}

#[test]
fn relative_wt_root_env_is_read_from_the_primary_checkout() {
    let r = Repo::new("wt-env-rel");
    r.ok(&r.main, &["wt", "new", "a/first"]);
    let sub = r.wt("a/first").join("deep/er");
    std::fs::create_dir_all(&sub).unwrap();
    let run = |cwd: &Path, args: &[&str]| {
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(cwd);
        env(&mut c, &r.root);
        c.env("FIVEW_WT_ROOT", "../wt-rel");
        let o = c.output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        assert!(
            o.status.success(),
            "{args:?}: {out}{}",
            String::from_utf8_lossy(&o.stderr)
        );
        out
    };
    // From a subdirectory of another worktree: lands under <primary>/../wt-rel, where `wt path` says.
    run(&sub, &["wt", "new", "a/second", "--from", "main"]);
    let want = r.root.join("wt-rel/a-second");
    assert!(want.join("README").exists(), "not at {}", want.display());
    assert_eq!(
        run(&sub, &["wt", "path", "a/second"]).trim(),
        want.to_str().unwrap()
    );
    assert_eq!(
        run(&r.main, &["wt", "path", "a/second"]).trim(),
        want.to_str().unwrap()
    );
    // The refusal check looks at the same directory git would use.
    std::fs::create_dir_all(r.root.join("wt-rel/a-third")).unwrap();
    let mut c = Command::new(bin5w());
    c.args(["wt", "new", "a/third"]).current_dir(&sub);
    env(&mut c, &r.root);
    c.env("FIVEW_WT_ROOT", "../wt-rel");
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success() && err.contains("exists"), "{err}");
}

#[test]
fn empty_wt_root_env_is_treated_as_unset() {
    let r = Repo::new("wt-env-empty");
    for (val, branch) in [("", "a/empty"), ("  ", "a/blank")] {
        let mut c = Command::new(bin5w());
        c.args(["wt", "new", branch]).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("FIVEW_WT_ROOT", val);
        let o = c.output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        let slug = branch.replace('/', "-");
        // The default root beside the primary, never inside it.
        assert!(r.root.join("repo-wt").join(&slug).join("README").exists());
        assert!(!r.main.join(&slug).exists());
        assert!(!r.main.join(val).join(&slug).exists());
    }
}

#[test]
fn wt_rm_finds_force_anywhere_in_the_arguments() {
    let r = Repo::new("wt-rm-force");
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    std::fs::write(wt.join("scratch"), "dirty").unwrap();
    assert!(r.refuses(&r.main, &["wt", "rm", "a/x"]).contains("--force"));
    r.ok(&r.main, &["wt", "rm", "--force", "a/x"]);
    assert!(!wt.exists());
    assert!(
        r.fails(&r.main, &["wt", "rm", "--forse", "a/x"])
            .contains("unknown flag")
    );
}

#[test]
fn wt_prune_lists_then_removes_only_empty_clean_unnamed_branches() {
    let r = Repo::new("wt-prune");
    std::fs::write(r.main.join(".gitignore"), ".env\ntarget\n").unwrap();
    r.git(&r.main, &["add", ".gitignore"]);
    r.git(&r.main, &["commit", "-qm", "ignore"]);
    // Empty, clean, and no open task suggests the name: removable, worktree or not, stacked or not.
    r.ok(&r.main, &["wt", "new", "t/empty"]);
    r.ok(&r.main, &["wt", "new", "t/stacked", "--from", "t/empty"]);
    r.git(&r.main, &["branch", "t/bare"]);
    // Kept: a commit past its parent; a task naming it; uncommitted or ignored files.
    r.ok(&r.main, &["wt", "new", "t/work"]);
    r.commit_in(&r.wt("t/work"), "x", "x\n");
    r.ok(&r.main, &["add", "named", "branch:t/named"]);
    r.ok(&r.main, &["wt", "new", "t/named"]);
    r.ok(&r.main, &["wt", "new", "t/dirty"]);
    std::fs::write(r.wt("t/dirty").join("scratch"), "s\n").unwrap();
    r.ok(&r.main, &["wt", "new", "t/ignored"]);
    std::fs::write(r.wt("t/ignored").join(".env"), "SECRET=1\n").unwrap();
    r.ok(&r.main, &["wt", "new", "t/disposable"]);
    std::fs::create_dir_all(r.wt("t/disposable").join("target")).unwrap();
    std::fs::write(r.wt("t/disposable").join("target/o"), "o\n").unwrap();
    r.ok(&r.main, &["wt", "new", "t/perennial"]);
    r.git(
        &r.main,
        &[
            "config",
            "git-town-branch.t/perennial.branchtype",
            "perennial",
        ],
    );

    let empty_wt = r.wt("t/empty");
    let dry = r.ok(&r.main, &["wt", "prune"]);
    for b in ["t/empty", "t/stacked", "t/bare", "t/disposable"] {
        assert!(dry.contains(&format!("remove {b}")), "{b}: {dry}");
    }
    assert!(
        dry.contains("kept t/dirty") && dry.contains("kept t/ignored"),
        "{dry}"
    );
    assert!(dry.contains(".env"), "{dry}");
    for b in ["t/work", "t/named", "t/perennial", "main"] {
        assert!(!dry.contains(&format!(" {b}")), "{b}: {dry}");
    }
    assert!(dry.contains("--yes"), "{dry}");
    // A dry run touches nothing.
    assert!(empty_wt.exists());
    r.git(&r.main, &["rev-parse", "--verify", "t/bare"]);

    assert!(
        r.fails(&r.main, &["wt", "prune", "--yse"])
            .contains("unknown flag")
    );

    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(out.contains("removed"), "{out}");
    assert!(!empty_wt.exists());
    let branches = r.git(&r.main, &["branch", "--format=%(refname:short)"]);
    for b in ["t/empty", "t/stacked", "t/bare", "t/disposable"] {
        assert!(!branches.lines().any(|l| l == b), "{b}: {branches}");
        assert!(
            r.git(&r.main, &["config", "--get-regexp", "git-town-branch"])
                .lines()
                .all(|l| !l.starts_with(&format!("git-town-branch.{b}."))),
            "{b}"
        );
    }
    for b in [
        "main",
        "t/work",
        "t/named",
        "t/dirty",
        "t/ignored",
        "t/perennial",
    ] {
        assert!(branches.lines().any(|l| l == b), "{b}: {branches}");
    }
    assert!(r.wt("t/ignored").join(".env").exists());
    assert!(r.main.join(".gitignore").exists());
}

#[test]
fn wt_prune_keeps_the_suggested_branch_of_a_task_not_closed() {
    let r = Repo::new("wt-prune-open");
    r.ok(&r.main, &["add", "open work", "area:t"]);
    // Before the first commit and before submit: nothing names the branch yet.
    r.ok(&r.main, &["wt", "new", "t/task-1"]);
    let wt = r.wt("t/task-1");
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(!out.contains("t/task-1"), "{out}");
    assert!(wt.exists());
    r.git(&r.main, &["rev-parse", "--verify", "t/task-1"]);
}

#[test]
fn wt_prune_keeps_a_task_branch_after_the_area_changes() {
    let r = Repo::new("wt-prune-area");
    r.ok(&r.main, &["add", "open work", "area:a"]);
    r.ok(&r.main, &["wt", "new", "a/task-1"]);
    // The suggestion is now b/task-1; the worker's a/task-1 is still the task's.
    r.ok(&r.main, &["set", "1", "area", "b"]);
    r.ok(&r.main, &["wt", "new", "x/task-99"]);
    let stray = r.wt("x/task-99");
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(!out.contains("a/task-1"), "{out}");
    assert!(r.wt("a/task-1").exists());
    r.git(&r.main, &["rev-parse", "--verify", "a/task-1"]);
    // No task 99: its branch goes.
    assert!(!stray.exists(), "{out}");
    let branches = r.git(&r.main, &["branch", "--format=%(refname:short)"]);
    assert!(!branches.lines().any(|l| l == "x/task-99"), "{branches}");
}

#[test]
fn wt_prune_keeps_a_worktree_outside_the_worktree_root() {
    let r = Repo::new("wt-prune-outside");
    let manual = r.root.join("manual");
    r.git(
        &r.main,
        &[
            "worktree",
            "add",
            "-q",
            &manual.to_string_lossy(),
            "-b",
            "manual/keep",
        ],
    );
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(
        out.contains("kept manual/keep — worktree outside the worktree root (FIVEW_WT_ROOT)"),
        "{out}"
    );
    assert!(manual.exists());
    r.git(&r.main, &["rev-parse", "--verify", "manual/keep"]);
}

#[test]
fn wt_prune_keeps_a_branch_under_a_rebase_or_bisect() {
    let r = Repo::new("wt-prune-rebase");
    r.ok(&r.main, &["wt", "new", "t/rebasing"]);
    r.ok(&r.main, &["wt", "new", "t/bisecting"]);
    r.commit_in(&r.main, "later", "later\n");
    let wt = r.wt("t/rebasing");
    let mut c = Command::new("git");
    c.args(["rebase", "-i", "main"]).current_dir(&wt);
    env(&mut c, &r.root);
    c.env("GIT_SEQUENCE_EDITOR", "sed -i 1ibreak");
    assert!(c.output().unwrap().status.success());
    r.git(&r.wt("t/bisecting"), &["bisect", "start"]);
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    for b in ["t/rebasing", "t/bisecting"] {
        assert!(
            out.contains(&format!("kept {b} — a rebase or bisect")),
            "{out}"
        );
        r.git(&r.main, &["rev-parse", "--verify", b]);
    }
    assert!(wt.exists());
}

#[test]
fn doctor_names_a_trunk_copy_of_a_branch_and_discard_copy_takes_only_an_exact_one() {
    let r = Repo::new("copy");
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    std::fs::create_dir_all(wt.join("new/deep")).unwrap();
    std::fs::write(wt.join("new/deep/file"), "added\n").unwrap();
    std::fs::write(wt.join("README"), "hi\nthere\n").unwrap();
    r.git(&wt, &["add", "-A"]);
    r.git(&wt, &["commit", "-qm", "change"]);
    r.ok(&r.main, &["wt", "new", "b/y"]);
    r.commit_in(&r.wt("b/y"), "README", "other\n");

    // Clean trunk: nothing to name, nothing to discard.
    assert!(!r.ok(&r.main, &["doctor"]).contains("discard-copy"));
    assert!(
        r.fails(&r.main, &["wt", "discard-copy", "a/x"])
            .contains("no uncommitted changes")
    );

    // The same change copied into the trunk checkout, part of it staged.
    std::fs::create_dir_all(r.main.join("new/deep")).unwrap();
    std::fs::write(r.main.join("new/deep/file"), "added\n").unwrap();
    std::fs::write(r.main.join("README"), "hi\nthere\n").unwrap();
    r.git(&r.main, &["add", "README"]);
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(doc.contains("`5w wt discard-copy a/x`"), "{doc}");
    assert!(!doc.contains("b/y"), "{doc}");

    // Not exact — a byte differs, or something else is changed too: refused, untouched.
    std::fs::write(r.main.join("new/deep/file"), "added \n").unwrap();
    assert!(!r.ok(&r.main, &["doctor"]).contains("discard-copy"));
    assert!(
        r.fails(&r.main, &["wt", "discard-copy", "a/x"])
            .contains("not exactly a/x's diff")
    );
    assert_eq!(
        std::fs::read_to_string(r.main.join("new/deep/file")).unwrap(),
        "added \n"
    );
    std::fs::write(r.main.join("new/deep/file"), "added\n").unwrap();
    std::fs::write(r.main.join("mine"), "keep\n").unwrap();
    assert!(
        r.fails(&r.main, &["wt", "discard-copy", "a/x"])
            .contains("not exactly")
    );
    std::fs::remove_file(r.main.join("mine")).unwrap();
    assert!(
        r.fails(&r.main, &["wt", "discard-copy", "b/y"])
            .contains("not exactly")
    );

    // Partly staged: the staged text is in neither HEAD nor the branch.
    std::fs::write(r.main.join("README"), "staged\n").unwrap();
    r.git(&r.main, &["add", "README"]);
    std::fs::write(r.main.join("README"), "hi\nthere\n").unwrap();
    assert!(
        r.fails(&r.main, &["wt", "discard-copy", "a/x"])
            .contains("partly staged")
    );
    r.git(&r.main, &["add", "README"]);

    // A sandbox's empty placeholder is no change, and it stays.
    use std::os::unix::fs::PermissionsExt;
    let stub = r.main.join(".zshrc");
    std::fs::write(&stub, "").unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o444)).unwrap();
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(doc.contains("`5w wt discard-copy a/x`"), "{doc}");
    let out = r.ok(&r.main, &["wt", "discard-copy", "a/x"]);
    assert!(out.contains("discarded 2 file(s)"), "{out}");
    std::fs::remove_file(&stub).expect("the placeholder stays");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    assert!(!r.main.join("new").exists());
    assert_eq!(
        r.git(&r.main, &["diff", "main...a/x", "--name-only"]),
        "README\nnew/deep/file"
    );
    assert!(!r.ok(&r.main, &["doctor"]).contains("discard-copy"));
}

#[test]
fn doctor_survives_what_the_copy_check_cannot_hash() {
    use std::os::unix::ffi::OsStrExt;
    let r = Repo::new("copy-unhashable");
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "README", "changed\n");
    std::fs::write(r.main.join("README"), "changed\n").unwrap();
    // An untracked nested repository, and a file whose name is not UTF-8.
    let nested = r.main.join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    r.git(&nested, &["init", "-q"]);
    assert!(r.ok(&r.main, &["doctor"]).contains("ok"));
    std::fs::write(
        r.main.join(std::ffi::OsStr::from_bytes(b"bad-\xff-name")),
        "x\n",
    )
    .unwrap();
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(doc.contains("ok"), "{doc}");
    assert!(!doc.contains("discard-copy"), "{doc}");
    assert!(r.ok(&r.main, &["audit"]).contains("doctor"));
    let out = r.fails(&r.main, &["wt", "discard-copy", "a/x"]);
    assert!(out.contains("nothing discarded"), "{out}");
    assert_eq!(
        std::fs::read_to_string(r.main.join("README")).unwrap(),
        "changed\n"
    );
    assert!(nested.join(".git").exists());
}

#[test]
fn discard_copy_refuses_a_file_that_becomes_a_directory_or_back() {
    let r = Repo::new("copy-filedir");
    std::fs::write(r.main.join(".gitignore"), "*.log\n").unwrap();
    std::fs::write(r.main.join("gone"), "file\n").unwrap();
    std::fs::create_dir_all(r.main.join("d")).unwrap();
    std::fs::write(r.main.join("d/x"), "x\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "base"]);

    // gone: a file on the trunk, a directory on the branch.
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    std::fs::remove_file(wt.join("gone")).unwrap();
    std::fs::create_dir_all(wt.join("gone")).unwrap();
    std::fs::write(wt.join("gone/q"), "q\n").unwrap();
    r.git(&wt, &["add", "-A"]);
    r.git(&wt, &["commit", "-qm", "file to dir"]);
    std::fs::remove_file(r.main.join("gone")).unwrap();
    std::fs::create_dir_all(r.main.join("gone")).unwrap();
    std::fs::write(r.main.join("gone/q"), "q\n").unwrap();
    std::fs::write(r.main.join("gone/p.log"), "mine\n").unwrap();
    assert!(!r.ok(&r.main, &["doctor"]).contains("discard-copy"));
    let out = r.fails(&r.main, &["wt", "discard-copy", "a/x"]);
    assert!(out.contains("nothing discarded"), "{out}");
    assert_eq!(
        std::fs::read_to_string(r.main.join("gone/p.log")).unwrap(),
        "mine\n"
    );
    assert!(r.main.join("gone/q").exists());
    std::fs::remove_dir_all(r.main.join("gone")).unwrap();
    r.git(&r.main, &["checkout", "--", "gone"]);

    // d: a directory on the trunk, a symlink on the branch.
    r.ok(&r.main, &["wt", "new", "b/y"]);
    let wt = r.wt("b/y");
    std::fs::remove_dir_all(wt.join("d")).unwrap();
    std::os::unix::fs::symlink("README", wt.join("d")).unwrap();
    r.git(&wt, &["add", "-A"]);
    r.git(&wt, &["commit", "-qm", "dir to link"]);
    std::fs::remove_dir_all(r.main.join("d")).unwrap();
    std::os::unix::fs::symlink("README", r.main.join("d")).unwrap();
    assert!(!r.ok(&r.main, &["doctor"]).contains("discard-copy"));
    let out = r.fails(&r.main, &["wt", "discard-copy", "b/y"]);
    assert!(out.contains("nothing discarded"), "{out}");
    let status = r.git(&r.main, &["status", "--porcelain"]);
    assert!(
        status.contains(" D d/x") && status.contains("?? d"),
        "{status}"
    );
}

#[test]
fn discard_copy_refuses_an_ignored_directory_where_the_branch_deletes_a_file() {
    let r = Repo::new("copy-ignored-dir");
    std::fs::write(r.main.join(".gitignore"), "*.log\n").unwrap();
    std::fs::write(r.main.join("gone"), "file\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "base"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.git(&wt, &["rm", "-q", "gone"]);
    r.git(&wt, &["commit", "-qm", "drop gone"]);
    // The trunk lost `gone` too, and has only an ignored file where it was.
    std::fs::remove_file(r.main.join("gone")).unwrap();
    std::fs::create_dir_all(r.main.join("gone")).unwrap();
    std::fs::write(r.main.join("gone/p.log"), "mine\n").unwrap();
    assert!(!r.ok(&r.main, &["doctor"]).contains("discard-copy"));
    let out = r.fails(&r.main, &["wt", "discard-copy", "a/x"]);
    assert!(out.contains("nothing discarded"), "{out}");
    assert_eq!(
        std::fs::read_to_string(r.main.join("gone/p.log")).unwrap(),
        "mine\n"
    );
}

#[test]
fn discard_copy_hashes_a_name_starting_with_a_quote_as_itself() {
    untracked_name_is_not_its_twin("copy-quote", "\"x\"", "x");
}

#[test]
fn discard_copy_hashes_a_name_ending_in_cr_as_itself() {
    untracked_name_is_not_its_twin("copy-cr", "y\r", "y");
}

#[test]
fn doctor_names_a_cited_doc_over_the_size_limit_and_only_that() {
    let r = Repo::new("heavy-doc");
    r.ok(&r.main, &["add", "work", "area:ara"]);
    std::fs::create_dir_all(r.main.join("ara")).unwrap();
    std::fs::write(r.main.join("PLAN.md"), "x".repeat(4000)).unwrap();
    std::fs::write(r.main.join("ara/README.md"), "x".repeat(4000)).unwrap();
    std::fs::write(r.main.join("ara/DESIGN.md"), "small\n").unwrap();
    std::fs::write(r.main.join("OTHER.md"), "x".repeat(4000)).unwrap();
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        format!("{cfg}\n[delegate]\ncontext = [\"PLAN.md\", \"GONE.md\"]\ndoc_max_kb = 2\n"),
    )
    .unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains("PLAN.md is 3 KB"), "{out}");
    assert!(out.contains("ara/README.md is 3 KB"), "{out}");
    assert!(!out.contains("DESIGN.md"), "{out}");
    assert!(
        !out.contains("OTHER.md") && !out.contains("GONE.md is"),
        "{out}"
    );

    // Under the limit, and with the note off, doctor says nothing of them.
    for v in ["doc_max_kb = 3", "doc_max_kb = 0"] {
        let t = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
        let t = t
            .lines()
            .map(|l| if l.starts_with("doc_max_kb") { v } else { l })
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(r.main.join(".5w.toml"), t + "\n").unwrap();
        r.git(&r.main, &["commit", "-qam", "limit"]);
        assert!(!r.ok(&r.main, &["doctor"]).contains("KB"), "{v}");
    }
}

#[test]
fn doctor_measures_the_file_a_directory_entry_resolves_to() {
    let r = Repo::new("heavy-doc-dir");
    r.ok(&r.main, &["add", "work", "area:ara"]);
    for d in ["plan", "ara/findings"] {
        std::fs::create_dir_all(r.main.join(d)).unwrap();
    }
    std::fs::write(r.main.join("plan/ara.md"), "x".repeat(4000)).unwrap();
    std::fs::write(r.main.join("plan/other.md"), "x".repeat(4000)).unwrap();
    std::fs::write(r.main.join("plan/README.md"), "small\n").unwrap();
    std::fs::write(r.main.join("ara/findings/index.md"), "x".repeat(4000)).unwrap();
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace(
            "context = []\narea_docs = [\"README.md\", \"DESIGN.md\"]",
            "context = [\"plan/\"]\narea_docs = [\"findings/\"]\ndoc_max_kb = 2",
        ),
    )
    .unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    let out = r.ok(&r.main, &["doctor"]);
    let notes: Vec<&str> = out.lines().filter(|l| l.contains(" KB")).collect();
    assert_eq!(notes.len(), 2, "{out}");
    assert!(out.contains("plan/ara.md is 3 KB"), "{out}");
    assert!(out.contains("ara/findings/index.md is 3 KB"), "{out}");
    assert!(
        !out.contains("plan/other.md") && !out.contains("plan/ is"),
        "{out}"
    );
    // The fix names the directory form.
    assert!(
        out.contains("an entry ending / cites <dir>/<area>.md"),
        "{out}"
    );
}

/// Doctor notes, never problems, what open tasks' section citations resolve to
/// (#152): a section no heading has, a cited id two headings share, a doc cited
/// by section with no id-shaped heading at all. A doc nothing cites is not read.
#[test]
fn doctor_notes_a_citation_that_resolves_to_nothing() {
    let r = Repo::new("cite-doctor");
    r.commit_in(
        &r.main,
        "PLAN.md",
        "## 17. Faces\n## 17 Again\n## 18. Gears\n",
    );
    r.commit_in(&r.main, "PROSE.md", "# Intro\n## Usage\n");
    r.commit_in(&r.main, "UNCITED.md", "## 1 One\n## 1 Two\n# Prose\n");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(!out.contains(".md"), "{out}");

    r.ok(
        &r.main,
        &["add", "one", "--body", "PLAN.md §17 §895, PROSE.md §2 §3"],
    );
    r.ok(&r.main, &["add", "two", "--body", "PROSE.md §4"]);
    r.ok(&r.main, &["add", "closed", "--body", "PLAN.md §999"]);
    r.ok(&r.main, &["done", "3", "--self"]);
    let out = r.ok(&r.main, &["doctor"]);
    let notes: Vec<&str> = out
        .lines()
        .filter(|l| l.contains(".md") && !l.contains("TASKS.md"))
        .collect();
    assert_eq!(
        notes,
        [
            "  note: #1 cites PLAN.md §17, which 2 headings share (lines 1, 2) — the brief takes the first",
            "  note: #1 cites PLAN.md §895, which no heading has",
            "  note: PROSE.md is cited by section but no heading opens with an id (`## 17. Title`) — every such citation resolves to nothing",
        ],
        "{out}"
    );
    assert!(out.contains("ok —"), "{out}");
}

/// Subsections numbered afresh under each parent repeat their ids by design:
/// only a citation of a shared id is noted, in one bounded line.
#[test]
fn doctor_notes_a_shared_id_only_where_a_task_cites_it() {
    let r = Repo::new("cite-local");
    let mut doc = String::new();
    for p in ["Login", "Crash", "Faces", "Gears", "Menus"] {
        doc += &format!("## {p}\n### 1. One\nx\n### 2. Two\ny\n");
    }
    r.commit_in(&r.main, "FINDINGS.md", &doc);
    r.ok(&r.main, &["add", "one", "--body", "FINDINGS.md"]);
    let out = r.ok(&r.main, &["doctor"]);
    assert!(!out.contains("FINDINGS.md"), "{out}");

    r.ok(&r.main, &["add", "two", "--body", "FINDINGS.md §2"]);
    let out = r.ok(&r.main, &["doctor"]);
    let notes: Vec<&str> = out.lines().filter(|l| l.contains("FINDINGS.md")).collect();
    assert_eq!(
        notes,
        [
            "  note: #2 cites FINDINGS.md §2, which 5 headings share (lines 4, 9, 14, …) — the brief takes the first"
        ],
        "{out}"
    );
}

#[test]
fn wt_prune_removes_a_worktree_holding_clean_submodules_and_keeps_one_that_would_lose_work() {
    let r = Repo::new("wt-prune-sub");
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    let add = ["-c", "protocol.file.allow=always", "submodule"];
    let mut a = add.to_vec();
    a.extend(["add", "-q", up.to_str().unwrap(), "sub"]);
    r.git(&r.main, &a);
    r.git(&r.main, &["commit", "-qm", "add submodule"]);
    for b in ["t/clean", "t/unpushed"] {
        r.ok(&r.main, &["wt", "new", b]);
        let mut u = add.to_vec();
        u.extend(["update", "-q", "--init", "sub"]);
        r.git(&r.wt(b), &u);
    }
    // A commit on a branch of the submodule that no remote has, with its HEAD back
    // where the gitlink records: the superproject stays clean, the submodule loses work.
    let sub = r.wt("t/unpushed").join("sub");
    r.git(&sub, &["checkout", "-q", "-b", "local"]);
    r.commit_in(&sub, "f", "2\n");
    r.git(&sub, &["checkout", "-q", "--detach", "HEAD~1"]);

    let clean = r.wt("t/clean");
    let dry = r.ok(&r.main, &["wt", "prune"]);
    assert!(dry.contains("remove t/clean"), "{dry}");
    assert!(
        dry.contains("kept t/unpushed") && dry.contains("submodule sub"),
        "{dry}"
    );
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(out.contains("removed t/clean"), "{out}");
    assert!(!clean.exists());
    assert!(r.wt("t/unpushed").join("sub/f").exists());
}

/// A bare server with no pin: the install probes the config before writing the hook, so
/// a config that cannot be written leaves nothing; once it can, the hook is executable
/// and the trunk pinned. A hook of ours that lost its execute bit is made executable
/// again, current or not, even when the pin is then refused.
#[test]
fn a_server_hook_install_never_leaves_a_hook_git_would_ignore() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("hook-mode");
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
    let hook = server.join("hooks/pre-receive");
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

    std::fs::create_dir(server.join("config.lock")).unwrap();
    let err = r.refuses(&server, &["hook", "install", "pre-receive"]);
    assert!(
        err.contains("config") && err.contains("5w hook install pre-receive"),
        "{err}"
    );
    assert!(!hook.exists(), "{err}");

    std::fs::remove_dir(server.join("config.lock")).unwrap();
    let out = r.ok(&server, &["hook", "install", "pre-receive"]);
    assert!(out.contains("hook: installed"), "{out}");
    assert_eq!(mode(&hook), 0o755);
    assert_eq!(r.git(&server, &["config", "5w.trunk"]), "main");

    // Installed with the right text but not executable (an earlier failed run, a copy):
    // the install says so and repairs it.
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o644)).unwrap();
    let out = r.ok(&server, &["hook", "install", "pre-receive"]);
    assert!(
        out.contains("already installed") && out.contains("not executable"),
        "{out}"
    );
    assert_eq!(mode(&hook), 0o755);
    let out = r.ok(&server, &["hook", "install", "pre-receive"]);
    assert!(!out.contains("not executable"), "{out}");
    // Git asks for the user running it: a bit for others does not count. What
    // read the mode gives stays what it was.
    for (was, now) in [
        (0o654, 0o755),
        (0o600, 0o700),
        (0o444, 0o555),
        (0o700, 0o700),
    ] {
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(was)).unwrap();
        r.ok(&server, &["hook", "install", "pre-receive"]);
        assert_eq!(mode(&hook), now, "{was:o}");
    }
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    // Unpinned again and the config unwritable: the repair still happens, for a hook
    // from another version too.
    let current = std::fs::read_to_string(&hook).unwrap();
    r.git(&server, &["config", "--unset", "5w.trunk"]);
    std::fs::create_dir(server.join("config.lock")).unwrap();
    for text in [current.clone(), format!("{current}# older\n")] {
        std::fs::write(&hook, &text).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o644)).unwrap();
        let err = r.fails(&server, &["hook", "install", "pre-receive"]);
        assert!(err.contains("run `5w hook install pre-receive`"), "{err}");
        assert_eq!(mode(&hook), 0o755);
        assert_eq!(std::fs::read_to_string(&hook).unwrap(), text);
    }
    std::fs::remove_dir(server.join("config.lock")).unwrap();

    // A config file git will not rewrite, which no probe foresees: no hook.
    std::fs::remove_file(&hook).unwrap();
    let ro = ReadOnly::new(server.join("config"));
    let o = r.cli(&server, &["hook", "install", "pre-receive"]);
    if !o.status.success() {
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(err.contains("run `5w hook install pre-receive`"), "{err}");
        assert!(!hook.exists(), "{err}");
    }
    drop(ro);
}
