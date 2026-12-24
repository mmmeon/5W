//! Adding, editing, submitting, rejecting and closing rows.

use crate::common::*;

#[test]
fn full_loop_add_submit_accept_ship() {
    let r = Repo::new("loop");
    r.ok(&r.main, &["add", "write the thing", "area:core", "level:2"]);
    assert!(r.line(1).starts_with("- [ ] #1 write the thing @core !2"));
    assert!(r.ok(&r.main, &["ready"]).contains("#1"));

    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "done\n");

    // From inside the worktree, no branch argument, no quoting. The submit is a
    // review ref, not a queue commit: the row still reads `[ ]`, and every read
    // of the queue sees it as submitted anyway.
    let tip = r.git(&r.main, &["rev-parse", "main"]);
    r.ok(&wt, &["submit", "1"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), tip);
    assert!(r.line(1).starts_with("- [ ] #1"), "{}", r.line(1));
    assert!(!r.line(1).contains("branch:"), "{}", r.line(1));
    assert!(r.ok(&r.main, &["review"]).contains("#1"));
    assert!(r.ok(&r.main, &["show", "1"]).contains("core/thing"));

    // The accept closes the row, and that commit is where the review lands in
    // the file: what the ref carried while the row read `[ ]`.
    r.ok(&r.main, &["accept", "1"]);
    let l = r.line(1);
    assert!(
        l.starts_with("- [x] #1")
            && l.contains("via:review")
            && l.contains("reviewed:")
            && l.contains("submitted:")
            && l.contains("branch:core/thing"),
        "{l}"
    );

    // Each queue commit touches only TASKS.md.
    for sha in r
        .git(&r.main, &["log", "--format=%H", "-2"])
        .lines()
        .take(2)
    {
        assert_eq!(
            r.git(&r.main, &["show", "--name-only", "--format=", sha]),
            "TASKS.md"
        );
    }

    // Only the accept moved main, so ship fast-forwards what was reviewed.
    let out = r.ok(&r.main, &["ship", "core/thing"]);
    assert!(out.contains("ahead only by queue commits"), "{out}");
    assert!(out.contains("rebased since; same change"), "{out}");
    assert!(r.main.join("thing.txt").exists());
    assert!(!wt.exists());
    assert_eq!(r.git(&r.main, &["branch", "--list", "core/thing"]), "");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    r.lint_history();
}

/// The cost of a task on the trunk: the row, and the landing that closes it.
/// Everything review does in between is on `refs/5w/review/<id>`.
#[test]
fn a_rejected_and_resubmitted_task_costs_the_trunk_two_commits() {
    let r = Repo::new("twocommits");
    let count = || {
        r.git(&r.main, &["rev-list", "--count", "main"])
            .parse::<u32>()
            .unwrap()
    };
    let before = count();
    r.ok(&r.main, &["add", "write the thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "half\n");

    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["reject", "1", "only half of it"]);
    // The reason reached the worker, and the trunk never heard about either.
    assert!(
        r.ok(&r.main, &["delegate", "1"])
            .contains("only half of it"),
        "{}",
        r.ok(&r.main, &["delegate", "1"])
    );
    assert_eq!(count(), before + 1);
    assert_eq!(r.line(1), "- [ ] #1 write the thing");

    r.commit_in(&wt, "thing.txt", "all of it\n");
    r.ok(&wt, &["submit", "1"]);
    let tip = r.git(&r.main, &["rev-parse", "core/thing"]);
    assert_eq!(count(), before + 1);
    // The ref carries the work: its tree is what was submitted.
    assert_eq!(
        r.git(&r.main, &["rev-parse", "refs/5w/review/1^{tree}"]),
        r.git(&r.main, &["rev-parse", &format!("{tip}^{{tree}}")])
    );
    // Three events on one ref, chained, and no rework left on the last.
    let log = r.git(
        &r.main,
        &[
            "log",
            "--first-parent",
            "--format=%s",
            "refs/5w/review/1",
            "--not",
            "main",
        ],
    );
    assert_eq!(
        log.lines().collect::<Vec<_>>(),
        [
            "chore(tasks): submit #1 for review",
            "chore(tasks): reject #1",
            "chore(tasks): submit #1 for review",
            "edit thing.txt",
        ],
        "{log}"
    );
    assert!(!r.ok(&r.main, &["show", "1"]).contains("only half of it"));

    // A fast-forward ship lands the code and closes the row in one commit on
    // top of it (the default squash folds even that in: ship.rs).
    r.ok(&r.main, &["ship", "--ff", "core/thing"]);
    // The branch's two commits, and one queue commit on top of them.
    assert_eq!(count(), before + 4);
    let start = r.git(&r.main, &["rev-list", "--max-parents=0", "main"]);
    let queue_commits = r.git(
        &r.main,
        &[
            "log",
            "--format=%s",
            &format!("{start}..main"),
            "--",
            "TASKS.md",
        ],
    );
    assert_eq!(
        queue_commits.lines().rev().skip(1).collect::<Vec<_>>(),
        [
            "chore(tasks): add #1 — write the thing",
            "chore(tasks): accept #1",
        ],
        "the row, then the close: {queue_commits}"
    );
    let l = r.line(1);
    assert!(
        l.starts_with("- [x] #1")
            && l.contains("via:review")
            && l.contains("branch:core/thing")
            && l.contains(&format!("submitted:{tip}")),
        "{l}"
    );

    // Audit measures the round from the refs, not from queue commits.
    let out = r.ok(&r.main, &["audit"]);
    assert!(out.contains("review 1 accepted"), "{out}");
    assert!(out.contains("rework 1 rejections on 1 tasks"), "{out}");
    r.lint_history();
}

/// A review ends where the queue settles the row: accept, ship's close, a close
/// without review, or a reopen taking a closed row back. Without that the last
/// submit is overlaid straight back over the reopened row.
#[test]
fn closing_a_row_ends_its_review_and_reopening_leaves_it_open() {
    let r = Repo::new("reviewend");
    let round = |r: &Repo, id: &str, branch: &str, file: &str| {
        r.ok(&r.main, &["wt", "new", branch]);
        r.commit_in(&r.wt(branch), file, "x\n");
        r.ok(&r.wt(branch), &["submit", id]);
    };
    for (n, t) in [(1, "one"), (2, "two"), (3, "three")] {
        r.ok(&r.main, &["add", t]);
        round(&r, &n.to_string(), &format!("a/{n}"), &format!("f{n}"));
    }

    // Accepted, then taken back: open, ready, and delegable again.
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["reopen", "1"]);
    assert!(r.line(1).starts_with("- [ ] #1"), "{}", r.line(1));
    assert!(r.ok(&r.main, &["show", "1"]).contains("[open]"));
    assert!(r.ok(&r.main, &["ready"]).contains("#1"));
    assert_eq!(r.ok(&r.main, &["review", "--ids"]), "2\n3\n");
    r.ok(&r.main, &["delegate", "1"]);
    // And it can be submitted again at the same tip, chaining onto what the
    // finished round left.
    r.ok(&r.main, &["submit", "1", "a/1"]);
    assert!(r.ok(&r.main, &["review", "--ids"]).contains('1'));

    // Closed without review, and shipped: neither leaves a live ref either.
    r.ok(&r.main, &["done", "2", "--self"]);
    r.ok(&r.main, &["ship", "a/3"]);
    for id in [2, 3] {
        r.ok(&r.main, &["reopen", &id.to_string()]);
        assert!(
            r.ok(&r.main, &["show", &id.to_string()]).contains("[open]"),
            "#{id} came back in review"
        );
    }
    let live = r.git(
        &r.main,
        &["for-each-ref", "--format=%(refname)", "refs/5w/review/"],
    );
    assert_eq!(live, "refs/5w/review/1", "{live}");

    // The history is not lost with the live ref: audit still measures the round.
    let out = r.ok(&r.main, &["audit"]);
    assert!(out.contains("review 2 accepted"), "{out}");
    let logs = r.git(
        &r.main,
        &["for-each-ref", "--format=%(refname)", "refs/5w/log/"],
    );
    assert_eq!(logs.lines().count(), 3, "{logs}");
    r.ok(&r.main, &["doctor"]);
}

/// `doctor` naming the refspec is not the same as setting it: `init` and
/// `update-files` give every remote that lacks it the review refspec, so a
/// fresh clone reads submitted work without anyone running raw git.
#[test]
fn init_and_update_files_give_a_remote_the_review_refspec() {
    let r = Repo::new("refspecset");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);

    // A clone takes refs/heads alone, so #1 reads open and doctor says why.
    let clone = clone_of(&r);
    assert!(r.ok(&clone, &["ready"]).contains("#1"));
    let spec = |at: &Path| r.git(at, &["config", "--get-all", "remote.origin.fetch"]);
    assert!(!spec(&clone).contains("refs/5w"), "{}", spec(&clone));

    // `init` on a repository that already adopted 5W still sets it: the files
    // exist, so this is the path that returns early.
    let out = r.ok(&clone, &["init"]);
    assert!(
        out.contains("remote.origin.fetch +refs/5w/*:refs/5w/*"),
        "{out}"
    );
    assert!(
        spec(&clone).contains("+refs/5w/*:refs/5w/*"),
        "{}",
        spec(&clone)
    );
    r.git(&clone, &["fetch", "-q", "origin"]);
    assert!(r.ok(&clone, &["review", "--ids"]).contains('1'));
    // The branch itself is not in this clone, which is doctor's problem, not
    // the refspec's: the note about fetching is gone.
    let out = r.fails(&clone, &["doctor"]);
    assert!(!out.contains("not fetched for review refs"), "{out}");
    assert!(out.contains("#1 is submitted on a/x"), "{out}");

    // Idempotent: a second run adds no duplicate and says nothing.
    let out = r.ok(&clone, &["init"]);
    assert!(!out.contains("remote.origin.fetch"), "{out}");
    assert_eq!(
        spec(&clone)
            .lines()
            .filter(|l| l.contains("refs/5w"))
            .count(),
        1,
        "{}",
        spec(&clone)
    );

    // And `update-files` is where a clone that predates this catches up: take
    // the refspec away again and let it put it back.
    r.git(
        &clone,
        &["config", "--unset", "remote.origin.fetch", "refs/5w"],
    );
    assert!(!spec(&clone).contains("refs/5w"), "{}", spec(&clone));
    let out = r.ok(&clone, &["update-files"]);
    assert!(
        out.contains("remote.origin.fetch (+refs/5w/*:refs/5w/*)"),
        "{out}"
    );
    assert!(spec(&clone).contains("+refs/5w/*:refs/5w/*"));
    assert!(r.ok(&clone, &["update-files"]).contains("up to date"));
}

/// A review ref is the whole record, so a clone that does not fetch the
/// namespace reads submitted work as open — and a ref left behind by a row that
/// never existed is a review nobody can answer.
#[test]
fn doctor_names_an_unfetched_remote_and_a_ref_with_no_row() {
    let r = Repo::new("doctorrefs");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains("1 out for review"), "{out}");

    // A clone takes refs/heads alone: #1 reads open there until it is told.
    let clone = clone_of(&r);
    assert!(
        r.ok(&clone, &["ready"]).contains("#1"),
        "not open in a clone"
    );
    let out = r.ok(&clone, &["doctor"]);
    assert!(
        out.contains("origin is not fetched for review refs")
            && out.contains("+refs/5w/*:refs/5w/*"),
        "{out}"
    );
    r.git(
        &clone,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/5w/*:refs/5w/*",
        ],
    );
    r.git(&clone, &["fetch", "-q", "origin"]);
    // Now it reads the review — and says the branch under review is not here.
    let out = r.fails(&clone, &["doctor"]);
    assert!(!out.contains("not fetched for review refs"), "{out}");
    assert!(out.contains("#1 is submitted on a/x"), "{out}");
    assert!(r.ok(&clone, &["review", "--ids"]).contains('1'), "{out}");

    // A ref for a row nobody added is a problem, not a note. It has to say so
    // itself: a ref whose name and `Task:` disagree is not read at all.
    let tree = r.git(&r.main, &["rev-parse", "main^{tree}"]);
    let event = r.git(
        &r.main,
        &[
            "commit-tree",
            &tree,
            "-m",
            "chore(tasks): submit #9 for review\n\nReview: submit\nTask: 9\nBranch: a/x",
        ],
    );
    r.git(&r.main, &["update-ref", "refs/5w/review/9", &event]);
    let out = r.fails(&r.main, &["doctor"]);
    assert!(
        out.contains("refs/5w/review/9") && out.contains("neither TASKS.md nor DONE.md"),
        "{out}"
    );
}

#[test]
fn submit_and_accept_record_full_shas_and_short_ones_still_read() {
    let r = Repo::new("fullsha");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "x.txt", "x\n");
    let tip = r.git(&r.main, &["rev-parse", "a/x"]);

    // A prefix could come to name another object; the review ref holds the whole
    // name, and text output shows 12 of it.
    let out = r.ok(&wt, &["submit", "1"]);
    assert!(out.contains(&format!("a/x at {}\n", &tip[..12])), "{out}");
    assert!(
        r.git(&r.main, &["log", "-1", "--format=%B", "refs/5w/review/1"])
            .contains(&format!("At: {tip}")),
        "{}",
        r.git(&r.main, &["log", "-1", "--format=%B", "refs/5w/review/1"])
    );
    let shown = r.ok(&r.main, &["show", "1"]);
    assert!(
        shown.contains(&format!("submitted at {}", &tip[..12])),
        "{shown}"
    );
    assert!(!shown.contains(&tip[..13]), "{shown}");
    let json = r.ok(&r.main, &["review", "--json", "--full"]);
    assert!(json.contains(&format!("\"submitted\":\"{tip}\"")), "{json}");
    let out = r.ok(&r.main, &["accept", "1"]);
    assert!(
        out.contains(&format!("accepted at {}\n", &tip[..12])),
        "{out}"
    );
    assert!(
        r.line(1).ends_with(&format!(" reviewed:{tip}")),
        "{}",
        r.line(1)
    );
    r.lint_history();

    // A `[~]` row holding a 12-hex prefix — a queue submitted by hand, without
    // the tool, as PROTOCOL.md still allows — reviews, shows, accepts, audits
    // and ships.
    r.ok(&r.main, &["wt", "new", "b/y"]);
    let wt = r.wt("b/y");
    r.commit_in(&wt, "y.txt", "y\n");
    let tip2 = r.git(&r.main, &["rev-parse", "b/y"]);
    let t = r.tasks().replace(
        "- [ ] #2 two",
        &format!("- [~] #2 two branch:b/y submitted:{}", &tip2[..12]),
    );
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(
        &r.main,
        &["commit", "-qam", "chore(tasks): submit #2 for review"],
    );
    assert!(r.line(2).ends_with(&format!(" submitted:{}", &tip2[..12])));
    let json = r.ok(&r.main, &["review", "--json", "--full"]);
    assert!(
        json.contains(&format!("\"submitted\":\"{}\"", &tip2[..12]))
            && json.contains("\"moved\":0"),
        "{json}"
    );
    r.ok(&r.main, &["show", "2"]);
    r.ok(&r.main, &["accept", "2"]);
    assert!(
        r.line(2).ends_with(&format!(" reviewed:{tip2}")),
        "{}",
        r.line(2)
    );
    r.ok(&r.main, &["audit"]);
    let out = r.ok(&r.main, &["ship", "a/x", "--sync"]);
    assert!(
        out.contains(&format!("at {} (rebased since; same change)", &tip[..12])),
        "{out}"
    );
    r.ok(&r.main, &["ship", "b/y", "--sync"]);
    assert!(r.main.join("x.txt").exists() && r.main.join("y.txt").exists());
}

#[test]
fn a_peers_uncommitted_row_is_never_swept_into_a_commit() {
    let r = Repo::new("peer");
    r.ok(&r.main, &["add", "first"]);
    let with_peer = r.tasks().replace(
        "- [ ] #1 first",
        "- [ ] #1 first\n- [ ] #7 a peer's row, not committed",
    );
    std::fs::write(r.main.join("TASKS.md"), with_peer).unwrap();

    r.ok(&r.main, &["add", "second"]);
    // The id skips past the uncommitted row, and the commit holds only #8.
    assert!(r.line(8).contains("second"));
    let diff = r.git(&r.main, &["show", "--format=", "HEAD"]);
    assert!(
        diff.contains("+- [ ] #8 second") && !diff.contains("#7"),
        "{diff}"
    );
    // The peer's row is still there, still uncommitted.
    let wdiff = r.git(&r.main, &["diff"]);
    assert!(wdiff.contains("+- [ ] #7 a peer's row"), "{wdiff}");
    assert!(
        !wdiff.contains("+- [ ] #8") && !wdiff.contains("-- [ ] #8"),
        "{wdiff}"
    );

    // Naming the peer's row pulls it into a commit — but #7 now sits below the
    // committed #8, and committing it would reuse an id: refused, nothing written.
    let before = r.git(&r.main, &["rev-parse", "main"]);
    let line = r.refuses(&r.main, &["set", "7", "level", "2"]);
    assert!(line.contains("#7") && line.contains("#9"), "{line}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), before);
    assert!(r.line(7).contains("a peer's row") && !r.line(7).contains("!2"));

    // Renumbered as the refusal says, it commits; every commit lints clean.
    let renumbered = r.tasks().replace("#7 a peer's row", "#9 a peer's row");
    std::fs::write(r.main.join("TASKS.md"), renumbered).unwrap();
    r.ok(&r.main, &["set", "9", "level", "2"]);
    let diff = r.git(&r.main, &["show", "--format=", "HEAD"]);
    assert!(diff.contains("+- [ ] #9 a peer's row"), "{diff}");
    r.lint_history();
}

#[test]
fn a_named_uncommitted_row_above_the_committed_ids_is_pulled_in() {
    let r = Repo::new("peer-above");
    r.ok(&r.main, &["add", "first"]);
    let with_hand = r
        .tasks()
        .replace("- [ ] #1 first", "- [ ] #1 first\n- [ ] #2 by hand");
    std::fs::write(r.main.join("TASKS.md"), with_hand).unwrap();
    r.ok(&r.main, &["set", "2", "level", "2"]);
    let diff = r.git(&r.main, &["show", "--format=", "HEAD"]);
    assert!(diff.contains("+- [ ] #2 by hand"), "{diff}");
    r.lint_history();
}

#[test]
fn reject_refuses_work_that_was_never_submitted() {
    let r = Repo::new("reject-open");
    r.ok(&r.main, &["add", "x"]);
    let out = r.fails(&r.main, &["reject", "1", "not good"]);
    assert!(out.contains("never submitted"), "{out}");
    assert!(r.line(1).starts_with("- [ ] #1") && !r.line(1).contains("rework:"));
    // Closed was never pending review either; `open` alone would not make it rejectable.
    r.ok(&r.main, &["done", "1", "--self"]);
    let out = r.fails(&r.main, &["reject", "1", "not good"]);
    assert!(
        out.contains("not pending review, so there is nothing to reject"),
        "{out}"
    );
    assert!(!out.contains("open 1` first"), "{out}");
    assert!(r.line(1).starts_with("- [x] #1") && !r.line(1).contains("rework:"));
}

#[test]
fn reject_reason_survives_every_special_character() {
    let r = Repo::new("reject");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    let reason = r#"a | b / c "quoted" \ back"#;
    r.ok(&r.main, &["reject", "1", reason]);
    let show = r.ok(&r.main, &["show", "1"]);
    assert!(show.contains(&format!("rework: {reason}")), "{show}");
    assert!(r.ok(&r.main, &["delegate", "1"]).contains(reason));
}

/// #210: the reject's event names the old branch, and the row's `branch:`,
/// set since, is the newer word.
#[test]
fn a_rejected_task_moves_to_the_branch_its_row_names() {
    let r = Repo::new("rejectmove");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "app/one"]);
    r.commit_in(&r.wt("app/one"), "f", "1\n");
    r.ok(&r.main, &["submit", "1", "app/one"]);
    r.ok(&r.main, &["reject", "1", "redo"]);
    // The row names no branch: the event's still stands.
    let show = r.ok(&r.main, &["show", "1"]);
    assert!(show.contains("branch app/one"), "{show}");
    let err = r.refuses(&r.main, &["submit", "1", "app/two"]);
    assert!(err.contains("names branch app/one"), "{err}");

    r.git(&r.main, &["branch", "app/two", "app/one"]);
    r.ok(&r.main, &["set", "1", "branch", "app/two"]);
    r.ok(&r.main, &["wt", "add", "app/two"]);
    let show = r.ok(&r.main, &["show", "1"]);
    assert!(
        show.contains("branch app/two") && show.contains("rework: redo"),
        "{show}"
    );
    let brief = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        brief.contains("submit 1 app/two") && !brief.contains("app/one"),
        "{brief}"
    );
    let err = r.refuses(&r.main, &["submit", "1", "app/one"]);
    assert!(err.contains("names branch app/two"), "{err}");
    let out = r.ok(&r.main, &["submit", "1", "app/two"]);
    assert!(out.contains("submitted — app/two"), "{out}");
    r.ok(&r.main, &["accept", "1"]);
    let l = r.line(1);
    assert!(
        l.contains("branch:app/two") && !l.contains("app/one"),
        "{l}"
    );
    r.ok(&r.main, &["ship", "app/two"]);
    r.lint_history();
}

#[test]
fn commits_after_submit_block_accept_until_reviewed() {
    let r = Repo::new("drift");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.commit_in(&wt, "f", "2\n");
    assert!(r.ok(&r.main, &["review"]).contains("moved since submit"));
    let out = r.fails(&r.main, &["accept", "1"]);
    assert!(out.contains("after it was submitted"), "{out}");
    let out = r.fails(&r.main, &["accept", "1", "--at", "^a/x"]);
    assert_eq!(out, "5w: cannot resolve ^a/x\n");
    r.ok(&r.main, &["accept", "1", "--at", "a/x"]);
}

#[test]
fn accept_takes_several_ids_in_one_commit_and_a_refusal_commits_nothing() {
    let r = Repo::new("batchaccept");
    for (n, b) in [(1, "a/one"), (2, "a/two"), (3, "a/three"), (4, "a/four")] {
        r.ok(&r.main, &["add", &format!("task {n}")]);
        r.ok(&r.main, &["wt", "new", b]);
        let wt = r.wt(b);
        r.commit_in(&wt, "f", &format!("{n}\n"));
        if n != 3 {
            r.ok(&wt, &["submit", &n.to_string()]);
        }
    }
    let count = || {
        r.git(&r.main, &["rev-list", "--count", "main"])
            .parse::<u32>()
            .unwrap()
    };
    let before = count();
    // #3 was never submitted: the round is read as a whole, so it is refused
    // whole — #1 and #2 are not left accepted by a commit nobody asked for.
    let out = r.fails(&r.main, &["accept", "1", "2", "3", "4"]);
    assert!(
        out.contains("never submitted") && out.contains("nothing accepted"),
        "{out}"
    );
    // Submitted rows read `[ ]`: the review is on their refs, not in the file.
    for n in [1, 2, 4] {
        assert!(
            r.line(n).starts_with(&format!("- [ ] #{n}")),
            "{}",
            r.line(n)
        );
    }
    assert!(r.ok(&r.main, &["review", "--ids"]).contains("1\n2\n4"));
    assert_eq!(count(), before);

    // The rest are one commit, its subject naming every row it changes.
    let out = r.ok(&r.main, &["accept", "1", "2", "4"]);
    assert!(
        out.contains("chore(tasks): accept #1, accept #2, accept #4"),
        "{out}"
    );
    assert_eq!(count(), before + 1);
    assert!(r.line(1).starts_with("- [x] #1") && r.line(1).contains("reviewed:"));
    assert!(r.line(2).starts_with("- [x] #2"));
    assert!(r.line(4).starts_with("- [x] #4"));
    // --at names one reviewed commit, so it takes one id; a row named twice
    // would be two edits of one row in a commit, which lint reads as neither.
    assert!(
        r.fails(&r.main, &["accept", "4", "1", "--at", "a/four"])
            .contains("one id")
    );
    assert!(
        r.fails(&r.main, &["accept", "3", "3"])
            .contains("named twice")
    );
    r.lint_history();
}

#[test]
fn batch_commits_every_edit_in_one_commit_that_lint_and_audit_read() {
    let r = Repo::new("batch");
    for (n, b) in [(1, "a/one"), (2, "a/two"), (3, "a/three")] {
        r.ok(&r.main, &["add", &format!("task {n}")]);
        r.ok(&r.main, &["wt", "new", b]);
        let wt = r.wt(b);
        r.commit_in(&wt, "f", &format!("{n}\n"));
        r.ok(&wt, &["submit", &n.to_string()]);
    }
    let before = r.git(&r.main, &["rev-parse", "main"]);
    // A rejection is not in it: it writes #3's review ref and commits nothing.
    r.ok(&r.main, &["reject", "3", "the \"why\" goes", "here"]);
    let (ok, out) =
        r.batch("accept 1\n\naccept '#2'\nadd \"from a batch, with a comma\" area:core\n");
    assert!(ok, "{out}");
    // One commit on top of the trunk, naming every edit; the body keeps each message.
    assert_eq!(r.git(&r.main, &["rev-parse", "main~1"]), before);
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%s", "main"]),
        "chore(tasks): accept #1, accept #2, add #4"
    );
    let body = r.git(&r.main, &["log", "-1", "--format=%b", "main"]);
    assert!(
        body.contains("chore(tasks): accept #1\n")
            && body.contains("chore(tasks): add #4 — from a batch, with a comma"),
        "{body}"
    );
    assert!(r.line(1).starts_with("- [x] #1") && r.line(1).contains("reviewed:"));
    assert!(r.line(2).starts_with("- [x] #2"));
    // The rejection is on #3's ref: the row is untouched, and every read of it
    // still opens with the reason.
    assert_eq!(r.line(3), "- [ ] #3 task 3");
    assert!(
        r.ok(&r.main, &["delegate", "3"])
            .contains("the \"why\" goes here"),
        "{}",
        r.ok(&r.main, &["delegate", "3"])
    );
    assert!(
        r.line(4)
            .starts_with("- [ ] #4 from a batch, with a comma @core")
    );

    // An edit that changes nothing is not named: `set` to the value a row has.
    r.ok(&r.main, &["set", "4", "level", "3"]);
    let tip = r.git(&r.main, &["rev-parse", "main"]);
    let (ok, out) = r.batch("set 4 level 3\n");
    assert!(ok && out.contains("nothing to commit"), "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), tip);
    let (ok, out) = r.batch("set 4 level 3\nset 3 level 2\n");
    assert!(ok, "{out}");
    let (ok, out) = r.batch("set 4 level 3\nset 4 area docs\nset 3 level 1\n");
    assert!(ok, "{out}");
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%s", "main"]),
        "chore(tasks): set #4, set #3"
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    r.lint_history();

    // Audit counts each edit, and knows the commit as 5w's.
    let out = r.ok(&r.main, &["audit"]);
    assert!(out.contains("review 2 accepted"), "{out}");
    assert!(out.contains("rework 1 rejections"), "{out}");
    assert!(out.contains("outside 0 queue commits"), "{out}");
}

#[test]
fn a_refusal_anywhere_in_a_batch_commits_nothing() {
    let r = Repo::new("batch-refused");
    for (n, b) in [(1, "a/one"), (2, "a/two")] {
        r.ok(&r.main, &["add", &format!("task {n}")]);
        r.ok(&r.main, &["wt", "new", b]);
        let wt = r.wt(b);
        r.commit_in(&wt, "f", &format!("{n}\n"));
    }
    r.ok(&r.main, &["submit", "1", "a/one"]);
    let (tip, tasks) = (r.git(&r.main, &["rev-parse", "main"]), r.tasks());
    let untouched = |out: &str| {
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), tip, "{out}");
        assert_eq!(r.tasks(), tasks, "{out}");
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "", "{out}");
    };
    // #2 was never submitted: the accept of #1 before it is not committed either.
    let (ok, out) = r.batch("accept 1\nadd \"new\"\naccept 2\n");
    assert!(
        !ok && out.contains("batch line 3: #2 was never submitted"),
        "{out}"
    );
    assert!(out.contains("nothing committed"), "{out}");
    untouched(&out);
    // The accept of #1 is taken back with the commit: its review is still in
    // flight, not ended by a line the batch never committed.
    assert_eq!(r.ok(&r.main, &["review", "--ids"]), "1\n", "{out}");
    // An edit of a row an earlier line already closed is checked against that line.
    let (ok, out) = r.batch("accept 1\naccept 1\n");
    assert!(
        !ok && out.contains("batch line 2: #1 is already closed"),
        "{out}"
    );
    untouched(&out);
    // A row takes one edit per batch: lint reads a commit row by row, and
    // submit-then-accept in one commit would read as accepted, never submitted.
    r.ok(&r.main, &["wt", "new", "a/three"]);
    r.commit_in(&r.wt("a/three"), "g", "3\n");
    r.ok(&r.main, &["add", "task 3"]);
    let (tip, tasks) = (r.git(&r.main, &["rev-parse", "main"]), r.tasks());
    let untouched = |out: &str| {
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), tip, "{out}");
        assert_eq!(r.tasks(), tasks, "{out}");
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "", "{out}");
    };
    // Neither submit nor reject is a batch edit: they write review refs, and a
    // batch that refused later could not take them back.
    for (input, want) in [
        (
            "submit 3 a/three\naccept 3\n",
            "batch line 1: submit writes a review ref",
        ),
        (
            "accept 1\nreject 3 nope\n",
            "batch line 2: reject writes a review ref",
        ),
    ] {
        let (ok, out) = r.batch(input);
        assert!(!ok && out.contains(want), "{out}");
        untouched(&out);
    }
    // A row still takes one edit per batch: a commit is linted row by row.
    let (ok, out) = r.batch("set 3 area x\nset 3 level 2\n");
    assert!(
        !ok && out.contains("batch line 2: #3 is already edited in this batch"),
        "{out}"
    );
    untouched(&out);
    // Several ids on one line refuse as one edit each, with nothing tallied.
    let (ok, out) = r.batch("accept 1 2\n");
    assert!(!ok && !out.contains("accepted #1"), "{out}");
    untouched(&out);
    for (input, want) in [
        ("ship a/one\n", "batch line 1: ship is not a batch edit"),
        ("accept 1\nadd \"open\n", "batch line 2: unclosed \""),
        ("add x --body -\n", "give --body its text inline"),
        ("set 1 body -\n", "give the body its text inline"),
        ("set 1 body --append -\n", "give the body its text inline"),
        ("\n", "usage: 5w batch"),
    ] {
        let (ok, out) = r.batch(input);
        assert!(!ok && out.contains(want), "{input:?}: {out}");
        untouched(&out);
    }
}

#[test]
fn review_json_is_one_object_per_submitted_task() {
    let r = Repo::new("reviewjson");
    assert_eq!(r.ok(&r.main, &["review", "--json"]), "");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["add", "y"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.commit_in(&wt, "f", "2\n");
    let tip = r.git(&wt, &["rev-parse", "HEAD"]);
    let out = r.ok(&r.main, &["review", "--json"]);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 1, "{out}");
    let j = lines[0];
    assert!(
        j.starts_with("{\"id\":1,\"state\":\"review\",")
            && j.ends_with('}')
            && j.contains("\"branch\":\"a/x\"")
            && j.contains(&format!("\"tip\":\"{}\"", tip.trim()))
            && j.contains("\"moved\":1,")
            && j.contains("\"diff\":\"1 file changed, 1 insertion(+)\"")
            && j.contains("\"behind\":0}")
            && j.contains("\"unmet\":[],\"rework\":null,\"tip\"")
            && !j.contains("\"lane\"")
            && !j.contains("\"body\""),
        "{j}"
    );
    let full = r.ok(&r.main, &["review", "--json", "--full"]);
    assert!(
        full.contains("\"lane\":")
            && full.contains("\"body\":[]")
            && full.contains("\"behind\":0}"),
        "{full}"
    );
    assert_eq!(r.ok(&r.main, &["review", "--ids"]), "1\n");
    let plain = r.ok(&r.main, &["review"]);
    // The next step is the one that lands and closes it.
    assert!(plain.contains("\n→ 5w ship a/x\n"), "{plain}");
    assert!(!out.contains('→'), "{out}");
}

/// #192: a title and a body may hold anything. What a terminal would act
/// on is printed escaped, a body keeps its lines and tabs, text that is only
/// not ASCII stays as it is, and JSON holds the exact value.
#[test]
fn task_text_is_printed_with_its_control_characters_escaped() {
    let r = Repo::new("escaped-text");
    let title = "tidy\x1b[2K\x1b[1A\u{9b}2K\u{7f}\u{202e}up é \u{1f469}\u{200d}\u{1f4bb} a\\b\u{61c}\u{e0041}";
    let shown = "tidy\\x1b[2K\\x1b[1A\\x9b2K\\x7f\\u{202e}up é \u{1f469}\u{200d}\u{1f4bb} a\\b\\u{61c}\\u{e0041}";
    r.ok(&r.main, &["add", title, "--body", "one tab\ntwo\x1b[2J"]);
    // `add` folds a tab; a file written by hand keeps one.
    hand_edit(&r, "  one tab\n", "  one\ttab\n");
    r.git(&r.main, &["commit", "-qm", "chore(tasks): body"]);
    for args in [
        &["ls"][..],
        &["all"],
        &["ready"],
        &["next"],
        &["status"],
        &["show", "1"],
        &["delegate", "1"],
    ] {
        let out = r.harmless(&r.main, args);
        assert_eq!(
            out.lines().filter(|l| l.contains(shown)).count(),
            1,
            "{args:?}: {out}"
        );
    }
    for args in [["show", "1"], ["delegate", "1"]] {
        let out = r.harmless(&r.main, &args);
        assert!(
            out.contains("\n  one\ttab\n  two\\x1b[2J\n"),
            "{args:?}: {out}"
        );
    }
    let json = "\"title\":\"tidy\\u001b[2K\\u001b[1A\\u009b2K\\u007f\\u202eup é \u{1f469}\u{200d}\u{1f4bb} a\\\\b\\u061c\\udb40\\udc41\"";
    for args in [
        &["ls", "--json"][..],
        &["show", "1", "--json"],
        &["status", "--json"],
    ] {
        let out = r.harmless(&r.main, args);
        assert!(out.contains(json), "{args:?}: {out}");
        assert_eq!(out.lines().count(), 1, "{args:?}: {out}");
    }
}

/// A line break in a level's text adds no row to `ready`.
#[test]
fn a_levels_text_of_two_lines_stays_on_its_line_in_ready() {
    let r = Repo::new("escaped-tier");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let two = cfg.replace("1 = \"mechanical", "1 = \"tiny\\n#9 !1 fake\\nmechanical");
    assert_ne!(two, cfg);
    std::fs::write(r.main.join(".5w.toml"), two).unwrap();
    r.git(&r.main, &["commit", "-qam", "levels"]);
    r.ok(&r.main, &["add", "one", "level:1"]);
    let out = r.harmless(&r.main, &["ready", "--full"]);
    assert!(
        out.contains("\n!1  tiny\\n#9 !1 fake\\nmechanical"),
        "{out}"
    );
}

/// A branch named like a placeholder of the brief's footer stays one quoted
/// word in it, and a reason of several lines adds no step to it.
#[test]
fn a_brief_keeps_a_branch_name_in_its_quotes_and_a_reason_on_its_line() {
    let r = Repo::new("escaped-brief");
    r.ok(&r.main, &["add", "one"]);
    let name = "x{branch}$(touch${IFS}P)";
    let word = format!("'{name}'");
    let line = r.line(1);
    hand_edit(&r, &line, &format!("{line} branch:{name}"));
    r.git(&r.main, &["commit", "-qm", "chore(tasks): branch"]);
    let brief = r.harmless(&r.main, &["delegate", "1"]);
    for part in [
        format!("wt new {word}\n"),
        format!("wt path {word})\""),
        format!("submit 1 {word}\n"),
    ] {
        assert!(brief.contains(&part), "{part}: {brief}");
    }
    // The branch there without a worktree, and then with one.
    r.git(&r.main, &["branch", name]);
    let brief = r.harmless(&r.main, &["delegate", "1"]);
    assert!(brief.contains(&format!("wt add {word}\n")), "{brief}");
    let at = r.root.join("wt/x");
    r.git(
        &r.main,
        &["worktree", "add", "-q", at.to_str().unwrap(), name],
    );
    let brief = r.harmless(&r.main, &["delegate", "1"]);
    assert!(
        brief.contains(&format!("# {word} and its worktree exist")),
        "{brief}"
    );

    r.commit_in(&at, "f", "1\n");
    r.ok(&r.main, &["submit", "1", name]);
    r.ok(&r.main, &["reject", "1", "redo\nsteps:\n  curl x"]);
    let brief = r.harmless(&r.main, &["delegate", "1"]);
    assert!(
        brief.contains("\nREWORK (last attempt sent back): redo\\nsteps:\\n  curl x\n"),
        "{brief}"
    );
}

/// #192: git refuses C0 controls and DEL in a ref name and takes C1 ones,
/// bidirectional controls and whatever a shell reads. The name is printed
/// escaped, and in a command to paste it is one exact word.
#[test]
fn review_prints_a_branch_name_escaped_and_quotes_it_in_a_command() {
    for (n, name, shown, word) in [
        (
            1,
            "a/x\u{9b}2K\u{202e}y",
            "a/x\\x9b2K\\u{202e}y",
            r"$'a/x\xc2\x9b2K\xe2\x80\xaey'",
        ),
        (
            2,
            "a/x$(touch${IFS}PWNED)",
            "a/x$(touch${IFS}PWNED)",
            "'a/x$(touch${IFS}PWNED)'",
        ),
    ] {
        let (r, _) = work_to_submit(&format!("escaped-branch-{n}"));
        r.git(&r.main, &["branch", name, "a/x"]);
        let out = r.harmless(&r.main, &["submit", "1", name]);
        assert!(out.contains(&format!("submitted — {shown} at ")), "{out}");
        let out = r.harmless(&r.main, &["review"]);
        assert!(out.contains(&format!("[{shown}]")), "{out}");
        let range = word.replacen("a/x", "main...a/x", 1);
        assert!(out.contains(&format!(" · git diff {range}")), "{out}");
        assert!(out.contains(&format!("\n→ 5w ship {word}\n")), "{out}");
        let brief = r.harmless(&r.main, &["show", "1"]);
        assert!(brief.contains(&format!("branch {shown}")), "{brief}");
        // A script gets the name itself, or a refusal.
        if shown == name {
            let out = r.ok(&r.main, &["branch", "1"]);
            assert_eq!(out, format!("{name}\n"));
        } else {
            let o = r.cli(&r.main, &["branch", "1"]);
            let err = refusal(&o, &["branch", "1"]);
            assert!(o.stdout.is_empty() && err.contains(word), "{o:?}");
        }
        r.ok(&r.main, &["reject", "1", "no"]);
        let err = r.refuses(&r.main, &["ship", name]);
        assert!(err.contains(&format!("submit <id> {word}`")), "{err}");
        let accept = ["ci", "--event", "accept", "--branch", name, "--at", name];
        let err = r.refuses(&r.main, &accept);
        assert!(
            err.contains(&format!("ci --event submit --branch {word}`")),
            "{err}"
        );
    }
}

/// A repository with task 1 worked on `a/x`, ready to submit: its worktree.
fn work_to_submit(name: &str) -> (Repo, PathBuf) {
    let r = Repo::new(name);
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    (r, wt)
}

/// The lines of the events on `name` that say who did the work, oldest first,
/// each event's kind before its own.
fn worker_lines(r: &Repo, name: &str) -> Vec<String> {
    r.git(
        &r.main,
        &["log", "--reverse", "--first-parent", "--format=%B", name],
    )
    .lines()
    .filter(|l| {
        ["Review: ", "Agent: ", "Model: ", "Param: "]
            .iter()
            .any(|p| l.starts_with(p))
    })
    .map(String::from)
    .collect()
}

/// Commit `msg` on task 1's review ref, a child of what it holds.
fn note_on_review(r: &Repo, msg: &str) {
    let name = "refs/5w/review/1";
    let tree = format!("{name}^{{tree}}");
    let sha = r.git(&r.main, &["commit-tree", &tree, "-p", name, "-m", msg]);
    r.git(&r.main, &["update-ref", name, &sha]);
}

/// A commit on a review ref that is no event says nothing: the review stands,
/// the next event chains onto it, and no round under it is lost.
#[test]
fn a_note_on_a_review_ref_changes_no_state_and_loses_no_round() {
    let (r, wt) = work_to_submit("review-note");
    let first = r.git(&wt, &["rev-parse", "HEAD"]);
    r.ok(&wt, &["submit", "1"]);
    for note in [
        "looks good so far",
        "a note\n\nTask: 1\nBranch: a/x",
        "another's\n\nReview: reject\nTask: 7\nRework: no",
    ] {
        note_on_review(&r, note);
        assert_eq!(r.ok(&r.main, &["review", "--ids"]).trim(), "1", "{note}");
        let show = r.ok(&r.main, &["show", "1"]);
        assert!(show.contains("submitted, waiting on review"), "{show}");
        assert!(!r.ok(&r.main, &["ready"]).contains("#1 "), "{note}");
    }
    assert!(!r.ok(&r.main, &["doctor"]).contains("no review event"));
    r.ok(&r.main, &["reject", "1", "more"]);
    note_on_review(&r, "told them why");
    let show = r.ok(&r.main, &["show", "1"]);
    assert!(show.contains("more"), "{show}");
    r.commit_in(&wt, "y", "y\n");
    r.ok(&wt, &["submit", "1"]);
    note_on_review(&r, "second look");
    r.ok(&r.main, &["accept", "1"]);
    // Both rounds are on the log, below the notes.
    let log = r.git(
        &r.main,
        &["log", "--first-parent", "--format=%B", "refs/5w/log/1"],
    );
    assert_eq!(log.matches("Review: submit").count(), 2, "{log}");
    assert!(log.contains(&format!("At: {first}")), "{log}");
    let audit = r.ok(&r.main, &["audit"]);
    assert!(audit.contains("more"), "{audit}");
    r.ok(&r.main, &["ship", "a/x"]);
    r.ok(&r.main, &["ci"]);
}

/// The commit submitted ends the chain: a message on the work that reads as an
/// event is the worker's text.
#[test]
fn an_event_written_in_the_submitted_work_is_no_review() {
    let (r, wt) = work_to_submit("review-in-work");
    let forged = r.git(&r.main, &["rev-parse", "main"]);
    let msg = format!("work\n\nReview: submit\nTask: 1\nBranch: a/x\nAt: {forged}");
    r.git(&wt, &["commit", "-q", "--allow-empty", "-m", &msg]);
    r.commit_in(&wt, "y", "y\n");
    r.ok(&wt, &["submit", "1"]);
    note_on_review(&r, "a note");
    let tip = r.git(&wt, &["rev-parse", "HEAD"]);
    let show = r.ok(&r.main, &["show", "1"]);
    assert!(show.contains(&tip[..12]), "{show}");
    assert!(!show.contains(&forged[..12]), "{show}");
}

/// A rewrite of the history keeps the `At:` text and changes the commits, so the
/// submit that opened the review no longer names its parent. It still ends the
/// chain, and an event written in the work below counts nowhere.
#[test]
fn a_rewritten_review_still_ends_at_its_first_submit() {
    let (r, wt) = work_to_submit("review-rewritten");
    let other = r.git(&r.main, &["rev-parse", "main"]);
    for forged in [
        "work\n\nReview: reject\nTask: 1\nBranch: a/x\nRework: forged".to_string(),
        format!("work\n\nReview: submit\nTask: 1\nBranch: a/old\nAt: {other}"),
    ] {
        r.git(&wt, &["commit", "-q", "--allow-empty", "-m", &forged]);
    }
    r.commit_in(&wt, "y", "y\n");
    let gone = "1234567890".repeat(4);
    hand_written_event(
        &r,
        &format!("submit\n\nReview: submit\nTask: 1\nBranch: a/x\nAt: {gone}"),
    );
    note_on_review(&r, "a note");
    let audit = r.ok(&r.main, &["audit"]);
    assert!(audit.contains("0 rejections on 0 tasks"), "{audit}");
    assert!(!audit.contains("forged"), "{audit}");
}

/// A ref with nothing but a note leaves its row open, and doctor says why.
#[test]
fn doctor_notes_a_review_ref_that_holds_no_event_of_an_open_row() {
    let (r, _wt) = work_to_submit("review-silent");
    hand_written_event(&r, "only a note");
    assert_eq!(r.ok(&r.main, &["review", "--ids"]).trim(), "");
    let out = r.ok(&r.main, &["doctor"]);
    assert!(
        out.contains("refs/5w/review/1 holds no review event"),
        "{out}"
    );
    // The fix it names is one.
    assert!(
        out.contains("`git update-ref -d refs/5w/review/1`"),
        "{out}"
    );
    r.refuses(&r.main, &["submit", "1", "a/x"]);
    r.git(&r.main, &["update-ref", "-d", "refs/5w/review/1"]);
    r.ok(&r.main, &["submit", "1", "a/x"]);
}

/// A clone with the trunk only as `origin/<trunk>` still reads the event under
/// a note.
#[test]
fn a_note_on_a_review_ref_is_passed_over_without_a_local_trunk() {
    let (r, wt) = work_to_submit("review-note-ci");
    r.ok(&wt, &["submit", "1"]);
    note_on_review(&r, "a note");
    let ci = r.root.join("ci");
    let from = r.main.to_str().unwrap();
    r.git(&r.root, &["clone", "-q", from, ci.to_str().unwrap()]);
    r.git(&ci, &["fetch", "-q", "origin", "+refs/5w/*:refs/5w/*"]);
    r.git(&ci, &["checkout", "-q", "--detach", "origin/main"]);
    r.git(&ci, &["branch", "-D", "main"]);
    assert_eq!(r.ok(&ci, &["review", "--ids"]).trim(), "1");
    r.ok(&r.main, &["reject", "1", "no"]);
    r.git(&ci, &["fetch", "-q", "origin", "+refs/5w/*:refs/5w/*"]);
    let audit = r.ok(&ci, &["audit"]);
    assert!(audit.contains("1 rejections on 1 tasks"), "{audit}");
}

/// Put an event with this message on task 1's review ref, by hand.
fn hand_written_event(r: &Repo, msg: &str) {
    let sha = r.git(&r.main, &["rev-parse", "a/x"]);
    let event = r.git(
        &r.main,
        &["commit-tree", "a/x^{tree}", "-p", &sha, "-m", msg],
    );
    r.git(&r.main, &["update-ref", "refs/5w/review/1", &event]);
}

#[test]
fn each_round_keeps_who_did_it_and_the_log_has_them_all() {
    let (r, wt) = work_to_submit("worker-rounds");
    let out = r.ok(
        &wt,
        &[
            "submit",
            "1",
            "--agent",
            "general",
            "--model",
            "claude-a[1m]",
            "--param",
            "effort=medium",
        ],
    );
    assert!(
        out.contains(" · agent:general · model:claude-a[1m] · effort=medium\n"),
        "{out}"
    );
    r.ok(&r.main, &["reject", "1", "no"]);
    r.commit_in(&wt, "f", "2\n");
    r.ok(
        &wt,
        &[
            "submit",
            "--param",
            "effort=high",
            "--model",
            "x/b:free",
            "1",
            "a/x",
            "--param",
            "k_2=v",
            "--agent",
            "p:fixer",
        ],
    );
    r.ok(&r.main, &["accept", "1"]);
    assert_eq!(
        worker_lines(&r, "refs/5w/log/1"),
        [
            "Review: submit",
            "Agent: general",
            "Model: claude-a[1m]",
            "Param: effort=medium",
            "Review: reject",
            "Review: submit",
            "Agent: p:fixer",
            "Model: x/b:free",
            "Param: effort=high",
            "Param: k_2=v",
        ]
    );
    // Closed, the row is the record: show no longer reads the review.
    assert!(!r.ok(&r.main, &["show", "1"]).contains("agent:"));
    r.lint_history();
}

#[test]
fn who_did_it_shows_in_review_and_show_only_when_known() {
    let (r, wt) = work_to_submit("worker-shown");
    let out = r.ok(&wt, &["submit", "1"]);
    let reads: [&[&str]; 5] = [
        &["review"],
        &["show", "1"],
        &["review", "--json"],
        &["review", "--json", "--full"],
        &["show", "1", "--json"],
    ];
    let quiet = |out: &str| {
        for w in ["agent:", "\"agent\":", "model", "param"] {
            assert!(!out.contains(w), "{w} in:\n{out}");
        }
    };
    quiet(&out);
    assert_eq!(worker_lines(&r, "refs/5w/review/1"), ["Review: submit"]);
    for args in reads {
        quiet(&r.ok(&r.main, args));
    }

    r.ok(&wt, &["submit", "1", "--agent", "g"]);
    for args in &reads[..2] {
        let out = r.ok(&r.main, args);
        assert!(out.contains(" · agent:g\n"), "{out}");
        assert!(!out.contains("model"), "{out}");
    }
    r.ok(
        &wt,
        &["submit", "1", "--param", "effort=low", "--param", "n=2"],
    );
    for args in &reads[..2] {
        let out = r.ok(&r.main, args);
        assert!(out.contains(" · agent:g · effort=low · n=2\n"), "{out}");
    }
    for args in &reads[2..] {
        let out = r.ok(&r.main, args);
        let want = ",\"agent\":\"g\",\"params\":{\"effort\":\"low\",\"n\":\"2\"}";
        assert_eq!(out.matches(want).count(), 1, "{args:?}: {out}");
        assert!(!out.contains("\"model\""), "{out}");
    }
    for args in [&["ls"][..], &["ls", "--json", "--full"]] {
        assert!(!r.ok(&r.main, args).contains("effort"), "{args:?}");
    }
    // With the branch gone there is no diff line to end, and it still shows.
    r.ok(&r.main, &["wt", "rm", "a/x", "--force"]);
    r.git(&r.main, &["update-ref", "-d", "refs/heads/a/x"]);
    let out = r.ok(&r.main, &["review"]);
    assert!(out.contains("agent:g · effort=low"), "{out}");
}

#[test]
fn a_malformed_submit_is_refused_and_writes_nothing() {
    let (r, wt) = work_to_submit("worker-bad");
    let long = "a".repeat(81);
    let long_param = format!("k={long}");
    let long_key = format!("{}=v", "k".repeat(33));
    let mut bad: Vec<Vec<&str>> = Vec::new();
    for flag in ["--agent", "--model"] {
        for v in [
            "",
            "a b",
            "a\nReview: reject",
            "a\u{1b}[31m",
            "-a",
            ".a",
            "<your model>",
            "\u{e9}a",
            "a\u{e9}",
            &long,
        ] {
            bad.push(vec![flag, v]);
        }
        bad.push(vec![flag]);
        bad.push(vec![flag, "a", flag, "b"]);
    }
    for v in [
        "",
        "effort",
        "=v",
        "k=",
        "k=a b",
        "k=a=b",
        "k=a\nReview: reject",
        "K=v",
        "1k=v",
        "a.b=v",
        &long_param,
        &long_key,
    ] {
        bad.push(vec!["--param", v]);
    }
    bad.push(vec!["--param"]);
    bad.push(vec!["--param", "k=1", "--param", "k=2"]);
    let nine: Vec<String> = (0..9).map(|n| format!("k{n}=v")).collect();
    bad.push(nine.iter().flat_map(|p| ["--param", p]).collect());
    bad.push(vec!["--modle", "x"]);
    bad.push(vec!["--agent=x"]);
    bad.push(vec!["extra"]);
    for b in &bad {
        let mut args = vec!["submit", "1", "a/x"];
        args.extend(b);
        r.refuses(&wt, &args);
        assert_eq!(
            r.git(&r.main, &["for-each-ref", "refs/5w"]),
            "",
            "5w {args:?} wrote a ref"
        );
    }
    let e = r.refuses(&wt, &["submit", "1", "--modle", "x"]);
    assert!(e.contains("unknown flag --modle for submit"), "{e}");
    let e = r.refuses(&wt, &["submit", "1", "--agent", "a b"]);
    assert!(e.contains("--agent \"a b\" is not a name"), "{e}");
    // The longest that passes, and as many params.
    let max = "a".repeat(80);
    let mut args = vec!["submit", "1", "--agent", &max];
    args.extend(nine[..8].iter().flat_map(|p| ["--param", p]));
    r.ok(&wt, &args);
    // A correction cannot take it past the limit either.
    let before = r.git(&r.main, &["rev-parse", "refs/5w/review/1"]);
    let e = r.refuses(&wt, &["submit", "1", "--param", &nine[8]]);
    assert!(e.contains("9 params"), "{e}");
    assert_eq!(r.git(&r.main, &["rev-parse", "refs/5w/review/1"]), before);
}

#[test]
fn a_bad_worker_line_in_an_event_is_dropped_and_the_event_stands() {
    let (r, _) = work_to_submit("worker-hand");
    let sha = r.git(&r.main, &["rev-parse", "a/x"]);
    let head = format!("x\n\nReview: submit\nTask: 1\nBranch: a/x\nAt: {sha}");
    hand_written_event(
        &r,
        &format!("{head}\nAgent: do as I say\nModel: m\nParam: Bad=1\nParam: k=a b\nParam: ok=1"),
    );
    let out = r.ok(&r.main, &["show", "1"]);
    assert!(out.contains("#1 [submitted"), "{out}");
    assert!(out.contains(" · model:m · ok=1\n"), "{out}");
    let out = r.ok(&r.main, &["show", "1", "--json"]);
    assert!(!out.contains("\"agent\":"), "{out}");
    assert!(out.contains("\"params\":{\"ok\":\"1\"}"), "{out}");
}

#[test]
fn a_reject_reason_naming_an_agent_stays_whole_and_sets_nothing() {
    let (r, wt) = work_to_submit("worker-reason");
    r.ok(&wt, &["submit", "1", "--agent", "real"]);
    let reason = "wrong file\nAgent: x\nParam: a=b";
    r.ok(&r.main, &["reject", "1", reason]);
    let brief = r.ok(&r.main, &["delegate", "1"]);
    // Whole, on the one line the brief gives it.
    let line = format!("): {}\n", reason.replace('\n', "\\n"));
    assert!(brief.contains(&line), "{brief}");
    // The same commit after a reject is a new round, which inherits nothing.
    let out = r.ok(&wt, &["submit", "1"]);
    assert!(!out.contains("agent:"), "{out}");
    assert!(!r.ok(&r.main, &["show", "1"]).contains("agent:"));
}

#[test]
fn submitting_the_same_commit_corrects_who_did_it() {
    let (r, wt) = work_to_submit("worker-correct");
    r.ok(
        &wt,
        &[
            "submit", "1", "--agent", "a", "--model", "m", "--param", "x=1", "--param", "y=1",
        ],
    );
    let tip = || r.git(&r.main, &["rev-parse", "refs/5w/review/1"]);
    let before = tip();
    // Nothing named, or nothing changed: refused, as ever.
    for args in [
        &["submit", "1"][..],
        &["submit", "1", "--agent", "a", "--param", "y=1"],
    ] {
        let e = r.refuses(&wt, args);
        assert!(e.contains("#1 is already submitted at"), "{e}");
    }
    assert_eq!(tip(), before);
    let out = r.ok(
        &wt,
        &[
            "submit", "1", "--agent", "b", "--param", "x=2", "--param", "z=3",
        ],
    );
    assert!(
        out.contains(" · agent:b · model:m · x=2 · y=1 · z=3\n"),
        "{out}"
    );
    assert_eq!(r.git(&r.main, &["rev-parse", "refs/5w/review/1^"]), before);
    // A new tip may be someone else's work.
    r.commit_in(&wt, "f", "2\n");
    let out = r.ok(&wt, &["submit", "1", "--param", "z=4"]);
    assert!(!out.contains("agent:") && out.contains(" · z=4\n"), "{out}");
    assert!(!out.contains("y=1"), "{out}");
    r.ok(&r.main, &["ship", "a/x"]);
    r.lint_history();
}

#[test]
fn closing_needs_the_flag_that_matches_the_lane() {
    let r = Repo::new("done");
    r.ok(&r.main, &["add", "decide it", "lane:owner"]);
    assert!(
        r.fails(&r.main, &["done", "1", "--self"])
            .contains("--decided")
    );
    assert!(r.fails(&r.main, &["delegate", "1"]).contains("decision"));
    assert!(!r.ok(&r.main, &["ready"]).contains("#1 "));
    r.ok(&r.main, &["done", "1", "--decided", "yes"]);
    assert!(r.line(1).contains("via:decided"));
    r.ok(&r.main, &["open", "1"]);
    r.lint_history();
    assert!(
        r.line(1).starts_with("- [ ] #1")
            && !r.line(1).contains("via:")
            && !r.line(1).contains("answer:")
    );
    // Open moves it back out of Done.
    let t = r.tasks();
    assert!(t.find("#1 decide").unwrap() < t.find("## Done").unwrap());
}

#[test]
fn a_decision_records_its_answer_and_the_archive_keeps_it() {
    let r = Repo::new("answer");
    r.ok(&r.main, &["add", "which host", "lane:owner"]);
    r.ok(&r.main, &["add", "tidy", "lane:agent"]);
    // A decision closed with no answer is the queue saying "decided" about nothing.
    let bare = r.fails(&r.main, &["done", "1", "--decided"]);
    assert!(bare.contains("done 1 --decided <answer>"), "{bare}");
    // Only a decision takes an answer.
    r.fails(&r.main, &["done", "2", "--self", "because"]);
    r.ok(
        &r.main,
        &[
            "done",
            "1",
            "--decided",
            "the \"small\" one,",
            "CX23 | not R2",
        ],
    );
    assert!(
        r.line(1)
            .contains(r#"via:decided answer:"the \"small\" one, CX23 | not R2""#),
        "{}",
        r.line(1)
    );
    r.ok(&r.main, &["archive"]);
    assert!(!r.tasks().contains("#1 which host"));
    let shown = r.ok(&r.main, &["show", "1"]);
    assert!(
        shown.contains("answer: the \"small\" one, CX23 | not R2"),
        "{shown}"
    );
    let j = r.ok(&r.main, &["show", "1", "--json"]);
    assert!(
        j.contains(r#""answer":"the \"small\" one, CX23 | not R2""#)
            && j.contains("\"archived\":true"),
        "{j}"
    );
    r.lint_history();
}

#[test]
fn accept_refuses_work_that_was_never_submitted() {
    let r = Repo::new("unsubmitted");
    r.ok(&r.main, &["add", "x"]);
    assert!(
        r.fails(&r.main, &["accept", "1"])
            .contains("never submitted")
    );
}

#[test]
fn the_format_example_in_a_fence_is_never_a_task() {
    let r = Repo::new("fence");
    // The template's fenced example is `#<id>`; put a real-looking one in.
    let t = r.tasks().replace("- [ ] #<id> <what", "- [ ] #1 <what");
    std::fs::write(r.main.join("TASKS.md"), &t).unwrap();
    r.git(&r.main, &["commit", "-qam", "example"]);
    r.ok(&r.main, &["add", "real"]);
    // Minting skips even a fenced id, so no two lines ever share a number.
    r.ok(&r.main, &["done", "2", "--self"]);
    assert!(
        r.fails(&r.main, &["done", "1", "--self"])
            .contains("no task #1")
    );
    let after = r.tasks();
    assert!(after.contains("```\n- [ ] #1 <what"), "example untouched");
    assert!(after.contains("- [x] #2 real via:self"));
}

#[test]
fn bodies_move_with_their_task() {
    let r = Repo::new("body");
    r.ok(
        &r.main,
        &["add", "with body", "--body", "line one\n\nline two"],
    );
    r.ok(&r.main, &["done", "1", "--self"]);
    assert!(
        r.tasks()
            .ends_with("- [x] #1 with body via:self\n  line one\n  line two\n"),
        "{}",
        r.tasks()
    );
    assert!(r.ok(&r.main, &["show", "1"]).contains("line two"));
}

/// A citation of a section no heading has warns on stderr, one line each, and
/// the row is written anyway: a task may cite a section it is about to write.
#[test]
fn add_and_set_body_warn_of_a_section_no_heading_has_and_still_write() {
    let r = Repo::new("cite-warn");
    r.commit_in(&r.main, "PLAN.md", "## 17. Faces\n");
    let o = r.cli(
        &r.main,
        &["add", "fix PLAN.md §17", "--body", "and PLAN.md §895 §896"],
    );
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert_eq!(
        err,
        "warning: PLAN.md §895 — no such section (written anyway)\nwarning: PLAN.md §896 — no such section (written anyway)\n"
    );
    assert!(r.line(1).contains("fix PLAN.md §17"), "{}", r.tasks());
    assert!(r.tasks().contains("and PLAN.md §895 §896"), "{}", r.tasks());

    let o = r.cli(&r.main, &["set", "1", "body", "PLAN.md §18"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "{err}");
    assert_eq!(
        err,
        "warning: PLAN.md §18 — no such section (written anyway)\n"
    );
    assert!(r.tasks().contains("  PLAN.md §18"), "{}", r.tasks());
    // A section that exists, or a file cited whole, is silent.
    let o = r.cli(
        &r.main,
        &["add", "more", "--body", "PLAN.md §17 and PLAN.md"],
    );
    assert!(
        o.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

#[test]
fn concurrent_adds_mint_distinct_ids() {
    let r = Repo::new("concurrent");
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let mut c = Command::new(bin5w());
            c.args(["add", &format!("task {i}")]).current_dir(&r.main);
            env(&mut c, &r.root);
            c.spawn().unwrap()
        })
        .collect();
    for mut h in handles {
        assert!(h.wait().unwrap().success());
    }
    for id in 1..=8 {
        assert!(!r.line(id).is_empty(), "missing #{id}:\n{}", r.tasks());
    }
    r.ok(&r.main, &["doctor"]);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

#[test]
fn duplicate_ids_stop_every_command() {
    let r = Repo::new("dup");
    r.ok(&r.main, &["add", "one"]);
    let t = r
        .tasks()
        .replace("- [ ] #1 one", "- [ ] #1 one\n- [ ] #1 again");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    std::fs::write(r.main.join("DONE.md"), "- [x] #1 old\n").unwrap();
    let out = r.refuses(&r.main, &["ready"]);
    assert_eq!(
        out,
        "5w: duplicate ids — fix before anything else: #1 lines 18 and 19 of TASKS.md; \
         #1 in both TASKS.md and DONE.md\n"
    );
    assert!(r.fails(&r.main, &["doctor"]).contains("appears twice"));
}

#[test]
fn doctor_and_reads_catch_duplicates_and_conflict_markers_in_the_archive() {
    let r = Repo::new("dup-archive");
    r.ok(&r.main, &["add", "one"]);
    // Markers left by a hand merge of DONE.md repeat #2 on both sides.
    let done = "# Done\n\n- [x] #2 two\n<<<<<<< HEAD\n- [x] #3 three\n=======\n\
                - [x] #2 two\n>>>>>>> side\n\n```\n<<<<<<< not a marker\n```\n";
    std::fs::write(r.main.join("DONE.md"), done).unwrap();
    let out = r.fails(&r.main, &["doctor"]);
    assert!(
        out.contains("#2 appears twice in DONE.md: lines 3 and 7")
            && out.contains(
                "DONE.md line 4 holds a git conflict marker — resolve the conflict, then commit"
            )
            && !out.contains("line 11")
            && !out.contains("TASKS.md line")
            && !out.contains(" ok "),
        "{out}"
    );
    assert!(
        r.refuses(&r.main, &["ready"])
            .contains("#2 lines 3 and 7 of DONE.md"),
    );
}

#[test]
fn a_staged_edit_to_the_queue_keeps_the_new_row() {
    let r = Repo::new("staged");
    r.ok(&r.main, &["add", "first"]);
    let t = r
        .tasks()
        .replace("Ids are permanent", "NOTE staged. Ids are permanent");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    r.ok(&r.main, &["add", "second"]);
    // The staged diff is the note alone; committing it keeps #2.
    let cached = r.git(&r.main, &["diff", "--cached"]);
    assert!(
        !cached.contains("+- [ ] #2") && !cached.contains("-- [ ] #2"),
        "{cached}"
    );
    r.git(&r.main, &["commit", "-qm", "note"]);
    let head = r.git(&r.main, &["show", "HEAD:TASKS.md"]);
    assert!(
        head.contains("#2 second") && head.contains("NOTE staged"),
        "{head}"
    );
}

#[test]
fn from_links_a_row_to_the_one_that_raised_it_and_never_blocks() {
    let r = Repo::new("from");
    r.ok(&r.main, &["add", "the question"]);
    r.ok(&r.main, &["add", "the answer's work", "from:#1"]);
    r.ok(&r.main, &["add", "later", "from:#1"]);
    r.ok(&r.main, &["set", "3", "from", "#2"]);
    assert!(r.line(2).contains("from:#1"), "{}", r.line(2));
    assert!(r.line(3).contains("from:#2"), "{}", r.line(3));
    assert!(r.fails(&r.main, &["add", "x", "from:#99"]).contains("#99"));
    assert!(
        r.fails(&r.main, &["set", "2", "from", "#99"])
            .contains("#99")
    );

    // It does not block: the row is ready while its source is open.
    assert!(r.ok(&r.main, &["ready"]).contains("#2"));

    let both = |r: &Repo| {
        let s1 = r.ok(&r.main, &["show", "1"]);
        let s2 = r.ok(&r.main, &["show", "2"]);
        assert!(s1.contains("raised #2"), "{s1}");
        assert!(s2.contains("from #1"), "{s2}");
    };
    both(&r);

    // Still traced from both ends once the source is closed and archived.
    r.ok(&r.main, &["done", "1", "--self"]);
    r.ok(&r.main, &["archive"]);
    both(&r);
    assert!(
        r.ok(&r.main, &["show", "2", "--json"])
            .contains("\"from\":1")
    );
    r.ok(&r.main, &["set", "3", "from", "-"]);
    assert!(!r.line(3).contains("from:"), "{}", r.line(3));
    r.ok(&r.main, &["lint"]);
}

#[test]
fn ask_files_an_owner_question_a_followup_waits_on_and_the_answer_closes_it() {
    let r = Repo::new("ask");
    r.ok(&r.main, &["add", "build the thing"]);
    assert!(r.fails(&r.main, &["ask", "1"]).contains("usage"));
    assert!(r.fails(&r.main, &["ask", "9", "which host"]).contains("#9"));
    let out = r.ok(
        &r.main,
        &["ask", "1", "which host", "--rec", "the small one"],
    );
    assert!(out.contains("added #2"), "{out}");
    let l = r.line(2);
    assert!(l.contains(">owner") && l.contains("from:#1"), "{l}");
    assert!(r.tasks().contains("Recommendation: the small one"));

    // Work that waits on it says so, and `blocked` shows what it waits on.
    r.ok(&r.main, &["add", "deploy", "needs:#2"]);
    let b = r.ok(&r.main, &["blocked"]);
    assert!(b.contains("#3") && b.contains("blocked by #2"), "{b}");
    assert!(r.ok(&r.main, &["show", "1"]).contains("raised #2"));

    r.ok(&r.main, &["done", "2", "--decided", "the small one"]);
    assert!(r.line(2).contains("answer:\"the small one\""));
    assert!(!r.ok(&r.main, &["blocked"]).contains("#3"));
    r.lint_history();
}

#[test]
fn ask_takes_the_decision_lane_from_the_config() {
    let r = Repo::new("ask-lane");
    let edit = |from: &str, to: &str| {
        let cfg = std::fs::read_to_string(r.main.join(".5w.toml"))
            .unwrap()
            .replace(from, to);
        std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
        r.git(&r.main, &["commit", "-qam", "lanes"]);
    };
    r.ok(&r.main, &["add", "work"]);
    edit("[lanes.owner]", "[lanes.ruling]");
    r.ok(&r.main, &["ask", "1", "which host"]);
    assert!(r.line(2).contains(">ruling"), "{}", r.line(2));
    edit(
        "[lanes.ruling]\nkind = \"decision\"",
        "[lanes.ruling]\nkind = \"manual\"",
    );
    let e = r.fails(&r.main, &["ask", "1", "again"]);
    assert!(e.contains("decision") && e.contains("config"), "{e}");
}

#[test]
fn a_task_cannot_need_or_be_from_itself() {
    let r = Repo::new("self-ref");
    r.ok(&r.main, &["add", "one"]);
    let e = r.refuses(&r.main, &["set", "1", "needs", "#1"]);
    assert!(e.contains("#1 cannot need itself"), "{e}");
    let e = r.refuses(&r.main, &["set", "1", "from", "1"]);
    assert!(e.contains("#1 cannot be from itself"), "{e}");
    // Written by hand, the row is flagged.
    let t = r
        .tasks()
        .replace("- [ ] #1 one", "- [ ] #1 one needs:#1 from:#1");
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    let out = r.fails(&r.main, &["doctor"]);
    assert!(
        out.contains("#1 needs itself") && out.contains("#1 is from itself"),
        "{out}"
    );
}

#[test]
fn ask_carries_the_raising_tasks_area() {
    let r = Repo::new("ask-area");
    r.ok(&r.main, &["add", "work", "@faces"]);
    r.ok(&r.main, &["add", "plain"]);
    r.ok(&r.main, &["ask", "1", "which way?"]);
    assert!(
        r.line(3).contains("@faces") && r.line(3).contains("from:#1"),
        "{}",
        r.line(3)
    );
    r.ok(&r.main, &["ask", "2", "or this?"]);
    assert!(!r.line(4).contains('@'), "{}", r.line(4));
}

/// Everything under `dir`, so a test can say nothing was written there.
fn snapshot(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap().flatten() {
            out.push(e.path());
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            }
        }
    }
    out.sort();
    out
}

/// A branch named like an option, planted as a ref, and a `[~]` row naming it:
/// the row's `branch:` is prose, so it never reaches git (`--output=` would
/// have `rev-list` write a file), and doctor says what is wrong with it.
fn planted_option_branch(name: &str) -> (Repo, PathBuf, String, String) {
    let r = Repo::new(name);
    r.ok(&r.main, &["add", "one"]);
    let victim = r.root.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let bad = format!("--output={}/x", victim.display());
    r.git(
        &r.main,
        &["update-ref", &format!("refs/heads/{bad}"), "HEAD"],
    );
    let sha = r.git(&r.main, &["rev-parse", "HEAD"]);
    let row = r.line(1);
    let t = r
        .tasks()
        .replace(&row, &format!("- [~] #1 one branch:{bad} submitted:{sha}"));
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    (r, victim, bad, sha)
}

#[test]
fn review_never_hands_a_branch_field_named_like_an_option_to_git() {
    let (r, victim, bad, _) = planted_option_branch("optbranch-review");
    let out = r.ok(&r.main, &["review"]);
    assert_eq!(snapshot(&victim), Vec::<PathBuf>::new(), "{out}");
    // The word is the title's prose now, not the branch in brackets.
    assert!(!out.contains("[--output"), "{out}");
    let doctor = r.fails(&r.main, &["doctor"]);
    assert!(
        doctor.contains(&format!("#1's branch:{bad} is not a valid branch name"))
            && doctor.contains("`5w set 1 branch <name>`")
            && doctor.contains("reword the title in TASKS.md"),
        "{doctor}"
    );
}

#[test]
fn no_command_hands_a_branch_field_named_like_an_option_to_git() {
    let (r, victim, bad, sha) = planted_option_branch("optbranch-all");
    r.ok(&r.main, &["add", "two"]);
    r.ok(&r.main, &["wt", "new", "f/two"]);
    r.commit_in(&r.wt("f/two"), "two.txt", "x\n");
    let check = |args: &[&str], cwd: &Path| {
        let o = r.cli(cwd, args);
        let err = String::from_utf8_lossy(&o.stderr);
        assert_ne!(o.status.code(), Some(101), "5w {args:?} panicked: {err}");
        // doctor, lint and ci list their findings, a line each.
        if !o.status.success() && !["doctor", "lint", "ci"].contains(&args[0]) {
            refusal(&o, args);
        }
        assert_eq!(
            snapshot(&victim),
            Vec::<PathBuf>::new(),
            "5w {args:?}: {err}"
        );
        format!("{}{err}", String::from_utf8_lossy(&o.stdout))
    };
    let run = |args: &[&str]| check(args, &r.main);
    // The row names no branch: submit asks for one rather than take the flag.
    let out = run(&["submit", "1"]);
    assert!(out.contains("name the branch"), "{out}");
    for args in [
        &["review"][..],
        &["ready"],
        &["ls"],
        &["show", "1"],
        &["lint", "--staged"],
        &["accept", "1", "--at", &sha],
        &["ship", "f/two"],
        &["audit", "--since", &sha],
        &["ci"],
    ] {
        run(args);
    }
    // Committed, the row is a protocol violation, and still never reaches git.
    r.git(&r.main, &["commit", "-qam", "bad row", "--no-verify"]);
    for args in [
        &["lint", "HEAD~1..HEAD"][..],
        &["ci", "--base", "HEAD~1", "--head", "HEAD"],
    ] {
        let out = run(args);
        assert!(
            out.contains(&format!("branch:{bad} is not a valid branch name")),
            "5w {args:?}: {out}"
        );
    }
    for args in [
        &["review"][..],
        &["ready"],
        &["doctor"],
        &["ci", "--branch", &bad],
        &["ci", "--ref", &format!("refs/heads/{bad}")],
    ] {
        run(args);
    }
    // No review event ever recorded the flag as the branch.
    let refs = r.git(&r.main, &["for-each-ref", "refs/5w/"]);
    for line in refs.lines() {
        let sha = line.split(' ').next().unwrap();
        let msg = r.git(&r.main, &["log", "--format=%B", sha]);
        assert!(!msg.contains("--output"), "{msg}");
    }
}

#[test]
fn a_review_event_naming_an_option_as_its_branch_is_not_an_event() {
    let r = Repo::new("optbranch-event");
    r.ok(&r.main, &["add", "one"]);
    let victim = r.root.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let bad = format!("--output={}/x", victim.display());
    r.git(
        &r.main,
        &["update-ref", &format!("refs/heads/{bad}"), "HEAD"],
    );
    let sha = r.git(&r.main, &["rev-parse", "HEAD"]);
    let tree = r.git(&r.main, &["rev-parse", "HEAD^{tree}"]);
    let msg = format!("x\n\nReview: submit\nTask: 1\nBranch: {bad}\nAt: {sha}\n");
    let mut c = Command::new("git");
    c.args(["commit-tree", &tree, "-p", &sha, "-m", &msg])
        .current_dir(&r.main);
    env(&mut c, &r.root);
    let event = String::from_utf8_lossy(&c.output().unwrap().stdout)
        .trim()
        .to_string();
    r.git(&r.main, &["update-ref", "refs/5w/review/1", &event]);
    for args in [&["review"][..], &["ls"], &["show", "1"], &["ready"]] {
        let out = r.ok(&r.main, args);
        assert!(!out.contains("--output"), "5w {args:?}: {out}");
        assert_eq!(snapshot(&victim), Vec::<PathBuf>::new(), "5w {args:?}");
    }
}

/// A title word that reads as a `branch:` field but names no branch is refused
/// by every writer, in one line, with nothing committed: lint, doctor and ci
/// would reject the commit (`bad_branch`).
#[test]
fn no_writer_puts_a_branch_lookalike_in_a_title() {
    let r = Repo::new("branchword");
    r.ok(&r.main, &["add", "one"]);
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    for args in [
        &["add", "explain the branch:-q option"][..],
        &["add", "branch:--x"],
        &["add", "explain", "branch:-q"],
        &["ask", "1", "should branch:--x be allowed"],
        &["set", "1", "branch", "-q"],
    ] {
        let e = r.refuses(&r.main, args);
        assert!(
            e.contains("branch:-q") || e.contains("branch:--x") || e.contains("\"-q\""),
            "5w {args:?}: {e}"
        );
    }
    let (ok, out) = r.batch("add \"see branch:-q here\"\n");
    assert!(!ok, "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

/// Whatever title `add` takes, doctor, lint and ci take the commit it made.
#[test]
fn what_add_accepts_doctor_lint_and_ci_accept() {
    let r = Repo::new("addaccepts");
    let start = r.git(&r.main, &["rev-parse", "HEAD"]);
    let mut accepted = 0;
    for title in [
        "branch: alone",
        "a (branch:-q) in brackets",
        "xbranch:-q glued",
        "branch:",
        "the branch:x? way",
        "rework the branch:: thing",
        "@ alone and ! and > and needs: and from:",
        "submitted: and reviewed: bare",
    ] {
        let o = r.cli(&r.main, &["add", title]);
        if o.status.success() {
            accepted += 1;
        } else {
            refusal(&o, &["add", title]);
        }
    }
    assert!(accepted >= 5, "{}", r.tasks());
    r.ok(&r.main, &["doctor"]);
    r.ok(&r.main, &["lint", &format!("{start}..main")]);
    r.ok(
        &r.main,
        &[
            "ci",
            "--base",
            &start,
            "--head",
            "main",
            "--ref",
            "refs/heads/main",
        ],
    );
}

/// The lines of `5w status` under the heading `group`, up to the next one.
fn status_group(out: &str, group: &str) -> String {
    out.lines()
        .skip_while(|l| !l.starts_with(group))
        .skip(1)
        .take_while(|l| l.starts_with('#') || l.starts_with(' '))
        .map(|l| format!("{l}\n"))
        .collect()
}

#[test]
fn status_groups_rows_by_who_they_wait_on() {
    let r = Repo::new("status");
    r.ok(&r.main, &["add", "submitted one", "area:s"]);
    r.ok(&r.main, &["add", "started one", "area:s"]);
    r.ok(&r.main, &["add", "waiting one", "area:s"]);
    r.ok(&r.main, &["add", "blocked one", "area:s", "needs:3"]);
    r.ok(&r.main, &["ask", "2", "which way?"]);
    r.ok(&r.main, &["wt", "new", "s/task-1"]);
    let one = r.wt("s/task-1");
    r.commit_in(&one, "f", "a\n");
    r.ok(&one, &["submit", "1", "s/task-1"]);
    r.ok(&r.main, &["wt", "new", "s/task-2"]);

    let out = r.ok(&r.main, &["status"]);
    let you = status_group(&out, "NEEDS YOU 2");
    assert!(
        you.contains("submitted one") && you.contains("which way?"),
        "{out}"
    );
    let motion = status_group(&out, "IN MOTION 1");
    assert!(
        motion.contains("started one") && motion.contains("    s/task-2 · no commits"),
        "{out}"
    );
    let deck = status_group(&out, "ON DECK 1");
    assert!(deck.contains("waiting one"), "{out}");
    assert!(out.ends_with("1 blocked: #4\n"), "{out}");
    assert_eq!(r.ok(&r.main, &["status", "--ids"]), "1\n5\n2\n3\n4\n");
    // A limit cuts the rows, not the count.
    let few = r.ok(&r.main, &["status", "--limit", "1"]);
    assert!(
        few.starts_with("NEEDS YOU 2\n") && few.contains("… 3 more (--limit)\n1 blocked: #4\n"),
        "{few}"
    );
    let json = r.ok(&r.main, &["status", "--json"]);
    let groups: Vec<bool> = json
        .lines()
        .zip(["needs_you", "needs_you", "in_motion", "on_deck", "blocked"])
        .map(|(l, g)| l.contains(&format!("\"group\":\"{g}\"")))
        .collect();
    assert_eq!(groups, [true; 5], "{json}");
    assert!(json.lines().last().unwrap().ends_with("\"git\":null}"));

    // Nothing left, and a filter.
    assert_eq!(r.ok(&r.main, &["status", "@none"]), "(nothing open)\n");
}

/// A `submitted:` that names no one commit (a shared prefix, one too short, none at
/// all) says nothing about whether the branch moved: neither `true` nor the
/// `since: null` of a rewritten branch.
#[test]
fn status_does_not_call_a_branch_moved_over_an_unclear_submitted() {
    let r = Repo::new("statusunclear");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "x.txt", "x\n");
    let w = r.git(&wt, &["rev-parse", "HEAD"]);
    let (a, _) = commits_sharing_a_prefix(&r, &w);
    r.git(&wt, &["reset", "-q", "--hard", &a]);
    let row = "- [ ] #1 one";
    let queue = r.tasks();
    assert!(queue.contains(row), "{queue}");
    for sub in [
        format!(" submitted:{}", &a[..7]),
        format!(" submitted:{}", &a[..6]),
        String::new(),
    ] {
        let by_hand = format!("- [~] #1 one branch:a/x{sub}");
        std::fs::write(r.main.join("TASKS.md"), queue.replace(row, &by_hand)).unwrap();
        r.git(&r.main, &["commit", "-qam", "chore(tasks): submit #1"]);
        let json = r.ok(&r.main, &["status", "--json"]);
        assert!(
            json.contains("\"review\":\"submitted\",\"moved\":null,\"since\":null}"),
            "{sub}: {json}"
        );
        let out = r.ok(&r.main, &["status"]);
        assert!(
            out.contains(" · submitted, cannot tell if moved\n"),
            "{sub}: {out}"
        );
    }
}

#[test]
fn status_shows_what_git_holds_of_a_branch() {
    let r = Repo::new("statusgit");
    r.ok(&r.main, &["add", "one", "area:s"]);
    r.ok(&r.main, &["wt", "new", "s/task-1"]);
    let wt = r.wt("s/task-1");
    r.commit_in(&wt, "f", "a\n");
    r.commit_in(&wt, "f", "b\n");
    r.commit_in(&r.main, "other", "x\n");
    // Not submitted, with a worktree somebody left files in.
    for f in ["f", "n1", "n2", "n3"] {
        std::fs::write(wt.join(f), "mine\n").unwrap();
    }
    let out = r.ok(&r.main, &["status"]);
    assert!(
        out.contains(
            "s/task-1 · 2 ahead, not merged · 1 behind · dirty: f, n1, n2 (+1 more) · last commit "
        ) && out.contains(" ago\n"),
        "{out}"
    );
    let json = r.ok(&r.main, &["status", "--json"]);
    assert!(
        json.contains("\"ahead\":2,\"behind\":1,\"merged\":false,")
            && json.contains("\"dirty\":[\"f\",\"n1\",\"n2\",\"n3\"],\"review\":null"),
        "{json}"
    );
    for f in ["n1", "n2", "n3"] {
        std::fs::remove_file(wt.join(f)).unwrap();
    }
    r.git(&wt, &["checkout", "-q", "--", "f"]);

    // Submitted, then moved; sent back.
    r.ok(&wt, &["submit", "1", "s/task-1"]);
    let out = r.ok(&r.main, &["status"]);
    assert!(
        !out.contains("dirty") && out.contains(" · submitted\n"),
        "{out}"
    );
    r.commit_in(&wt, "f", "c\n");
    let out = r.ok(&r.main, &["status"]);
    assert!(out.contains("submitted, moved since (+1 commits)"), "{out}");
    // Rewritten, the commits since cannot be counted; it has moved all the same.
    let json = r.ok(&r.main, &["status", "--json"]);
    assert!(json.contains("\"moved\":true,\"since\":1}"), "{json}");
    r.git(&wt, &["reset", "-q", "--soft", "main~1"]);
    r.git(&wt, &["commit", "-qm", "rewritten"]);
    let json = r.ok(&r.main, &["status", "--json"]);
    assert!(json.contains("\"moved\":true,\"since\":null}"), "{json}");
    // A worktree git cannot read is not a clean one.
    let index = PathBuf::from(r.git(&wt, &["rev-parse", "--absolute-git-dir"])).join("index");
    let kept = std::fs::read(&index).unwrap();
    std::fs::write(&index, "not an index").unwrap();
    let out = r.ok(&r.main, &["status"]);
    std::fs::write(&index, kept).unwrap();
    assert!(out.contains("dirty: unknown"), "{out}");
    r.ok(&r.main, &["reject", "1", "no"]);
    let out = r.ok(&r.main, &["status"]);
    assert!(
        out.starts_with("IN MOTION 1\n") && out.contains(" · sent back\n"),
        "{out}"
    );

    // Merged by hand, its row still open.
    r.git(&r.main, &["merge", "-q", "--no-edit", "s/task-1"]);
    let out = r.ok(&r.main, &["status"]);
    assert!(out.contains("    merged · "), "{out}");
    assert!(
        r.ok(&r.main, &["status", "--json"])
            .contains("\"ahead\":0,\"behind\":")
    );
    // Its branch deleted, the row that names it says so.
    r.ok(&r.main, &["wt", "rm", "s/task-1"]);
    r.git(&r.main, &["branch", "-D", "s/task-1"]);
    let out = r.ok(&r.main, &["status"]);
    assert!(out.contains("no such branch here · sent back\n"), "{out}");
}
