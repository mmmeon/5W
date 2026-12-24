//! Regressions from the adversarial review.

use crate::common::*;

#[test]
fn a_trunk_checked_out_in_a_linked_worktree_is_kept_in_step() {
    let r = Repo::new("linkedtrunk");
    r.git(&r.main, &["checkout", "-qb", "side"]);
    let mainwt = r.root.join("mainwt");
    r.git(
        &r.main,
        &["worktree", "add", "-q", mainwt.to_str().unwrap(), "main"],
    );
    r.ok(&r.main, &["add", "x"]);
    assert_eq!(r.git(&mainwt, &["status", "--porcelain"]), "");
    std::fs::write(mainwt.join("other"), "o\n").unwrap();
    r.git(&mainwt, &["add", "other"]);
    r.git(&mainwt, &["commit", "-qm", "work"]);
    assert!(r.git(&mainwt, &["show", "HEAD:TASKS.md"]).contains("#1 x"));
}

#[test]
fn a_closed_task_cannot_be_repointed_at_another_branch() {
    let r = Repo::new("repoint");
    r.ok(&r.main, &["add", "old chore"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    assert!(
        r.fails(&r.main, &["set", "1", "branch", "evil"])
            .contains("closed")
    );
}

#[test]
fn field_values_cannot_inject_lines() {
    let r = Repo::new("inject");
    r.ok(&r.main, &["add", "a"]);
    r.fails(
        &r.main,
        &[
            "set",
            "1",
            "branch",
            "x\n- [x] #7 forged via:review branch:evil",
        ],
    );
    r.fails(&r.main, &["set", "1", "branch", "a b"]);
    r.fails(&r.main, &["add", "b", "branch:x\n- [x] #9 forged"]);
    r.fails(&r.main, &["add", "c\r- [x] #9 forged"]);
    assert!(!r.tasks().contains("forged"));
}

#[test]
fn a_whitespace_change_after_review_blocks_ship() {
    let r = Repo::new("ws");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "a.py", "if ok:\n    run()\nsafe()\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.commit_in(&wt, "a.py", "if ok:\n    run()\n    safe()\n");
    let out = r.fails(&r.main, &["ship", "f/a", "--sync"]);
    assert!(out.contains("is not the change #1 accepted"), "{out}");
    // Refused before the rebase, so the branch was never rewritten.
    assert!(!out.contains("rebasing"), "{out}");
}

#[test]
fn a_change_to_bytes_that_are_not_utf8_after_review_blocks_ship() {
    let r = Repo::new("notutf8");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    let commit = |bytes: &[u8]| {
        std::fs::write(wt.join("f"), bytes).unwrap();
        r.git(&wt, &["commit", "-qam", "f", "--allow-empty"]);
    };
    std::fs::write(wt.join("f"), b"").unwrap();
    r.git(&wt, &["add", "f"]);
    commit(b"limit = \xfe\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // Text to git (no NUL), and read lossily both would be U+FFFD.
    commit(b"limit = \xff\n");
    let out = r.fails(&r.main, &["ship", "f/a", "--sync"]);
    assert!(out.contains("is not the change #1 accepted"), "{out}");
}

#[test]
fn a_textconv_driver_does_not_hide_a_change_after_review() {
    a_change_after_review_hidden_by_diff_config_blocks_ship(
        |r| {
            attributes(r, "f diff=hide\n");
            r.git(
                &r.main,
                &["config", "diff.hide.textconv", "sh -c \"echo same\""],
            );
        },
        |r, wt| r.commit_in(wt, "f", "evil\n"),
    );
}

#[test]
fn a_no_diff_attribute_does_not_hide_a_change_after_review() {
    a_change_after_review_hidden_by_diff_config_blocks_ship(
        |r| attributes(r, "f -diff\n"),
        |r, wt| r.commit_in(wt, "f", "evil\n"),
    );
}

#[test]
fn ignored_submodules_do_not_hide_a_gitlink_added_after_review() {
    a_change_after_review_hidden_by_diff_config_blocks_ship(
        |r| {
            r.git(&r.main, &["config", "diff.ignoreSubmodules", "all"]);
        },
        |r, wt| {
            let sha = r.git(wt, &["rev-parse", "HEAD"]);
            r.git(
                wt,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    &format!("160000,{sha},sub"),
                ],
            );
            r.git(wt, &["commit", "-qm", "gitlink"]);
        },
    );
}

#[test]
fn a_branch_that_removes_a_submodule_ships() {
    a_branch_that_replaces_a_submodule_ships(false);
}

#[test]
fn a_branch_that_turns_a_submodule_into_a_file_ships() {
    a_branch_that_replaces_a_submodule_ships(true);
}

#[test]
fn a_replaced_blob_does_not_disguise_a_change_after_review() {
    a_replace_ref_does_not_disguise_a_change_after_review(false);
}

#[test]
fn a_replaced_commit_does_not_disguise_a_change_after_review() {
    a_replace_ref_does_not_disguise_a_change_after_review(true);
}

#[test]
fn zero_diff_context_still_refuses_a_rebase_that_changed_nearby_lines() {
    let r = Repo::new("context0");
    r.git(&r.main, &["config", "diff.context", "0"]);
    r.commit_in(&r.main, "g", "1\n2\n3\n4\n5\n6\n7\n");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "g", "1\n2\n3\n4\n55\n6\n7\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // The trunk changes a line the reviewed hunk showed as context. (Digits
    // only, so no hunk header names a function and tells the two apart.)
    r.commit_in(&r.main, "g", "1\n2\n33\n4\n5\n6\n7\n");
    let out = r.fails(&r.main, &["ship", "f/a", "--sync"]);
    assert!(out.contains("is not the change #1 accepted"), "{out}");
}

#[test]
fn a_reviewed_hunk_moved_to_an_identical_copy_blocks_ship_and_ci() {
    let r = Repo::new("twins");
    r.commit_in(&r.main, "g", TWIN_BLOCKS);
    r.ok(&r.main, &["add", "feature", "branch:f/a"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "g", &twin_blocks_with(0, "check()"));
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // The same hunk, byte for byte, in the copy nobody reviewed.
    r.commit_in(&wt, "g", &twin_blocks_with(1, "check()"));
    let o = r.cli(&r.main, &["ci", "--head", "f/a", "--branch", "f/a"]);
    let text = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && text.contains("not the change accepted"),
        "{text}"
    );
    let out = r.fails(&r.main, &["ship", "f/a", "--sync"]);
    assert!(out.contains("is not the change #1 accepted"), "{out}");
    assert_eq!(r.git(&r.main, &["show", "main:g"]), TWIN_BLOCKS.trim_end());
}

#[test]
fn a_rebase_that_moves_a_hunk_in_an_identical_copy_down_still_ships() {
    let r = Repo::new("twins-rebase");
    r.commit_in(&r.main, "g", TWIN_BLOCKS);
    r.ok(&r.main, &["add", "feature", "branch:f/a"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "g", &twin_blocks_with(1, "check()"));
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // An unrelated trunk commit, and one that shifts every line of g down.
    r.commit_in(&r.main, "other", "o\n");
    r.commit_in(&r.main, "g", &format!("0\n0\n{TWIN_BLOCKS}"));
    r.git(&wt, &["rebase", "-q", "main"]);
    let o = r.cli(&r.main, &["ci", "--head", "f/a", "--branch", "f/a"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = r.ok(&r.main, &["ship", "f/a", "--sync"]);
    assert!(out.contains("same change"), "{out}");
    assert_eq!(
        r.git(&r.main, &["show", "main:g"]),
        format!("0\n0\n{}", twin_blocks_with(1, "check()")).trim_end()
    );
}

#[test]
fn a_failing_fast_forward_changes_nothing() {
    let r = Repo::new("ffail");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "f1", "1\n");
    r.commit_in(&wt, "f2", "2\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // An untracked file in the trunk checkout the merge would overwrite.
    std::fs::write(r.main.join("f2"), "u\n").unwrap();
    r.fails(&r.main, &["ship", "f/a", "--sync", "--squash"]);
    assert!(wt.exists());
    assert_eq!(
        r.git(&r.main, &["rev-list", "--count", "main..f/a"]),
        "2",
        "branch not squashed"
    );
}

#[test]
fn ignored_files_in_the_worktree_stop_ship_until_discarded() {
    let r = Repo::new("ignored");
    std::fs::write(r.main.join(".gitignore"), ".env\nnode_modules\n").unwrap();
    r.git(&r.main, &["add", ".gitignore"]);
    r.git(&r.main, &["commit", "-qm", "ignore"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "x", "x\n");
    std::fs::create_dir_all(wt.join("node_modules/pkg")).unwrap();
    std::fs::write(wt.join("node_modules/pkg/i.js"), "\n").unwrap();
    std::fs::write(wt.join(".env"), "SECRET=1\n").unwrap();
    let out = r.fails(&r.main, &["ship", "f/a"]);
    assert!(
        out.contains(".env") && !out.contains("node_modules"),
        "{out}"
    );
    r.ok(&r.main, &["ship", "f/a", "--discard-ignored"]);
}

/// What a sandbox leaves at the names it protects: an empty file nobody may write.
fn placeholder(at: std::path::PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(&at, "").unwrap();
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o444)).unwrap();
}

/// A branch `f/a` with a commit, where git ignores `.claude/` and `.mcp.json`.
fn ignoring_claude(name: &str) -> (Repo, std::path::PathBuf) {
    let r = Repo::new(name);
    r.commit_in(&r.main, ".gitignore", ".claude/\n.mcp.json\n");
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "x", "x\n");
    (r, wt)
}

/// #260: ignored or untracked, a sandbox's placeholders are nothing to lose. Those in
/// the main checkout stay: a running sandbox may be using them.
#[test]
fn sandbox_placeholders_stop_no_submit_ship_or_removal_and_are_counted() {
    let (r, wt) = ignoring_claude("placeholders");
    r.ok(&r.main, &["add", "one"]);
    let fill = |wt: &std::path::Path| {
        for f in [".claude/agents", ".claude/skills", ".mcp.json", ".bashrc"] {
            placeholder(wt.join(f));
        }
        std::fs::create_dir(wt.join(".claude/empty")).unwrap();
    };
    fill(&wt);
    placeholder(r.main.join(".zshrc"));
    let out = r.ok(&r.main, &["submit", "1", "f/a"]);
    assert!(out.contains("4 sandbox placeholders in "), "{out}");
    let json = r.ok(&r.main, &["status", "--json"]);
    assert!(json.contains("\"dirty\":[]"), "{json}");
    r.ok(&r.main, &["accept", "1"]);
    let out = r.ok(&r.main, &["ship", "f/a"]);
    assert!(
        out.contains("4 sandbox placeholders went with it") && !wt.exists(),
        "{out}"
    );
    assert!(r.main.join(".zshrc").exists());

    r.ok(&r.main, &["wt", "new", "f/b"]);
    fill(&r.wt("f/b"));
    let out = r.ok(&r.main, &["wt", "rm", "f/b"]);
    assert!(out.contains("4 sandbox placeholders went with it"), "{out}");
    r.ok(&r.main, &["wt", "new", "f/c"]);
    let wt = r.wt("f/c");
    placeholder(wt.join("sub/.vscode"));
    let out = r.ok(&r.main, &["wt", "prune", "--yes"]);
    assert!(out.contains("1 sandbox placeholder went with"), "{out}");
    assert!(!wt.exists());
}

/// `commit --all` leaves placeholders out and one named is committed; a rebase git will
/// not begin over one is not called a conflict.
#[test]
fn sandbox_placeholders_stay_out_of_commit_all_and_a_rebase_they_block_says_so() {
    let (r, wt) = ignoring_claude("placeholdercommit");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    placeholder(wt.join(".bashrc"));
    placeholder(wt.join("a b/.zshrc"));
    // Its directory named is not the file named.
    for what in [&["--all"][..], &["--", "."]] {
        let args = [&["commit", "-m", "none"], what].concat();
        let err = r.refuses(&wt, &args);
        assert!(
            err.contains("nothing to commit") && err.contains("(2 sandbox placeholders left out"),
            "{what:?}: {err}"
        );
    }
    std::fs::write(wt.join("y"), "y\n").unwrap();
    let out = r.ok(&wt, &["commit", "-m", "more", "--all"]);
    assert!(out.contains("2 sandbox placeholders left out"), "{out}");
    assert_eq!(
        r.git(&wt, &["show", "--format=", "--name-only", "HEAD"]),
        "y"
    );

    r.commit_in(&r.main, ".bashrc", "real\n");
    let tip = r.git(&wt, &["rev-parse", "HEAD"]);
    let err = r.refuses(&r.main, &["ship", "f/a", "--sync"]);
    assert!(
        err.contains("was refused in ") && err.contains(".bashrc") && !err.contains("conflicts"),
        "{err}"
    );
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD"]), tip);
    assert_eq!(r.git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "f/a");

    r.ok(&wt, &["commit", "-m", "named", "--", "a b/.zshrc"]);
    let out = r.ok(&r.main, &["wt", "rm", "f/a"]);
    assert!(out.contains("1 sandbox placeholder went with it"), "{out}");
}

/// The branch once held a file of the name: the rebase starts, and stops at its commit.
#[test]
fn a_rebase_stopped_midway_by_a_sandbox_placeholder_is_no_conflict() {
    let (r, wt) = ignoring_claude("placeholdermidway");
    r.commit_in(&wt, ".zshrc", "z\n");
    r.git(&wt, &["rm", "-q", ".zshrc"]);
    r.git(&wt, &["commit", "-qm", "drop it"]);
    placeholder(wt.join(".zshrc"));
    r.commit_in(&r.main, "other", "o\n");
    let tip = r.git(&wt, &["rev-parse", "HEAD"]);
    let err = r.refuses(&r.main, &["ship", "f/a", "--sync"]);
    assert!(
        err.contains("was refused in ") && err.contains(".zshrc") && !err.contains("conflicts"),
        "{err}"
    );
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD"]), tip);
    assert_eq!(r.git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "f/a");
    assert!(wt.join(".zshrc").exists());
}

/// Each of the three conditions counts.
#[test]
fn what_is_not_quite_a_sandbox_placeholder_still_refuses() {
    use std::os::unix::fs::PermissionsExt;
    let put = |at: std::path::PathBuf, text: &str, mode| {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, text).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let (r, wt) = ignoring_claude("noplaceholder");
    placeholder(wt.join(".claude/agents"));
    // Gitignored: ship names it.
    for (file, text, mode) in [
        (".mcp.json", "{}", 0o444),
        (".mcp.json", "", 0o644),
        (".claude/notes.md", "", 0o444),
        (".claude/settings.json", "{}", 0o444),
        (".claude/agents.d/a.md", "x", 0o444),
    ] {
        put(wt.join(file), text, mode);
        let err = r.refuses(&r.main, &["ship", "f/a"]);
        assert!(
            err.contains("would delete ignored files: "),
            "{file}: {err}"
        );
        std::fs::remove_file(wt.join(file)).unwrap();
    }
    // Untracked: nothing goes, and it is still there.
    for (file, text, mode) in [
        (".bashrc", "x", 0o444),
        (".bashrc", "", 0o644),
        ("bashrc", "", 0o444),
    ] {
        put(wt.join(file), text, mode);
        for args in [&["ship", "f/a"][..], &["wt", "rm", "f/a"]] {
            let err = r.refuses(&r.main, args);
            assert!(err.contains("uncommitted"), "{file} {args:?}: {err}");
        }
        assert!(wt.join(file).exists());
        std::fs::remove_file(wt.join(file)).unwrap();
    }
    // A link at such a name is no plain file.
    std::os::unix::fs::symlink(wt.join(".claude/agents"), wt.join(".bashrc")).unwrap();
    r.refuses(&r.main, &["wt", "rm", "f/a"]);
    std::fs::remove_file(wt.join(".bashrc")).unwrap();
    // Added to the index, it is work: the branch would lack it.
    placeholder(wt.join(".zshrc"));
    r.git(&wt, &["add", ".zshrc"]);
    r.refuses(&r.main, &["wt", "rm", "f/a"]);
}

/// #211: a bare name is a directory at any depth, an entry with a slash a path
/// from the root, and neither reaches a file so named or a longer sibling.
#[test]
fn disposable_directories_match_nested_and_by_path_but_only_whole() {
    let r = Repo::new("disposable");
    std::fs::write(r.main.join(".gitignore"), "node_modules/\nout*\ngen*/\n").unwrap();
    let toml = r.main.join(".5w.toml");
    let cfg = std::fs::read_to_string(&toml).unwrap();
    let default = "# disposable = [\"node_modules\", \"target\", \".next\"]\n";
    assert!(cfg.contains(default), "{cfg}");
    let cfg = cfg.replace(
        default,
        "disposable = [\"node_modules\", \"out\", \"app/gen/\"]\n",
    );
    std::fs::write(&toml, cfg).unwrap();
    r.git(&r.main, &["add", ".gitignore", ".5w.toml"]);
    r.git(&r.main, &["commit", "-qm", "ignore"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "x", "x\n");
    let put = |f: &str| {
        let f = wt.join(f);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, "\n").unwrap();
    };
    let disposable = [
        "node_modules/p/i.js",
        "app/node_modules/p/i.js",
        "app/web/out/a/b",
        "app/gen/a/b",
    ];
    let kept = [
        "lib/out",
        "app/out2/f",
        "app/gen2/f",
        "gen/f",
        "lib/app/gen/f",
    ];
    for f in disposable.iter().chain(&kept) {
        put(f);
    }
    let err = r.refuses(&r.main, &["ship", "f/a"]);
    let listed = err
        .split("ignored files: ")
        .nth(1)
        .and_then(|s| s.split(" — ").next())
        .unwrap_or_else(|| panic!("no list in: {err}"));
    let mut listed: Vec<&str> = listed.split(", ").collect();
    listed.sort();
    let mut want = kept.to_vec();
    want.sort();
    assert_eq!(listed, want, "{err}");
    for f in kept {
        std::fs::remove_file(wt.join(f)).unwrap();
    }
    r.ok(&r.main, &["ship", "f/a"]);
    assert!(!wt.exists());
}

#[test]
fn a_crlf_queue_still_gates_its_branches() {
    let r = Repo::new("crlf");
    r.ok(&r.main, &["add", "feature", "branch:f/a"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "x", "x\n");
    let crlf = r.tasks().replace('\n', "\r\n");
    std::fs::write(r.main.join("TASKS.md"), crlf).unwrap();
    r.git(&r.main, &["commit", "-qam", "crlf"]);
    assert!(
        r.fails(&r.main, &["ship", "f/a", "--sync"])
            .contains("never submitted")
    );
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    let t = r.tasks();
    assert!(
        t.contains("branch:f/a")
            && t.contains("submitted:")
            && t.contains("\r\n")
            && !t.contains("\r "),
        "{t:?}"
    );
    assert!(
        !t.replace("\r\n", "").contains('\n'),
        "line endings stay CRLF"
    );
}

#[test]
fn state_checks_read_the_committed_queue() {
    let r = Repo::new("handedit");
    r.ok(&r.main, &["add", "x"]);
    // A hand edit claims it was submitted; neither the trunk's row nor the
    // task's review ref says so.
    let t = r.tasks().replace("- [ ] #1 x", "- [~] #1 x");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    assert!(
        r.fails(&r.main, &["accept", "1"])
            .contains("is not submitted"),
        "{}",
        r.fails(&r.main, &["accept", "1"])
    );
}

#[test]
fn an_unclosed_fence_does_not_reuse_ids() {
    let r = Repo::new("fenceid");
    r.ok(&r.main, &["add", "one"]);
    let t = r.tasks().replace("## Open", "```\n## Open");
    std::fs::write(r.main.join("TASKS.md"), &t).unwrap();
    r.git(&r.main, &["commit", "-qam", "break"]);
    r.fails(&r.main, &["doctor"]);
    r.ok(&r.main, &["add", "two"]);
    assert!(r.tasks().contains("#2 two"));
}

#[test]
fn a_rebase_that_changes_the_reviewed_context_is_rolled_back() {
    let r = Repo::new("rollback");
    std::fs::write(r.main.join("c"), "1\n2\n3\n4\n5\n6\n7\n8\n").unwrap();
    r.git(&r.main, &["add", "c"]);
    r.git(&r.main, &["commit", "-qm", "c"]);
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "c", "1\nTWO\n3\n4\n5\n6\n7\n8\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    let before = r.git(&r.main, &["rev-parse", "f/a"]);
    // The trunk changes the line next to the reviewed one: the rebase is clean,
    // but what lands is no longer exactly what was read.
    std::fs::write(r.main.join("c"), "1\n2\n3\n4\nFIVE\n6\n7\n8\n").unwrap();
    r.git(&r.main, &["commit", "-qam", "neighbour"]);
    let o = r.cli(&r.main, &["ship", "f/a", "--sync"]);
    assert!(String::from_utf8_lossy(&o.stdout).contains("rebasing"));
    let err = refusal(&o, &["ship", "f/a", "--sync"]);
    assert!(err.contains("; f/a is back at "), "{err}");
    assert_eq!(r.git(&r.main, &["rev-parse", "f/a"]), before);
}

// --- context economy -----------------------------------------------------------------

#[test]
fn archive_moves_closed_tasks_and_keeps_every_guarantee() {
    let r = Repo::new("archive");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["add", "second", "needs:#1"]);
    r.ok(&r.main, &["archive"]);
    // One commit, both files.
    assert_eq!(
        r.git(&r.main, &["show", "--name-only", "--format=", "HEAD"]),
        "DONE.md\nTASKS.md"
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    assert!(!r.tasks().contains("#1 first"));
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert!(
        done.contains("- [x] #1 first") && done.contains("reviewed:"),
        "{done}"
    );
    // Blockers still satisfied, ids never reused, show still finds it.
    assert!(r.ok(&r.main, &["ready"]).contains("#2"));
    r.ok(&r.main, &["add", "third"]);
    assert!(r.tasks().contains("#3 third"));
    assert!(r.ok(&r.main, &["show", "1"]).contains("archived"));
    // Ship's gate reads the archive: the accepted, archived row still authorises.
    let out = r.ok(&r.main, &["ship", "a/x", "--sync"]);
    assert!(out.contains("authorised by #1"), "{out}");
    r.ok(&r.main, &["doctor"]);
    r.lint_history();
}

/// #224: a child gets none of the caller's environment but what `spawn` passes
/// back, and no test reaches `std`'s `Command`, which would pass it all. (cargo
/// sets CARGO_* around the suite, so there is something here to drop.)
#[test]
fn every_spawn_starts_from_a_cleared_environment() {
    let o = Command::new("env").output().unwrap();
    for l in String::from_utf8_lossy(&o.stdout).lines() {
        let k = l.split('=').next().unwrap();
        assert!(["PATH", "TMPDIR", "LLVM_PROFILE_FILE"].contains(&k), "{l}");
    }

    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    for dir in [tests.join("flow"), tests] {
        for f in std::fs::read_dir(dir).unwrap() {
            let f = f.unwrap().path();
            if f.extension().is_none_or(|e| e != "rs") || f.ends_with("spawn.rs") {
                continue;
            }
            for (n, l) in std::fs::read_to_string(&f).unwrap().lines().enumerate() {
                // In two halves, so that this line does not match itself.
                let std_command = l.contains(concat!("process", "::")) && l.contains("Command");
                let by_type = l.contains(concat!("Cmd", "::new"));
                assert!(
                    !by_type && (!std_command || l.contains("CommandExt")),
                    "{}:{}: use spawn's Command, which clears the environment",
                    f.display(),
                    n + 1
                );
            }
        }
    }
}

#[test]
fn a_test_that_times_out_leaves_no_grandchild() {
    let dir = std::env::temp_dir().join(format!("5w-test-group-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pid = dir.join("pid");
    let mut c = Command::new("sh");
    c.args(["-c", "sleep 60 & echo $! > \"$1\"; wait", "sh"])
        .arg(&pid);
    assert!(within(1, &mut c).is_none());
    let pid: u32 = std::fs::read_to_string(pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // Killed, it may stay a zombie until its new parent waits for it.
    let gone = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let o = Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let stat = String::from_utf8_lossy(&o.stdout).trim().to_string();
        stat.is_empty() || stat.starts_with('Z')
    });
    let _ = std::fs::remove_dir_all(&dir);
    assert!(gone, "{pid} still runs");
}
