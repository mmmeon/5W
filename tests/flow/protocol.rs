//! The protocol, without the tool: lint, the hooks and hand edits.

use crate::common::*;

#[test]
fn lint_passes_a_correct_hand_edit_and_names_each_violation() {
    let r = Repo::new("lint");
    r.ok(&r.main, &["add", "agent work"]);
    r.ok(&r.main, &["add", "a call", "lane:owner"]);
    r.git(&r.main, &["branch", "a/x"]);
    let sha = r.git(&r.main, &["rev-parse", "a/x"]);

    // A correct hand submit passes.
    hand_edit(
        &r,
        "- [ ] #1 agent work",
        &format!("- [~] #1 agent work branch:a/x submitted:{sha}"),
    );
    r.ok(&r.main, &["lint"]);
    r.git(&r.main, &["commit", "-qm", "chore(tasks): submit #1"]);

    let cases: &[(&str, String, &str)] = &[
        (
            "- [ ] #2 a call >owner",
            "- [x] #2 a call >owner via:self".into(),
            "closes via:decided",
        ),
        ("- [ ] #2 a call >owner\n", "".into(), "deleted"),
        (
            "- [ ] #2 a call >owner",
            "- [ ] #2 a call >owner needs:#2".into(),
            "needs itself",
        ),
        (
            "- [ ] #2 a call >owner",
            "- [ ] #2 a call >owner from:#2".into(),
            "is from itself",
        ),
        (
            &format!("- [~] #1 agent work branch:a/x submitted:{sha}"),
            "- [x] #1 agent work branch:a/x via:review".into(),
            "without reviewed",
        ),
        (
            &format!("- [~] #1 agent work branch:a/x submitted:{sha}"),
            "- [ ] #1 agent work branch:a/x".into(),
            "without rework",
        ),
        (
            "- [ ] #2 a call >owner",
            "- [ ] #2 a call >owner\n- [ ] #1 reused id".into(),
            "twice",
        ),
        (
            "- [ ] #2 a call >owner",
            "- [~] #2 a call >owner".into(),
            "without branch",
        ),
        // A sha written by hand is the full name; under 7 digits is none at all.
        (
            &format!("submitted:{sha}"),
            format!("submitted:{}", &sha[..12]),
            "is not a full sha",
        ),
        (
            &format!("- [~] #1 agent work branch:a/x submitted:{sha}"),
            format!(
                "- [x] #1 agent work branch:a/x via:review reviewed:{}",
                &sha[..12]
            ),
            "is not a full sha",
        ),
        (
            &format!("submitted:{sha}"),
            format!("submitted:{}", &sha[..6]),
            "submitted without submitted:<sha>",
        ),
    ];
    for (from, to, want) in cases {
        let before = r.tasks();
        hand_edit(&r, from, to);
        let out = r.fails(&r.main, &["lint"]);
        assert!(out.contains(want), "want {want:?} in:\n{out}");
        std::fs::write(r.main.join("TASKS.md"), before).unwrap();
        r.git(&r.main, &["add", "TASKS.md"]);
    }

    // A prefix the tool recorded (releases through 0.1.3 wrote 12 digits) passes
    // in its submit or accept commit, and stays valid while the row keeps it.
    // Any other length there is a hand edit.
    hand_edit(
        &r,
        &format!("submitted:{sha}"),
        &format!("submitted:{}", &sha[..8]),
    );
    r.git(
        &r.main,
        &["commit", "-qm", "chore(tasks): submit #1 for review"],
    );
    assert!(
        r.fails(&r.main, &["lint", "HEAD"])
            .contains("is not a full sha")
    );
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    let short = format!("submitted:{}", &sha[..12]);
    hand_edit(&r, &format!("submitted:{sha}"), &short);
    r.git(&r.main, &["commit", "-qm", "chore(tasks): shorten #1"]);
    assert!(
        r.fails(&r.main, &["lint", "HEAD"])
            .contains("is not a full sha")
    );
    r.git(
        &r.main,
        &[
            "commit",
            "-q",
            "--amend",
            "-m",
            "chore(tasks): submit #1 for review",
        ],
    );
    r.ok(&r.main, &["lint", "HEAD"]);
    hand_edit(&r, "- [~] #1 agent work", "- [~] #1 agent work again");
    r.ok(&r.main, &["lint"]);
    r.git(&r.main, &["reset", "-q", "--hard"]);

    // Shape: a queue edit mixed with code, and one made on a branch.
    hand_edit(&r, "- [ ] #2 a call", "- [ ] #2 a better call");
    std::fs::write(r.main.join("code.rs"), "x\n").unwrap();
    r.git(&r.main, &["add", "code.rs"]);
    assert!(r.fails(&r.main, &["lint"]).contains("its own commit"));
    r.git(&r.main, &["reset", "-q", "code.rs"]);
    r.ok(&r.main, &["lint"]);
    r.git(&r.main, &["reset", "-q", "--hard"]);
    r.git(&r.main, &["checkout", "-q", "a/x"]);
    hand_edit(&r, "- [ ] #2 a call", "- [ ] #2 a better call");
    assert!(
        r.fails(&r.main, &["lint"])
            .contains("queue edits go on main")
    );
}

#[test]
fn lint_flags_rework_gained_outside_a_reject() {
    let r = Repo::new("lint-rework");
    r.ok(&r.main, &["add", "agent work"]);
    r.ok(&r.main, &["add", "other"]);
    r.ok(&r.main, &["done", "2", "--self"]);

    // An open row that gains a reason was never rejected.
    hand_edit(
        &r,
        "- [ ] #1 agent work",
        "- [ ] #1 agent work rework:\"bad\"",
    );
    let out = r.fails(&r.main, &["lint"]);
    assert!(out.contains("gained rework:"), "{out}");
    r.git(&r.main, &["reset", "-q", "--hard"]);

    // Nor was a closed row reopened with one.
    hand_edit(
        &r,
        "- [x] #2 other via:self",
        "- [ ] #2 other rework:\"bad\"",
    );
    let out = r.fails(&r.main, &["lint"]);
    assert!(out.contains("gained rework:"), "{out}");
    r.git(&r.main, &["reset", "-q", "--hard"]);

    // A reject by hand passes — `5w reject` writes the task's review ref and
    // leaves the row alone — and so does fixing its reason afterwards.
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    submit_by_hand(&r, 1, "a/x");
    reject_by_hand(&r, 1, "bad");
    r.ok(&r.main, &["lint", "HEAD"]);
    hand_edit(&r, "rework:\"bad\"", "rework:\"worse\"");
    r.ok(&r.main, &["lint"]);
    r.git(&r.main, &["reset", "-q", "--hard"]);

    // Released versions through 0.1.3 let `5w reject` send back an open task:
    // that commit is the tool's, and a range lint of old history passes it.
    r.ok(&r.main, &["add", "third"]);
    hand_edit(&r, "- [ ] #3 third", "- [ ] #3 third rework:\"old\"");
    r.git(&r.main, &["commit", "-qm", "chore(tasks): reject #3"]);
    r.lint_history();
    // So does a batch commit whose subject names that reject among its edits.
    r.ok(&r.main, &["add", "fifth"]);
    let batch_edit = || {
        hand_edit(
            &r,
            "- [ ] #4 fifth",
            "- [ ] #4 fifth rework:\"old\"\n- [ ] #5 sixth",
        )
    };
    batch_edit();
    r.git(
        &r.main,
        &["commit", "-qm", "chore(tasks): add #5, reject #4"],
    );
    r.lint_history();
    // A queue subject names exactly the rows its commit changes, each once:
    // a batch's list, and a single edit's one row.
    for subject in [
        "chore(tasks): add #9, reject #4",
        "chore(tasks): add #5, reject #4, accept #1",
        "chore(tasks): add #5, reject #4, reject #4",
        "chore(tasks): reject #4",
        "chore(tasks): add #5 — sixth",
        "chore(tasks): set #100 level 1",
    ] {
        r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
        batch_edit();
        r.git(&r.main, &["commit", "-qm", subject]);
        let out = r.fails(&r.main, &["lint", "HEAD"]);
        assert!(
            out.contains("its subject names") && out.contains("but it changes #4 #5"),
            "{subject}: {out}"
        );
    }
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~2"]);
    // The same edit under any other message is a hand edit, and a range names it.
    r.ok(&r.main, &["add", "fourth"]);
    hand_edit(&r, "- [ ] #4 fourth", "- [ ] #4 fourth rework:\"old\"");
    r.git(&r.main, &["commit", "-qm", "chore(tasks): note #4"]);
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(out.contains("#4: gained rework:"), "{out}");
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // A new row cannot arrive with a reason either.
    hand_edit(
        &r,
        "- [ ] #4 fourth",
        "- [ ] #4 fourth\n- [ ] #5 new rework:\"x\"",
    );
    let out = r.fails(&r.main, &["lint"]);
    assert!(out.contains("#5: a new row carries rework:"), "{out}");
}

#[test]
fn lint_of_a_commit_or_range_flags_an_id_in_both_files_even_from_a_merge() {
    let r = Repo::new("lint-both");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    let closed = r.tasks();
    r.git(&r.main, &["branch", "side"]);
    r.ok(&r.main, &["archive"]);
    r.lint_history();
    let root = r.git(&r.main, &["rev-list", "--max-parents=0", "main"]);
    let range = format!("{root}..main");

    // A commit that puts the archived row back in TASKS.md.
    std::fs::write(r.main.join("TASKS.md"), &closed).unwrap();
    r.git(&r.main, &["commit", "-qam", "restore the row"]);
    for args in [&["lint", "HEAD"][..], &["lint", &range]] {
        let out = r.fails(&r.main, args);
        assert!(out.contains("#1: in both TASKS.md and DONE.md"), "{out}");
    }
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // A merge whose resolution does the same, changing neither file against
    // one parent: lint reads the tree it makes, not only what it changed.
    r.git(&r.main, &["checkout", "-q", "side"]);
    r.commit_in(&r.main, "f", "1\n");
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.git(
        &r.main,
        &["merge", "-q", "--no-commit", "-s", "ours", "side"],
    );
    std::fs::write(r.main.join("TASKS.md"), &closed).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(&r.main, &["commit", "-qm", "merge side"]);
    for args in [&["lint", "HEAD"][..], &["lint", &range]] {
        let out = r.fails(&r.main, args);
        assert!(out.contains("#1: in both TASKS.md and DONE.md"), "{out}");
    }
}

#[test]
fn lint_passes_ordinary_merges_that_carry_a_parent_queue() {
    let r = Repo::new("lint-merges-clean");
    let wt = merge_base_queue(&r);
    // The trunk moves on; the feature branch merges it in, then more work.
    r.ok(&r.main, &["add", "fourth"]);
    r.git(&wt, &["merge", "-q", "--no-edit", "main"]);
    r.ok(&wt, &["lint", "HEAD"]);
    r.commit_in(&wt, "f", "2\n");
    r.ok(&r.main, &["add", "fifth"]);
    r.ok(&r.main, &["archive"]);
    // Rows the trunk archived move for the feature too.
    r.git(&wt, &["merge", "-q", "--no-edit", "main"]);
    r.ok(&wt, &["lint", "HEAD"]);
    // Two more branches, one cut before the archive.
    r.git(&r.main, &["branch", "a", "main~1"]);
    r.git(&r.main, &["branch", "b", "main"]);
    for (b, f) in [("a", "a"), ("b", "b")] {
        r.git(&r.main, &["checkout", "-q", b]);
        r.commit_in(&r.main, f, "x\n");
    }
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.git(&r.main, &["merge", "-q", "--no-ff", "--no-edit", "feat"]);
    r.ok(&r.main, &["lint", "HEAD"]);
    r.git(&r.main, &["merge", "-q", "--no-ff", "--no-edit", "a", "b"]);
    assert!(r.git(&r.main, &["rev-parse", "--verify", "HEAD^3"]).len() >= 40);
    r.ok(&r.main, &["lint", "HEAD"]);
    r.ok(&r.main, &["add", "sixth"]);
    r.lint_history();
}

#[test]
fn lint_judges_a_merge_queue_against_its_parents() {
    let r = Repo::new("lint-merge-rows");
    merge_base_queue(&r);
    r.git(&r.main, &["branch", "side", "main~2"]);
    r.git(&r.main, &["checkout", "-q", "side"]);
    r.commit_in(&r.main, "s", "1\n");
    r.git(&r.main, &["checkout", "-q", "main"]);
    r.lint_history();
    let root = r.git(&r.main, &["rev-list", "--max-parents=0", "main"]);
    let range = format!("{root}..main");
    let merge = |tasks: &str| {
        r.git(
            &r.main,
            &["merge", "-q", "--no-commit", "-s", "ours", "side"],
        );
        std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
        r.git(&r.main, &["add", "TASKS.md"]);
        r.git(&r.main, &["commit", "-qm", "merge side", "--no-verify"]);
    };
    let tasks = r.tasks();

    // A resolution that drops a row the trunk has.
    let dropped: String = tasks
        .lines()
        .filter(|l| !l.contains("#3 third"))
        .map(|l| format!("{l}\n"))
        .collect();
    merge(&dropped);
    for args in [&["lint", "HEAD"][..], &["lint", &range]] {
        let out = r.fails(&r.main, args);
        assert!(out.contains("#3: deleted"), "{out}");
    }
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // One that takes the side's older rows is judged as the trunk sees it.
    let side = r.git(&r.main, &["show", "side:TASKS.md"]);
    merge(&format!("{side}\n"));
    for args in [&["lint", "HEAD"][..], &["lint", &range]] {
        let out = r.fails(&r.main, args);
        assert!(out.contains("#2: rejected without rework"), "{out}");
    }
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // A row edited as no parent had it is a queue edit inside a merge.
    merge(&tasks.replace("#3 third", "#3 third, retitled"));
    for args in [&["lint", "HEAD"][..], &["lint", &range]] {
        let out = r.fails(&r.main, args);
        assert!(out.contains("a merge changes #3 against"), "{out}");
    }
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // The trunk's queue, unchanged, passes.
    merge(&tasks);
    r.lint_history();
}

#[test]
fn lint_passes_a_clean_merge_in_a_criss_cross_history() {
    let r = Repo::new("lint-criss-cross");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["wt", "new", "feat"]);
    let wt = r.wt("feat");
    r.commit_in(&wt, "f", "1\n");
    let f1 = r.git(&wt, &["rev-parse", "HEAD"]);
    r.ok(&r.main, &["add", "third"]);
    r.ok(&r.main, &["add", "fourth"]);
    // Each side merges the other as it was: two merge bases.
    r.git(&wt, &["merge", "-q", "--no-edit", "main"]);
    r.git(&r.main, &["merge", "-q", "--no-ff", "--no-edit", &f1]);
    r.ok(&r.main, &["set", "4", "level", "2"]);
    r.commit_in(&wt, "f", "2\n");
    let bases = r.git(&wt, &["merge-base", "--all", "HEAD", "main"]);
    assert_eq!(bases.lines().count(), 2, "{bases}");
    r.git(&wt, &["merge", "-q", "--no-edit", "main"]);
    r.ok(&wt, &["lint", "HEAD"]);
    let root = r.git(&r.main, &["rev-list", "--max-parents=0", "main"]);
    r.ok(&wt, &["lint", &format!("{root}..HEAD")]);
    r.git(&r.main, &["merge", "-q", "--no-ff", "--no-edit", "feat"]);
    r.lint_history();
}

#[test]
fn lint_passes_a_resolved_conflict_on_a_row_both_clones_edited() {
    let r = Repo::new("lint-merge-conflict");
    r.ok(&r.main, &["hook", "install"]);
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["add", "third"]);
    let clone = clone_of(&r);
    r.ok(&clone, &["set", "3", "area", "ui"]);
    r.ok(&r.main, &["set", "3", "level", "1"]);
    let theirs = std::fs::read_to_string(clone.join("TASKS.md")).unwrap();
    let ours = r.tasks();
    let root = r.git(&r.main, &["rev-list", "--max-parents=0", "main"]);
    let range = format!("{root}..main");
    let pull = || {
        let pulled = git_may_conflict(
            &r,
            &r.main,
            &["pull", "-q", "--no-rebase", "--no-edit", "../clone", "main"],
        );
        assert!(!pulled, "the same row edited on both sides conflicts");
    };
    let both = ours
        .lines()
        .map(|l| match l.contains("#3 third") {
            true => format!("{l} @ui\n"),
            false => format!("{l}\n"),
        })
        .collect::<String>();
    // A resolution that keeps both edits passes the pre-commit hook, and lint
    // of the commit agrees.
    pull();
    std::fs::write(r.main.join("TASKS.md"), &both).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.ok(&r.main, &["lint", "--staged"]);
    r.git(&r.main, &["commit", "-q", "--no-edit"]);
    r.ok(&r.main, &["lint", "HEAD"]);
    r.ok(&r.main, &["lint", &range]);
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // Taking their row whole discards the trunk's level: refused at commit
    // time as in a range.
    pull();
    std::fs::write(r.main.join("TASKS.md"), &theirs).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(out.contains("a merge changes #3 against"), "{out}");
    r.git(&r.main, &["commit", "-q", "--no-edit", "--no-verify"]);
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(out.contains("a merge changes #3 against"), "{out}");
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // A resolution that also retitles a row neither side changed is a queue edit
    // inside a merge, at commit time as in a range.
    pull();
    std::fs::write(
        r.main.join("TASKS.md"),
        both.replace("#1 first", "#1 retitled"),
    )
    .unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(out.contains("a merge changes #1 against"), "{out}");
    r.git(&r.main, &["commit", "-q", "--no-edit", "--no-verify"]);
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(out.contains("a merge changes #1 against"), "{out}");
}

#[test]
fn lint_refuses_a_merge_that_undoes_or_breaks_the_trunk_edit_of_a_row_both_sides_changed() {
    let theirs_whole: Resolve = |_, theirs| theirs.to_string();
    let close = &["done", "5", "--self"][..];
    let cases: [(&[&str], &[&str], Resolve); 4] = [
        // The side's row whole reverts the close.
        (close, &["set", "5", "level", "1"], theirs_whole),
        // The side's open state with the trunk's via.
        (close, &["set", "5", "level", "1"], |_, theirs| {
            with_row(theirs, 5, &format!("{} via:self", row_of(theirs, 5)))
        }),
        // The trunk's close with the side's level: a closed row changed.
        (close, &["set", "5", "level", "1"], |ours, _| {
            with_row(ours, 5, &format!("{} !1", row_of(ours, 5)))
        }),
        // The side's row undoes the accept.
        (&["accept", "4"], &["set", "4", "level", "1"], theirs_whole),
    ];
    for (i, (trunk, side, resolve)) in cases.into_iter().enumerate() {
        let r = Repo::new(&format!("lint-merge-undo-{i}"));
        let clone = apart(&r, trunk, side);
        let base = r.git(&r.main, &["rev-parse", "main~1"]);
        let theirs = std::fs::read_to_string(clone.join("TASKS.md")).unwrap();
        merge_clone_as(&r, &resolve(&r.tasks(), &theirs));
        let id = format!("#{}", trunk[1]);
        for args in [&["lint", "HEAD"][..], &["lint", &format!("{base}..main")]] {
            let out = r.fails(&r.main, args);
            assert!(out.contains(&id), "case {i}: {out}");
        }
    }
}

/// The same rule for a rejection, which `5w reject` now writes to the task's
/// review ref: a queue rejected by hand still carries `rework:`, and a merge
/// must not strip it.
#[test]
fn lint_refuses_a_merge_that_strips_a_hand_rejects_rework() {
    let r = Repo::new("lint-merge-rework");
    let clone = apart_with(
        &r,
        |r| reject_by_hand(r, 4, "bad"),
        &["set", "4", "level", "1"],
    );
    let base = r.git(&r.main, &["rev-parse", "main~1"]);
    let theirs = std::fs::read_to_string(clone.join("TASKS.md")).unwrap();
    merge_clone_as(&r, &theirs);
    for args in [&["lint", "HEAD"][..], &["lint", &format!("{base}..main")]] {
        let out = r.fails(&r.main, args);
        assert!(out.contains("#4"), "{out}");
    }
}

#[test]
fn lint_passes_a_merge_that_keeps_a_close_over_an_edit_made_while_open() {
    let r = Repo::new("lint-merge-close-wins");
    let clone = apart(&r, &["set", "5", "level", "1"], &["done", "5", "--self"]);
    let base = r.git(&r.main, &["rev-parse", "main~1"]);
    let theirs = std::fs::read_to_string(clone.join("TASKS.md")).unwrap();
    merge_clone_as(&r, &theirs);
    r.ok(&r.main, &["lint", "HEAD"]);
    r.ok(&r.main, &["lint", &format!("{base}..main")]);
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    // Keeping the level as well changes the closed row.
    let closed = row_of(&theirs, 5);
    merge_clone_as(&r, &with_row(&theirs, 5, &format!("{closed} !1")));
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(
        out.contains(
            "#5: a closed row changed — reopen it first (take the closed side's row whole)"
        ),
        "{out}"
    );
}

#[test]
fn a_range_names_a_side_hand_edit_at_its_commit_not_at_the_merge_that_brings_it() {
    let r = Repo::new("lint-merge-side-edit");
    let clone = apart(&r, &["set", "3", "level", "1"], &["done", "1", "--self"]);
    let tasks = std::fs::read_to_string(clone.join("TASKS.md")).unwrap();
    std::fs::write(
        clone.join("TASKS.md"),
        tasks.replace("#1 first", "#1 first, rewritten"),
    )
    .unwrap();
    r.git(&clone, &["commit", "-qam", "tidy", "--no-verify"]);
    let bad = r.git(&clone, &["rev-parse", "--short=12", "HEAD"]);
    let base = r.git(&r.main, &["rev-parse", "main~1"]);
    assert!(git_may_conflict(
        &r,
        &r.main,
        &["pull", "-q", "--no-rebase", "--no-edit", "../clone", "main"]
    ));
    let merge = r.git(&r.main, &["rev-parse", "--short=12", "HEAD"]);
    let out = r.fails(&r.main, &["lint", &format!("{base}..main")]);
    assert!(
        out.contains(&format!("{bad} #1: a closed row changed")),
        "{out}"
    );
    assert!(!out.contains(&merge), "{out}");
    // The merge alone trusts its side: a side edit outside the range goes unseen.
    r.ok(&r.main, &["lint", "HEAD"]);
}

#[test]
fn a_trunk_hand_edit_is_named_once_after_a_pull_merge() {
    let r = Repo::new("lint-merge-pull-bad");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    let clone = clone_of(&r);
    let (bad, before) = bad_trunk_edit(&r, &r.main);
    // The clone commits locally, then pulls: its own commit is the first parent.
    r.ok(&clone, &["add", "third"]);
    r.git(
        &clone,
        &["pull", "-q", "--no-rebase", "--no-edit", "origin", "main"],
    );
    r.git(&clone, &["rev-parse", "--verify", "HEAD^2"]);
    // And pushes: the remote trunk is the merge, as ci's checkout sees it.
    r.git(&clone, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    only_bad_is_named(&r, &clone, &bad, &before);
}

#[test]
fn a_trunk_hand_edit_is_named_once_after_a_fast_forward_landing() {
    let r = Repo::new("lint-merge-ff-bad");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["wt", "new", "feat"]);
    let wt = r.wt("feat");
    r.commit_in(&wt, "f", "1\n");
    let (bad, before) = bad_trunk_edit(&r, &r.main);
    r.git(&wt, &["merge", "-q", "--no-edit", "main"]);
    r.git(&r.main, &["merge", "-q", "--ff-only", "feat"]);
    only_bad_is_named(&r, &r.main, &bad, &before);
}

#[test]
fn lint_does_not_blame_a_merge_for_a_trunk_commit_it_brings_in() {
    let r = Repo::new("lint-merge-trunk-finding");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["wt", "new", "feat"]);
    let wt = r.wt("feat");
    r.commit_in(&wt, "f", "1\n");
    // A hand edit lands on the trunk, flagged there, and stays in history.
    let tasks = r.tasks().replace("#1 first", "#1 first, retitled");
    std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
    r.git(&r.main, &["commit", "-qam", "retitle", "--no-verify"]);
    r.fails(&r.main, &["lint", "HEAD"]);
    let before = r.git(&r.main, &["rev-parse", "main"]);

    r.git(&wt, &["merge", "-q", "--no-edit", "main"]);
    r.ok(&wt, &["lint", "HEAD"]);
    r.ok(&r.main, &["add", "third"]);
    let before_landing = r.git(&r.main, &["rev-parse", "main"]);
    r.git(&r.main, &["merge", "-q", "--no-ff", "--no-edit", "feat"]);
    r.ok(&r.main, &["lint", "HEAD"]);
    r.ok(&r.main, &["lint", &format!("{before}..main")]);
    r.ok(
        &r.main,
        &[
            "ci",
            "--ref",
            "refs/heads/main",
            "--base",
            &before_landing,
            "--head",
            "main",
        ],
    );
}

/// Two clones that each add a row give it the same id; the merge renumbers one
/// past every parent's highest id — a new row, as an add is. Renumbering into
/// an id either side holds is not.
#[test]
fn lint_passes_a_merge_that_renumbers_a_colliding_new_row() {
    let r = Repo::new("lint-merge-renumber");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    let clone = clone_of(&r);
    r.ok(&clone, &["add", "from the clone"]);
    r.ok(&r.main, &["add", "from main"]);
    let ours = r.tasks();
    let row = |id: u64| {
        ours.lines()
            .find(|l| l.contains("from main"))
            .unwrap()
            .replace("#3 from main", &format!("#{id} from the clone"))
    };
    let root = r.git(&r.main, &["rev-list", "--max-parents=0", "main"]);
    let range = format!("{root}..main");
    let merge = |tasks: String| {
        assert!(!git_may_conflict(
            &r,
            &r.main,
            &["pull", "-q", "--no-rebase", "--no-edit", "../clone", "main"]
        ));
        std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
        r.git(&r.main, &["add", "TASKS.md"]);
        r.git(&r.main, &["commit", "-q", "--no-edit", "--no-verify"]);
    };
    let with = |line: String| ours.replace("#3 from main", &format!("#3 from main\n{line}"));

    merge(with(row(4)));
    r.ok(&r.main, &["lint", "HEAD"]);
    r.ok(&r.main, &["lint", &range]);
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    merge(with(row(2)));
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(out.contains("#2"), "{out}");
}

#[test]
fn a_single_edit_subject_may_rewrite_its_own_row_but_changes_no_other() {
    let r = Repo::new("lint-single-subject");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second", "area:core"]);
    r.ok(&r.main, &["set", "2", "needs", "1"]);

    hand_edit(&r, "@core needs:1", "needs:#1 @core");
    r.git(&r.main, &["commit", "-qm", "tidy the queue by hand"]);

    // `set` to the value a row has commits nothing, and says so — alone or in
    // a batch, though it would spell the line differently.
    let tip = r.git(&r.main, &["rev-parse", "main"]);
    let out = r.ok(&r.main, &["set", "2", "needs", "#1"]);
    assert!(out.contains("nothing to commit"), "{out}");
    let (ok, out) = r.batch("set 2 needs 1\n");
    assert!(ok && out.contains("nothing to commit"), "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), tip);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    assert!(r.line(2).contains("needs:#1 @core"));

    // Releases through 0.1.3 committed it as a rewrite of the row's line that
    // reads the same: that history lints, and audit counts it as 5w's.
    hand_edit(&r, "needs:#1 @core", "@core needs:1");
    r.git(&r.main, &["commit", "-qm", "chore(tasks): set #2 needs 1"]);
    r.lint_history();
    let out = r.ok(&r.main, &["audit"]);
    assert!(out.contains("outside 1 queue commits"), "{out}");

    // A subject naming one row on a commit that changes another is a hand edit.
    hand_edit(&r, "- [ ] #1 first", "- [ ] #1 first !1");
    r.git(
        &r.main,
        &["commit", "-qm", "chore(tasks): set #100 level 1"],
    );
    let out = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(
        out.contains("its subject names #100, but it changes #1"),
        "{out}"
    );
    let out = r.ok(&r.main, &["audit"]);
    assert!(out.contains("outside 2 queue commits"), "{out}");
    assert!(
        out.contains("set #100 level 1 — its subject and the rows it changes disagree"),
        "{out}"
    );
}

#[test]
fn a_same_value_edit_still_fixes_the_checkout_and_the_rows_section() {
    let r = Repo::new("same-value-writes");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace(
            "[lanes.manual]\nkind = \"manual\"",
            "[lanes.manual]\nkind = \"manual\"\nsection = \"## By hand\"",
        );
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(
        &r.main,
        &["commit", "-qam", "manual rows sit under By hand"],
    );
    r.ok(&r.main, &["add", "first", "level:2"]);
    r.ok(&r.main, &["add", "by hand", "lane:manual"]);
    assert!(r.tasks().contains("## By hand\n\n- [ ] #2 by hand >manual"));

    // The committed row already reads so, but the checkout's copy does not:
    // it is rewritten, alone or in a batch, and nothing is left dirty.
    for batch in [false, true] {
        let t = r.tasks().replace("#1 first !2", "#1 first !4");
        std::fs::write(r.main.join("TASKS.md"), t).unwrap();
        let out = match batch {
            false => r.ok(&r.main, &["set", "1", "level", "2"]),
            true => r.batch("set 1 level 2\n").1,
        };
        assert!(!out.contains("nothing to commit"), "{out}");
        assert!(r.line(1).ends_with("#1 first !2"), "{}", r.tasks());
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    }

    // A row outside its lane's section reads the same, but `set` to its lane
    // moves it there, alone or in a batch, and lint passes the commit.
    let moved = "## Open\n\n- [ ] #1 first !2\n\n## By hand\n\n- [ ] #2 by hand >manual";
    let astray = "## Open\n\n- [ ] #1 first !2\n- [ ] #2 by hand >manual\n\n## By hand\n";
    for input in ["", "set 2 lane manual\nset 1 level 3\n"] {
        let t = r.tasks();
        assert!(t.contains(moved), "{t}");
        std::fs::write(r.main.join("TASKS.md"), t.replace(moved, astray)).unwrap();
        r.git(&r.main, &["commit", "-qam", "a row astray"]);
        let out = match input {
            "" => r.ok(&r.main, &["set", "2", "lane", "manual"]),
            i => r.batch(i).1,
        };
        assert!(!out.contains("nothing to commit"), "{out}");
        assert!(
            r.tasks().contains("## By hand\n\n- [ ] #2 by hand >manual"),
            "{}",
            r.tasks()
        );
        r.ok(&r.main, &["lint", "HEAD"]);
        r.ok(&r.main, &["set", "1", "level", "2"]);
    }
}

#[test]
fn a_same_value_edit_fixes_a_stale_staged_row() {
    let r = Repo::new("same-value-staged");
    r.ok(&r.main, &["add", "first", "level:2"]);
    r.ok(&r.main, &["add", "second"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    let staged = || r.git(&r.main, &["show", ":TASKS.md"]);

    // The committed row reads !2 but the index holds !4: the edit commits
    // nothing, yet the index takes it, so a plain commit cannot bring !4 back.
    for batch in [false, true] {
        let t = r.tasks().replace("#1 first !2", "#1 first !4");
        std::fs::write(r.main.join("TASKS.md"), t).unwrap();
        r.git(&r.main, &["add", "TASKS.md"]);
        let out = match batch {
            false => r.ok(&r.main, &["set", "1", "level", "2"]),
            true => r.batch("set 1 level 2\n").1,
        };
        assert!(out.contains("  checkout fixed: #1 matches main"), "{out}");
        assert!(!out.contains("committed"), "{out}");
        assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head);
        assert_eq!(staged(), r.git(&r.main, &["show", "HEAD:TASKS.md"]));
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    }

    // A peer's unrelated staged row stays staged; only #1 is fixed.
    let t = r
        .tasks()
        .replace("#1 first !2", "#1 first !4")
        .replace("#2 second", "#2 second, by a peer");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let out = r.ok(&r.main, &["set", "1", "level", "2"]);
    assert!(out.contains("  checkout fixed: #1 matches main"), "{out}");
    let s = staged();
    assert!(
        s.contains("#1 first !2") && s.contains("#2 second, by a peer"),
        "{s}"
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "M  TASKS.md");
}

#[test]
fn an_archive_that_commits_nothing_stages_both_files_together() {
    let r = Repo::new("archive-staged-only");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["add", "third"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);

    // A peer closes #3 by hand and stages only that: nothing is closed on the
    // trunk, so archive commits nothing, but the staged move of #3 takes both
    // files, and the line does not claim the checkout matches main.
    let t = r
        .tasks()
        .replace("- [ ] #3 third", "- [x] #3 third via:self");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let out = r.ok(&r.main, &["archive"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head);
    assert!(out.contains("  checkout updated: #3"), "{out}");
    assert!(!out.contains("matches main"), "{out}");
    let (sq, sa) = (
        r.git(&r.main, &["show", ":TASKS.md"]),
        r.git(&r.main, &["show", ":DONE.md"]),
    );
    assert!(
        !sq.contains("#3 third") && sa.contains("- [x] #3 third"),
        "{sq}\n{sa}"
    );
    r.ok(&r.main, &["lint", "--staged"]);
}

#[test]
fn an_archive_of_a_staged_close_stages_a_done_file_the_trunk_lacks() {
    let r = Repo::new("archive-staged-no-done");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    assert!(r.git(&r.main, &["ls-files", "DONE.md"]).is_empty());

    // #2 is closed only in the staged copy and DONE.md is on neither the trunk
    // nor the index: the staged move takes a new DONE.md holding just that row.
    hand_edit(&r, "- [ ] #2 second", "- [x] #2 second via:self");
    let out = r.ok(&r.main, &["archive"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head, "{out}");
    let (sq, sa) = (
        r.git(&r.main, &["show", ":TASKS.md"]),
        r.git(&r.main, &["show", ":DONE.md"]),
    );
    assert!(
        !sq.contains("#2 second") && sa.contains("- [x] #2 second") && !sa.contains("#1"),
        "{sq}\n{sa}"
    );
    r.ok(&r.main, &["lint", "--staged"]);
    r.lint_history();

    // An untracked DONE.md holding only archive's own header has nothing to
    // leave half-tracked: the staged move goes ahead the same.
    let r = Repo::new("archive-staged-header-done");
    r.ok(&r.main, &["add", "first"]);
    hand_edit(&r, "- [ ] #1 first", "- [x] #1 first via:self");
    std::fs::write(r.main.join("DONE.md"), ARCHIVE_HEADER).unwrap();
    r.ok(&r.main, &["archive"]);
    assert!(
        r.git(&r.main, &["show", ":DONE.md"])
            .contains("- [x] #1 first")
    );
    r.ok(&r.main, &["lint", "--staged"]);
}

#[test]
fn an_archive_refuses_an_untracked_done_file_of_its_own_and_names_a_clean_fix() {
    let r = Repo::new("archive-staged-untracked-done");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    // A checkout-only archive leaves #1 in an untracked DONE.md.
    let t = r
        .tasks()
        .replace("- [ ] #1 first", "- [x] #1 first via:self");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.ok(&r.main, &["archive"]);
    assert!(r.git(&r.main, &["ls-files", "DONE.md"]).is_empty());

    // #2 is then closed in both the working copy and the index, which still
    // has #1: staging DONE.md would stage rows that are not the plan's.
    let close2 = |t: &str| t.replace("- [ ] #2 second", "- [x] #2 second via:self");
    std::fs::write(r.main.join("TASKS.md"), close2(&r.tasks())).unwrap();
    let staged = close2(&r.git(&r.main, &["show", "HEAD:TASKS.md"]));
    let path = r.main.join(".git").join("staged-tasks");
    std::fs::write(&path, format!("{staged}\n")).unwrap();
    let blob = r.git(&r.main, &["hash-object", "-w", path.to_str().unwrap()]);
    std::fs::remove_file(&path).unwrap();
    r.git(
        &r.main,
        &[
            "update-index",
            "--cacheinfo",
            &format!("100644,{blob},TASKS.md"),
        ],
    );
    let (tasks, done, index) = (
        r.tasks(),
        std::fs::read_to_string(r.main.join("DONE.md")).unwrap(),
        r.git(&r.main, &["show", ":TASKS.md"]),
    );
    let err = r.fails(&r.main, &["archive"]);
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    assert!(
        err.contains("`git add -f DONE.md && git add -p TASKS.md`"),
        "{err}"
    );
    assert_eq!(r.tasks(), tasks);
    assert_eq!(
        std::fs::read_to_string(r.main.join("DONE.md")).unwrap(),
        done
    );
    assert_eq!(r.git(&r.main, &["show", ":TASKS.md"]), index);

    // Following the fix line (here every hunk `add -p` offers is #1's removal)
    // leaves a staged copy lint passes, and archive then runs.
    r.git(&r.main, &["add", "-f", "DONE.md"]);
    r.git(&r.main, &["add", "TASKS.md"]);
    r.ok(&r.main, &["lint", "--staged"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["lint", "--staged"]);

    // Plain notes in an untracked DONE.md are refused the same, untouched.
    let r = Repo::new("archive-staged-notes-done");
    r.ok(&r.main, &["add", "first"]);
    hand_edit(&r, "- [ ] #1 first", "- [x] #1 first via:self");
    std::fs::write(r.main.join("DONE.md"), "my notes\n").unwrap();
    let (tasks, index) = (r.tasks(), r.git(&r.main, &["show", ":TASKS.md"]));
    let err = r.fails(&r.main, &["archive"]);
    assert!(err.contains("untracked DONE.md has content"), "{err}");
    assert_eq!(r.tasks(), tasks);
    assert_eq!(r.git(&r.main, &["show", ":TASKS.md"]), index);
    assert_eq!(
        std::fs::read_to_string(r.main.join("DONE.md")).unwrap(),
        "my notes\n"
    );
}

#[test]
fn an_archive_into_a_missing_directory_creates_it_and_moves_the_row() {
    let r = Repo::new("archive-missing-dir");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("archive = \"DONE.md\"", "archive = \"docs/CLOSED.md\"");
    assert!(cfg.contains("docs/CLOSED.md"), "{cfg}");
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "archive into docs"]);
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    assert!(!r.main.join("docs").exists());

    let out = r.ok(&r.main, &["archive"]);
    let closed = std::fs::read_to_string(r.main.join("docs/CLOSED.md")).unwrap();
    assert!(closed.contains("- [x] #1 first"), "{out}\n{closed}");
    assert!(!r.tasks().contains("#1 first"), "{}", r.tasks());
    assert!(
        r.git(&r.main, &["show", "main:docs/CLOSED.md"])
            .contains("- [x] #1 first")
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    r.ok(&r.main, &["lint"]);
}

#[test]
fn a_queue_edit_through_a_symlinked_directory_is_refused_and_writes_nothing_there() {
    // The archive's directory is missing on the trunk, and a link in the
    // checkout stands in its place.
    let r = Repo::new("archive-linked-dir");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("archive = \"DONE.md\"", "archive = \"docs/CLOSED.md\"");
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "archive into docs"]);
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, r.main.join("docs")).unwrap();
    let (head, tasks) = (r.git(&r.main, &["rev-parse", "main"]), r.tasks());
    let err = r.refuses(&r.main, &["archive"]);
    assert!(
        err.contains(
            "docs is a symlink; 5w reads and writes docs/CLOSED.md only through real directories"
        ),
        "{err}"
    );
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
    assert_eq!(r.tasks(), tasks);
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

    // The queue itself in a directory the checkout swapped for a link: the
    // edit lands neither there nor on the trunk.
    let r = Repo::new("queue-linked-dir");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("file = \"TASKS.md\"", "file = \"q/TASKS.md\"");
    std::fs::create_dir_all(r.main.join("q")).unwrap();
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["mv", "TASKS.md", "q/TASKS.md"]);
    r.git(&r.main, &["commit", "-qam", "queue in q"]);
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::rename(r.main.join("q/TASKS.md"), outside.join("TASKS.md")).unwrap();
    std::fs::remove_dir(r.main.join("q")).unwrap();
    std::os::unix::fs::symlink(&outside, r.main.join("q")).unwrap();
    let before = std::fs::read_to_string(outside.join("TASKS.md")).unwrap();
    let head = r.git(&r.main, &["rev-parse", "main"]);
    let err = r.refuses(&r.main, &["add", "x"]);
    assert!(
        err.contains(
            "q is a symlink; 5w reads and writes q/TASKS.md only through real directories"
        ),
        "{err}"
    );
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
    assert_eq!(
        std::fs::read_to_string(outside.join("TASKS.md")).unwrap(),
        before
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 1);
}

#[test]
fn a_fifo_or_symlink_for_the_lock_or_the_missed_marker_is_refused_not_waited_on() {
    let r = Repo::new("lock-fifo");
    let lock = r.main.join(".git/5w.lock");
    let _ = std::fs::remove_file(&lock);
    let head = r.git(&r.main, &["rev-parse", "main"]);
    mkfifo(&lock);
    let err = refusal(&r.cli_within(10, &r.main, &["add", "x"]), &["add", "x"]);
    assert!(
        err.contains("5w.lock is not a regular file") && err.contains("(`rm "),
        "{err}"
    );
    std::fs::remove_file(&lock).unwrap();
    let outside = r.root.join("outside-lock");
    std::os::unix::fs::symlink(&outside, &lock).unwrap();
    let err = r.refuses(&r.main, &["add", "x"]);
    assert!(
        err.contains("5w.lock is a symlink; 5w does not write through one — remove it (`rm "),
        "{err}"
    );
    assert!(!outside.exists());
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
    std::fs::remove_file(&lock).unwrap();

    // The missed-archive marker: read by doctor and every queue command.
    mkfifo(&r.main.join(".git/5w-missed-main"));
    for cmd in [&["doctor"][..], &["ready"], &["add", "y"]] {
        let o = r.cli_within(10, &r.main, cmd);
        assert!(o.status.success(), "{cmd:?}: {o:?}");
    }
}

#[test]
fn an_archive_that_cannot_write_the_archive_file_writes_nothing() {
    let r = Repo::new("archive-unwritable");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    // The archive's path is a directory: no file can land there, so neither
    // working file changes and the trunk does not move.
    std::fs::create_dir_all(r.main.join("DONE.md/inside")).unwrap();
    let (head, tasks) = (r.git(&r.main, &["rev-parse", "main"]), r.tasks());
    let err = r.refuses(&r.main, &["archive"]);
    assert!(err.contains("cannot write DONE.md"), "{err}");
    assert!(err.contains("nothing written"), "{err}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
    assert_eq!(r.tasks(), tasks);
    assert!(r.main.join("DONE.md/inside").is_dir());
    let stray = std::fs::read_dir(&r.main)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("5w-"))
        .collect::<Vec<_>>();
    assert!(stray.is_empty(), "{stray:?}");
}

#[test]
fn a_queue_tracked_as_a_symlink_refuses_writes_and_names_the_fix() {
    let r = Repo::new("symlinked-queue");
    r.ok(&r.main, &["add", "first"]);
    let (wt, local) = wt_with_local_queue_line(&r);
    link_queue(&r);
    let head = r.git(&r.main, &["rev-parse", "main"]);
    let err = r.refuses(&wt, &["add", "second"]);
    assert!(err.contains("TASKS.md is a symlink on main"), "{err}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
    assert!(r.main.join("TASKS.md").is_symlink());
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    // Reads refuse it too, with the same fix: read through, a link would show
    // whatever it points at.
    for cmd in [&["show", "1"][..], &["ls"], &["ready"]] {
        assert_eq!(r.refuses(&wt, cmd), err, "{cmd:?}");
    }

    // Typed in a worktree, the fix still lands in the checkout.
    follow_fix_in(&r, &wt, &err);
    assert_eq!(std::fs::read_to_string(wt.join("TASKS.md")).unwrap(), local);
    // The fix itself passes lint.
    r.ok(&r.main, &["lint", "--staged"]);
    r.git(&r.main, &["commit", "-qm", "queue back in place"]);
    r.ok(&r.main, &["add", "second"]);
    let entry = r.git(&r.main, &["ls-tree", "main", "TASKS.md"]);
    assert!(entry.starts_with("100644 "), "{entry}");
    assert!(r.tasks().contains("#2 second"), "{}", r.tasks());
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

#[test]
fn a_queue_symlink_to_a_non_queue_file_names_a_path_scoped_restore() {
    let r = Repo::new("symlinked-queue-source");
    r.ok(&r.main, &["add", "first"]);
    let (wt, local) = wt_with_local_queue_line(&r);
    // One commit points the link at a source file and adds another file.
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink("README", r.main.join("TASKS.md")).unwrap();
    std::fs::write(r.main.join("app.rs"), "fn main() {}\n").unwrap();
    r.git(&r.main, &["add", "TASKS.md", "app.rs"]);
    r.git(&r.main, &["commit", "-qm", "retarget", "--no-verify"]);
    let err = r.refuses(&wt, &["add", "second"]);
    assert!(err.contains("not a queue file"), "{err}");
    assert!(!err.contains("cp ") && !err.contains("revert"), "{err}");

    follow_fix_in(&r, &wt, &err);
    assert_eq!(std::fs::read_to_string(wt.join("TASKS.md")).unwrap(), local);
    assert!(!r.main.join("TASKS.md").is_symlink());
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "T  TASKS.md");
    r.ok(&r.main, &["lint", "--staged"]);
    r.git(&r.main, &["commit", "-qm", "queue back in place"]);
    assert!(r.main.join("app.rs").exists());
    r.ok(&r.main, &["add", "second"]);
    assert!(r.tasks().contains("#2 second"), "{}", r.tasks());
}

#[test]
fn a_queue_symlink_merged_from_a_side_branch_restores_the_trunk_queue() {
    let r = Repo::new("symlinked-queue-merged");
    merge_a_side_link(&r);
    let err = r.refuses(&r.main, &["add", "fourth"]);
    assert!(err.contains("~1 -- TASKS.md"), "{err}");
    follow_fix(&r, &err);
    r.ok(&r.main, &["lint", "--staged"]);
    r.git(&r.main, &["commit", "-qm", "queue back in place"]);
    r.ok(&r.main, &["lint", "HEAD"]);
    let tasks = r.tasks();
    for row in ["#1 first", "#2 second", "#3 third"] {
        assert!(tasks.contains(row), "{tasks}");
    }
    r.ok(&r.main, &["add", "fourth"]);
    assert!(r.tasks().contains("#4 fourth"), "{}", r.tasks());
    assert!(r.main.join("app.rs").exists());
}

#[test]
fn lint_judges_a_queue_link_made_a_file_against_the_file_before_the_link() {
    let r = Repo::new("lint-unlinked-queue");
    merge_a_side_link(&r);
    // The merge that took the link is flagged, as a commit making one is.
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(err.contains("makes it a symlink"), "{err}");
    // So is a merge whose resolution restores the stale file.
    r.git(&r.main, &["branch", "stale", "side~1"]);
    r.git(
        &r.main,
        &["merge", "-q", "--no-commit", "-s", "ours", "stale"],
    );
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["checkout", "side~1", "--", "TASKS.md"]);
    r.git(&r.main, &["commit", "-qm", "merge stale", "--no-verify"]);
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(err.contains("#3: deleted"), "{err}");
    r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);
    // The side commit's parent predates #3: restoring from it drops a row.
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["checkout", "side~1", "--", "TASKS.md"]);
    let err = r.fails(&r.main, &["lint", "--staged"]);
    assert!(err.contains("#3") && err.contains("deleted"), "{err}");
    r.git(&r.main, &["commit", "-qm", "stale restore", "--no-verify"]);
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(err.contains("#3") && err.contains("deleted"), "{err}");
}

#[test]
fn a_queue_symlink_set_by_a_root_commit_names_a_fix_by_hand() {
    let r = Repo::new("symlinked-queue-root");
    r.ok(&r.main, &["add", "first"]);
    // A new history whose first commit already tracks the link.
    r.git(&r.main, &["checkout", "-q", "--orphan", "fresh"]);
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink("README", r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "fresh", "--no-verify"]);
    r.git(&r.main, &["branch", "-M", "fresh", "main"]);
    let err = r.refuses(&r.main, &["add", "second"]);
    assert!(err.contains("by hand"), "{err}");
    assert!(!err.contains('`'), "{err}");
}

#[test]
fn a_queue_symlinked_only_in_the_checkout_refuses_writes() {
    let r = Repo::new("working-symlinked-queue");
    r.ok(&r.main, &["add", "first"]);
    let (wt, local) = wt_with_local_queue_line(&r);
    // TASKS.md stays a file on main; the checkout's copy is a link outside it.
    let outside = r.root.join("elsewhere.md");
    std::fs::copy(r.main.join("TASKS.md"), &outside).unwrap();
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink(&outside, r.main.join("TASKS.md")).unwrap();
    let before = std::fs::read_to_string(&outside).unwrap();
    let head = r.git(&r.main, &["rev-parse", "main"]);
    let err = r.refuses(&wt, &["add", "second"]);
    assert!(err.contains("TASKS.md in "), "{err}");
    assert!(
        err.contains(&format!("symlink to {}", outside.display())),
        "{err}"
    );
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), before);
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);

    follow_fix_in(&r, &wt, &err);
    assert_eq!(std::fs::read_to_string(wt.join("TASKS.md")).unwrap(), local);
    assert!(!r.main.join("TASKS.md").is_symlink());
    r.ok(&r.main, &["add", "second"]);
    assert_eq!(std::fs::read_to_string(&outside).unwrap(), before);
    assert!(r.tasks().contains("#2 second"), "{}", r.tasks());
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

#[test]
fn a_queue_or_archive_linked_outside_the_checkout_is_never_read() {
    for name in ["TASKS.md", "DONE.md"] {
        let r = Repo::new("queue-linked-outside");
        r.ok(&r.main, &["add", "first"]);
        let secret = secret_file(&r);
        let _ = std::fs::remove_file(r.main.join(name));
        std::os::unix::fs::symlink(&secret, r.main.join(name)).unwrap();
        never_shows_the_secret(&r);
        let err = r.refuses(&r.main, &["ls"]);
        assert!(err.contains(&format!("{name} in ")), "{name}: {err}");
        assert!(err.contains("is a symlink to"), "{name}: {err}");
        assert_eq!(std::fs::read_to_string(&secret).unwrap(), SECRET);
    }
}

#[test]
fn a_fifo_or_device_for_the_queue_or_archive_is_refused_not_waited_on() {
    for name in ["TASKS.md", "DONE.md"] {
        let r = Repo::new("queue-fifo");
        r.ok(&r.main, &["add", "first"]);
        let _ = std::fs::remove_file(r.main.join(name));
        mkfifo(&r.main.join(name));
        for cmd in [&["ls"][..], &["show", "1"], &["add", "x"]] {
            let err = refusal(&r.cli_within(10, &r.main, cmd), cmd);
            assert!(
                err.contains(&format!("{name} is not a regular file (a FIFO or device?)")),
                "{name} {cmd:?}: {err}"
            );
        }
        // /dev/zero would read forever: refused as a link, never opened.
        std::fs::remove_file(r.main.join(name)).unwrap();
        std::os::unix::fs::symlink("/dev/zero", r.main.join(name)).unwrap();
        let err = refusal(&r.cli_within(10, &r.main, &["ls"]), &["ls"]);
        assert!(err.contains("is a symlink to /dev/zero"), "{name}: {err}");
    }
}

#[test]
fn a_queue_over_its_size_cap_is_refused_in_one_line() {
    let r = Repo::new("queue-too-big");
    r.ok(&r.main, &["add", "first"]);
    // Sparse: 32 MB and one byte, nothing written to disk but its length.
    let f = std::fs::OpenOptions::new()
        .append(true)
        .open(r.main.join("TASKS.md"))
        .unwrap();
    f.set_len((32 << 20) + 1).unwrap();
    let err = refusal(&r.cli_within(10, &r.main, &["ls"]), &["ls"]);
    assert!(
        err.contains("TASKS.md is larger than the 32 MB 5w reads of it"),
        "{err}"
    );
}

#[test]
fn a_queue_read_through_a_symlinked_directory_is_refused() {
    let r = Repo::new("queue-read-linked-dir");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
        .unwrap()
        .replace("file = \"TASKS.md\"", "file = \"q/TASKS.md\"");
    std::fs::create_dir_all(r.main.join("q")).unwrap();
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["mv", "TASKS.md", "q/TASKS.md"]);
    r.git(&r.main, &["commit", "-qam", "queue in q"]);
    let outside = r.root.join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("TASKS.md"), SECRET).unwrap();
    std::fs::remove_dir_all(r.main.join("q")).unwrap();
    std::os::unix::fs::symlink(&outside, r.main.join("q")).unwrap();
    never_shows_the_secret(&r);
    let err = r.refuses(&r.main, &["ready"]);
    assert!(
        err.contains(
            "q is a symlink; 5w reads and writes q/TASKS.md only through real directories"
        ),
        "{err}"
    );
}

#[test]
fn a_queue_the_trunk_tracks_as_a_link_outside_is_never_read() {
    let r = Repo::new("queue-tracked-link-outside");
    r.ok(&r.main, &["add", "first"]);
    let secret = secret_file(&r);
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink(&secret, r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(&r.main, &["commit", "-qm", "link out", "--no-verify"]);
    never_shows_the_secret(&r);
    let err = r.refuses(&r.main, &["ls"]);
    assert!(err.contains("TASKS.md is a symlink on main"), "{err}");
    // With no checkout of the trunk, the commit's link text is refused alike.
    r.git(&r.main, &["checkout", "-q", "--detach"]);
    let err = r.refuses(&r.main, &["ls"]);
    assert!(err.contains("TASKS.md is a symlink on main"), "{err}");
}

/// Commit the queue as a symlink to `to`, with whatever else is staged.
fn commit_queue_link(r: &Repo, to: &std::path::Path) {
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink(to, r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(&r.main, &["commit", "-qm", "link", "--no-verify"]);
}

/// A queue linked to a `.md` file the trunk does not track: the fix the refusal
/// names restores the queue, and never copies or stages the file.
#[test]
fn the_fix_for_a_queue_linked_to_an_untracked_file_never_copies_it() {
    // Outside absolutely, by climbing, and through a link the checkout holds;
    // then in `.git` by name and by a chain, ignored, a loop, and nothing.
    for (i, to) in [
        "",
        "../secret.md",
        "up/secret.md",
        ".git/secret.md",
        "chain.md",
        "private.md",
        "TASKS.md",
        "missing.md",
    ]
    .iter()
    .enumerate()
    {
        let r = Repo::new(&format!("queue-link-untracked-{i}"));
        r.ok(&r.main, &["add", "first"]);
        let queue = r.tasks();
        let outside = r.main.parent().unwrap().join("secret.md");
        for f in [
            outside.clone(),
            r.main.join(".git/secret.md"),
            r.main.join("private.md"),
        ] {
            std::fs::write(f, "TOP SECRET\n").unwrap();
        }
        std::fs::write(r.main.join(".gitignore"), "private.md\n").unwrap();
        std::os::unix::fs::symlink("..", r.main.join("up")).unwrap();
        std::os::unix::fs::symlink(".git/secret.md", r.main.join("chain.md")).unwrap();
        r.git(&r.main, &["add", ".gitignore", "up", "chain.md"]);
        let to = match *to {
            "" => outside.as_path(),
            to => std::path::Path::new(to),
        };
        commit_queue_link(&r, to);
        let err = r.refuses(&r.main, &["add", "second"]);
        follow_fix(&r, &err);
        assert_eq!(r.tasks(), queue, "{to:?}: {err}");
        let staged = r.git(&r.main, &["show", ":TASKS.md"]);
        assert_eq!(staged.trim(), queue.trim(), "{to:?}: {err}");
        assert!(err.contains("no file main tracks"), "{to:?}: {err}");
        r.git(&r.main, &["commit", "-qm", "queue back in place"]);
        r.ok(&r.main, &["add", "second"]);
    }
}

/// The fix takes the queue the trunk tracks, never the file on disk: that one
/// can be another branch's, or be made a link once the refusal is printed.
#[test]
fn the_fix_for_a_linked_queue_copies_what_the_trunk_tracks_not_the_disk() {
    for detached in [false, true] {
        let r = Repo::new(&format!("queue-link-disk-{detached}"));
        r.ok(&r.main, &["add", "first"]);
        let queue = r.tasks();
        link_queue(&r);
        let secret = r.main.parent().unwrap().join("secret.md");
        std::fs::write(&secret, "TOP SECRET\n").unwrap();
        if detached {
            r.git(&r.main, &["checkout", "-q", "--detach"]);
        }
        let err = r.refuses(&r.main, &["add", "second"]);
        std::fs::remove_file(r.main.join("docs/TASKS.md")).unwrap();
        std::os::unix::fs::symlink(&secret, r.main.join("docs/TASKS.md")).unwrap();
        follow_fix(&r, &err);
        assert_eq!(r.tasks(), queue, "{err}");
        let staged = r.git(&r.main, &["show", ":TASKS.md"]);
        assert_eq!(staged.trim(), queue.trim(), "{err}");
    }
}

/// A tracked `.md` file that is no queue is not offered as one, and with the
/// trunk checked out nowhere the fix says where to run it.
#[test]
fn the_fix_for_a_queue_linked_to_a_tracked_document_restores_the_rows() {
    let r = Repo::new("queue-link-document");
    r.ok(&r.main, &["add", "first"]);
    let queue = r.tasks();
    commit_queue_link(&r, std::path::Path::new("PROTOCOL.md"));
    r.git(&r.main, &["checkout", "-q", "--detach"]);
    let err = r.refuses(&r.main, &["ls"]);
    assert!(err.contains("at the top of a checkout of main"), "{err}");
    r.git(&r.main, &["checkout", "-q", "main"]);
    let err = r.refuses(&r.main, &["ls"]);
    assert!(err.contains("not a queue file"), "{err}");
    follow_fix(&r, &err);
    assert_eq!(r.tasks(), queue, "{err}");
}

/// A link that reaches a tracked queue by another spelling of the checkout's
/// path, or through a linked folder in it, keeps the rows added since.
#[test]
fn the_fix_for_a_linked_queue_follows_the_link_to_the_tracked_file() {
    for through_alias in [true, false] {
        let r = Repo::new(&format!("queue-link-alias-{through_alias}"));
        r.ok(&r.main, &["add", "first"]);
        r.ok(&r.main, &["add", "second"]);
        let queue = r.tasks();
        std::fs::create_dir_all(r.main.join("docs")).unwrap();
        std::fs::copy(r.main.join("TASKS.md"), r.main.join("docs/TASKS.md")).unwrap();
        let alias = r.root.join("alias");
        std::os::unix::fs::symlink(&r.main, &alias).unwrap();
        std::os::unix::fs::symlink("docs", r.main.join("d")).unwrap();
        r.git(&r.main, &["add", "docs", "d"]);
        let to = match through_alias {
            true => alias.join("docs/TASKS.md"),
            false => PathBuf::from("d/TASKS.md"),
        };
        commit_queue_link(&r, &to);
        let moved = queue.replace("second", "second, edited since");
        std::fs::write(r.main.join("docs/TASKS.md"), &moved).unwrap();
        r.git(&r.main, &["commit", "-qam", "edit", "--no-verify"]);
        let err = r.refuses(&r.main, &["ls"]);
        follow_fix(&r, &err);
        assert_eq!(r.tasks(), moved, "{to:?}: {err}");
    }
}

#[test]
fn a_queue_links_text_is_printed_escaped() {
    let r = Repo::new("queue-link-text");
    r.ok(&r.main, &["add", "first"]);
    let text = "\x1b[2J\nfake line";
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink(text, r.main.join("TASKS.md")).unwrap();
    let err = r.refuses(&r.main, &["ls"]);
    assert!(err.contains("symlink to \\x1b[2J\\nfake line;"), "{err}");
    // Committed: to a file that is not a queue, and to one ending in .md,
    // whose path the fix quotes.
    for to in [text.to_string(), format!("{text}.md")] {
        std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
        std::os::unix::fs::symlink(&to, r.main.join("TASKS.md")).unwrap();
        r.git(&r.main, &["add", "TASKS.md"]);
        r.git(&r.main, &["commit", "-qm", "link", "--no-verify"]);
        for cmd in [&["ls"][..], &["add", "x"]] {
            let err = r.refuses(&r.main, cmd);
            assert!(!err.contains('\x1b'), "{to:?} {cmd:?}: {err:?}");
            assert!(err.contains("\\x1b[2J"), "{to:?} {cmd:?}: {err:?}");
        }
    }
}

#[test]
fn lint_reads_merge_head_only_as_a_regular_file() {
    let r = Repo::new("merge-head-oracle");
    r.ok(&r.main, &["add", "first"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    // A queue edit staged, or lint --staged returns before MERGE_HEAD is read.
    std::fs::write(
        r.main.join("TASKS.md"),
        r.tasks().replace("first", "first, edited"),
    )
    .unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let probe = r.root.join("probe");
    std::os::unix::fs::symlink(&probe, r.main.join(".git/MERGE_HEAD")).unwrap();
    let absent = r.cli(&r.main, &["lint", "--staged"]);
    std::fs::write(&probe, format!("{head}\n")).unwrap();
    let present = r.cli(&r.main, &["lint", "--staged"]);
    assert_eq!(
        (absent.status.code(), &absent.stdout, &absent.stderr),
        (present.status.code(), &present.stdout, &present.stderr)
    );
    std::fs::remove_file(r.main.join(".git/MERGE_HEAD")).unwrap();
    mkfifo(&r.main.join(".git/MERGE_HEAD"));
    let o = r.cli_within(10, &r.main, &["lint", "--staged"]);
    assert_eq!(o.status.code(), absent.status.code(), "{o:?}");
}

#[test]
fn lint_flags_a_queue_file_made_a_symlink() {
    let r = Repo::new("lint-symlinked-queue");
    r.ok(&r.main, &["add", "first"]);
    link_queue(&r);
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(
        err.contains("TASKS.md") && err.contains("makes it a symlink"),
        "{err}"
    );
}

#[test]
fn lint_flags_a_queue_symlink_pointed_elsewhere() {
    let r = Repo::new("lint-retargeted-queue");
    r.ok(&r.main, &["add", "first"]);
    link_queue(&r);
    // Retargeted at another file, the link shows no row change at all.
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink("README", r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(&r.main, &["commit", "-qm", "retarget", "--no-verify"]);
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(err.contains("points its symlink elsewhere"), "{err}");

    // The same change staged.
    std::fs::remove_file(r.main.join("TASKS.md")).unwrap();
    std::os::unix::fs::symlink(".5w.toml", r.main.join("TASKS.md")).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let err = r.fails(&r.main, &["lint", "--staged"]);
    assert!(err.contains("points its symlink elsewhere"), "{err}");
}

#[test]
fn a_queue_write_removes_a_private_index_a_killed_run_left() {
    let r = Repo::new("stale-private-index");
    // A killed run (say, at the pinentry during commit-tree) leaves its private
    // index in the git dir; the next write removes it under the lock.
    let stale = r.main.join(".git/5w-index-99999");
    std::fs::write(&stale, "stale\n").unwrap();
    // The user's look-alikes stay.
    let mine: Vec<_> = ["5w-index-mine", "5w-index-99999.bak", "5w-index-1-2"]
        .iter()
        .map(|n| r.main.join(".git").join(n))
        .collect();
    for m in &mine {
        std::fs::write(m, "mine\n").unwrap();
    }
    r.ok(&r.main, &["add", "first"]);
    assert!(r.tasks().contains("#1 first"));
    assert!(!stale.exists());
    assert!(mine.iter().all(|m| m.exists()));
}

#[test]
fn an_archive_whose_checkout_index_is_locked_says_it_committed_and_keeps_a_hand_line() {
    let r = Repo::new("archive-index-locked");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    // A hand line of the checkout's own, away from the rows.
    let t = r.tasks().replacen("# Tasks\n", "# Tasks\n\nmy note\n", 1);
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    // A temporary file a killed run left in the git dir goes under the lock.
    let stale = r.main.join(".git/5w-write-99999-0-TASKS.md");
    std::fs::write(&stale, "stale\n").unwrap();
    // One of the user's that only looks alike stays.
    let mine = r.main.join(".git/5w-write-mine-TASKS.md");
    std::fs::write(&mine, "mine\n").unwrap();
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    let head = r.git(&r.main, &["rev-parse", "main"]);

    let err = r.lands_behind(&r.main, &["archive"]);
    assert_ne!(r.git(&r.main, &["rev-parse", "main"]), head);
    assert!(
        err.contains("committed #1 to main, but the checkout was not updated"),
        "{err}"
    );
    // A diff can meet the hand line: the remedy named is a write.
    assert!(
        err.contains("any 5w edit") && !err.contains("git -C") && !err.contains("--3way"),
        "{err}"
    );
    assert!(!stale.exists() && mine.exists());
    assert!(r.tasks().contains("#1 first") && r.tasks().contains("my note"));

    // Following it once the lock is gone catches the checkout up to main and
    // keeps the hand line.
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #1"), "{out}");
    let t = r.tasks();
    assert!(!t.contains("#1 first") && t.contains("my note"), "{t}");
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert!(done.contains("- [x] #1 first"), "{done}");
    assert_eq!(r.git(&r.main, &["diff", "--cached", "--name-only"]), "");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), " M TASKS.md");
}

#[test]
fn a_missed_first_archive_reads_each_row_once_and_the_next_write_catches_it_up() {
    let r = Repo::new("first-archive-behind");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();

    // Nothing edited there: reads take main's copy, which has #1 once.
    let out = r.ok(&r.main, &["ready"]);
    assert!(!out.contains("behind"), "{out}");
    // With a hand edit they take the checkout's, whose queue still has #1; it is
    // not read from main's new archive as well.
    let t = r.tasks().replacen("# Tasks\n", "# Tasks\n\nmy note\n", 1);
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let out = r.ok(&r.main, &["ready"]);
    assert!(
        out.contains("edited by hand") && out.contains("(lacks main's #1)"),
        "{out}"
    );

    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #1"), "{out}");
    let out = r.ok(&r.main, &["ready"]);
    assert!(!out.contains("behind"), "{out}");
    // The archive arrives whole, its heading too.
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), " M TASKS.md");
    assert!(r.tasks().contains("my note") && !r.tasks().contains("#1 first"));
    assert!(!r.main.join(".git/5w-missed-main").exists());
    assert!(!r.main.join(".git/5w-behind-main").exists());
}

#[test]
fn an_archived_row_reworded_in_a_checkout_that_missed_it_is_read_once() {
    let r = Repo::new("first-archive-reworded");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let t = r.tasks().replace("#1 first", "#1 first, reworded");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();

    // Main has #1 in the archive, the checkout its own #1 in the queue.
    let out = r.ok(&r.main, &["ready"]);
    assert!(out.contains("(differs on #1)"), "{out}");
    r.ok(&r.main, &["add", "third"]);
    let out = r.ok(&r.main, &["ready"]);
    assert!(
        out.contains("#3 third") && out.contains("(differs on #1)"),
        "{out}"
    );
    assert!(r.tasks().contains("#1 first, reworded"), "{}", r.tasks());
    let main = |f: &str| r.git(&r.main, &["show", &format!("main:{f}")]);
    assert!(!main("TASKS.md").contains("#1 first") && main("DONE.md").contains("#1 first"));
}

#[test]
fn an_archived_row_reworded_in_the_checkout_is_not_archived_a_second_time() {
    let r = Repo::new("archive-twice");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let t = r.tasks().replace("#1 first", "#1 first, reworded");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    // A write takes main's archive in and leaves the row edited by hand.
    r.ok(&r.main, &["add", "third"]);
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        out.contains("settle #1 by hand") && !out.contains("5w archive"),
        "{out}"
    );

    let head = r.git(&r.main, &["rev-parse", "main"]);
    let out = r.ok(&r.main, &["archive"]);
    assert!(
        out.contains("#1 already in DONE.md and still closed in the checkout's TASKS.md")
            && out.contains("settle #1 by hand, `git -C "),
        "{out}"
    );
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert_eq!(done.matches("#1 first").count(), 1, "{done}");
    assert!(r.tasks().contains("#1 first, reworded"), "{}", r.tasks());
    // Another closed row still goes, and every command still reads the queue.
    r.ok(&r.main, &["done", "2", "--self"]);
    let out = r.ok(&r.main, &["archive"]);
    assert!(out.contains("archived 1"), "{out}");
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert!(
        done.contains("#2 second") && !done.contains("reworded"),
        "{done}"
    );
    r.ok(&r.main, &["ready"]);
}

#[test]
fn a_hand_row_staged_on_an_index_left_behind_is_caught_up_by_the_steps_named() {
    let r = Repo::new("behind-staged-hand-row");
    r.ok(&r.main, &["add", "first"]);
    let t = r.tasks().replace("## Done", "- [ ] #9 by hand\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    let err = r.lands_behind(&r.main, &["set", "1", "level", "3"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    assert!(!err.contains("apply"), "{err}");
    // The steps in the order named: what is staged is dropped, then a write.
    follow_fix(&r, &err[err.find("do not repeat").unwrap()..]);
    assert!(err.contains("; then any 5w edit"), "{err}");
    let out = r.ok(&r.main, &["add", "second"]);
    assert!(out.contains("checkout caught up: #1"), "{out}");
    let t = r.tasks();
    assert!(t.contains("#9 by hand") && t.contains("!3"), "{t}");
    assert_eq!(r.git(&r.main, &["diff", "--cached", "--name-only"]), "");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(!out.contains("behind") && !out.contains("missed"), "{out}");
}

#[test]
fn a_write_killed_once_the_trunk_moved_leaves_the_checkout_known_to_be_behind() {
    let r = Repo::new("behind-killed");
    r.ok(&r.main, &["add", "first"]);
    let (path, _) = recording_git(&r.root);
    let script = r.root.join("recording-git/git");
    let text = std::fs::read_to_string(&script).unwrap();
    let (head, exec) = text.split_once("\nexec ").unwrap();
    let text = format!(
        "{head}\ncase \"$*\" in *' update-ref '*refs/heads/main*) {}; kill -9 $PPID; exit;; esac\nexec {exec}",
        exec.trim_end()
    );
    std::fs::write(&script, text).unwrap();
    let mut c = Command::new(bin5w());
    c.args(["add", "second"]).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.env("PATH", path).output().unwrap();
    assert!(!o.status.success());
    assert!(
        r.git(&r.main, &["show", "main:TASKS.md"])
            .contains("#2 second"),
        "{o:?}"
    );

    // Edited by hand after it, only a marker can tell.
    let t = r.tasks().replacen("# Tasks\n", "# Tasks\n\nmy note\n", 1);
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let out = r.fails(&r.main, &["doctor"]);
    assert!(out.contains("(lacks main's #2)"), "{out}");
    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #2"), "{out}");
    assert!(r.tasks().contains("#2 second") && r.tasks().contains("my note"));
}

/// #246: the hook of a commit made meanwhile finds the markers before the trunk has
/// moved, when they read as left over, and leaves them to the write that has the lock.
#[test]
fn the_hook_leaves_the_markers_of_a_write_under_way() {
    let r = Repo::new("behind-hook-race");
    r.ok(&r.main, &["add", "first"]);
    let (path, _) = recording_git(&r.root);
    let script = r.root.join("recording-git/git");
    let ran = r.root.join("hook-ran");
    let text = std::fs::read_to_string(&script).unwrap().replace(
        "\nexec ",
        &format!(
            "\ncase \"$*\" in *' update-ref '*refs/heads/main*) (cd '{}' && 5w lint --staged && [ -e .git/5w-behind-main ] && [ -e .git/5w-missed-main ] && touch '{}');; esac\nexec ",
            r.main.display(),
            ran.display()
        ),
    );
    std::fs::write(&script, text).unwrap();
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    let mut c = Command::new(bin5w());
    c.args(["add", "second"]).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.env("PATH", path).output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success() && ran.exists(), "{o:?}");
    assert!(err.contains("but the checkout was not updated"), "{err}");
    for m in ["behind", "missed"] {
        assert!(
            r.main.join(format!(".git/5w-{m}-main")).exists(),
            "{m}: {err}"
        );
    }
}

/// #246: with the lock taken, a marker left over stays as it is, and so does the
/// verdict on what is staged; once it is free, the hook clears it.
#[test]
fn the_hook_touches_no_marker_while_the_lock_is_taken() {
    let r = Repo::new("behind-hook-lock");
    r.ok(&r.main, &["add", "first"]);
    let tip = r.git(&r.main, &["rev-parse", "main"]);
    let markers = ["behind", "missed"].map(|m| r.main.join(format!(".git/5w-{m}-main")));
    let text = format!("{tip} {tip}\n");
    for m in &markers {
        std::fs::write(m, &text).unwrap();
    }
    let lock = std::fs::File::open(r.main.join(".git/5w.lock")).unwrap();
    lock.lock().unwrap();
    r.ok(&r.main, &["lint", "--staged"]);
    for m in &markers {
        assert_eq!(std::fs::read_to_string(m).unwrap(), text);
    }
    // Not by closing it: a child another test is starting may hold a copy.
    lock.unlock().unwrap();
    r.ok(&r.main, &["lint", "--staged"]);
    assert!(markers.iter().all(|m| !m.exists()));

    // A copy that is behind is refused all the same.
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["set", "1", "level", "2"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let t = r.tasks().replace("# Tasks\n", "# Tasks\n\nmy note\n");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let read = || markers.each_ref().map(|m| std::fs::read(m).ok());
    let before = read();
    let lock = std::fs::File::open(r.main.join(".git/5w.lock")).unwrap();
    lock.lock().unwrap();
    let held = r.fails(&r.main, &["lint", "--staged"]);
    assert!(held.contains("it undoes main's #1"), "{held}");
    assert_eq!(read(), before);
    lock.unlock().unwrap();
    assert_eq!(r.fails(&r.main, &["lint", "--staged"]), held);
}

#[test]
fn an_archived_row_still_staged_is_named_as_staged() {
    let r = Repo::new("archive-twice-staged");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    // A hand row of its own keeps the index as it is staged.
    let t = r.tasks().replace("## Done", "- [ ] #9 by hand\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    r.ok(&r.main, &["add", "third"]);
    // Something closed on main, or there is nothing to run for.
    r.ok(&r.main, &["done", "10", "--self"]);
    let out = r.ok(&r.main, &["archive"]);
    assert!(
        out.contains("#1 already in DONE.md and still closed in the staged TASKS.md")
            && out.contains(" diff --cached main "),
        "{out}"
    );
    let staged = r.git(&r.main, &["show", ":TASKS.md"]);
    assert!(staged.contains("#1 first"), "{staged}");
}

#[test]
fn a_write_leaves_no_marker_where_the_checkout_took_it_nor_a_directory_in_its_place() {
    let r = Repo::new("behind-marker-gone");
    let markers = ["behind", "missed"].map(|m| r.main.join(format!(".git/5w-{m}-main")));
    r.ok(&r.main, &["add", "first"]);
    assert!(markers.iter().all(|m| !m.exists()));
    for m in &markers {
        std::fs::create_dir(m).unwrap();
    }
    r.ok(&r.main, &["add", "second"]);
    assert!(markers.iter().all(|m| !m.exists()));
}

#[test]
fn a_commit_over_a_missed_first_archive_does_not_delete_the_archive() {
    let r = Repo::new("first-archive-commit");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["hook", "install"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    // The checkout's index still holds the queue before the archive, and no
    // archive: committed as it stands, it would take DONE.md off main and put
    // #1 back in TASKS.md.
    assert_eq!(
        r.git(&r.main, &["status", "--porcelain", "--", "DONE.md"]),
        "D  DONE.md"
    );
    let commit = |args: &[&str]| {
        let mut c = Command::new("git");
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    // The queue files alone pass every other rule: the hook refuses the move back
    // and names the diff that catches the checkout up.
    let (ok, err) = commit(&["commit", "-qm", "wip"]);
    assert!(!ok, "{err}");
    assert!(
        err.contains("#1: archived in DONE.md, back in TASKS.md") && err.contains("apply --cached"),
        "{err}"
    );
    std::fs::write(r.main.join("README"), "changed\n").unwrap();
    let (ok, err) = commit(&["commit", "-qam", "unrelated"]);
    assert!(!ok && err.contains("back in TASKS.md"), "{err}");
    assert!(
        r.git(&r.main, &["ls-tree", "--name-only", "main"])
            .contains("DONE.md")
    );
    let out = String::from_utf8_lossy(&r.cli(&r.main, &["doctor"]).stdout).to_string();
    assert!(
        out.contains("missed a commit to main") && out.contains("apply --cached"),
        "{out}"
    );

    // A commit that skipped the hook is caught by linting it.
    let (ok, err) = commit(&[
        "commit",
        "-qm",
        "wip",
        "--no-verify",
        "--",
        "DONE.md",
        "TASKS.md",
    ]);
    assert!(ok, "{err}");
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(
        err.contains("#1: archived in DONE.md, back in TASKS.md"),
        "{err}"
    );
}

#[test]
fn a_commit_over_a_missed_later_archive_is_refused_by_the_hook() {
    let r = Repo::new("later-archive-commit");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    r.ok(&r.main, &["hook", "install"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let marker = r.main.join(".git/5w-missed-main");
    assert!(marker.exists());
    let commit = |args: &[&str]| {
        let mut c = Command::new("git");
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    // DONE.md is still there: only the marker tells the hook this is the missed
    // archive and not an unarchive.
    for args in [&["commit", "-qm", "wip"][..], &["commit", "-qam", "wip"]] {
        let (ok, err) = commit(args);
        assert!(!ok, "{args:?}: {err}");
        assert!(
            err.contains("#2: archived in DONE.md, back in TASKS.md")
                && err.contains("missed a commit to main")
                && err.contains("apply --cached"),
            "{err}"
        );
    }
    assert!(
        r.git(&r.main, &["show", "main:DONE.md"])
            .contains("#2 second")
    );

    // The next write catches the checkout up and removes the marker.
    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #2"), "{out}");
    assert!(!marker.exists());
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

#[test]
fn a_checkout_fixed_by_hand_after_a_missed_archive_can_unarchive() {
    let r = Repo::new("missed-archive-fixed-by-hand");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    r.ok(&r.main, &["hook", "install"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let marker = r.main.join(".git/5w-missed-main");
    assert!(marker.exists());

    // Doctor names the fix while the checkout is behind, and writes nothing.
    let out = r.fails(&r.main, &["doctor"]);
    assert!(
        out.contains("missed a commit to main") && out.contains("apply --cached"),
        "{out}"
    );
    assert!(marker.exists());

    // The checkout fixed by hand: doctor notes the marker left over, and leaves
    // it for a write or the hook.
    r.git(
        &r.main,
        &[
            "restore",
            "--staged",
            "--worktree",
            "--source=HEAD",
            "--",
            "TASKS.md",
            "DONE.md",
        ],
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        !out.contains("missed a commit") && out.contains("marker for main is left over"),
        "{out}"
    );
    assert!(marker.exists());

    // A deliberate unarchive staged over the fixed checkout passes the hook,
    // which removes the marker: #2, the row the missed archive moved, is in
    // DONE.md as main has it.
    let row = "- [x] #1 first via:self";
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert!(done.contains(row), "{done}");
    std::fs::write(
        r.main.join("DONE.md"),
        done.replace(&format!("{row}\n"), ""),
    )
    .unwrap();
    let tasks = r
        .tasks()
        .replace("## Done\n\n", &format!("## Done\n\n{row}\n"));
    std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
    r.git(&r.main, &["add", "TASKS.md", "DONE.md"]);
    let mut c = Command::new("git");
    c.args(["commit", "-qm", "chore(tasks): unarchive #1"])
        .current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(!marker.exists());
    r.ok(&r.main, &["lint", "HEAD"]);
}

#[test]
fn a_row_staged_over_a_missed_archive_keeps_the_hook_refusing() {
    let r = Repo::new("missed-archive-new-row");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    r.ok(&r.main, &["hook", "install"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let marker = r.main.join(".git/5w-missed-main");

    // A new row staged by hand changes the index, not #2, which the checkout
    // still has back in the queue: the marker stands.
    let tasks = r
        .tasks()
        .replace("## Open\n\n", "## Open\n\n- [ ] #3 third\n");
    assert!(tasks.contains("#3 third"), "{tasks}");
    std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let mut c = Command::new("git");
    c.args(["commit", "-qm", "add third"]).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    assert!(
        err.contains("#2: archived in DONE.md, back in TASKS.md")
            && err.contains("missed a commit to main"),
        "{err}"
    );
    assert!(marker.exists());
    assert!(
        r.git(&r.main, &["show", "main:DONE.md"])
            .contains("#2 second")
    );
}

#[test]
fn a_write_over_a_staged_row_keeps_the_marker_of_the_archive_the_index_missed() {
    let r = Repo::new("missed-archive-staged-write");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    r.ok(&r.main, &["hook", "install"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    let tasks = r
        .tasks()
        .replace("## Open\n\n", "## Open\n\n- [ ] #3 third\n");
    std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);

    // The write updates the index, on top of what is staged: #2 is still in its
    // queue, so the marker stands and the hook still reads it as the miss.
    r.ok(&r.main, &["add", "fourth"]);
    let staged = r.git(&r.main, &["show", ":TASKS.md"]);
    assert!(
        staged.contains("#2 second") && staged.contains("#4 fourth"),
        "{staged}"
    );
    assert!(r.main.join(".git/5w-missed-main").exists());
    let mut c = Command::new("git");
    c.args(["commit", "-qm", "wip"]).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "{err}");
    assert!(
        err.contains("#2: archived in DONE.md, back in TASKS.md")
            && err.contains("missed a commit to main"),
        "{err}"
    );
}

#[test]
fn an_older_queue_staged_on_purpose_is_not_undone_by_a_write() {
    let r = Repo::new("queue-staged-back");
    for i in 1..=17 {
        r.ok(&r.main, &["add", &format!("task {i}")]);
    }
    r.git(&r.main, &["checkout", "-q", "main~15", "--", "TASKS.md"]);
    assert!(!r.tasks().contains("#17 "), "{}", r.tasks());

    let out = r.ok(&r.main, &["add", "last"]);
    assert!(!out.contains("caught up"), "{out}");
    let staged = r.git(&r.main, &["show", ":TASKS.md"]);
    for t in [r.tasks(), staged] {
        assert!(t.contains("#18 last") && !t.contains("#17 "), "{t}");
    }
    assert!(
        r.git(&r.main, &["show", "main:TASKS.md"])
            .contains("#17 task 17")
    );
}

#[test]
fn a_checkout_index_update_that_fails_changes_neither_queue_entry() {
    let r = Repo::new("index-both-or-neither");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    // A git that refuses to stage the archive in the checkout's own index: an
    // update of both entries that takes the queue's alone leaves #1 in neither.
    let real = Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real = String::from_utf8_lossy(&real.stdout).trim().to_string();
    let dir = r.root.join("fake-git");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("git"),
        format!(
            "#!/bin/sh\n\
             if [ -z \"$GIT_INDEX_FILE\" ]; then case \" $* \" in *\" update-index \"*)\n\
             case \" $* \" in *\" --index-info \"*) in=$(cat)\n\
             case $in in *DONE.md*) echo 'busy' >&2; exit 1;; esac\n\
             printf '%s\\n' \"$in\" | exec {real} \"$@\";;\n\
             *DONE.md*) echo 'busy' >&2; exit 1;; esac;; esac; fi\n\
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
    c.args(["archive"]).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("PATH", format!("{}:{}", dir.display(), path_with_5w()));
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(o.status.success(), "{err}");
    assert!(err.contains("committed #1 to main"), "{err}");

    // Neither entry moved, so the fix's diff applies to both.
    follow_fix(&r, &err);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

#[test]
fn a_write_after_a_locked_index_catches_the_checkout_up_to_the_trunk() {
    let r = Repo::new("catch-up");
    r.ok(&r.main, &["add", "first"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    let err = r.lands_behind(&r.main, &["add", "second"]);
    assert!(err.contains("committed #2 to main"), "{err}");
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    // A hand line of the checkout's own stays.
    let t = r.tasks().replacen("# Tasks\n", "# Tasks\n\nmy note\n", 1);
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();

    // The next write puts the row the checkout missed back in before its own
    // edit: nothing staged or working reads as a revert of #2.
    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #2"), "{out}");
    let t = r.tasks();
    assert!(
        t.contains("#1 first") && t.contains("#2 second") && t.contains("#3 third"),
        "{t}"
    );
    assert!(t.contains("my note"), "{t}");
    r.ok(&r.main, &["lint", "--staged"]);
    assert_eq!(r.git(&r.main, &["diff", "--cached", "--name-only"]), "");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), " M TASKS.md");

    // Caught up, the next write says nothing of it.
    let out = r.ok(&r.main, &["add", "fourth"]);
    assert!(!out.contains("caught up"), "{out}");
}

#[test]
fn catching_the_checkout_up_moves_a_row_the_missed_archive_moved() {
    let r = Repo::new("catch-up-archive");
    r.ok(&r.main, &["add", "zero"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    // A peer's uncommitted row stays uncommitted.
    let t = r.tasks().replace("## Done", "- [ ] #9 peer\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["archive"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();

    let out = r.ok(&r.main, &["add", "second"]);
    assert!(out.contains("checkout caught up: #2"), "{out}");
    r.ok(&r.main, &["lint", "--staged"]);
    let t = r.tasks();
    assert!(!t.contains("#2 first") && t.contains("#9 peer"), "{t}");
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert!(done.contains("- [x] #2 first"), "{done}");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), " M TASKS.md");
}

#[test]
fn catching_the_checkout_up_leaves_a_row_edited_there_by_hand() {
    let r = Repo::new("catch-up-edited");
    r.ok(&r.main, &["add", "first"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["done", "1", "--self"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    // The checkout's #1 is edited by hand after the missed commit.
    let t = r.tasks().replace("#1 first", "#1 first, reworded");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();

    let out = r.ok(&r.main, &["add", "second"]);
    assert!(
        out.contains("differs on #1") && !out.contains("caught up"),
        "{out}"
    );
    // The index takes the trunk's #1; the working file keeps the hand edit.
    r.ok(&r.main, &["lint", "--staged"]);
    assert_eq!(r.git(&r.main, &["diff", "--cached", "--name-only"]), "");
    let t = r.tasks();
    assert!(
        t.contains("- [ ] #1 first, reworded") && t.contains("#2 second"),
        "{t}"
    );
}

/// The one fix `text` names between backticks.
fn fix_in(text: &str) -> String {
    let at = text.find("`git -C ").unwrap_or_else(|| panic!("{text}"));
    text[at + 1..].split('`').next().unwrap().to_string()
}

#[test]
fn edits_from_a_sandbox_that_cannot_write_the_checkout_are_read_back_and_one_fix_covers_them() {
    let r = Repo::new("checkout-read-only");
    r.ok(&r.main, &["add", "first", "branch:s/old"]);
    r.ok(&r.main, &["wt", "new", "s/new"]);
    let wt = r.wt("s/new");
    r.commit_in(&wt, "work", "done\n");
    let before = r.tasks();
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&wt, &["set", "1", "branch", "s/new"]);
        r.lands_behind(&wt, &["add", "second"]);
        // The checkout never got #2, and an edit of it still works.
        let last = r.lands_behind(&wt, &["set", "2", "level", "3"]);
        assert_eq!(r.tasks(), before);

        let out = r.ok(&wt, &["show", "1"]);
        assert!(out.contains("s/new") && !out.contains("s/old"), "{out}");
        assert!(!out.contains("behind"), "{out}");
        let out = r.ok(&wt, &["ready"]);
        assert!(out.contains("#2 !3") && out.contains("second"), "{out}");
        // Said again, an edit is no failure and no second commit.
        let head = r.git(&r.main, &["rev-parse", "main"]);
        r.ok(&wt, &["set", "2", "level", "3"]);
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
        r.ok(&wt, &["submit", "1", "s/new"]);

        // Doctor notes it, with the command the last edit named.
        let out = r.ok(&wt, &["doctor"]);
        assert!(out.contains("TASKS.md is behind main in "), "{out}");
        assert_eq!(fix_in(&out), fix_in(&last));
    }
    let out = r.ok(&r.main, &["doctor"]);
    follow_fix(&r, &format!("`{}`", fix_in(&out)));
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    assert!(r.tasks().contains("#2 second"));
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        !out.contains("behind") && out.contains("marker for main is left over"),
        "{out}"
    );
    r.ok(&r.main, &["add", "third"]);
    assert!(!r.main.join(".git/5w-behind-main").exists());
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    r.lint_history();
}

#[test]
fn a_write_that_can_reach_a_checkout_left_behind_catches_it_up() {
    let r = Repo::new("read-only-caught-up");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["add", "second"]);
        r.lands_behind(&r.main, &["archive"]);
        r.ok(&r.main, &["ready"]);
    }
    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #1, #2"), "{out}");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    assert!(!r.main.join(".git/5w-behind-main").exists());

    // An edit that changes no row writes the missed ones too.
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["set", "2", "level", "2"]);
    }
    let out = r.ok(&r.main, &["set", "2", "level", "2"]);
    assert!(out.contains("checkout caught up: #2"), "{out}");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

/// `git <args>` in the trunk checkout, hooks and all: whether it passed, and stderr.
fn commits(r: &Repo, args: &[&str]) -> (bool, String) {
    let mut c = Command::new("git");
    c.args(args).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    (o.status.success(), err)
}

/// A checkout with the hook that missed `set 1 branch s/new`, and tracks `f`.
fn missed_a_branch(name: &str) -> Repo {
    let r = Repo::new(name);
    r.commit_in(&r.main, "f", "a\n");
    r.ok(&r.main, &["add", "first", "branch:s/old"]);
    r.ok(&r.main, &["hook", "install"]);
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["set", "1", "branch", "s/new"]);
    }
    assert!(r.tasks().contains("s/old"), "{}", r.tasks());
    r
}

#[test]
fn the_hook_refuses_the_old_queue_a_checkout_left_behind_would_commit() {
    for staged in [false, true] {
        let r = missed_a_branch("behind-commit");
        let head = r.git(&r.main, &["rev-parse", "main"]);
        if staged {
            r.git(&r.main, &["add", "TASKS.md"]);
        }
        let how = if staged { "-qm" } else { "-qam" };
        let (ok, err) = commits(&r, &["commit", how, "chore(tasks): set #1 title"]);
        assert!(!ok, "{how}: {err}");
        assert!(
            err.contains("TASKS.md is an older copy of main's,")
                && err.contains("it undoes main's #1 — `git -C "),
            "{how}: {err}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);

        // The command it names, run once, covers the files and what is staged.
        follow_fix(&r, &err);
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "", "{how}");
        std::fs::write(r.main.join("f"), "b\n").unwrap();
        let (ok, err) = commits(&r, &["commit", "-qam", "edit f"]);
        assert!(ok, "{how}: {err}");
        let queue = r.git(&r.main, &["show", "main:TASKS.md"]);
        assert!(
            queue.contains("s/new") && !queue.contains("s/old"),
            "{queue}"
        );
        assert_eq!(r.git(&r.main, &["show", "main:f"]), "b");
        // Caught up, the hook removed the markers.
        assert!(!r.main.join(".git/5w-behind-main").exists());
        assert!(!r.main.join(".git/5w-missed-main").exists());
    }
}

#[test]
fn an_old_queue_left_staged_is_refused_after_the_files_have_caught_up() {
    let r = missed_a_branch("behind-staged");
    r.git(&r.main, &["add", "TASKS.md"]);
    // The files alone put right: the marker that tells of them goes, not what
    // it says of the index.
    follow_fix(&r, "`git show main:TASKS.md > TASKS.md`");
    for _ in 0..2 {
        let (ok, err) = commits(&r, &["commit", "-qm", "wip"]);
        assert!(
            !ok && err.contains("TASKS.md is an older copy of main's,")
                && err.contains("apply --cached"),
            "{err}"
        );
    }
    let (_, err) = commits(&r, &["commit", "-qm", "wip"]);
    follow_fix(&r, &err);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    std::fs::write(r.main.join("f"), "b\n").unwrap();
    let (ok, err) = commits(&r, &["commit", "-qam", "edit f"]);
    assert!(ok, "{err}");
    assert!(r.git(&r.main, &["show", "main:TASKS.md"]).contains("s/new"));
}

#[test]
fn the_hook_refuses_an_old_queue_edited_by_hand_and_the_edit_survives_the_fix() {
    for staged in [false, true] {
        let r = missed_a_branch("behind-commit-edited");
        let t = r.tasks().replace("## Done", "- [ ] #9 by hand\n\n## Done");
        std::fs::write(r.main.join("TASKS.md"), t).unwrap();
        if staged {
            r.git(&r.main, &["add", "TASKS.md"]);
        }
        let how = if staged { "-qm" } else { "-qam" };
        let (ok, err) = commits(&r, &["commit", how, "add #9"]);
        assert!(
            !ok && err.contains("TASKS.md is an older copy of main's, edited by hand,")
                && err.contains("it undoes main's #1 — ")
                && err.contains("any 5w edit made where that checkout can be written"),
            "{how}: {err}"
        );

        // What was staged is dropped first: a write leaves an edited index alone.
        assert_eq!(err.contains(" reset -q -- TASKS.md`"), staged, "{err}");
        if staged {
            follow_fix(&r, &err);
        }
        let out = r.ok(&r.main, &["set", "1", "level", "3"]);
        assert!(out.contains("checkout caught up: #1"), "{out}");
        let (ok, err) = commits(&r, &["commit", "-qam", "add #9"]);
        assert!(ok, "{how}: {err}");
        let queue = r.git(&r.main, &["show", "main:TASKS.md"]);
        assert!(
            queue.contains("s/new") && queue.contains("#9 by hand"),
            "{queue}"
        );
    }
}

#[test]
fn an_edit_staged_on_an_old_queue_is_refused_after_a_write_caught_the_files_up() {
    let r = missed_a_branch("behind-staged-write");
    let t = r.tasks().replace("## Done", "- [ ] #9 by hand\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    // The write leaves an index with an edit of its own as it is, but for its row.
    let out = r.ok(&r.main, &["add", "second"]);
    assert!(out.contains("checkout caught up: #1"), "{out}");
    let staged = r.git(&r.main, &["show", ":TASKS.md"]);
    assert!(
        staged.contains("s/old") && staged.contains("#9 by hand"),
        "{staged}"
    );

    let (ok, err) = commits(&r, &["commit", "-qm", "wip"]);
    assert!(
        !ok && err.contains("TASKS.md is an older copy of main's, edited by hand,")
            && err.contains("it undoes main's #1 — `git -C "),
        "{err}"
    );
    follow_fix(&r, &err);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), " M TASKS.md");
    let t = r.tasks();
    assert!(t.contains("s/new") && t.contains("#9 by hand"), "{t}");
}

#[test]
fn text_staged_on_an_old_queue_that_the_files_lack_is_named_before_it_is_dropped() {
    // Prose outside any row; the file is then put right without it.
    let r = missed_a_branch("behind-staged-prose");
    let t = r
        .tasks()
        .replace("## Open\n", "## Open\n\nkeep this note\n");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    follow_fix(&r, "`git show main:TASKS.md > TASKS.md`");
    let (ok, err) = commits(&r, &["commit", "-qm", "wip"]);
    assert!(
        !ok && err.contains("has text as the files do not: `git -C ")
            && err.contains(" diff --cached -- TASKS.md` shows it")
            && !err.contains("no line of which the files lack"),
        "{err}"
    );
    // Kept in the file, it is dropped from the index without a loss.
    let t = r
        .tasks()
        .replace("## Open\n", "## Open\n\nkeep this note\n");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let (ok, err) = commits(&r, &["commit", "-qm", "wip"]);
    assert!(
        !ok && err.contains("no line of which the files lack"),
        "{err}"
    );
    follow_fix(&r, &err);
    let (ok, err) = commits(&r, &["commit", "-qam", "a note"]);
    assert!(ok, "{err}");
    let queue = r.git(&r.main, &["show", "main:TASKS.md"]);
    assert!(
        queue.contains("s/new") && queue.contains("keep this note"),
        "{queue}"
    );
}

/// The working file a plain old copy again, the edit only staged: the steps, in
/// the order named, catch the file up and keep the edit.
#[test]
fn an_edit_staged_over_a_plain_old_file_survives_the_steps_in_their_order() {
    let r = missed_a_branch("behind-staged-only");
    let old = r.tasks();
    let edited = old.replace("## Done", "- [ ] #9 by hand\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), edited).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    std::fs::write(r.main.join("TASKS.md"), old).unwrap();

    let err = r.fails(&r.main, &["lint", "--staged"]);
    let steps: Vec<&str> = err.split('`').skip(1).step_by(2).collect();
    let [apply, show, reset, ..] = steps[..] else {
        panic!("{err}")
    };
    assert!(
        err.contains("` catches the files up; then what is staged there has #9 as")
            && apply.contains(" apply")
            && show.contains(" diff --cached ")
            && reset.contains(" reset -q "),
        "{err}"
    );
    follow_fix(&r, &format!("`{apply}`"));
    let t = r.tasks();
    assert!(t.contains("s/new"), "{t}");
    let t = t.replace("## Done", "- [ ] #9 by hand\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    follow_fix(&r, &format!("`{reset}`"));
    let (ok, err) = commits(&r, &["commit", "-qam", "chore(tasks): add #9"]);
    assert!(ok, "{err}");
    let queue = r.git(&r.main, &["show", "main:TASKS.md"]);
    assert!(
        queue.contains("s/new") && queue.contains("#9 by hand"),
        "{queue}"
    );
}

/// A row staged in another place, or taken out, has no line the files lack.
#[test]
fn a_row_moved_or_removed_in_what_is_staged_is_named_before_it_is_dropped() {
    for (name, moved) in [("behind-staged-move", true), ("behind-staged-gone", false)] {
        let r = missed_a_branch(name);
        r.ok(&r.main, &["add", "third"]);
        let line = r.line(2);
        assert!(line.contains("third"), "{}", r.tasks());
        // Old again: what the checkout missed, with the row on the trunk too.
        {
            let _ro = sandboxed(&r);
            r.lands_behind(&r.main, &["set", "1", "branch", "s/newer"]);
        }
        let without = r.tasks().replace(&format!("{line}\n"), "");
        let t = match moved {
            true => without.replace("## Done\n", &format!("## Done\n\n{line}\n")),
            false => without,
        };
        std::fs::write(r.main.join("TASKS.md"), t).unwrap();
        r.git(&r.main, &["add", "TASKS.md"]);
        follow_fix(&r, "`git show main:TASKS.md > TASKS.md`");
        let err = r.fails(&r.main, &["lint", "--staged"]);
        assert!(
            err.contains("has #2 as the files do not: `git -C ")
                && !err.contains("no line of which the files lack"),
            "{err}"
        );
    }
}

#[test]
fn a_row_staged_beside_a_missed_one_and_then_changed_is_named_and_no_diff_promised() {
    let r = missed_a_branch("behind-staged-row");
    let first = r.line(1);
    let t = r
        .tasks()
        .replace(&first, &format!("{first}\n- [ ] #9 by hand"));
    std::fs::write(r.main.join("TASKS.md"), &t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    std::fs::write(
        r.main.join("TASKS.md"),
        t.replace("#9 by hand", "#9 changed"),
    )
    .unwrap();
    let (ok, err) = commits(&r, &["commit", "-qm", "add #9"]);
    assert!(
        !ok && err.contains("what is staged there has #9 as the files do not: `git -C ")
            && err.contains(" diff --cached -- TASKS.md` shows it")
            && !err.contains("catches it up")
            && !err.contains(" apply"),
        "{err}"
    );
    // The file's #9 is the one to keep: what is staged goes, a write takes #1 in.
    follow_fix(&r, &err);
    let reset = err.split('`').nth(3).unwrap();
    assert!(reset.contains(" reset -q -- TASKS.md"), "{err}");
    follow_fix(&r, &format!("`{reset}`"));
    r.ok(&r.main, &["set", "1", "level", "3"]);
    let (ok, err) = commits(&r, &["commit", "-qam", "add #9"]);
    assert!(ok, "{err}");
    let queue = r.git(&r.main, &["show", "main:TASKS.md"]);
    assert!(
        queue.contains("s/new") && queue.contains("#9 changed"),
        "{queue}"
    );
}

#[test]
fn the_hook_refuses_a_missed_row_reworded_by_hand_until_it_is_settled() {
    let r = missed_a_branch("behind-commit-reworded");
    let t = r.tasks().replace("#1 first", "#1 first, reworded");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let (ok, err) = commits(&r, &["commit", "-qam", "chore(tasks): set #1 title"]);
    assert!(
        !ok && err.contains("it undoes main's #1 — settle #1 by hand, `git -C "),
        "{err}"
    );
    follow_fix(&r, &err);
    let t = r.tasks().replace("s/old", "s/new");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let (ok, err) = commits(&r, &["commit", "-qam", "chore(tasks): set #1 title"]);
    assert!(ok, "{err}");
    let queue = r.git(&r.main, &["show", "main:TASKS.md"]);
    assert!(
        queue.contains("s/new") && queue.contains("#1 first, reworded"),
        "{queue}"
    );
}

/// The index has a marker of its own when an old copy is staged. Where it still
/// lacks a row its range goes on from there; else it goes, as a row the index has
/// right, or edited, would vouch for the rest.
#[test]
fn an_index_marker_older_than_the_files_keeps_its_start_only_while_a_row_is_lacking() {
    for (name, from, to) in [
        ("behind-marker-lacks", "#3 third !3", "#3 third"),
        ("behind-marker-stale", "", ""),
        ("behind-marker-edited", "#2 second !3", "#2 second !4"),
        ("behind-marker-reworded", "#2 second", "#2 reworded"),
    ] {
        index_marker_older_than_the_files(name, from, to);
    }
}

fn index_marker_older_than_the_files(name: &str, was: &str, now: &str) {
    let lacks = name.ends_with("lacks");
    let r = Repo::new(name);
    r.ok(&r.main, &["add", "first", "branch:s/old"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["add", "third"]);
    let start = r.git(&r.main, &["rev-parse", "main"]);
    r.ok(&r.main, &["set", "2", "level", "3"]);
    r.ok(&r.main, &["set", "3", "level", "3"]);
    let mid = r.git(&r.main, &["rev-parse", "main"]);
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["set", "1", "branch", "s/new"]);
    }
    let tip = r.git(&r.main, &["rev-parse", "main"]);
    // As if the index had missed the commit before, which it now has.
    let marker = r.main.join(".git/5w-missed-main");
    std::fs::write(&marker, format!("{start} {mid}\n")).unwrap();
    let mut t = r.tasks().replace("## Done", "- [ ] #9 by hand\n\n## Done");
    assert!(t.contains(was), "{t}");
    if !was.is_empty() {
        t = t.replace(was, now);
    }
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);

    let err = r.fails(&r.main, &["lint", "--staged"]);
    assert!(err.contains("it undoes main's #1 — "), "{err}");
    let text = std::fs::read_to_string(&marker).unwrap();
    let from = if lacks { &start } else { &mid };
    assert_eq!(text, format!("{from} {tip}\n"));

    // The files put right, their marker goes: the index's still tells, unless it
    // was brought part of the way (the README's limit).
    if lacks {
        return;
    }
    follow_fix(&r, "`git show main:TASKS.md > TASKS.md`");
    for _ in 0..2 {
        let err = r.fails(&r.main, &["lint", "--staged"]);
        assert!(err.contains("it undoes main's #1 — "), "{err}");
    }
}

#[test]
fn the_hook_refuses_the_old_archive_a_checkout_left_behind_would_commit() {
    let r = Repo::new("behind-commit-archive");
    r.commit_in(&r.main, "f", "a\n");
    r.ok(&r.main, &["add", "zero"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    r.ok(&r.main, &["hook", "install"]);
    {
        let _done = ReadOnly::new(r.main.join("DONE.md"));
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["archive"]);
    }
    // Both files: main's archive would lose #2, which goes back in the queue.
    let (ok, err) = commits(&r, &["commit", "-qam", "wip"]);
    assert!(
        !ok && err.contains("TASKS.md and DONE.md are older copies of main's,")
            && err.contains("it undoes main's #2 — "),
        "{err}"
    );
    // The archive alone.
    let (ok, err) = commits(&r, &["commit", "-qm", "wip", "--", "DONE.md"]);
    assert!(
        !ok && err.contains("staged: DONE.md is an older copy of main's,"),
        "{err}"
    );

    let fix = err[err.find("staged: DONE.md").unwrap()..].to_string();
    follow_fix(&r, &fix);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    std::fs::write(r.main.join("f"), "b\n").unwrap();
    let (ok, err) = commits(&r, &["commit", "-qam", "edit f"]);
    assert!(ok, "{err}");
    let done = r.git(&r.main, &["show", "main:DONE.md"]);
    assert!(
        done.contains("#1 zero") && done.contains("#2 first"),
        "{done}"
    );
}

#[test]
fn a_checkout_left_behind_commits_what_does_not_undo_the_queue() {
    let r = missed_a_branch("behind-commit-else");
    let marker = r.main.join(".git/5w-behind-main");
    std::fs::write(r.main.join("f"), "b\n").unwrap();
    for args in [
        &["commit", "-qm", "edit f", "--", "f"][..],
        &["commit", "-q", "--amend", "-m", "edit f again"],
    ] {
        let (ok, err) = commits(&r, args);
        assert!(ok, "{args:?}: {err}");
    }
    assert!(marker.exists() && r.tasks().contains("s/old"));

    // Off the trunk, in a rebase say, the old queue is refused as any queue
    // edit there is, and not as an undoing of the trunk.
    r.git(&r.main, &["checkout", "-q", "--detach"]);
    let (ok, err) = commits(&r, &["commit", "-qam", "wip"]);
    assert!(
        !ok && err.contains("queue edits go on main") && !err.contains("older copy"),
        "{err}"
    );
    r.git(&r.main, &["checkout", "-q", "-b", "s/side"]);
    let (ok, err) = commits(&r, &["commit", "-qam", "wip"]);
    assert!(
        !ok && err.contains("queue edits go on main") && !err.contains("older copy"),
        "{err}"
    );
    std::fs::write(r.main.join("f"), "c\n").unwrap();
    let (ok, err) = commits(&r, &["commit", "-qm", "edit f", "--", "f"]);
    assert!(ok, "{err}");
}

#[test]
fn a_hand_edit_over_a_marker_left_over_commits() {
    // On the row the missed commits changed: what they changed edited anew, one
    // of two such fields, and the title alone. Then the row put back as it was
    // before them, while another row they changed reads as main has it.
    let edits = [
        (["set", "1", "branch", "s/newer"], "s/newer", "s/other"),
        (["set", "1", "level", "3"], "!3", "!1"),
        (["set", "1", "level", "3"], "#1 first", "#1 first, reworded"),
        (["add", "second", "--body", "b"], "s/new", "s/old"),
    ];
    for (missed, from, to) in edits {
        let r = missed_a_branch("behind-left-over");
        let fix = {
            let _ro = sandboxed(&r);
            r.lands_behind(&r.main, &missed)
        };
        follow_fix(&r, &fix);
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
        assert!(r.main.join(".git/5w-behind-main").exists());

        let t = r.tasks();
        assert!(t.contains(from), "{t}");
        std::fs::write(r.main.join("TASKS.md"), t.replace(from, to)).unwrap();
        let (ok, err) = commits(&r, &["commit", "-qam", "chore(tasks): set #1 title"]);
        assert!(ok, "{to}: {err}");
        assert!(r.git(&r.main, &["show", "main:TASKS.md"]).contains(to));
    }
}

#[test]
fn a_row_added_by_hand_to_a_checkout_left_behind_still_shows_and_the_lag_is_said() {
    let r = Repo::new("read-only-hand-row");
    r.ok(&r.main, &["add", "zero"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    {
        let _done = ReadOnly::new(r.main.join("DONE.md"));
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["archive"]);
        r.lands_behind(&r.main, &["add", "second"]);
    }
    let t = r.tasks().replace("## Done", "- [ ] #9 by hand\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();

    // Both files are read from the checkout: #2 is not in two places.
    let o = r.cli(&r.main, &["ready"]);
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout).to_string(),
        String::from_utf8_lossy(&o.stderr).to_string(),
    );
    assert!(o.status.success(), "{err}");
    assert!(
        out.contains("#9 by hand") && !out.contains("#3 second"),
        "{out}"
    );
    assert!(
        err.contains("behind main in ")
            && err.contains("edited by hand")
            && err.contains("(lacks main's #2, #3)")
            && err.lines().count() == 1,
        "{err}"
    );
    // The remedy is a write, not a diff that can meet the hand edit.
    let named = "any 5w edit made where that checkout can be written";
    assert!(err.contains(named) && !err.contains("git -C"), "{err}");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains(named), "{out}");

    // The next write takes the missed rows in and leaves the hand-added one.
    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #2, #3"), "{out}");
    let t = r.tasks();
    assert!(
        t.contains("#9 by hand") && t.contains("#3 second") && !t.contains("#2 first"),
        "{t}"
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), " M TASKS.md");
    let out = r.ok(&r.main, &["ready"]);
    assert!(!out.contains("behind"), "{out}");
}

#[test]
fn a_checkout_given_only_the_first_missed_commit_is_told_the_rest() {
    let r = Repo::new("read-only-half-fixed");
    r.ok(&r.main, &["add", "first"]);
    let first = {
        let _ro = sandboxed(&r);
        let first = r.lands_behind(&r.main, &["add", "second"]);
        r.lands_behind(&r.main, &["add", "third"]);
        first
    };
    follow_fix(&r, &first);
    assert!(r.ok(&r.main, &["ready"]).contains("#3 third"));
    let out = r.ok(&r.main, &["doctor"]);
    follow_fix(&r, &format!("`{}`", fix_in(&out)));
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

#[test]
fn an_older_queue_put_back_by_hand_is_read_as_it_is_and_doctor_notes_it() {
    let r = Repo::new("queue-put-back");
    r.ok(&r.main, &["add", "first"]);
    let old = r.tasks();
    r.ok(&r.main, &["add", "second"]);
    std::fs::write(r.main.join("TASKS.md"), &old).unwrap();
    // No commit was missed: the older copy is someone's edit.
    let out = r.ok(&r.main, &["ready"]);
    assert!(
        out.contains("#1 first") && !out.contains("#2 second"),
        "{out}"
    );
    // Doctor cannot tell it from a miss an older 5w left, and names the way back.
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains("TASKS.md is behind main in "), "{out}");
    follow_fix(&r, &format!("`{}`", fix_in(&out)));
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    assert!(!r.ok(&r.main, &["doctor"]).contains("behind"));
}

#[test]
fn a_checkout_reset_below_a_missed_commit_keeps_its_uncommitted_row() {
    for how in ["--mixed", "--soft"] {
        let r = Repo::new("behind-then-reset");
        r.ok(&r.main, &["add", "zero"]);
        r.ok(&r.main, &["add", "first"]);
        {
            let _ro = sandboxed(&r);
            r.lands_behind(&r.main, &["add", "second"]);
        }
        // The file holds what the commit before the miss held, and that commit
        // is no longer main's: #2 is on no commit, so it is nobody's old copy.
        r.git(&r.main, &["reset", "-q", how, "HEAD~2"]);
        assert!(!r.git(&r.main, &["show", "main:TASKS.md"]).contains("#2"));
        let out = r.ok(&r.main, &["ready"]);
        assert!(out.contains("#2 first"), "{how}: {out}");
        let out = r.ok(&r.main, &["add", "third"]);
        assert!(!out.contains("added #2"), "{how}: {out}");
        assert!(r.tasks().contains("#2 first"), "{how}: {}", r.tasks());
    }
}

#[test]
fn a_hand_added_row_that_took_a_missed_id_is_named_until_it_is_settled() {
    let r = Repo::new("behind-same-id");
    r.ok(&r.main, &["add", "first"]);
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["add", "second"]);
    }
    let t = r.tasks().replace("## Done", "- [ ] #2 mine\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let marker = r.main.join(".git/5w-behind-main");

    let out = r.ok(&r.main, &["ready"]);
    assert!(
        out.contains("#2 mine") && out.contains("(differs on #2)"),
        "{out}"
    );
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        out.contains("(differs on #2)") && out.contains("settle #2 by hand"),
        "{out}"
    );
    // A write settles nothing: said again, and still marked.
    let out = r.ok(&r.main, &["set", "2", "level", "1"]);
    assert!(out.contains("(differs on #2)"), "{out}");
    assert!(marker.exists() && r.tasks().contains("#2 mine"));
    r.ok(&r.main, &["add", "third"]);
    assert!(r.ok(&r.main, &["ready"]).contains("(differs on #2)"));

    r.git(&r.main, &["checkout", "-q", "main", "--", "TASKS.md"]);
    assert!(!r.ok(&r.main, &["ready"]).contains("behind"));
    r.ok(&r.main, &["add", "fourth"]);
    assert!(!marker.exists());
}

#[test]
fn a_row_reworded_by_hand_that_missed_a_commit_is_named_where_a_submit_reads_it() {
    let r = Repo::new("behind-reworded");
    r.ok(&r.main, &["add", "first", "branch:s/old"]);
    r.ok(&r.main, &["wt", "new", "s/new"]);
    let wt = r.wt("s/new");
    r.commit_in(&wt, "work", "done\n");
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&wt, &["set", "1", "branch", "s/new"]);
    }
    let t = r.tasks().replace("#1 first", "#1 first, reworded");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let out = r.fails(&wt, &["submit", "1"]);
    assert!(
        out.contains("s/old") && out.contains("(differs on #1)"),
        "{out}"
    );
}

#[test]
fn one_fix_covers_two_edits_made_while_the_index_was_locked() {
    let r = Repo::new("index-locked-twice");
    r.ok(&r.main, &["add", "first"]);
    std::fs::write(r.main.join(".git/index.lock"), "").unwrap();
    r.lands_behind(&r.main, &["add", "second"]);
    // This one can write the files, so they and the index miss different commits.
    let err = r.lands_behind(&r.main, &["add", "third"]);
    std::fs::remove_file(r.main.join(".git/index.lock")).unwrap();
    follow_fix(&r, &err);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    let t = r.tasks();
    assert!(t.contains("#2 second") && t.contains("#3 third"), "{t}");
}

#[test]
fn a_marker_that_cannot_be_used_does_not_hide_a_checkout_left_behind() {
    let gone = format!("{0} {0}\n", "de".repeat(20));
    for marker in ["not a commit\n", "", &gone] {
        let r = Repo::new("behind-bad-marker");
        r.ok(&r.main, &["add", "first"]);
        {
            let _ro = sandboxed(&r);
            r.lands_behind(&r.main, &["add", "second"]);
        }
        std::fs::write(r.main.join(".git/5w-behind-main"), marker).unwrap();
        let out = r.ok(&r.main, &["doctor"]);
        assert!(
            out.contains("TASKS.md is behind main in ") && !out.contains("left over"),
            "{marker:?}: {out}"
        );
        let out = r.ok(&r.main, &["add", "third"]);
        assert!(out.contains("checkout caught up: #2"), "{marker:?}: {out}");
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    }
}

#[test]
fn a_queue_write_refuses_while_the_queue_has_an_unresolved_conflict() {
    // Ours drops the row: the markers hold one #1, so reads pass.
    let r = queue_in_conflict("queue-conflict", "");
    let head = r.git(&r.main, &["rev-parse", "main"]);
    // Taken as it is, the write would collapse the conflict's stages into one
    // entry and leave the markers in the file.
    is_conflict_refusal(&r.refuses(&r.main, &["add", "second"]));
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);
    assert_ne!(r.git(&r.main, &["ls-files", "-u", "--", "TASKS.md"]), "");
    assert!(r.tasks().contains("<<<<<<<") && !r.tasks().contains("#2 second"));

    // Both sides keep a #1: the conflict, not its duplicate, is what to fix.
    let r = queue_in_conflict("queue-conflict-dup", "- [ ] #1 first, ours\n");
    is_conflict_refusal(&r.refuses(&r.main, &["ready"]));
}

#[test]
fn doctor_names_an_unresolved_queue_conflict() {
    let r = queue_in_conflict("doctor-conflict", "");
    let out = r.fails(&r.main, &["doctor"]);
    assert!(
        out.contains("TASKS.md has an unresolved conflict in ")
            && out.contains("TASKS.md line ")
            && out.contains("holds a git conflict marker"),
        "{out}"
    );
    // Markers removed by hand but never added: the stages still stand.
    let clean = r
        .tasks()
        .lines()
        .filter(|l| {
            !l.starts_with("<<<<<<<") && !l.starts_with("=======") && !l.starts_with(">>>>>>>")
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    std::fs::write(r.main.join("TASKS.md"), clean).unwrap();
    let out = r.fails(&r.main, &["doctor"]);
    assert!(
        out.contains("TASKS.md has an unresolved conflict in ") && !out.contains("marker"),
        "{out}"
    );
    r.git(&r.main, &["add", "TASKS.md"]);
    r.git(&r.main, &["commit", "-qm", "merged", "--no-verify"]);
    r.ok(&r.main, &["doctor"]);
}

#[test]
fn an_archive_that_cannot_rename_out_of_the_git_dir_copies_beside_each_file() {
    let r = Repo::new("archive-exdev");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    // A stale temporary file beside the queue goes; a user's look-alike stays.
    let stale = r.main.join(".TASKS.md.5w-write-99999-0");
    let mine = r.main.join(".TASKS.md.5w-write-mine");
    std::fs::write(&stale, "stale\n").unwrap();
    std::fs::write(&mine, "mine\n").unwrap();

    // One filesystem bind-mounted twice shares a device id, yet a rename from
    // the git dir into the checkout fails EXDEV; the test hook fails it so.
    let mut c = Command::new(bin5w());
    c.args(["archive"]).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("FIVEW_TEST_EXDEV", "1");
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));

    let t = r.tasks();
    assert!(!t.contains("#1 first") && t.contains("#2 second"), "{t}");
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert!(done.contains("- [x] #1 first"), "{done}");
    assert!(!stale.exists() && mine.exists());
    assert_eq!(
        r.git(&r.main, &["status", "--porcelain"]),
        "?? .TASKS.md.5w-write-mine"
    );
    let left: Vec<_> = std::fs::read_dir(r.main.join(".git"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("5w-write-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    r.ok(&r.main, &["lint"]);
}

#[test]
fn an_archive_whose_queue_rename_fails_leaves_the_row_in_both_files() {
    let r = Repo::new("archive-rename-fails");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    // A hand line of the checkout's own, away from the rows.
    let t = r.tasks().replacen("# Tasks\n", "# Tasks\n\nmy note\n", 1);
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    // The signing program runs between writing the files aside and renaming
    // them: it takes away the queue's, so only that rename fails.
    let git_dir = r.main.join(".git");
    let gpg = r.root.join("fake-gpg");
    std::fs::write(
        &gpg,
        format!(
            "#!/bin/sh\nrm -f {}/5w-write-*TASKS.md\ncat >/dev/null\nprintf '\\n[GNUPG:] SIG_CREATED D 1 8 00 0 0\\n' >&2\nprintf -- '-----BEGIN PGP SIGNATURE-----\\n\\nx\\n-----END PGP SIGNATURE-----\\n'\n",
            git_dir.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&gpg, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    r.git(&r.main, &["config", "gpg.program", gpg.to_str().unwrap()]);
    r.git(&r.main, &["config", "commit.gpgsign", "true"]);

    let err = r.lands_behind(&r.main, &["archive"]);
    assert!(
        err.contains("committed #1 to main") && err.contains("cannot write TASKS.md"),
        "{err}"
    );
    assert!(
        !err.contains("--cached") && !err.contains("DONE.md |"),
        "{err}"
    );
    let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
    assert!(done.contains("- [x] #1 first"), "{done}");
    assert!(r.tasks().contains("#1 first"));

    // #1 is in both files on disk, and read once; the write the message names
    // finishes the move.
    assert!(err.contains("any 5w edit"), "{err}");
    r.git(&r.main, &["config", "commit.gpgsign", "false"]);
    r.ok(&r.main, &["ready"]);
    let out = r.ok(&r.main, &["add", "third"]);
    assert!(out.contains("checkout caught up: #1"), "{out}");
    let t = r.tasks();
    assert!(!t.contains("#1 first") && t.contains("my note"), "{t}");
    assert_eq!(r.git(&r.main, &["diff", "--cached", "--name-only"]), "");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), " M TASKS.md");
    let left: Vec<_> = std::fs::read_dir(&git_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("5w-write-"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn an_archive_skips_a_trunk_closed_row_the_checkout_reopened() {
    let r = Repo::new("archive-reopened-by-hand");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    // #1 is reopened by hand in the working copy: it stays where it is on the
    // trunk and in the checkout, and only #2 is archived.
    let t = r
        .tasks()
        .replace("- [x] #1 first via:self", "- [ ] #1 first");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let out = r.ok(&r.main, &["archive"]);
    assert!(
        out.contains(
            "  note: #1 is closed on main but open in the checkout; not archived — `5w reopen 1` reopens it on main, or restore the checkout's row"
        ),
        "{out}"
    );
    assert!(out.contains("  archived 1 → DONE.md"), "{out}");
    let (tq, ta) = (
        r.git(&r.main, &["show", "HEAD:TASKS.md"]),
        r.git(&r.main, &["show", "HEAD:DONE.md"]),
    );
    assert!(
        tq.contains("- [x] #1 first") && !ta.contains("#1 first") && ta.contains("#2 second"),
        "{tq}\n{ta}"
    );
    assert!(r.tasks().contains("- [ ] #1 first"));
    // The note's fix works and leaves no id in both files.
    r.ok(&r.main, &["reopen", "1"]);
    r.ok(&r.main, &["list"]);
    r.lint_history();
    r.ok(&r.main, &["lint", "--staged"]);
}

#[test]
fn an_edit_of_a_row_archived_on_the_trunk_is_refused_even_when_the_checkout_still_has_it() {
    let r = Repo::new("reopen-archived");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    let fix = "5w: #1 is archived; to reopen it, move its block from DONE.md back to TASKS.md unchanged and commit it as `chore(tasks): unarchive #1`, then `5w reopen 1`\n";
    // Archived in the checkout too: refused, naming the move back.
    assert_eq!(r.refuses(&r.main, &["reopen", "1"]), fix);
    // The checkout's copies still show #1 open in TASKS.md and not in DONE.md:
    // no edit may carry the row onto the trunk beside its archived copy.
    let tasks = r.tasks().replace("## Done", "- [ ] #1 first\n\n## Done");
    std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
    let done = r
        .git(&r.main, &["show", "HEAD:DONE.md"])
        .replace("- [x] #1 first via:self", "");
    std::fs::write(r.main.join("DONE.md"), done).unwrap();
    r.ok(&r.main, &["list"]);
    for args in [
        &["reopen", "1"][..],
        &["open", "1"],
        &["set", "1", "level", "2"],
    ] {
        assert_eq!(r.refuses(&r.main, args), fix, "{args:?}");
    }
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head);
    r.lint_history();
}

#[test]
fn an_unarchive_commit_moves_an_archived_row_back_to_be_reopened() {
    let r = Repo::new("unarchive");
    for t in ["a", "b", "c"] {
        r.ok(&r.main, &["add", t]);
    }
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    r.ok(&r.main, &["archive"]);
    r.ok(&r.main, &["hook", "install"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    assert!(
        r.refuses(&r.main, &["reopen", "2"])
            .contains("unarchive #2")
    );
    let git = |args: &[&str]| {
        let mut c = Command::new("git");
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        let o = c.output().unwrap();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).to_string(),
        )
    };
    // The move the refusal names: #2's block, as DONE.md has it, under TASKS.md's
    // `## Done` — which leaves both files as the trunk had them before the
    // second archive, so the content alone reads like a missed archive.
    let move_back = |row: &str| {
        let tasks = r
            .tasks()
            .replace("## Done\n\n", &format!("## Done\n\n{row}\n"));
        std::fs::write(r.main.join("TASKS.md"), tasks).unwrap();
        // `git` trims the output's last newline.
        let done = format!("{}\n", r.git(&r.main, &["show", "HEAD:DONE.md"]))
            .replace("- [x] #2 b via:self\n", "");
        std::fs::write(r.main.join("DONE.md"), done).unwrap();
    };
    let reset = || r.git(&r.main, &["reset", "-q", "--hard", &head]);

    // No checkout missed a commit, so the hook passes the move, staged or with
    // `commit -a`, and the unarchive subject passes once committed; #2 reopens.
    move_back("- [x] #2 b via:self");
    r.git(&r.main, &["add", "TASKS.md", "DONE.md"]);
    assert_eq!(
        r.git(
            &r.main,
            &["diff", "--cached", "HEAD~1", "--", "TASKS.md", "DONE.md"]
        ),
        ""
    );
    let (ok, err) = git(&["commit", "-qm", "chore(tasks): unarchive #2"]);
    assert!(ok, "{err}");
    r.ok(&r.main, &["lint", "HEAD"]);
    reset();
    move_back("- [x] #2 b via:self");
    let (ok, err) = git(&["commit", "-qam", "chore(tasks): unarchive #2"]);
    assert!(ok, "{err}");
    r.ok(&r.main, &["lint", "HEAD"]);
    r.ok(&r.main, &["reopen", "2"]);
    assert!(r.tasks().contains("- [ ] #2 b"), "{}", r.tasks());
    r.lint_history();
    reset();

    // Under another subject the same move is flagged once committed.
    move_back("- [x] #2 b via:self");
    let (ok, err) = git(&["commit", "-qam", "reopen b"]);
    assert!(ok, "{err}");
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(
        err.contains("#2: archived in DONE.md, back in TASKS.md")
            && err.contains("`chore(tasks): unarchive #2`"),
        "{err}"
    );
    reset();

    // An unarchive commit that also edits the row is refused, by the hook and
    // once committed.
    move_back("- [x] #2 b, edited via:self");
    let (ok, err) = git(&["commit", "-qam", "chore(tasks): unarchive #2"]);
    assert!(!ok && err.contains("a closed row changed"), "{err}");
    let (ok, err) = git(&[
        "commit",
        "-qam",
        "chore(tasks): unarchive #2",
        "--no-verify",
    ]);
    assert!(ok, "{err}");
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(
        err.contains("#2: an unarchive commit moves rows back unchanged"),
        "{err}"
    );
    reset();

    // An unarchive subject on a commit that moves no row is flagged too.
    std::fs::write(r.main.join("README"), "changed\n").unwrap();
    let (ok, err) = git(&["commit", "-qam", "chore(tasks): unarchive #2"]);
    assert!(ok, "{err}");
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(
        err.contains("#2: named by an unarchive commit that does not move it"),
        "{err}"
    );
}

#[test]
fn an_archive_of_a_row_deleted_by_hand_gives_the_checkout_the_archived_row() {
    // #1 is closed on the trunk but deleted by hand from the checkout's queue,
    // working or staged: the commit archives it, and the checkout's DONE.md
    // gets the row too — whether the commit creates the file or changes it —
    // so no copy of the checkout would delete it from the trunk.
    for (name, on_trunk) in [
        ("archive-deleted-new", false),
        ("archive-deleted-old", true),
    ] {
        for stage in [false, true] {
            let r = Repo::new(name);
            r.ok(&r.main, &["add", "first"]);
            r.ok(&r.main, &["add", "second"]);
            r.ok(&r.main, &["add", "third"]);
            r.ok(&r.main, &["add", "fourth"]);
            if on_trunk {
                r.ok(&r.main, &["done", "3", "--self"]);
                r.ok(&r.main, &["archive"]);
            }
            // #4, closed after #1 and kept by the checkout, stays after it.
            r.ok(&r.main, &["done", "1", "--self"]);
            r.ok(&r.main, &["done", "4", "--self"]);
            let t = r
                .tasks()
                .replace("- [x] #1 first via:self\n", "")
                .replace("#2 second", "#2 second, edited");
            std::fs::write(r.main.join("TASKS.md"), t).unwrap();
            if stage {
                r.git(&r.main, &["add", "TASKS.md"]);
            }
            let out = r.ok(&r.main, &["archive"]);
            assert!(out.contains("  archived 2 → DONE.md"), "{out}");
            let head = r.git(&r.main, &["show", "HEAD:DONE.md"]);
            let (one, four) = (head.find("- [x] #1 first"), head.find("- [x] #4 fourth"));
            assert!(one.is_some() && one < four, "{head}");
            let done = std::fs::read_to_string(r.main.join("DONE.md")).unwrap();
            assert_eq!(done.trim_end(), head, "{out}");
            assert_eq!(r.git(&r.main, &["show", ":DONE.md"]), head);
            assert!(r.tasks().contains("#2 second, edited"));
            let status = r.git(&r.main, &["status", "--porcelain"]);
            let want = if stage { "M  TASKS.md" } else { " M TASKS.md" };
            assert_eq!(status, want, "{out}");
            r.ok(&r.main, &["lint", "--staged"]);
            r.lint_history();
        }
    }
}

#[test]
fn an_archive_with_every_trunk_closed_row_reopened_commits_nothing() {
    let r = Repo::new("archive-all-reopened");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    let reopen = |t: &str| t.replace("- [x] #1 first via:self", "- [ ] #1 first");

    // Reopened in the working copy only, then staged: neither run commits,
    // and DONE.md appears in no copy.
    std::fs::write(r.main.join("TASKS.md"), reopen(&r.tasks())).unwrap();
    for stage in [false, true] {
        if stage {
            r.git(&r.main, &["add", "TASKS.md"]);
        }
        let out = r.ok(&r.main, &["archive"]);
        assert!(out.contains("  note: #1 is closed on main"), "{out}");
        assert!(out.contains("  nothing closed on main to archive"), "{out}");
        assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head, "{out}");
        assert!(!r.main.join("DONE.md").exists());
        assert!(r.git(&r.main, &["ls-files", "DONE.md"]).is_empty());
        let status = r.git(&r.main, &["status", "--porcelain"]);
        let want = if stage { "M  TASKS.md" } else { " M TASKS.md" };
        assert_eq!(status, want);
        r.ok(&r.main, &["lint", "--staged"]);
    }

    // Reopened only in the index, the working copy still closed: skipped the same.
    r.git(&r.main, &["checkout", "--", "TASKS.md"]);
    std::fs::write(
        r.main.join("TASKS.md"),
        r.git(&r.main, &["show", "HEAD:TASKS.md"]) + "\n",
    )
    .unwrap();
    let out = r.ok(&r.main, &["archive"]);
    assert!(out.contains("  note: #1 is closed on main"), "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head, "{out}");
    assert!(r.git(&r.main, &["ls-files", "DONE.md"]).is_empty());
    r.ok(&r.main, &["lint", "--staged"]);
}

#[test]
fn an_archive_with_nothing_closed_on_the_trunk_commits_nothing() {
    let r = Repo::new("archive-working-only");
    r.ok(&r.main, &["add", "first"]);
    let root = r.git(&r.main, &["rev-list", "--max-parents=0", "HEAD"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);

    // #1 is closed only in the working copy: the trunk has nothing closed, so
    // no commit (not even DONE.md's header) and no claim that anything was archived.
    let t = r
        .tasks()
        .replace("- [ ] #1 first", "- [x] #1 first via:self");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let out = r.ok(&r.main, &["archive"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head, "{out}");
    assert!(!out.contains("archived"), "{out}");
    assert!(out.contains("  nothing closed on main to archive"), "{out}");
    assert!(out.contains("  checkout updated: #1"), "{out}");
    r.ok(&r.main, &["lint", "--staged"]);
    r.ok(&r.main, &["lint", &format!("{root}..main")]);
}

#[test]
fn an_archive_counts_only_the_rows_closed_on_the_trunk() {
    let r = Repo::new("archive-count");
    r.ok(&r.main, &["add", "first"]);
    r.ok(&r.main, &["add", "second"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    let t = r
        .tasks()
        .replace("- [ ] #2 second", "- [x] #2 second via:self");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let out = r.ok(&r.main, &["archive"]);
    assert!(out.contains("archive 1 closed tasks"), "{out}");
    assert!(out.contains("  archived 1 → DONE.md"), "{out}");
    let done = r.git(&r.main, &["show", "HEAD:DONE.md"]);
    assert!(
        done.contains("#1 first") && !done.contains("#2 second"),
        "{done}"
    );
    r.lint_history();
}

/// #153: a re-accept is the one edit a closed row takes in place — its
/// `reviewed:` and `submitted:` move, under `accept #<id>`, and nothing else.
#[test]
fn lint_takes_a_reaccept_and_refuses_any_other_edit_of_a_closed_row() {
    let r = Repo::new("reacceptlint");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "g", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    let old = r.git(&r.main, &["rev-parse", "f/a"]);
    r.commit_in(&wt, "g", "2\n");
    let new = r.git(&r.main, &["rev-parse", "f/a"]);
    let reaccepted = |extra: &str| {
        let row = r.line(1);
        let to = row.replace(&old, &new);
        hand_edit(&r, &row, &format!("{to}{extra}"));
    };
    let commit = |msg: &str| r.git(&r.main, &["commit", "-q", "--no-verify", "-m", msg]);
    let undo = || r.git(&r.main, &["reset", "-q", "--hard", "HEAD~1"]);

    // By hand, under its own subject: lint takes it, staged and committed.
    reaccepted("");
    r.ok(&r.main, &["lint"]);
    commit("chore(tasks): accept #1");
    r.ok(&r.main, &["lint", "HEAD"]);
    undo();

    // Under another subject.
    reaccepted("");
    commit("chore(tasks): set #1");
    let err = r.fails(&r.main, &["lint", "HEAD"]);
    assert!(err.contains("a re-accept is its own commit"), "{err}");
    undo();

    // Anything else on the row with it.
    reaccepted(" !2");
    let err = r.fails(&r.main, &["lint"]);
    assert!(err.contains("a closed row changed"), "{err}");
    r.git(&r.main, &["reset", "-q", "--hard"]);
    let row = r.line(1);
    hand_edit(&r, &row, &row.replace("branch:f/a", "branch:f/b"));
    let err = r.fails(&r.main, &["lint"]);
    assert!(err.contains("a closed row changed"), "{err}");
}

#[test]
fn a_closed_row_is_immutable_but_may_be_reflowed_or_archived() {
    let r = Repo::new("immutable");
    r.ok(&r.main, &["add", "One sentence here. And a second sentence that is long enough to push well past the title limit of the queue for sure."]);
    r.ok(&r.main, &["done", "1", "--self"]);
    hand_edit(&r, "- [x] #1 One", "- [x] #1 Uno");
    assert!(r.fails(&r.main, &["lint"]).contains("closed row changed"));
    r.git(&r.main, &["checkout", "--", "."]);
    r.git(&r.main, &["reset", "-q", "--hard"]);
    r.ok(&r.main, &["split", "--all"]);
    r.ok(&r.main, &["archive"]);
    r.lint_history();
}

/// `split` drops the punctuation it cuts a title at: no rewording of a closed row.
#[test]
fn a_closed_row_split_at_any_punctuation_is_reflowed_and_not_changed() {
    let tail = "and then a good deal more text that runs on with no stop in it and well past the limit a title has";
    for (name, sep) in [("semicolon", ";"), ("comma", ","), ("colon", ":")] {
        let r = Repo::new(&format!("split-closed-{name}"));
        // The cut goes at the last separator before the limit: this one, as the
        // tail has none. The comma before it stays in the title.
        let title = format!("The first, short part of a title without a stop etc…{sep} {tail}");
        r.ok(&r.main, &["add", "short"]);
        hand_edit(&r, "- [ ] #1 short", &format!("- [ ] #1 {title}"));
        r.git(&r.main, &["commit", "-qam", "chore(tasks): set #1 title"]);
        r.ok(&r.main, &["done", "1", "--self"]);
        r.ok(&r.main, &["split", "--all"]);
        assert!(
            r.line(1)
                .contains("The first, short part of a title without a stop etc… via:self"),
            "{name}: {}",
            r.tasks()
        );
        r.ok(&r.main, &["lint", "HEAD"]);

        // Punctuation taken from within the title is a change.
        hand_edit(&r, "The first, short", "The first short");
        let err = r.fails(&r.main, &["lint"]);
        assert!(err.contains("a closed row changed"), "{name}: {err}");
    }
    // So is a word's own punctuation dropped along with a cut made by hand.
    let r = Repo::new("split-closed-and-more");
    r.ok(&r.main, &["add", "The first, short part; another"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    let row = r.line(1);
    let cut = |row: &str| row.replace("; another", "") + "\n  another";
    hand_edit(&r, &row, &cut(&row));
    r.ok(&r.main, &["lint"]);
    hand_edit(&r, "The first, short", "The first short");
    let err = r.fails(&r.main, &["lint"]);
    assert!(err.contains("a closed row changed"), "{err}");
    // So is the separator taken where no text moved to the body.
    let r = Repo::new("split-closed-unmoved");
    r.ok(&r.main, &["add", "One part of it; another"]);
    r.ok(&r.main, &["done", "1", "--self"]);
    hand_edit(&r, "One part of it; another", "One part of it another");
    let err = r.fails(&r.main, &["lint"]);
    assert!(err.contains("a closed row changed"), "{err}");
}

#[test]
fn the_hook_blocks_a_bad_hand_edit_and_warns_without_the_binary() {
    let r = Repo::new("hook");
    r.ok(&r.main, &["hook", "install"]);
    r.ok(&r.main, &["add", "x"]);
    hand_edit(&r, "- [ ] #1 x", "- [x] #1 x");
    let bin = std::path::Path::new(&bin5w())
        .parent()
        .unwrap()
        .to_path_buf();
    let commit = |path: String| {
        let mut c = Command::new("git");
        c.args(["commit", "-qm", "bad"]).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("PATH", path);
        c.output().unwrap()
    };
    let with = commit(format!("{}:/usr/bin:/bin", bin.display()));
    assert!(!with.status.success());
    assert!(String::from_utf8_lossy(&with.stderr).contains("closed without via"));
    let without = commit(path_without_5w(&r.root));
    assert!(without.status.success());
    assert!(String::from_utf8_lossy(&without.stderr).contains("Follow PROTOCOL.md"));
    // And range lint catches what the missing binary let through.
    assert!(
        r.fails(&r.main, &["lint", "HEAD"])
            .contains("closed without via")
    );
    assert!(r.main.join("PROTOCOL.md").exists());
}

#[test]
fn lint_wants_an_answer_on_a_closed_decision_and_none_elsewhere() {
    let r = Repo::new("answer-lint");
    r.ok(&r.main, &["add", "pick", "lane:owner"]);
    r.ok(&r.main, &["add", "do", "lane:agent"]);
    hand_edit(
        &r,
        "- [ ] #1 pick >owner",
        "- [x] #1 pick >owner via:decided",
    );
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(out.contains("a decision closed without answer:"), "{out}");
    hand_edit(
        &r,
        "via:decided",
        "via:decided answer:\"the second, \\\"cheap\\\" one\"",
    );
    r.ok(&r.main, &["lint", "--staged"]);
    hand_edit(
        &r,
        "- [ ] #2 do >agent",
        "- [x] #2 do >agent via:self answer:\"x\"",
    );
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(
        out.contains("answer: on a row that is not a decision"),
        "{out}"
    );
}

#[test]
fn the_hook_lints_what_commit_a_and_commit_path_are_committing() {
    // git hands the hook a temporary index (GIT_INDEX_FILE) for these: the
    // commit is that index, not .git/index.
    let r = Repo::new("hook-index");
    r.ok(&r.main, &["hook", "install"]);
    r.ok(&r.main, &["add", "x"]);
    let bad = r.tasks().replace("- [ ] #1 x", "- [x] #1 x");
    let commit = |args: &[&str]| {
        let mut c = Command::new("git");
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        c.output().unwrap()
    };
    std::fs::write(r.main.join("TASKS.md"), &bad).unwrap();
    let o = commit(&["commit", "-qam", "chore(tasks): bad"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && err.contains("closed without via"),
        "{err}"
    );

    // Only TASKS.md is committed; the staged README is not, and is no queue edit.
    std::fs::write(r.main.join("README"), "changed\n").unwrap();
    r.git(&r.main, &["add", "README"]);
    let o = commit(&["commit", "-qm", "chore(tasks): bad", "TASKS.md"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !o.status.success() && err.contains("closed without via"),
        "{err}"
    );

    // A good edit committed the same ways goes through.
    let good = r.tasks().replace("- [x] #1 x", "- [x] #1 x via:self");
    std::fs::write(r.main.join("TASKS.md"), &good).unwrap();
    let o = commit(&["commit", "-qm", "chore(tasks): done #1", "TASKS.md"]);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        r.git(&r.main, &["diff", "--cached", "--name-only"]),
        "README"
    );
}

#[test]
fn a_hook_in_a_linked_worktree_leaves_every_index_alone() {
    // git sets GIT_DIR (the worktree's gitdir) and GIT_INDEX_FILE for a hook in a
    // linked worktree; 5w's calls in other worktrees must not inherit them.
    let r = Repo::new("hook-wt");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    std::fs::write(
        r.main.join(".git/hooks/post-commit"),
        // The submit writes a review ref; the accept is the queue commit, and it
        // is the commit that must leave both indexes alone.
        "#!/bin/sh\n[ \"$(git symbolic-ref --short HEAD)\" = a/x ] && { 5w submit 1 && exec 5w accept 1; }\nexit 0\n",
    )
    .unwrap();
    std::fs::set_permissions(
        r.main.join(".git/hooks/post-commit"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    r.commit_in(&wt, "f", "1\n");
    assert!(r.line(1).starts_with("- [x] #1"), "{}", r.tasks());
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    assert_eq!(r.git(&wt, &["status", "--porcelain"]), "");
}

#[test]
fn a_git_dir_naming_another_repository_is_refused() {
    let r = Repo::new("gitdir");
    let other = r.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    r.git(&other, &["init", "-q", "-b", "main"]);
    let run = |k: &str, v: &Path, cwd: &Path| {
        let mut c = Command::new(bin5w());
        c.args(["ready"]).current_dir(cwd);
        env(&mut c, &r.root);
        c.env(k, v);
        c.output().unwrap()
    };
    let err = refusal(&run("GIT_DIR", &other.join(".git"), &r.main), &["ready"]);
    assert!(err.contains("unset GIT_DIR"), "{err}");
    let err = refusal(&run("GIT_WORK_TREE", &other, &r.main), &["ready"]);
    assert!(err.contains("unset GIT_WORK_TREE"), "{err}");
    // Naming the repository it runs in, relative or not, is no conflict.
    assert!(run("GIT_DIR", Path::new(".git"), &r.main).status.success());
    assert!(
        run("GIT_DIR", &r.main.join(".git"), &r.main)
            .status
            .success()
    );
}

#[test]
fn hardened_a_git_dir_naming_another_repository_is_refused_before_git_runs() {
    let r = Repo::new("gitdir-hard");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let other = r.root.join("other");
    let marker = fsmonitor_repo(&r, &other);
    let (path, log) = recording_git(&r.root);
    let run = |vars: &[(&str, &Path)], cwd: &Path| {
        let _ = std::fs::remove_file(&log);
        let mut c = Command::new(bin5w());
        c.args(["ready"]).current_dir(cwd);
        env(&mut c, &r.root);
        c.env("PATH", &path);
        for (k, v) in vars {
            c.env(k, v);
        }
        c.output().unwrap()
    };
    for (k, v) in [
        ("GIT_DIR", other.join(".git")),
        ("GIT_WORK_TREE", other.clone()),
        ("GIT_COMMON_DIR", other.join(".git")),
        // The repository's own, but another worktree's.
        ("GIT_WORK_TREE", wt.clone()),
    ] {
        let err = refusal(&run(&[(k, &v)], &r.main), &["ready"]);
        assert!(err.contains(&format!("unset {k}")), "{err}");
        // Git ran only to read the admitted repository's own config: nothing
        // was found from here, and nothing ran in the other repository.
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        let own = format!("--git-dir={}", r.main.join(".git").display());
        assert!(
            calls
                .lines()
                .all(|l| l.contains(&own) && !l.contains("rev-parse")),
            "{k}: {calls}"
        );
    }
    assert!(!marker.exists());
    // What git sets for a hook — here and in the linked worktree, relative or
    // not — is the repository 5w runs in.
    let gd = r.main.join(".git/worktrees/a-x");
    assert!(gd.is_dir());
    let main_git = r.main.join(".git");
    for (vars, cwd) in [
        (vec![("GIT_DIR", Path::new(".git"))], &r.main),
        (vec![("GIT_DIR", main_git.as_path())], &r.main),
        (
            vec![("GIT_DIR", main_git.as_path()), ("GIT_WORK_TREE", &r.main)],
            &r.main,
        ),
        (vec![("GIT_DIR", gd.as_path())], &wt),
        (
            vec![
                ("GIT_DIR", gd.as_path()),
                ("GIT_COMMON_DIR", main_git.as_path()),
            ],
            &wt,
        ),
    ] {
        let o = run(&vars, cwd);
        assert!(
            o.status.success(),
            "{vars:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
}

/// A revision given on the command line that reads like a git option is a
/// revision or a refusal: `--output=<path>` never has git write the file.
#[test]
fn a_revision_argument_named_like_an_option_writes_nothing() {
    let r = Repo::new("optrev");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "f/one"]);
    r.commit_in(&r.wt("f/one"), "one.txt", "x\n");
    r.ok(&r.main, &["submit", "1", "f/one"]);
    let victim = r.root.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let flag = format!("--output={}/y", victim.display());
    let range = format!("{flag}..main");
    // Planted, so the name resolves and reaches git if anything lets it.
    let planted = format!("--output={}/x", victim.display());
    r.git(
        &r.main,
        &["update-ref", &format!("refs/heads/{planted}"), "HEAD~1"],
    );
    let planted_range = format!("{planted}..main");
    for args in [
        &["lint", &flag][..],
        &["lint", &range],
        &["lint", &planted_range],
        &["accept", "1", "--at", &flag],
        &["accept", "1", "--at", &planted],
        &["audit", "--since", &flag],
        &["audit", "--since", &planted],
        &["ci", "--base", &flag, "--head", "main"],
        &["ci", "--base", "main", "--head", &flag],
        &["ci", "--base", &planted, "--head", "main"],
        &["ci", "--base", "main", "--head", &planted],
    ] {
        let o = r.cli(&r.main, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {err}");
        let written: Vec<_> = std::fs::read_dir(&victim).unwrap().flatten().collect();
        assert!(written.is_empty(), "5w {args:?} wrote {written:?}: {err}");
    }
}
