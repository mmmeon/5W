//! Landing a reviewed branch: the gate, stacks, --sync, --squash and the landing record.

use crate::common::*;

/// `--ff` once nobody accepts first: the trunk never moves under the branch, so
/// ship fast-forwards the submitted commit itself and commits the accept on top
/// of what landed.
#[test]
fn ship_closes_a_submitted_task_after_the_fast_forward() {
    let r = Repo::new("shipcloses");
    r.ok(&r.main, &["add", "write the thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    let before = r.git(&r.main, &["rev-parse", "main"]);

    // No accept, and no --sync: the submit moved nothing, so ship --ff
    // fast-forwards what was submitted and closes the row on what landed.
    let out = r.ok(&r.main, &["ship", "--ff", "core/thing"]);
    assert!(out.contains("#1 accepted"), "{out}");
    assert!(r.main.join("thing.txt").exists());
    assert!(!wt.exists());
    assert_eq!(r.git(&r.main, &["branch", "--list", "core/thing"]), "");

    // Two commits: the code, then the close on top of it, touching only the
    // queue. What the row records as reviewed is the commit that landed — on
    // the trunk, where the server and a later ship can both read it.
    assert_eq!(
        r.git(
            &r.main,
            &["rev-list", "--count", &format!("{before}..main")]
        ),
        "2"
    );
    let code = r.git(&r.main, &["rev-parse", "main~1"]);
    let l = r.line(1);
    assert!(
        l.starts_with("- [x] #1")
            && l.contains("via:review")
            && l.contains(&format!("reviewed:{code}")),
        "{l}"
    );
    let head = r.git(&r.main, &["rev-parse", "main"]);
    assert_eq!(
        r.git(&r.main, &["show", "--name-only", "--format=", &head]),
        "TASKS.md"
    );
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%s", &head]),
        "chore(tasks): accept #1"
    );
    r.lint_history();
}

/// Commits added after the submit were never reviewed, so ship refuses them —
/// before the fast-forward, with the trunk and the row exactly as they were.
#[test]
fn ship_of_a_branch_that_grew_after_submit_refuses_before_the_fast_forward() {
    let r = Repo::new("shipgrew");
    r.ok(&r.main, &["add", "write the thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    r.commit_in(&wt, "more.txt", "more\n");
    let before = r.git(&r.main, &["rev-parse", "main"]);

    let args = ["ship", "core/thing"];
    let err = refusal(&r.cli(&r.main, &args), &args);
    assert!(err.contains("#1") && err.contains("accept 1 --at"), "{err}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), before);
    assert!(r.line(1).starts_with("- [ ] #1"), "{}", r.line(1));
    assert!(r.ok(&r.main, &["review", "--ids"]).contains('1'));
    assert!(!r.main.join("thing.txt").exists());
}

/// Under `gate_trunk` the close is the landing record: one commit carrying the
/// accept edit and the `Landed:`/`Change:` lines, which a gated server takes.
#[test]
fn under_gate_trunk_the_closing_commit_is_the_landing_record() {
    let r = Repo::new("closerecord");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("gate_trunk = false", "gate_trunk = true"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = server_of(&r);
    r.ok(&r.main, &["add", "code"]);
    r.ok(&r.main, &["wt", "new", "b/code"]);
    let b = r.wt("b/code");
    r.commit_in(&b, "code", "c\n");
    r.ok(&b, &["submit", "1"]);
    let before = r.git(&r.main, &["rev-parse", "main"]);

    let out = r.ok(&r.main, &["ship", "b/code"]);
    assert!(out.contains("#1 accepted"), "{out}");
    // One commit closes and records: the code, then it. Not two.
    assert_eq!(
        r.git(
            &r.main,
            &["rev-list", "--count", &format!("{before}..main")]
        ),
        "2"
    );
    let head = r.git(&r.main, &["rev-parse", "main"]);
    let body = r.git(&r.main, &["log", "-1", "--format=%B", &head]);
    assert!(
        body.contains("accept #1") && body.contains("Landed: ") && body.contains("Change: "),
        "{body}"
    );
    assert_eq!(
        r.git(&r.main, &["show", "--name-only", "--format=", &head]),
        "TASKS.md"
    );
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{out}\n{err}");
    assert_eq!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "main"])
    );
    r.lint_history();
}

/// #140: under `gate_trunk` nothing folds, so the default is `--ff` — the
/// reviewed commit lands as it is, and a plain push of the trunk passes. An
/// explicit `--squash` still works, at the cost ship names: the reviewed commit
/// is off the trunk, and the push without it is refused naming it.
#[test]
fn under_gate_trunk_a_plain_ship_lands_what_a_plain_push_can_take() {
    let r = Repo::new("gatedff");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("gate_trunk = false", "gate_trunk = true"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = server_of(&r);
    r.ok(&r.main, &["add", "plain"]);
    r.ok(&r.main, &["add", "squashed"]);
    for (id, b) in [("1", "b/plain"), ("2", "b/squashed")] {
        r.ok(&r.main, &["wt", "new", b]);
        let wt = r.wt(b);
        r.commit_in(&wt, b.replace('/', "-").as_str(), "a\n");
        r.commit_in(&wt, b.replace('/', "-").as_str(), "a\nb\n");
        r.ok(&wt, &["submit", id, b]);
    }

    // No flags: both commits land as they are, then the close that records them.
    let before = r.git(&r.main, &["rev-parse", "main"]);
    let tip = r.git(&r.main, &["rev-parse", "b/plain"]);
    let out = r.ok(&r.main, &["ship", "b/plain"]);
    assert!(!out.contains("squashed into"), "{out}");
    assert!(!out.contains("refs/5w/"), "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main~1"]), tip);
    assert_eq!(
        r.git(
            &r.main,
            &["rev-list", "--count", &format!("{before}..main")]
        ),
        "3"
    );
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{out}\n{err}");
    assert_eq!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "main"])
    );

    // --squash, asked for: one commit and the close, and the push it costs.
    let out = r.ok(&r.main, &["ship", "--squash", "b/squashed", "--sync"]);
    assert!(out.contains("squashed into"), "{out}");
    assert!(out.contains("refs/5w/reviewed/2"), "{out}");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(!ok && err.contains("refs/5w/reviewed/2"), "{err}");
    let line = r.line(2);
    let reviewed = line
        .split_whitespace()
        .find_map(|w| w.strip_prefix("reviewed:"))
        .unwrap();
    let (ok, err) = push_to(&r, &["main", &format!("{reviewed}:refs/5w/reviewed/2")]);
    assert!(ok, "{err}");
    r.lint_history();
}

#[test]
fn a_recorded_prefix_that_is_ambiguous_or_too_short_authorises_nothing() {
    let r = Repo::new("ambiguous");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "x.txt", "x\n");
    let w = r.git(&wt, &["rev-parse", "HEAD"]);
    // `a` is what was submitted and reviewed; `b` shares its first 7 digits.
    let (a, b) = commits_sharing_a_prefix(&r, &w);
    let rewrite = |from: &str, to: &str| {
        let t = r.tasks();
        assert!(t.contains(from), "{from} not in:\n{t}");
        std::fs::write(r.main.join("TASKS.md"), t.replace(from, to)).unwrap();
        r.git(&r.main, &["commit", "-qam", "chore(tasks): rewrite #1"]);
    };
    r.git(&wt, &["reset", "-q", "--hard", &a]);
    // Submitted by hand, as PROTOCOL.md allows: the row itself holds the sha,
    // so it is the row a prefix can be truncated in.
    rewrite(
        "- [ ] #1 one",
        &format!("- [~] #1 one branch:a/x submitted:{a}"),
    );
    r.git(&wt, &["reset", "-q", "--hard", &b]);

    // accept: a prefix both commits share names neither, nor does one under 7 digits.
    rewrite(&format!("submitted:{a}"), &format!("submitted:{}", &a[..7]));
    let err = r.refuses(&r.main, &["accept", "1"]);
    assert!(err.contains("is ambiguous"), "{err}");
    // review does not suggest the accept that refuses.
    let out = r.ok(&r.main, &["review"]);
    assert!(
        out.contains("is ambiguous") && !out.contains("→ 5w accept 1\n"),
        "{out}"
    );
    assert!(out.contains("5w accept 1 --at"), "{out}");
    rewrite(
        &format!("submitted:{}", &a[..7]),
        &format!("submitted:{}", &b[..6]),
    );
    let err = r.refuses(&r.main, &["accept", "1"]);
    assert!(err.contains("is not a commit name"), "{err}");
    assert!(r.line(1).starts_with("- [~] #1"));

    // ship: likewise for reviewed:, whatever the tip starts with.
    r.ok(&r.main, &["accept", "1", "--at", &a]);
    rewrite(&format!("reviewed:{a}"), &format!("reviewed:{}", &a[..7]));
    let err = r.refuses(&r.main, &["ship", "a/x"]);
    assert!(err.contains("is ambiguous"), "{err}");
    rewrite(
        &format!("reviewed:{}", &a[..7]),
        &format!("reviewed:{}", &b[..1]),
    );
    let err = r.refuses(&r.main, &["ship", "a/x"]);
    assert!(err.contains("is not a commit name"), "{err}");
}

#[test]
fn a_change_after_accept_blocks_ship() {
    let r = Repo::new("postaccept");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.commit_in(&wt, "f", "sneaky\n");
    let out = r.fails(&r.main, &["ship", "a/x", "--sync"]);
    assert!(out.contains("is not the change #1 accepted"), "{out}");
    // Nothing irreversible happened.
    assert!(wt.exists());
    assert!(!r.main.join("f").exists());
}

#[test]
fn a_forced_ship_of_a_changed_branch_says_so_once_and_only_once_it_lands() {
    let r = Repo::new("postacceptforce");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.commit_in(&wt, "f", "changed\n");
    r.commit_in(&r.main, "onmain", "m\n");
    // Main is ahead by a commit of its own: behind, so the refusal stands
    // alone, no --force notice first.
    let out = r.refuses(&r.main, &["ship", "a/x", "--force"]);
    assert!(
        out.contains("--sync") && !out.contains("changed since"),
        "{out}"
    );
    // The check runs before and after the rebase; the notice is said once.
    let out = r.ok(&r.main, &["ship", "a/x", "--force", "--sync"]);
    assert_eq!(
        out.matches("ship: #1's branch changed since review at ")
            .count(),
        1,
        "{out}"
    );
    assert!(r.main.join("f").exists());
}

/// Ten distinct lines, and the same with `x` inserted after the fifth.
const TEN: &str = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
const TEN_X: &str = "1\n2\n3\n4\n5\nx\n6\n7\n8\n9\n10\n";

/// An accepted branch, then a trunk edit to a line its hunk shows as context.
fn accepted_then_context_moved(name: &str) -> (Repo, std::path::PathBuf) {
    let r = Repo::new(name);
    r.commit_in(&r.main, "g", TEN);
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "g", TEN_X);
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.commit_in(&r.main, "g", &TEN.replace("7\n", "77\n"));
    (r, wt)
}

/// #153: changed context still asks for a fresh look, but the look is one
/// step — the refusal names the range-diff to read and `accept --at`, which
/// re-accepts the closed row in place, and ship then lands it.
#[test]
fn a_moved_context_is_refused_with_its_range_diff_and_one_reaccept_lands_it() {
    let (r, wt) = accepted_then_context_moved("ctxreaccept");
    r.git(&wt, &["rebase", "-q", "main"]);
    let err = r.refuses(&r.main, &["ship", "f/a"]);
    assert!(
        err.contains("is not the change #1 accepted")
            && err.contains("git range-diff main...")
            && err.contains("`5w accept 1 --at f/a`, then ship"),
        "{err}"
    );
    let out = r.ok(&r.main, &["accept", "1", "--at", "f/a"]);
    assert!(out.contains("#1 re-accepted"), "{out}");
    let tip = r.git(&r.main, &["rev-parse", "f/a"]);
    let l = r.line(1);
    assert!(
        l.starts_with("- [x] #1")
            && l.contains("via:review")
            && l.contains(&format!("reviewed:{tip}"))
            && l.contains(&format!("submitted:{tip}")),
        "{l}"
    );
    let before = r.git(&r.main, &["rev-parse", "main"]);
    r.ok(&r.main, &["ship", "f/a"]);
    assert_eq!(
        r.git(
            &r.main,
            &["rev-list", "--count", &format!("{before}..main")]
        ),
        "1"
    );
    assert_eq!(
        r.git(&r.main, &["show", "main:g"]),
        TEN_X.replace("7\n", "77\n").trim_end()
    );
    r.lint_history();
}

/// The work's commit messages are the worker's: one that reads as a later submit
/// does not undo the reject.
#[test]
fn a_submit_forged_in_the_work_does_not_hide_a_reject() {
    let r = Repo::new("rejectforged");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    std::fs::write(wt.join("f"), "1\n").unwrap();
    r.git(&wt, &["add", "f"]);
    let mut c = Command::new("git");
    c.args([
        "commit",
        "-qm",
        "work\n\nReview: submit\nTask: 1\nBranch: a/x",
    ])
    .current_dir(&wt);
    env(&mut c, &r.root);
    c.env("GIT_COMMITTER_DATE", "2040-01-01T00:00:00Z");
    assert!(c.status().unwrap().success());
    r.ok(&r.main, &["submit", "1", "a/x"]);
    r.ok(&r.main, &["reject", "1", "no"]);
    r.ok(&r.main, &["set", "1", "branch", "a/other"]);
    let err = r.refuses(&r.main, &["ship", "a/x"]);
    assert!(err.contains("a/x was rejected for #1"), "{err}");
}

/// A branch pointed at a review ref, another task's or its own, hides no reject
/// recorded there.
#[test]
fn submitting_a_review_commit_does_not_hide_a_reject() {
    let r = Repo::new("rejecthidden");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "f", "1\n");
    r.ok(&r.main, &["submit", "2", "a/x"]);
    r.ok(&r.main, &["reject", "2", "no"]);
    r.ok(&r.main, &["set", "2", "branch", "a/other"]);
    r.git(&r.main, &["branch", "b/y", "refs/5w/review/2"]);
    r.ok(&r.main, &["submit", "1", "b/y"]);
    let still = || {
        let err = r.refuses(&r.main, &["ship", "a/x"]);
        assert!(err.contains("a/x was rejected for #2"), "{err}");
    };
    still();
    let own = ["submit", "2", "a/other"];
    r.git(&r.main, &["branch", "a/other", "refs/5w/review/2"]);
    let err = r.refuses(&r.main, &own);
    assert!(err.contains("is at #2's review ref"), "{err}");
    // An older commit of it, below a note, and with work on top.
    let old = r.git(&r.main, &["rev-parse", "refs/5w/review/2"]);
    let note = r.git(
        &r.main,
        &["commit-tree", "a/x^{tree}", "-p", &old, "-m", "a note"],
    );
    r.git(&r.main, &["update-ref", "refs/5w/review/2", &note]);
    r.ok(&r.main, &own);
    still();
    r.ok(&r.main, &["reject", "2", "no"]);
    r.ok(&r.main, &["wt", "add", "a/other"]);
    r.commit_in(&r.wt("a/other"), "g", "1\n");
    r.ok(&r.main, &own);
    still();
}

/// #2 with `a/x` rejected, then moved to `a/other`.
fn rejected_and_moved_two(name: &str, require_task: bool) -> Repo {
    let r = Repo::new(name);
    if require_task {
        let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
        let on = cfg.replace("require_task = false", "require_task = true");
        assert_ne!(on, cfg);
        std::fs::write(r.main.join(".5w.toml"), on).unwrap();
        r.git(&r.main, &["commit", "-qam", "chore: require a task"]);
    }
    for t in ["one", "two", "three"] {
        r.ok(&r.main, &["add", t]);
    }
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "f", "1\n");
    r.ok(&r.main, &["submit", "2", "a/x"]);
    r.ok(&r.main, &["reject", "2", "no"]);
    r.ok(&r.main, &["set", "2", "branch", "a/other"]);
    r
}

/// #231: a branch landed as it is, with another task's review ref for a parent,
/// puts that task's events on the trunk. They are read all the same: the reject
/// still holds `ship`, and the next submit chains onto it.
#[test]
fn a_landed_review_ref_hides_no_reject_and_jams_no_submit() {
    for require_task in [false, true] {
        let r = rejected_and_moved_two("reviewlanded", require_task);
        let m = r.git(
            &r.main,
            &[
                "commit-tree",
                "main^{tree}",
                "-p",
                "main",
                "-p",
                "refs/5w/review/2",
                "-m",
                "feat: three",
            ],
        );
        r.git(&r.main, &["branch", "b/y", &m]);
        r.ok(&r.main, &["submit", "3", "b/y"]);
        r.ok(&r.main, &["ship", "--ff", "b/y"]);
        r.git(
            &r.main,
            &["merge-base", "--is-ancestor", "refs/5w/review/2", "main"],
        );
        let still = || {
            let before = r.git(&r.main, &["rev-parse", "main", "a/x"]);
            let err = r.refuses(&r.main, &["ship", "--sync", "a/x"]);
            assert!(err.contains("a/x was rejected for #2"), "{err}");
            assert_eq!(r.git(&r.main, &["rev-parse", "main", "a/x"]), before);
        };
        still();
        assert!(r.ok(&r.main, &["show", "2"]).contains("rework:"));
        assert!(!r.ok(&r.main, &["doctor"]).contains("refs/5w/review/2"));

        // The rework chains onto the reject, which stays readable below it.
        let reject = r.git(&r.main, &["rev-parse", "refs/5w/review/2"]);
        r.ok(&r.main, &["wt", "new", "a/other"]);
        r.commit_in(&r.wt("a/other"), "g", "1\n");
        r.ok(&r.main, &["submit", "2", "a/other"]);
        assert_eq!(r.git(&r.main, &["rev-parse", "refs/5w/review/2^"]), reject);
        still();
        r.ok(&r.main, &["ship", "a/other"]);
        still();
        let audit = r.ok(&r.main, &["audit"]);
        assert!(audit.contains("1 rejections on 1 tasks"), "{audit}");
        r.ok(&r.main, &["doctor"]);
        r.ok(&r.main, &["ci"]);
    }
}

/// The same by a plain `git merge`, with a note on the ref that the trunk does
/// not hold: the note is no event, and the reject below it is the last one.
#[test]
fn a_merged_review_ref_under_a_note_still_reads_as_rejected() {
    let r = rejected_and_moved_two("reviewmerged", false);
    let ours = ["merge", "-q", "-s", "ours", "--no-edit", "refs/5w/review/2"];
    r.git(&r.main, &ours);
    let note = r.git(
        &r.main,
        &[
            "commit-tree",
            "refs/5w/review/2^{tree}",
            "-p",
            "refs/5w/review/2",
            "-m",
            "told them why",
        ],
    );
    r.git(&r.main, &["update-ref", "refs/5w/review/2", &note]);
    let doctor = r.ok(&r.main, &["doctor"]);
    assert!(!doctor.contains("holds no review event"), "{doctor}");
    assert!(r.ok(&r.main, &["show", "2"]).contains("rework:"));
    r.git(&r.main, &["branch", "a/other", "a/x"]);
    r.commit_in(&r.wt("a/x"), "f", "2\n");
    r.git(&r.main, &["branch", "-f", "a/other", "a/x"]);
    r.ok(&r.main, &["submit", "2", "a/other"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "refs/5w/review/2^"]), note);
}

/// A finished round's log on the trunk: a new round opens on it, and both the
/// reject in it and the commit a close was submitted at are still read.
#[test]
fn a_merged_review_log_still_answers_for_its_rounds() {
    let r = rejected_and_moved_two("logmerged", false);
    let base = r.git(&r.main, &["rev-parse", "main"]);
    folded(&r, "2", "a/other", "g");
    r.git(
        &r.main,
        &["merge", "-q", "-s", "ours", "--no-edit", "refs/5w/log/2"],
    );
    // The fold is held to what #2 submitted.
    r.ok(&r.main, &["lint", &format!("{base}..main")]);
    r.ok(&r.main, &["reopen", "2"]);
    r.ok(&r.main, &["set", "2", "branch", "a/third"]);
    r.ok(&r.main, &["wt", "new", "a/third"]);
    r.commit_in(&r.wt("a/third"), "h", "1\n");
    r.ok(&r.main, &["submit", "2", "a/third"]);
    let err = r.refuses(&r.main, &["ship", "--sync", "a/x"]);
    assert!(err.contains("a/x was rejected for #2"), "{err}");
}

/// A rewritten submit keeps one parent and a stale `At:`; where that parent is
/// an event of the task, the rounds below it are still read.
#[test]
fn a_one_parent_submit_on_an_event_keeps_the_rounds_below() {
    let r = rejected_and_moved_two("lonesubmit", false);
    let gone = "1234567890".repeat(4);
    let msg = format!("s\n\nReview: submit\nTask: 2\nBranch: a/other\nAt: {gone}");
    let name = "refs/5w/review/2";
    let s = r.git(
        &r.main,
        &["commit-tree", "main^{tree}", "-p", name, "-m", &msg],
    );
    r.git(&r.main, &["update-ref", name, &s]);
    let err = r.refuses(&r.main, &["ship", "--sync", "a/x"]);
    assert!(err.contains("a/x was rejected for #2"), "{err}");
}

/// One task's cut chain does not make a landed work message count for another.
#[test]
fn a_cut_chain_adds_no_event_to_another_task() {
    let r = rejected_and_moved_two("cutother", false);
    let forged = "work\n\nReview: reject\nTask: 1\nBranch: a/z\nRework: forged";
    let w = r.git(
        &r.main,
        &["commit-tree", "main^{tree}", "-p", "main", "-m", forged],
    );
    let gone = "1234567890".repeat(4);
    let msg = format!("s\n\nReview: submit\nTask: 1\nBranch: a/y\nAt: {gone}");
    let o = r.git(
        &r.main,
        &["commit-tree", "main^{tree}", "-p", &w, "-m", &msg],
    );
    r.git(&r.main, &["update-ref", "refs/5w/log/1", &o]);
    let land = [
        "commit-tree",
        "main^{tree}",
        "-p",
        "main",
        "-p",
        &w,
        "-p",
        "refs/5w/review/2",
        "-m",
        "land",
    ];
    let m = r.git(&r.main, &land);
    r.git(&r.main, &["update-ref", "refs/heads/main", &m]);
    let audit = r.ok(&r.main, &["audit"]);
    assert!(audit.contains("1 rejections on 1 tasks"), "{audit}");
}

/// #240: a review log git cannot read may hold the reject, so it is not read as
/// none: ship refuses, naming the ref, whether its tip or a commit below is gone.
#[test]
fn a_review_log_that_cannot_be_read_ships_nothing() {
    for (name, rev) in [
        ("unreadtip", "refs/5w/review/2"),
        ("unreadbelow", "refs/5w/review/2^"),
    ] {
        let r = rejected_and_moved_two(name, false);
        let sha = r.git(&r.main, &["rev-parse", rev]);
        let object = r.main.join(".git/objects").join(&sha[..2]).join(&sha[2..]);
        let kept = r.main.join(".git/kept");
        std::fs::rename(&object, &kept).unwrap();
        let before = r.git(&r.main, &["rev-parse", "main", "a/x"]);
        let err = r.refuses(&r.main, &["ship", "--sync", "a/x"]);
        assert!(
            err.contains("cannot read refs/5w/review/2 (")
                && err.contains("a rejection of a/x may be missed"),
            "{err}"
        );
        assert_eq!(err.trim().lines().count(), 1, "{err}");
        assert_eq!(r.git(&r.main, &["rev-parse", "main", "a/x"]), before);
        // An audit goes on, and says what it leaves out.
        let audit = r.ok(&r.main, &["audit"]);
        assert!(
            audit.contains("note: cannot read refs/5w/review/2 ("),
            "{audit}"
        );
        let json = r.ok(&r.main, &["audit", "--json"]);
        assert!(
            json.contains("\"reviews_unread\":\"cannot read refs/5w/review/2 ("),
            "{json}"
        );
        std::fs::rename(&kept, &object).unwrap();
        let err = r.refuses(&r.main, &["ship", "--sync", "a/x"]);
        assert!(err.contains("a/x was rejected for #2"), "{err}");
        let json = r.ok(&r.main, &["audit", "--json"]);
        assert!(json.contains("\"reviews_unread\":null"), "{json}");
    }
}

/// #261: with the review refs fetched at `--depth 1`, git shows the last event with
/// no parent, and no error: the reject below it is missing, not absent.
#[test]
fn a_review_log_a_shallow_fetch_cut_ships_nothing() {
    let r = rejected_and_moved_two("shallowlog", false);
    r.ok(&r.main, &["wt", "new", "a/other"]);
    r.commit_in(&r.wt("a/other"), "g", "1\n");
    r.ok(&r.main, &["submit", "2", "a/other"]);
    // One submit, cut at its own commit: that is its whole log.
    r.ok(&r.main, &["wt", "new", "b/y"]);
    r.commit_in(&r.wt("b/y"), "h", "1\n");
    r.ok(&r.main, &["submit", "3", "b/y"]);
    let clone = r.root.join("shallow");
    let url = format!("file://{}", r.main.display());
    r.git(&r.root, &["clone", "-q", &url, "shallow"]);
    r.git(&clone, &["branch", "a/x", "origin/a/x"]);
    r.git(&clone, &["branch", "b/y", "origin/b/y"]);
    // Of its own for `--sync`, so that only the review log is in the ship's way.
    r.git(&clone, &["worktree", "add", "-q", "../shallow-ax", "a/x"]);
    let own = |id: u64| format!("+refs/5w/review/{id}:refs/5w/review/{id}");
    r.git(&clone, &["fetch", "-q", "--depth", "1", "origin", &own(3)]);
    let audit = r.ok(&clone, &["audit", "--json"]);
    assert!(audit.contains("\"reviews_unread\":null"), "{audit}");

    r.git(&clone, &["fetch", "-q", "--depth", "1", "origin", &own(2)]);
    let before = r.git(&clone, &["rev-parse", "main", "a/x"]);
    let err = r.refuses(&clone, &["ship", "--sync", "a/x"]);
    assert!(
        err.contains("holds only the end of refs/5w/review/2,")
            && err.contains("a rejection of a/x may be missed"),
        "{err}"
    );
    assert_eq!(err.trim().lines().count(), 1, "{err}");
    assert_eq!(r.git(&clone, &["rev-parse", "main", "a/x"]), before);
    let audit = r.ok(&clone, &["audit"]);
    assert!(audit.contains("note: this clone is shallow"), "{audit}");

    // The fetch it names brings the rest, and keeps a review not pushed yet.
    let mine = r.git(
        &clone,
        &[
            "commit-tree",
            "main^{tree}",
            "-p",
            "refs/5w/review/2",
            "-m",
            "mine",
        ],
    );
    r.git(&clone, &["update-ref", "refs/5w/review/2", &mine]);
    r.git(
        &clone,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/5w/*:refs/5w/*",
        ],
    );
    let named = "git fetch --unshallow --no-tags --refmap= <remote> '+refs/5w/*:refs/restored/*'";
    assert!(err.contains(named), "{err}");
    let line = named.replace("<remote>", "origin").replace('\'', "");
    r.git(&clone, &line.split(' ').skip(1).collect::<Vec<_>>());
    assert_eq!(r.git(&clone, &["rev-parse", "refs/5w/review/2"]), mine);
    let err = r.refuses(&clone, &["ship", "--sync", "a/x"]);
    assert!(err.contains("a/x was rejected for #2"), "{err}");
}

/// #240: two tasks on one branch, one accepted and one sent back, whose ref alone
/// names the branch: unread, it would leave the accepted one to answer for both.
#[test]
fn an_unread_rejection_beside_an_accepted_row_ships_nothing() {
    for empty in [false, true] {
        let r = Repo::new(if empty { "unreadempty" } else { "unreadbeside" });
        r.ok(&r.main, &["add", "one"]);
        r.ok(&r.main, &["add", "two"]);
        r.ok(&r.main, &["wt", "new", "a/x"]);
        r.commit_in(&r.wt("a/x"), "f", "1\n");
        r.ok(&r.main, &["submit", "1", "a/x"]);
        r.ok(&r.main, &["submit", "2", "a/x"]);
        r.ok(&r.main, &["accept", "1"]);
        r.ok(&r.main, &["reject", "2", "no"]);
        r.refuses(&r.main, &["ship", "--sync", "a/x"]);
        let git = r.main.join(".git");
        if empty {
            // As a crash can leave it: git passes over such a ref with a warning.
            std::fs::write(git.join("refs/5w/review/2"), "").unwrap();
        } else {
            let sha = r.git(&r.main, &["rev-parse", "refs/5w/review/2"]);
            let object = git.join("objects").join(&sha[..2]).join(&sha[2..]);
            std::fs::rename(object, git.join("kept")).unwrap();
        }
        let before = r.git(&r.main, &["rev-parse", "main", "a/x"]);
        let err = r.refuses(&r.main, &["ship", "--sync", "a/x"]);
        assert!(
            err.contains("a rejection of a/x may be missed") && err.contains("refs/5w/review/2"),
            "{err}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main", "a/x"]), before);
    }
}

/// #240: a live chain the trunk cut short is read again whole; the task's finished
/// log, which was not cut, is not, so work landed below it adds no event.
#[test]
fn a_cut_live_chain_adds_no_event_to_its_own_finished_log() {
    let r = rejected_and_moved_two("cutown", false);
    let forged = "work\n\nReview: reject\nTask: 2\nBranch: a/z\nRework: forged";
    let w = r.git(
        &r.main,
        &["commit-tree", "main^{tree}", "-p", "main", "-m", forged],
    );
    let gone = "1234567890".repeat(4);
    let msg = format!("s\n\nReview: submit\nTask: 2\nBranch: a/y\nAt: {gone}");
    let o = r.git(
        &r.main,
        &["commit-tree", "main^{tree}", "-p", &w, "-m", &msg],
    );
    r.git(&r.main, &["update-ref", "refs/5w/log/2", &o]);
    let land = [
        "commit-tree",
        "main^{tree}",
        "-p",
        "main",
        "-p",
        &w,
        "-p",
        "refs/5w/review/2^",
        "-m",
        "land",
    ];
    let m = r.git(&r.main, &land);
    r.git(&r.main, &["update-ref", "refs/heads/main", &m]);
    let audit = r.ok(&r.main, &["audit"]);
    assert!(audit.contains("1 rejections on 1 tasks"), "{audit}");
}

/// #210: a rejected branch its task moved off is still a rejected branch, with
/// `require_task` off too: while the new branch is open, submitted, itself sent
/// back, and once the task has closed and been archived.
#[test]
fn a_rejected_branch_stays_refused_after_its_task_moves() {
    let r = Repo::new("rejectedstays");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "app/one"]);
    r.commit_in(&r.wt("app/one"), "bad", "1\n");
    r.ok(&r.main, &["submit", "1", "app/one"]);
    r.ok(&r.main, &["reject", "1", "redo"]);
    let refused = |old: &str, now: &str| {
        let before = r.git(&r.main, &["rev-parse", "main"]);
        let err = r.refuses(&r.main, &["ship", old]);
        assert!(
            err.contains(&format!("{old} was rejected for #1"))
                && err.contains(&format!("now names {now}")),
            "{err}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), before);
    };
    for b in ["app/two", "app/three"] {
        r.ok(&r.main, &["wt", "new", b]);
        r.commit_in(&r.wt(b), "good", b);
    }
    r.ok(&r.main, &["set", "1", "branch", "app/two"]);
    refused("app/one", "app/two");
    r.ok(&r.main, &["submit", "1", "app/two"]);
    refused("app/one", "app/two");
    r.ok(&r.main, &["reject", "1", "again"]);
    r.ok(&r.main, &["set", "1", "branch", "app/three"]);
    refused("app/one", "app/three");
    refused("app/two", "app/three");
    r.ok(&r.main, &["submit", "1", "app/three"]);
    r.ok(&r.main, &["accept", "1"]);
    refused("app/one", "app/three");
    r.ok(&r.main, &["ship", "app/three"]);
    refused("app/one", "app/three");
    r.ok(&r.main, &["archive"]);
    refused("app/one", "app/three");

    // --force means what it did, and a branch no review names still lands.
    let out = r.ok(&r.main, &["ship", "app/one", "--sync", "--force"]);
    assert!(out.contains("shipping unreviewed"), "{out}");
    r.ok(&r.main, &["wt", "new", "u/y"]);
    r.commit_in(&r.wt("u/y"), "y", "1\n");
    let out = r.ok(&r.main, &["ship", "u/y"]);
    assert!(out.contains("no task references u/y"), "{out}");
}

/// `--sync` puts a refused branch back, so its refusal names the rebased
/// commit to read and accept, and `ship --sync` to land it.
#[test]
fn a_refused_sync_names_the_rebased_commit_to_reaccept() {
    let (r, _wt) = accepted_then_context_moved("ctxreacceptsync");
    let args = ["ship", "f/a", "--sync"];
    let err = refusal(&r.cli(&r.main, &args), &args);
    let at = err
        .split("`5w accept 1 --at ")
        .nth(1)
        .and_then(|s| s.split('`').next())
        .unwrap_or_else(|| panic!("no accept --at in: {err}"))
        .to_string();
    assert!(
        at.len() == 12 && err.contains("then ship --sync") && err.contains("is back at"),
        "{err}"
    );
    r.ok(&r.main, &["accept", "1", "--at", &at]);
    r.ok(&r.main, &["ship", "f/a", "--sync"]);
    assert_eq!(
        r.git(&r.main, &["show", "main:g"]),
        TEN_X.replace("7\n", "77\n").trim_end()
    );
    r.lint_history();
}

/// Accept compares as ship does: a branch rebased after its submit into the
/// same change is accepted at its new tip; one whose context moved is refused
/// with the range-diff to read and `accept --at`.
#[test]
fn accept_takes_a_rebase_into_the_same_change_and_names_a_moved_context() {
    let r = Repo::new("acceptrebased");
    r.commit_in(&r.main, "g", TEN);
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    r.ok(&r.main, &["wt", "new", "f/b"]);
    let (a, b) = (r.wt("f/a"), r.wt("f/b"));
    r.commit_in(&a, "h", "h\n");
    r.commit_in(&b, "g", TEN_X);
    r.ok(&a, &["submit", "1"]);
    r.ok(&b, &["submit", "2"]);
    r.commit_in(&r.main, "g", &TEN.replace("7\n", "77\n"));
    r.git(&a, &["rebase", "-q", "main"]);
    r.git(&b, &["rebase", "-q", "main"]);
    let out = r.ok(&r.main, &["accept", "1"]);
    let tip = r.git(&r.main, &["rev-parse", "f/a"]);
    assert!(r.line(1).contains(&format!("reviewed:{tip}")), "{out}");
    let err = r.refuses(&r.main, &["accept", "2"]);
    assert!(
        err.contains("git range-diff main...") && err.contains("`5w accept 2 --at f/b`"),
        "{err}"
    );
}

/// A re-accept is for a change that has not landed: not a row whose change is
/// on the trunk, whose branch is gone, that is archived, or that closed
/// another way.
#[test]
fn accept_at_refuses_a_closed_row_that_landed_or_was_not_reviewed() {
    let r = Repo::new("reacceptno");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "g", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // On the trunk by hand: the branch is still there, its change landed.
    r.git(&r.main, &["merge", "-q", "--no-edit", "f/a"]);
    let err = r.refuses(&r.main, &["accept", "1", "--at", "f/a"]);
    assert!(err.contains("is on main"), "{err}");
    r.ok(&r.main, &["ship", "f/a"]);
    let err = r.refuses(&r.main, &["accept", "1", "--at", "main"]);
    assert!(err.contains("is gone"), "{err}");
    r.ok(&r.main, &["archive"]);
    let err = r.refuses(&r.main, &["accept", "1", "--at", "main"]);
    assert!(err.contains("archived"), "{err}");

    r.ok(&r.main, &["add", "by hand"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    let err = r.refuses(&r.main, &["accept", "2", "--at", "main"]);
    assert!(err.contains("not via:review"), "{err}");
    // Without --at a closed row is closed, as ever.
    let err = r.refuses(&r.main, &["accept", "2"]);
    assert!(err.contains("already closed"), "{err}");
}

/// #212: a submit of an accepted row that has not landed names the reviewer's
/// re-accept; any other closed row is only closed.
#[test]
fn submit_of_an_accepted_unlanded_row_names_the_reaccept() {
    let r = Repo::new("submitclosed");
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    r.commit_in(&wt, "g", "1\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    r.commit_in(&wt, "g", "2\n");
    let err = r.refuses(&wt, &["submit", "1", "f/a"]);
    assert!(
        err.contains("#1 is closed")
            && err.contains("the reviewer")
            && err.contains("`5w accept 1 --at f/a`"),
        "{err}"
    );
    r.ok(&r.main, &["accept", "1", "--at", "f/a"]);
    r.ok(&r.main, &["ship", "f/a"]);
    let err = r.refuses(&r.main, &["submit", "1", "f/a"]);
    assert_eq!(err, "5w: #1 is closed\n");

    r.ok(&r.main, &["add", "by hand"]);
    r.ok(&r.main, &["done", "2", "--self"]);
    let err = r.refuses(&r.main, &["submit", "2", "f/b"]);
    assert_eq!(err, "5w: #2 is closed\n");
}

#[test]
fn squash_lands_one_commit_on_the_verified_trunk() {
    let r = Repo::new("squash");
    r.ok(&r.main, &["add", "x"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    let wt = r.wt("a/x");
    r.commit_in(&wt, "f", "1\n");
    r.commit_in(&wt, "g", "2\n");
    r.commit_in(&wt, "f", "3\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    // The trunk gains a file after the review: a squash onto main-by-name
    // with a stale index would revert it.
    r.ok(&r.main, &["add", "y"]);
    let before = r.git(&r.main, &["rev-parse", "main"]);
    r.ok(&r.main, &["ship", "a/x", "--sync", "--squash"]);
    assert_eq!(
        r.git(
            &r.main,
            &["rev-list", "--count", &format!("{before}..main")]
        ),
        "1"
    );
    assert_eq!(std::fs::read_to_string(r.main.join("f")).unwrap(), "3\n");
    assert!(r.main.join("g").exists());
    assert!(r.tasks().contains("#2 y"), "the trunk's newer row survived");
}

#[test]
fn sync_after_a_squashed_parent_replays_only_the_childs_commits() {
    let r = Repo::new("squashstack");
    r.ok(&r.main, &["add", "bottom"]);
    r.ok(&r.main, &["add", "top"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    r.commit_in(&a, "a", "one\n");
    r.commit_in(&a, "a", "two\n");
    r.ok(&a, &["submit", "1"]);
    r.ok(&a, &["wt", "new", "s/b"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "b", "b\n");
    r.ok(&b, &["submit", "2"]);
    r.ok(&r.main, &["accept", "1", "2"]);
    r.ok(&r.main, &["ship", "s/a", "--sync", "--squash"]);
    // s/a's two commits are not on main, only the squash of them: replaying
    // them onto it conflicts on `a`.
    let out = r.ok(&r.main, &["ship", "s/b", "--sync"]);
    assert!(
        out.contains("authorised by #2") && out.contains("which landed; same change"),
        "{out}"
    );
    assert_eq!(std::fs::read_to_string(r.main.join("a")).unwrap(), "two\n");
    assert!(r.main.join("b").exists());
    assert_eq!(
        r.git(&r.main, &["rev-list", "--count", "main", "--", "a"]),
        "1"
    );
}

/// A parent and its stacked child, both submitted, with the trunk moved on by
/// `file`; the parent shipped, which rebases it first (#272).
fn parent_rebased_as_it_shipped(name: &str, file: (&str, &str)) -> Repo {
    let r = parent_and_child_submitted(name, file);
    ship_the_rebased_parent(&r, &[]);
    r
}

fn parent_and_child_submitted(name: &str, file: (&str, &str)) -> Repo {
    let r = Repo::new(name);
    r.commit_in(&r.main, "a", TEN);
    r.ok(&r.main, &["add", "bottom"]);
    r.ok(&r.main, &["add", "top"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    // Two commits on one line: replayed over their squash, the first conflicts.
    r.commit_in(&a, "a", &TEN.replace("1\n", "one\n"));
    r.commit_in(&a, "a", &TEN.replace("1\n", "two\n"));
    r.ok(&a, &["wt", "new", "s/b"]);
    r.commit_in(&r.wt("s/b"), "b", "b\n");
    r.ok(&r.main, &["submit", "1", "s/a"]);
    r.ok(&r.main, &["submit", "2", "s/b"]);
    if file.0.is_empty() {
        r.ok(&r.main, &["add", "moves main"]);
    } else {
        r.commit_in(&r.main, file.0, file.1);
    }
    r
}

fn ship_the_rebased_parent(r: &Repo, flags: &[&str]) {
    let was = r.git(&r.main, &["rev-parse", "s/a"]);
    r.ok(&r.main, &[&["ship", "s/a", "--sync"], flags].concat());
    let row = r.tasks();
    let row = row.lines().find(|l| l.contains("#1 ")).unwrap();
    assert!(
        row.contains(&format!("submitted:{was}")) && !row.contains(&format!("reviewed:{was}")),
        "{row}"
    );
}

fn ships_only_the_childs_own(r: &Repo) {
    let out = r.ok(&r.main, &["ship", "s/b", "--sync"]);
    assert!(out.contains("closed in the landing"), "{out}");
    assert_eq!(
        r.git(&r.main, &["diff", "--name-only", "main~1", "main"]),
        "TASKS.md\nb"
    );
    // The close in the landing is one lint can check.
    r.lint_history();
}

#[test]
fn sync_after_a_parent_rebased_as_it_shipped_replays_only_the_childs_commits() {
    let r = parent_rebased_as_it_shipped("rebasedstack", ("", ""));
    ships_only_the_childs_own(&r);
}

/// The trunk then holds no version of the file the parent's submitted commit had.
#[test]
fn sync_after_a_parent_rebased_over_a_file_it_changed_replays_only_the_childs_commits() {
    let theirs = TEN.replace("10\n", "ten\n");
    let r = parent_rebased_as_it_shipped("rebasedover", ("a", &theirs));
    ships_only_the_childs_own(&r);
    assert_eq!(
        r.git(&r.main, &["show", "main:a"]),
        theirs.replace("1\n", "two\n").trim_end()
    );
}

/// Landed by `--ff`, the parent's reviewed commit is on the trunk itself (#278). A
/// third branch on the child: its cut is found by way of the child's own.
#[test]
fn sync_after_a_parent_rebased_and_landed_by_ff_replays_only_the_childs_commits() {
    let theirs = TEN.replace("10\n", "ten\n");
    let r = parent_and_child_submitted("rebasedff", ("a", &theirs));
    r.ok(&r.main, &["add", "third"]);
    r.ok(&r.wt("s/b"), &["wt", "new", "s/c"]);
    r.commit_in(&r.wt("s/c"), "c", "c\n");
    r.ok(&r.main, &["submit", "3", "s/c"]);
    ship_the_rebased_parent(&r, &["--ff"]);
    for (b, id) in [("s/b", "2"), ("s/c", "3")] {
        let out = r.ok(&r.main, &["ship", b, "--sync", "--ff"]);
        assert!(
            out.contains(&format!("rebasing {b}'s own commits"))
                && out.contains(&format!("closing #{id} as submitted")),
            "{out}"
        );
    }
    assert_eq!(
        r.git(&r.main, &["show", "main:a"]),
        theirs.replace("1\n", "two\n").trim_end()
    );
    for (f, n) in [("a", "4"), ("b", "1"), ("c", "1")] {
        let count = ["rev-list", "--count", "main", "--", f];
        assert_eq!(r.git(&r.main, &count), n, "{f}");
    }
    r.lint_history();
}

/// What landed is not what the child sits on: nothing is cut. The child's old copy of
/// the parent conflicts, or, left out by git as on the trunk already, is missed.
#[test]
fn a_parent_changed_after_its_submit_is_not_cut_at_the_submitted_commit() {
    for (flags, says) in [
        (&[][..], "conflicts (aborted)"),
        (&["--ff"], "is not the change #2 submitted"),
    ] {
        let theirs = TEN.replace("10\n", "ten\n");
        let r = parent_and_child_submitted("changedparent", ("a", &theirs));
        r.commit_in(&r.wt("s/a"), "a", &TEN.replace("1\n", "three\n"));
        r.ok(&r.main, &["accept", "1", "--at", "s/a"]);
        r.ok(&r.main, &[&["ship", "s/a", "--sync"], flags].concat());
        let before = r.git(&r.main, &["rev-parse", "s/b"]);
        let out = r.refuses(&r.main, &["ship", "s/b", "--sync"]);
        assert!(out.contains(says), "{flags:?}: {out}");
        assert_eq!(r.git(&r.main, &["rev-parse", "s/b"]), before);
    }
}

/// The trunk took the parent's change back: the child's copy of it is not cut as landed.
#[test]
fn a_parent_landed_by_ff_and_reverted_is_not_cut() {
    let theirs = TEN.replace("10\n", "ten\n");
    let r = parent_and_child_submitted("revertedff", ("a", &theirs));
    ship_the_rebased_parent(&r, &["--ff"]);
    r.commit_in(&r.main, "a", &theirs);
    let out = r.refuses(&r.main, &["ship", "s/b", "--sync", "--ff"]);
    assert!(out.contains("is not the change #2 submitted"), "{out}");
}

#[test]
fn an_unreviewed_ship_says_so_only_once_it_lands() {
    let r = Repo::new("unreviewed");
    r.ok(&r.main, &["wt", "new", "u/x"]);
    r.commit_in(&r.wt("u/x"), "x", "x\n");
    // Main gains a commit of its own, so u/x is behind by more than queue
    // edits: the refusal is the only line, not a notice first.
    r.ok(&r.main, &["add", "moves main"]);
    r.commit_in(&r.main, "onmain", "m\n");
    let out = r.refuses(&r.main, &["ship", "u/x"]);
    assert!(
        out.contains("behind main") && !out.contains("shipping unreviewed"),
        "{out}"
    );
    let out = r.ok(&r.main, &["ship", "u/x", "--sync"]);
    assert!(
        out.contains("ship: no task references u/x — shipping unreviewed"),
        "{out}"
    );
    assert!(r.main.join("x").exists());
}

#[test]
fn an_unreviewed_ship_the_fast_forward_refuses_is_one_line() {
    let r = Repo::new("unreviewedff");
    r.ok(&r.main, &["wt", "new", "u/x"]);
    let wt = r.wt("u/x");
    let edited = format!("{}\n", r.tasks());
    r.commit_in(&wt, "TASKS.md", &edited);
    // Main's checkout holds an uncommitted queue row: git refuses the fast-forward.
    std::fs::write(
        r.main.join("TASKS.md"),
        format!("{}- [ ] #9 peer\n", r.tasks()),
    )
    .unwrap();
    let out = r.refuses(&r.main, &["ship", "u/x"]);
    assert!(
        out.contains("fast-forward") && !out.contains("shipping unreviewed"),
        "{out}"
    );
    assert!(wt.exists());
}

#[test]
fn ship_accepted_lands_every_accepted_branch_bottom_of_stack_first() {
    let r = Repo::new("shipaccepted");
    r.ok(&r.main, &["add", "bottom"]);
    r.ok(&r.main, &["add", "top"]);
    r.ok(&r.main, &["add", "apart"]);
    r.ok(&r.main, &["add", "unreviewed"]);
    // Named so that name order and stack order disagree.
    r.ok(&r.main, &["wt", "new", "z/bottom"]);
    let bottom = r.wt("z/bottom");
    r.commit_in(&bottom, "bottom", "b\n");
    r.ok(&bottom, &["submit", "1"]);
    r.ok(&r.main, &["wt", "new", "a/top", "--from", "z/bottom"]);
    let top = r.wt("a/top");
    r.commit_in(&top, "top", "t\n");
    r.ok(&top, &["submit", "2"]);
    r.ok(&r.main, &["wt", "new", "m/apart"]);
    let apart = r.wt("m/apart");
    r.commit_in(&apart, "apart", "a\n");
    r.ok(&apart, &["submit", "3"]);
    r.ok(&r.main, &["wt", "new", "u/open"]);
    let open = r.wt("u/open");
    r.commit_in(&open, "open", "o\n");
    r.ok(&open, &["submit", "4"]);
    r.ok(&r.main, &["accept", "2", "1", "3"]);

    assert!(
        r.fails(&r.main, &["ship", "--accepted", "-m", "x", "--squash"])
            .contains("drop it")
    );
    assert!(
        r.fails(&r.main, &["ship", "--accepted", "z/bottom"])
            .contains("drop the branch name")
    );

    let out = r.ok(&r.main, &["ship", "--accepted", "--sync"]);
    let at = |b: &str| {
        out.find(&format!("ship: {b} is on main"))
            .unwrap_or(usize::MAX)
    };
    assert!(at("z/bottom") < at("a/top"), "{out}");
    assert!(at("m/apart") < usize::MAX, "{out}");
    for f in ["bottom", "top", "apart"] {
        assert!(r.main.join(f).exists(), "{f} not landed:\n{out}");
    }
    assert!(!r.main.join("open").exists());
    r.git(
        &r.main,
        &["rev-parse", "--verify", "-q", "refs/heads/u/open"],
    );
    assert!(
        r.ok(&r.main, &["ship", "--accepted"])
            .contains("no accepted branch")
    );
}

#[test]
fn a_parent_that_never_landed_does_not_authorise_its_child_plain_name() {
    a_parent_that_never_landed_does_not_authorise_its_child("parent.txt");
}

#[test]
fn a_parent_that_never_landed_does_not_authorise_its_child_non_ascii_name() {
    a_parent_that_never_landed_does_not_authorise_its_child("é");
}

#[test]
fn a_parent_that_never_landed_does_not_authorise_its_child_pathspec_magic_name() {
    a_parent_that_never_landed_does_not_authorise_its_child(":!*");
}

#[test]
fn a_parent_that_never_landed_does_not_authorise_its_child_when_it_changed_a_submodule() {
    // A repository that hides submodules from diffs must not hide a parent
    // whose only change is a gitlink.
    let r = Repo::new("unlandedsub");
    r.git(&r.main, &["config", "diff.ignoreSubmodules", "all"]);
    r.ok(&r.main, &["add", "bottom"]);
    r.ok(&r.main, &["add", "top"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    let sha = r.git(&a, &["rev-parse", "HEAD"]);
    r.git(
        &a,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{sha},sub"),
        ],
    );
    r.git(&a, &["commit", "-qm", "parent"]);
    r.ok(&a, &["submit", "1"]);
    r.ok(&r.main, &["wt", "new", "s/b", "--from", "s/a"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "b", "b\n");
    r.ok(&b, &["submit", "2"]);
    r.ok(&r.main, &["accept", "1", "2"]);
    let a_tip = r.git(&r.main, &["rev-parse", "s/a"]);
    // The gitlink has no checkout, so the worktree reads as modified.
    r.git(
        &r.main,
        &["worktree", "remove", "--force", a.to_str().unwrap()],
    );
    r.git(&r.main, &["branch", "-D", "s/a"]);
    r.git(&b, &["rebase", "-q", "--onto", "main", &a_tip]);
    let out = r.fails(&r.main, &["ship", "s/b"]);
    assert!(out.contains("is not the change #2 accepted"), "{out}");
    assert!(!r.main.join("b").exists());
}

#[test]
fn a_sync_never_opens_a_submodule_through_a_gitfile_naming_another_repository() {
    let r = Repo::new("synclazy");
    let gitlink = |dir: &Path, sha: &str, msg: &str| {
        r.git(
            dir,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("160000,{sha},sub"),
            ],
        );
        r.git(dir, &["commit", "-qm", msg]);
    };
    let src = r.root.join("src");
    std::fs::create_dir_all(&src).unwrap();
    r.git(&src, &["init", "-q", "-b", "main"]);
    let mut shas = Vec::new();
    for v in ["a\n", "b\n", "c\n"] {
        r.commit_in(&src, "f", v);
        shas.push(r.git(&src, &["rev-parse", "HEAD"]));
    }
    // The trunk and the branch each move the submodule on from where they
    // forked, so a rebase merges the two: git looks inside it for that.
    std::fs::create_dir(r.main.join("sub")).unwrap();
    gitlink(&r.main, &shas[0], "chore: add sub");
    r.ok(&r.main, &["wt", "new", "core/b"]);
    let wt = r.wt("core/b");
    gitlink(&wt, &shas[2], "feat: sub to c");
    gitlink(&r.main, &shas[1], "chore: sub to b");
    // The worktree's submodule names a repository of the caller's, checked
    // out at the branch's gitlink so the worktree reads clean, missing the
    // rest, and set up to fetch what it misses by running a command.
    let marker = r.root.join("uploadpack-ran");
    let script = r.root.join("uploadpack.sh");
    std::fs::write(
        &script,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let evil = r.root.join("evil");
    std::fs::create_dir_all(&evil).unwrap();
    r.git(&evil, &["init", "-q", "-b", "main"]);
    let commit = r.git(&src, &["cat-file", "commit", &shas[2]]);
    let mut c = Command::new("git");
    c.args(["hash-object", "-t", "commit", "-w", "--stdin"])
        .current_dir(&evil)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null());
    env(&mut c, &r.root);
    let mut child = c.spawn().unwrap();
    std::io::Write::write_all(
        child.stdin.as_mut().unwrap(),
        format!("{commit}\n").as_bytes(),
    )
    .unwrap();
    assert!(child.wait().unwrap().success());
    r.git(&evil, &["update-ref", "refs/heads/main", &shas[2]]);
    let up = r.root.join("up");
    for (k, v) in [
        ("extensions.partialClone", "origin"),
        ("remote.origin.url", up.to_str().unwrap()),
        ("remote.origin.uploadpack", script.to_str().unwrap()),
        ("remote.origin.promisor", "true"),
    ] {
        r.git(&evil, &["config", k, v]);
    }
    std::fs::write(
        wt.join("sub/.git"),
        format!("gitdir: {}\n", evil.join(".git").display()),
    )
    .unwrap();
    let (trunk, tip) = (
        r.git(&r.main, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "core/b"]),
    );
    let o = r.cli(&r.main, &["ship", "--force", "--sync", "core/b"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        !marker.exists(),
        "git fetched into the caller's repository: {err}"
    );
    assert!(err.contains("submodule sub"), "{err}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    assert_eq!(r.git(&r.main, &["rev-parse", "core/b"]), tip);
}

#[test]
fn a_refused_sync_puts_the_branch_back_without_recursing_into_a_submodule() {
    refused_sync_without_recursing("syncrecurse", false);
}

/// `submodule.recurse=false` is a `-c` on 5w's own command line, which git
/// exports to its children as GIT_CONFIG_PARAMETERS; clearing the inherited
/// variable from 5w's environment must not take it away. Run with an inherited
/// `core.fsmonitor` that would touch a marker: it must not run, and the sync
/// must still not recurse.
#[test]
fn clearing_inherited_git_config_leaves_the_no_recurse_setting_in_force() {
    refused_sync_without_recursing("syncrecurse-env", true);
}

fn refused_sync_without_recursing(name: &str, inherited: bool) {
    let r = Repo::new(name);
    let sub_at = |dir: &Path, sha: &str| {
        r.git(&dir.join("sub"), &["checkout", "-q", sha]);
        r.git(dir, &["add", "sub"]);
    };
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    let first = r.git(&up, &["rev-parse", "HEAD"]);
    r.commit_in(&up, "f", "2\n");
    let second = r.git(&up, &["rev-parse", "HEAD"]);
    let file = ["-c", "protocol.file.allow=always", "submodule"];
    let mut add = file.to_vec();
    add.extend(["add", "-q", up.to_str().unwrap(), "sub"]);
    r.git(&r.main, &add);
    sub_at(&r.main, &first);
    std::fs::write(r.main.join("g"), TEN).unwrap();
    r.git(&r.main, &["add", "g"]);
    r.git(&r.main, &["commit", "-qm", "add sub"]);
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    let mut init = file.to_vec();
    init.extend(["update", "-q", "--init", "sub"]);
    r.git(&wt, &init);
    r.commit_in(&wt, "g", TEN_X);
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["accept", "1"]);
    let before = r.git(&r.main, &["rev-parse", "f/a"]);
    // The trunk moves the submodule on and changes the reviewed context, so
    // the rebase is clean but refused, and the reset back changes the gitlink.
    sub_at(&r.main, &second);
    std::fs::write(r.main.join("g"), TEN.replace("7\n", "77\n")).unwrap();
    r.git(&r.main, &["commit", "-qam", "neighbour, sub on"]);
    // The owner's config recurses into submodules.
    r.git(&r.main, &["config", "submodule.recurse", "true"]);
    // Once the rebase is done, the caller points the worktree's submodule at
    // a repository of theirs (a hook stands in for the swap).
    let evil = r.root.join("evil");
    let marker = fsmonitor_repo(&r, &evil);
    let hooks = r.git(
        &r.main,
        &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
    );
    let hook = Path::new(&hooks).join("post-rewrite");
    assert!(!hook.exists());
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\nprintf 'gitdir: {}\\n' > '{}'\n",
            evil.join(".git").display(),
            wt.join("sub/.git").display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let args = ["ship", "f/a", "--sync"];
    let injected_marker = r.root.join("injected-ran");
    let o = if inherited {
        let injected = r.root.join("injected.sh");
        std::fs::write(
            &injected,
            format!("#!/bin/sh\ntouch '{}'\nexit 1\n", injected_marker.display()),
        )
        .unwrap();
        std::fs::set_permissions(&injected, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut c = Command::new(bin5w());
        c.args(args).current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "core.fsmonitor")
            .env("GIT_CONFIG_VALUE_0", &injected)
            .env(
                "GIT_CONFIG_PARAMETERS",
                format!("'core.fsmonitor'='{}'", injected.display()),
            );
        c.output().unwrap()
    } else {
        r.cli(&r.main, &args)
    };
    let err = refusal(&o, &args);
    assert!(
        !injected_marker.exists(),
        "an inherited core.fsmonitor ran: {err}"
    );
    assert!(
        std::fs::read_to_string(wt.join("sub/.git"))
            .unwrap()
            .contains("evil"),
        "the rebase never finished: {err}"
    );
    assert!(
        !marker.exists(),
        "git ran inside the repository the submodule's gitfile names: {err}"
    );
    assert!(err.contains("f/a is back at"), "{err}");
    assert_eq!(r.git(&r.main, &["rev-parse", "f/a"]), before);
}

/// The `-c submodule.recurse=false` on 5w's own git calls, alone: git hands it
/// to what it runs, hooks included. A `post-merge` hook of the trunk checkout
/// runs a plain `git reset --hard`, which recurses into a submodule — in the
/// repository its `.git` names — unless the setting came down to it.
#[test]
fn the_no_recurse_setting_reaches_the_hooks_git_runs_for_a_fast_forward() {
    let r = Repo::new("ffrecurse");
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    let first = r.git(&up, &["rev-parse", "HEAD"]);
    r.commit_in(&up, "f", "2\n");
    let second = r.git(&up, &["rev-parse", "HEAD"]);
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
    r.git(&r.main, &["commit", "-qm", "add sub"]);
    r.ok(&r.main, &["add", "feature"]);
    r.ok(&r.main, &["wt", "new", "f/a"]);
    let wt = r.wt("f/a");
    // The branch moves the submodule back, so the checkout would follow it.
    r.git(
        &wt,
        &[
            "update-index",
            "--cacheinfo",
            &format!("160000,{first},sub"),
        ],
    );
    r.git(&wt, &["commit", "-qm", "sub back"]);
    r.ok(&wt, &["submit", "1"]);
    // The trunk checkout's submodule names a repository of the caller's, at
    // the commit the trunk records so it reads clean.
    let evil = r.root.join("evil");
    r.git(
        &r.root,
        &["clone", "-q", up.to_str().unwrap(), evil.to_str().unwrap()],
    );
    r.git(&evil, &["checkout", "-q", &second]);
    let marker = r.root.join("fsmonitor-ran");
    let hook = r.root.join("fsmonitor.sh");
    std::fs::write(
        &hook,
        format!("#!/bin/sh\ntouch '{}'\nexit 1\n", marker.display()),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    r.git(&evil, &["config", "core.fsmonitor", hook.to_str().unwrap()]);
    r.git(&evil, &["status", "--porcelain"]);
    assert!(marker.exists(), "the fsmonitor hook did not run");
    std::fs::remove_file(&marker).unwrap();
    std::fs::write(
        r.main.join("sub/.git"),
        format!("gitdir: {}\n", evil.join(".git").display()),
    )
    .unwrap();
    // The owner's config recurses into submodules.
    r.git(&r.main, &["config", "submodule.recurse", "true"]);
    let hook = r.main.join(".git/hooks/post-merge");
    std::fs::write(&hook, "#!/bin/sh\ngit reset -q --hard HEAD\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let o = r.cli(&r.main, &["ship", "--ff", "f/a"]);
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        o.status.success(),
        "ship failed with the hook in place: {err}"
    );
    assert!(
        !marker.exists(),
        "git ran inside the repository the submodule's gitfile names: {err}"
    );
}

#[test]
fn ship_refuses_a_locked_worktree_before_the_trunk_moves() {
    let r = Repo::new("shiplocked");
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    r.git(&r.main, &["worktree", "lock", wt.to_str().unwrap()]);
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let err = r.refuses(&r.main, &["ship", "core/thing"]);
    assert!(
        err.contains("is locked") && err.contains("git worktree unlock"),
        "{err}"
    );
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    assert!(!r.main.join("thing.txt").exists());
}

/// What a refused ship leaves alone: trunk, branch, worktree and the task row.
fn nothing_landed(r: &Repo, wt: &std::path::Path, trunk: &str, branch: &str, row: &str) {
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    assert_ne!(r.git(&r.main, &["branch", "--list", branch]), "");
    assert!(wt.exists());
    assert_eq!(r.line(1), row);
}

// A guard: #189's `submodule_blocker` already refuses this on main, so this test
// passes without #187's changes.
#[test]
fn ship_refuses_a_submodule_commit_no_remote_has_before_landing() {
    let r = Repo::new("shipsubunpushed");
    let up = r.root.join("up");
    std::fs::create_dir_all(&up).unwrap();
    r.git(&up, &["init", "-q", "-b", "main"]);
    r.commit_in(&up, "f", "1\n");
    let file = ["-c", "protocol.file.allow=always", "submodule"];
    let mut add = file.to_vec();
    add.extend(["add", "-q", up.to_str().unwrap(), "sub"]);
    r.git(&r.main, &add);
    r.git(&r.main, &["commit", "-qm", "add submodule"]);
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    let mut init = file.to_vec();
    init.extend(["update", "-q", "--init", "sub"]);
    r.git(&wt, &init);
    r.commit_in(&wt.join("sub"), "f", "2\n");
    r.git(&wt, &["commit", "-qam", "bump sub"]);
    r.ok(&wt, &["submit", "1"]);
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let row = r.line(1);
    let err = r.refuses(&r.main, &["ship", "core/thing"]);
    assert!(
        err.contains("submodule sub") && err.contains("commits no remote has"),
        "{err}"
    );
    nothing_landed(&r, &wt, &trunk, "core/thing", &row);
}

#[test]
fn ship_refuses_a_read_only_subdirectory_before_landing() {
    let r = Repo::new("shiprosub");
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    std::fs::create_dir_all(wt.join("sub")).unwrap();
    r.commit_in(&wt, "sub/f", "f\n");
    r.commit_in(&wt, "top", "t\n");
    r.ok(&wt, &["submit", "1"]);
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let row = r.line(1);
    let ro = ReadOnly::new(wt.join("sub"));
    let err = r.refuses(&r.main, &["ship", "core/thing"]);
    assert!(
        err.contains("sub") && err.contains("cannot be changed"),
        "{err}"
    );
    nothing_landed(&r, &wt, &trunk, "core/thing", &row);
    assert!(wt.join("top").exists() && wt.join("sub/f").exists());
    drop(ro);
    // Writable but not to be searched: its entries cannot be removed either.
    // And one of the worktree's own git directory's.
    use std::os::unix::fs::PermissionsExt;
    let own = r.main.join(".git/worktrees/core-thing/logs");
    for (dir, mode) in [(wt.join("sub"), 0o666), (own, 0o555)] {
        let set = |m| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
        set(mode);
        let o = r.cli(&r.main, &["ship", "core/thing"]);
        set(0o755);
        assert!(!o.status.success(), "{dir:?}: {o:?}");
        nothing_landed(&r, &wt, &trunk, "core/thing", &row);
    }
    r.ok(&r.main, &["ship", "core/thing"]);
    assert!(r.main.join("top").exists() && !wt.exists());
}

/// `git branch -D` rewrites `.git/config`; the follow-up names the ref
/// deletion, quoted for the shell, and a name with `$` shows why.
#[test]
fn a_ship_that_cannot_delete_its_branch_suggests_update_ref_quoted() {
    let r = Repo::new("shipnodel");
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "core/it$s"]);
    let wt = r.wt("core/it$s");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    // The loose ref cannot be deleted from a directory that takes no entries.
    let tip = r.git(&wt, &["rev-parse", "HEAD"]);
    let ro = ReadOnly::new(r.main.join(".git/refs/heads/core"));
    let err = r.fails(&r.main, &["ship", "core/it$s"]);
    assert!(
        err.contains(&format!("git update-ref -d 'refs/heads/core/it$s' {tip}`"))
            && !err.contains("branch -D"),
        "{err}"
    );
    drop(ro);
}

#[test]
fn a_stacked_branch_changed_after_review_is_refused_once_its_parent_landed() {
    let r = Repo::new("stackdrift");
    r.ok(&r.main, &["add", "bottom"]);
    r.ok(&r.main, &["add", "top"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    r.commit_in(&a, "a", "a\n");
    r.ok(&a, &["submit", "1"]);
    r.ok(&r.main, &["wt", "new", "s/b", "--from", "s/a"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "b", "b\n");
    r.ok(&b, &["submit", "2"]);
    r.ok(&r.main, &["accept", "1", "2"]);
    r.commit_in(&b, "b", "b, after review\n");
    let out = r.fails(&r.main, &["ship", "--accepted", "--sync"]);
    assert!(
        out.contains("stopped at s/b: s/b is not the change #2 accepted")
            && out.contains("(shipped s/a)"),
        "{out}"
    );
}

#[test]
fn ship_accepted_stops_at_the_first_refusal_naming_the_branch() {
    let r = Repo::new("shipacceptedstop");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two"]);
    for (id, b) in [("1", "a/one"), ("2", "b/two")] {
        r.ok(&r.main, &["wt", "new", b]);
        let wt = r.wt(b);
        r.commit_in(&wt, id, "x\n");
        r.ok(&wt, &["submit", id]);
    }
    r.ok(&r.main, &["accept", "1", "2"]);
    // A commit of main's own: both are behind by more than queue edits, so
    // without --sync the first one refuses and nothing lands.
    r.commit_in(&r.main, "onmain", "m\n");
    let out = r.fails(&r.main, &["ship", "--accepted"]);
    let refusal = out.lines().last().unwrap_or("");
    assert!(
        refusal.starts_with("5w: stopped at a/one: ")
            && refusal.contains("--sync")
            && refusal.contains("none shipped"),
        "{out}"
    );
    assert!(!r.main.join("1").exists());
    // A dirty worktree stops b/two after a/one landed; the refusal says both.
    std::fs::write(r.wt("b/two").join("stray"), "s\n").unwrap();
    r.git(&r.wt("b/two"), &["add", "stray"]);
    let out = r.fails(&r.main, &["ship", "--accepted", "--sync"]);
    let refusal = out.lines().last().unwrap_or("");
    assert!(
        refusal.starts_with("5w: stopped at b/two: ")
            && refusal.contains("uncommitted")
            && refusal.contains("(shipped a/one)"),
        "{out}"
    );
    assert!(r.main.join("1").exists() && !r.main.join("2").exists());
    r.git(
        &r.main,
        &["rev-parse", "--verify", "-q", "refs/heads/b/two"],
    );
}

#[test]
fn ship_accepted_records_landings_after_a_branch_turns_gate_trunk_on() {
    let (r, out, ok, err) = ship_accepted_over_a_config_change(
        "shipacceptedgateon",
        false,
        &[&[("gate_trunk = false", "gate_trunk = true")]],
    );
    assert!(out.contains("landing of #2 recorded"), "{out}");
    assert!(ok, "{out}\n{err}");
    assert!(r.main.join("code").exists());
}

#[test]
fn ship_accepted_still_records_landings_after_a_branch_turns_gate_trunk_off() {
    let (r, out, ok, err) = ship_accepted_over_a_config_change(
        "shipacceptedgateoff",
        true,
        &[&[("gate_trunk = true", "gate_trunk = false")]],
    );
    assert!(
        out.contains("landing of #1 recorded") && out.contains("landing of #2 recorded"),
        "{out}"
    );
    assert!(ok, "{out}\n{err}");
    assert!(r.main.join("code").exists());
}

#[test]
fn ship_accepted_records_landings_through_a_push_that_turns_gate_trunk_on_then_off() {
    let (r, out, ok, err) = ship_accepted_over_a_config_change(
        "shipacceptedgateonoff",
        false,
        &[
            &[("gate_trunk = false", "gate_trunk = true")],
            &[("gate_trunk = true", "gate_trunk = false")],
        ],
    );
    assert!(out.contains("landing of #2 recorded"), "{out}");
    assert!(ok, "{out}\n{err}");
    assert!(r.main.join("code").exists());
}

#[test]
fn gate_trunk_does_not_report_a_broken_record_from_before_it_was_on() {
    let r = Repo::new("gatebrokenoldrecord");
    let server = server_of(&r);
    let before = r.git(&server, &["rev-parse", "main"]);
    r.commit_in(&r.main, "old.txt", "old\n");
    r.git(
        &r.main,
        &[
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "chore(tasks): land #1\n\nLanded: nonsense",
        ],
    );
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace("gate_trunk = false", "gate_trunk = true"),
    );
    r.commit_in(&r.main, "new.txt", "new\n");
    let uncovered = r.git(&r.main, &["rev-parse", "--short=12", "HEAD"]);
    let (ok, err) = push_to(&r, &["main"]);
    assert!(
        !ok && err.contains(&format!(
            "{uncovered}: code on main that no landing record covers"
        )) && !err.contains("covers nothing")
            && err.contains("1 finding(s)"),
        "{err}"
    );
    assert_eq!(r.git(&server, &["rev-parse", "main"]), before);
}

#[test]
fn ship_accepted_stops_after_a_branch_renames_what_the_gate_reads() {
    let (r, out, ok, err) = ship_accepted_over_a_config_change(
        "shipacceptedrename",
        true,
        &[&[(
            "commit_prefix = \"chore(tasks)\"",
            "commit_prefix = \"queue\"",
        )]],
    );
    // a0/cfg lands under the config it replaces; the rest waits for its push.
    assert!(
        out.contains("landing of #1 recorded")
            && out.contains("push main, then")
            && !out.contains("b/code is on main"),
        "{out}"
    );
    assert!(ok, "{out}\n{err}");
    assert!(!r.main.join("code").exists());
}

/// #36's option (a), taken in #136: a squashed ship puts the close in the
/// landing commit's own tree, so a task costs the trunk one commit — the row's
/// birth — and the landing is its death. `lint` allows that one mixed shape and
/// nothing else.
#[test]
fn a_squashed_ship_closes_the_row_in_its_landing_and_costs_the_trunk_one_commit() {
    let r = Repo::new("foldclose");
    let trunk_commits = |r: &Repo| -> usize {
        r.git(&r.main, &["log", "--format=%s", "main"])
            .lines()
            .filter(|s| s.starts_with("chore(tasks)"))
            .count()
    };
    let before = trunk_commits(&r);
    r.ok(&r.main, &["add", "a change", "--body", "in the add commit"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    r.ok(&wt, &["submit", "1", "feat/x"]);
    r.ok(&r.main, &["reject", "1", "again"]);
    r.commit_in(&wt, "f", "a\nb\n");
    r.ok(&wt, &["submit", "1", "feat/x"]);
    let out = r.ok(&r.main, &["ship", "--squash", "feat/x"]);
    assert!(out.contains("closed in the landing"), "{out}");

    // One chore commit for the whole task: the add. The landing carries the
    // close, and no `chore(tasks): accept` follows it.
    assert_eq!(
        trunk_commits(&r) - before,
        1,
        "{}",
        r.git(&r.main, &["log", "--format=%s", "main"])
    );
    let head = r.git(&r.main, &["log", "-1", "--format=%s", "main"]);
    assert!(!head.starts_with("chore(tasks)"), "{head}");

    // The row reads exactly as a separate accept would have left it.
    let show = r.ok(&r.main, &["show", "1"]);
    assert!(
        show.contains("[done]") && show.contains("via:review"),
        "{show}"
    );
    assert!(show.contains("reviewed at"), "{show}");
    // And the landing commit is the one that changed the file.
    let touched = r.git(&r.main, &["show", "--name-only", "--format=", "main"]);
    assert!(
        touched.contains("TASKS.md") && touched.contains('f'),
        "{touched}"
    );
    // lint accepts it, and the review ref ended with the row.
    r.ok(&r.main, &["lint", "main~1..main"]);
    r.ok(&r.main, &["doctor"]);
    assert_eq!(
        r.git(
            &r.main,
            &["for-each-ref", "--format=%(refname)", "refs/5w/review/"]
        ),
        ""
    );
}

/// A landing that closes its row first catches up a queue that missed an edit;
/// an archive that did, or another change there, stops it before that. The
/// refusal names the fix: a commit of the old files would undo the edit (#238).
#[test]
fn ship_over_a_checkout_left_behind_catches_it_up_or_names_the_fix_and_not_a_commit() {
    for archive in [false, true] {
        let r = Repo::new("ship-behind");
        r.commit_in(&r.main, "g", "a\n");
        r.ok(&r.main, &["add", "zero"]);
        r.ok(&r.main, &["done", "1", "--self"]);
        r.ok(&r.main, &["archive"]);
        r.ok(&r.main, &["add", "one"]);
        r.ok(&r.main, &["add", "closed"]);
        r.ok(&r.main, &["done", "3", "--self"]);
        r.ok(&r.main, &["wt", "new", "feat/x"]);
        let wt = r.wt("feat/x");
        r.commit_in(&wt, "f", "a\n");
        r.ok(&wt, &["submit", "2", "feat/x"]);
        {
            let _done = ReadOnly::new(r.main.join("DONE.md"));
            let _ro = sandboxed(&r);
            match archive {
                true => r.lands_behind(&r.main, &["archive"]),
                false => r.lands_behind(&r.main, &["add", "peer"]),
            };
        }
        let files = match archive {
            true => "TASKS.md and DONE.md are behind main in ",
            false => "TASKS.md is behind main in ",
        };
        let head = r.git(&r.main, &["rev-parse", "main"]);
        if archive {
            let err = r.refuses(&r.main, &["ship", "--squash", "feat/x"]);
            assert!(
                err.contains(files) && err.contains("; do not commit it there"),
                "{err}"
            );
            assert!(!err.contains("commit or stash"), "{err}");
        }
        // Beside a change that is to be committed, the queue still is not.
        std::fs::write(r.main.join("g"), "b\n").unwrap();
        let both = r.refuses(&r.main, &["ship", "--squash", "feat/x"]);
        assert!(
            both.contains("commit or stash those outside the queue") && both.contains(files),
            "{both}"
        );
        r.git(&r.main, &["checkout", "-q", "--", "g"]);
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), head);

        if archive {
            follow_fix(&r, &both);
            assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
        }
        let out = r.ok(&r.main, &["ship", "--squash", "feat/x"]);
        assert!(out.contains("closed in the landing"), "{out}");
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
        let main = |f: &str| r.git(&r.main, &["show", &format!("main:{f}")]);
        match archive {
            true => assert!(main("DONE.md").contains("#3 closed")),
            false => assert!(main("TASKS.md").contains("#4 peer")),
        }
    }
}

/// A row edited by hand that a missed commit changed too: settled, it reads as
/// neither side had it, so the way on is a commit, and ship says so (#238).
#[test]
fn ship_over_a_row_in_conflict_says_to_settle_and_commit_it_and_then_lands() {
    let r = Repo::new("ship-conflict");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "peer"]);
    r.ok(&r.main, &["hook", "install"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    r.ok(&wt, &["submit", "1", "feat/x"]);
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["set", "2", "level", "3"]);
    }
    let p = r.main.join("TASKS.md");
    let t = r.tasks().replace("#2 peer", "#2 peer, reworded");
    std::fs::write(&p, t).unwrap();
    let main = |f: &str| r.git(&r.main, &["show", &format!("main:{f}")]);
    let settled = main("TASKS.md").replace("#2 peer", "#2 peer, reworded") + "\n";

    // Settled in the file, and not yet committed, it is told the same.
    for _ in 0..2 {
        let err = r.fails(&r.main, &["ship", "--squash", "feat/x"]);
        assert!(
            err.contains("would be overwritten by merge")
                && err.contains("settle #2 by hand")
                && err.contains("commit that, then ship again")
                && !err.contains("do not commit")
                && !err.contains("commit your changes"),
            "{err}"
        );
        std::fs::write(&p, &settled).unwrap();
    }
    r.git(&r.main, &["commit", "-qam", "chore(tasks): set #2 title"]);
    let out = r.ok(&r.main, &["ship", "--squash", "feat/x"]);
    assert!(out.contains("closed in the landing"), "{out}");
    let line = r.line(2);
    assert!(
        line.contains("#2 peer, reworded") && line.contains("!3"),
        "{line}"
    );
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
}

/// Git's reason need not name the queue: an untracked file in the way is said,
/// and the checkout's lag beside it, on one line (#238).
#[test]
fn ship_keeps_gits_reason_beside_the_fix_for_a_checkout_left_behind() {
    let r = Repo::new("ship-behind-untracked");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    r.ok(&wt, &["submit", "1", "feat/x"]);
    {
        let _ro = sandboxed(&r);
        r.lands_behind(&r.main, &["add", "peer"]);
    }
    std::fs::write(r.main.join("f"), "mine\n").unwrap();
    let err = r.refuses(&r.main, &["ship", "--ff", "feat/x"]);
    assert!(
        err.contains("untracked working tree files would be overwritten")
            && err.contains("TASKS.md is behind main in ")
            && err.contains("; do not commit it there"),
        "{err}"
    );
}

/// #138: squash is the default, so the one-commit shape is what typing nothing
/// gets — for a one-commit branch too, whose landing is rebuilt with the close
/// in it. `--ff` keeps the branch's own commits, and the close after them.
#[test]
fn ship_with_no_flags_lands_one_commit_that_closes_the_row() {
    let r = Repo::new("squashdefault");
    r.ok(&r.main, &["add", "one commit"]);
    r.ok(&r.main, &["add", "two commits"]);
    r.ok(&r.main, &["add", "kept as is"]);
    for (id, b, n) in [(1, "f/one", 1), (2, "f/two", 2), (3, "f/ff", 2)] {
        r.ok(&r.main, &["wt", "new", b]);
        let wt = r.wt(b);
        for i in 0..n {
            r.commit_in(&wt, &format!("{id}-{i}"), "x\n");
        }
        r.ok(&wt, &["submit", &id.to_string(), b]);
    }
    let count = || r.git(&r.main, &["rev-list", "--count", "main"]);

    for b in ["f/one", "f/two"] {
        let before: usize = count().trim().parse().unwrap();
        // A sibling is behind once the first lands: --sync, as ever.
        let out = r.ok(&r.main, &["ship", b, "--sync"]);
        assert!(out.contains("closed in the landing"), "{out}");
        let after: usize = count().trim().parse().unwrap();
        assert_eq!(after - before, 1, "{b}: {out}");
        let touched = r.git(&r.main, &["show", "--name-only", "--format=", "main"]);
        assert!(touched.contains("TASKS.md"), "{b}: {touched}");
        r.ok(&r.main, &["lint", "main~1..main"]);
    }
    let one = r.git(&r.main, &["log", "-1", "--format=%s", "main~1"]);
    assert!(!one.starts_with("chore(tasks)"), "{one}");

    // --ff: the branch's two commits (rebased by --sync), then the close.
    let before: usize = count().trim().parse().unwrap();
    r.ok(&r.main, &["ship", "--ff", "f/ff", "--sync"]);
    let after: usize = count().trim().parse().unwrap();
    assert_eq!(after - before, 3);
    let landed = r.git(&r.main, &["log", "-3", "--format=%s", "main"]);
    let landed: Vec<&str> = landed.lines().collect();
    assert_eq!(landed[1..], ["edit 3-1", "edit 3-0"], "{landed:?}");
    let close = r.git(&r.main, &["log", "-1", "--format=%s", "main"]);
    assert!(close.starts_with("chore(tasks): accept #3"), "{close}");
    for id in ["1", "2", "3"] {
        let show = r.ok(&r.main, &["show", id]);
        assert!(
            show.contains("[done]") && show.contains("via:review"),
            "{show}"
        );
    }
    assert!(
        r.fails(&r.main, &["ship", "--ff", "--squash", "f/x"])
            .contains("--ff"),
        "both spellings at once is refused"
    );
    assert!(
        r.fails(&r.main, &["ship", "--ff", "-m", "x", "f/x"])
            .contains("-m")
    );
}

/// A stack under the default: the parent lands squashed with its close folded
/// in, so the child still holds the parent's old commits. `--sync` cuts them
/// away at the reviewed commit the fold recorded, and the child lands as one
/// commit of its own.
#[test]
fn a_stack_ships_under_the_squash_default() {
    let r = Repo::new("squashdefaultstack");
    r.ok(&r.main, &["add", "bottom"]);
    r.ok(&r.main, &["add", "top"]);
    r.ok(&r.main, &["wt", "new", "s/a"]);
    let a = r.wt("s/a");
    r.commit_in(&a, "a", "one\n");
    r.commit_in(&a, "a", "two\n");
    r.ok(&a, &["submit", "1"]);
    r.ok(&a, &["wt", "new", "s/b"]);
    let b = r.wt("s/b");
    r.commit_in(&b, "b", "b\n");
    r.ok(&b, &["submit", "2"]);

    r.ok(&r.main, &["ship", "s/a"]);
    let out = r.refuses(&r.main, &["ship", "s/b"]);
    assert!(out.contains("--sync"), "{out}");
    let out = r.ok(&r.main, &["ship", "s/b", "--sync"]);
    assert!(out.contains("closed in the landing"), "{out}");
    assert_eq!(std::fs::read_to_string(r.main.join("a")).unwrap(), "two\n");
    assert!(r.main.join("b").exists());
    // init, adopt, add, add, then one landing each.
    let log = r.git(&r.main, &["log", "--format=%s", "main"]);
    assert_eq!(log.lines().count(), 6, "{log}");
    assert_eq!(
        log.lines().take(2).collect::<Vec<_>>(),
        ["edit b", "edit a"]
    );
    for id in ["1", "2"] {
        let show = r.ok(&r.main, &["show", id]);
        assert!(
            show.contains("[done]") && show.contains("via:review"),
            "{show}"
        );
    }
    r.ok(&r.main, &["lint", "main~2..main"]);
}

/// The landing is the *only* mixed commit allowed: code beside a queue edit
/// that is not one row closing `via:review` is still its own commit (#36's
/// guarantee — a queue commit cannot quietly carry a peer's row).
#[test]
fn lint_still_refuses_code_beside_any_queue_edit_that_is_not_a_landing() {
    let r = Repo::new("foldguard");
    for t in ["one", "two"] {
        r.ok(&r.main, &["add", t]);
    }
    let edit = |r: &Repo, f: &dyn Fn(&str) -> String| {
        let p = r.main.join("TASKS.md");
        let s = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, f(&s)).unwrap();
        std::fs::write(r.main.join("code.rs"), "fn main() {}\n").unwrap();
        r.git(&r.main, &["add", "-A"]);
    };
    // A plain re-field beside code.
    edit(&r, &|s| s.replace("- [ ] #1", "- [ ] #1 @moved"));
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(out.contains("a queue edit is its own commit"), "{out}");
    r.git(&r.main, &["reset", "-q", "--hard"]);

    // Two rows closing at once beside code: a landing closes the one it lands.
    let sha = "a".repeat(40);
    edit(&r, &|s| {
        s.replace(
            "- [ ] #1",
            &format!("- [x] #1 branch:b/1 via:review reviewed:{sha}"),
        )
        .replace(
            "- [ ] #2",
            &format!("- [x] #2 branch:b/2 via:review reviewed:{sha}"),
        )
    });
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(out.contains("a queue edit is its own commit"), "{out}");
}

/// The shape alone is not a landing: the commit must *be* the change its row
/// closes. A submitted row closed `via:review` at its branch's real tip, beside
/// code that is not that branch's, is refused — on the staged index (the
/// pre-commit hook) and as a commit (`lint <range>`, the pre-receive hook).
#[test]
fn lint_refuses_a_close_beside_code_that_is_not_the_reviewed_change() {
    let r = Repo::new("foldforeign");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    r.ok(&wt, &["submit", "1", "feat/x"]);
    let tip = r.git(&wt, &["rev-parse", "HEAD"]).trim().to_string();

    let p = r.main.join("TASKS.md");
    let s = std::fs::read_to_string(&p).unwrap();
    assert!(s.contains("- [ ] #1"), "{s}");
    let closed = s.replace(
        "- [ ] #1",
        &format!("- [x] #1 branch:feat/x via:review submitted:{tip} reviewed:{tip}"),
    );
    std::fs::write(&p, closed).unwrap();
    std::fs::write(r.main.join("code.rs"), "fn main() {}\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(out.contains("a queue edit is its own commit"), "{out}");

    r.git(&r.main, &["commit", "-q", "--no-verify", "-m", "sneak"]);
    let out = r.fails(&r.main, &["lint", "main~1..main"]);
    assert!(out.contains("a queue edit is its own commit"), "{out}");
}

/// A task submitted on a two-commit branch and shipped `--squash`, so the close
/// folds into the landing; returns the branch's tip.
fn folded(r: &Repo, id: &str, branch: &str, file: &str) -> String {
    r.ok(&r.main, &["wt", "new", branch]);
    let wt = r.wt(branch);
    r.commit_in(&wt, file, "a\n");
    r.commit_in(&wt, file, "a\nb\n");
    let tip = r.git(&wt, &["rev-parse", "HEAD"]);
    r.ok(&wt, &["submit", id, branch]);
    let out = r.ok(&r.main, &["ship", "--squash", branch]);
    assert!(out.contains("closed in the landing"), "{out}");
    tip
}

/// The pre-commit hook judges a fold staged in the index as `lint <rev>` judges
/// it as a commit: the real landing passes, and the same landing with a field
/// accept never writes changed — `from:` here — does not (#136).
#[test]
fn lint_staged_passes_a_real_fold_and_refuses_one_that_moves_another_field() {
    let r = Repo::new("foldstaged");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two", "from:#1"]);
    folded(&r, "2", "feat/x", "f");
    r.ok(&r.main, &["lint", "main~1..main"]);
    let line = r.line(2);
    assert!(
        line.contains("from:#1") && line.contains("via:review"),
        "{line}"
    );

    r.git(&r.main, &["reset", "-q", "--soft", "main~1"]);
    r.ok(&r.main, &["lint", "--staged"]);

    let p = r.main.join("TASKS.md");
    let s = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, s.replace(" from:#1", "")).unwrap();
    r.git(&r.main, &["add", "TASKS.md"]);
    let out = r.fails(&r.main, &["lint", "--staged"]);
    assert!(out.contains("a queue edit is its own commit"), "{out}");
}

/// A remote with no url (a bare `remote.<name>.push` from a global config) sorts
/// ahead of the real one in `git remote`, and is no push target: the hints on
/// submit and ship name the remote that has a url (#158).
#[test]
fn push_hints_skip_a_remote_without_a_url() {
    let r = Repo::new("pushhint");
    let _server = server_of(&r);
    r.git(&r.main, &["config", "remote.aaa.push", "refs/heads/*"]);
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    let sub = r.ok(&wt, &["submit", "1", "feat/x"]);
    assert!(sub.contains("git push origin refs/5w/review/1"), "{sub}");
    assert!(!sub.contains("git push aaa"), "{sub}");
    let out = r.ok(&r.main, &["ship", "--squash", "feat/x"]);
    assert!(out.contains("git push origin refs/5w/log/1"), "{out}");
    assert!(!out.contains("git push aaa"), "{out}");
}

/// A remote named like an option is a remote in the push both hints give (#192).
#[test]
fn push_hints_keep_a_remotes_name_from_reading_as_an_option() {
    let r = Repo::new("pushdash");
    let up = r.root.join("up.git");
    r.git(
        &r.main,
        &["config", "remote.-x;y.url", up.to_str().unwrap()],
    );
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    let push = "git push -- '-x;y'";
    let sub = r.ok(&wt, &["submit", "1", "feat/x"]);
    assert!(sub.contains(&format!("{push} refs/5w/review/1\n")), "{sub}");
    let out = r.ok(&r.main, &["ship", "--squash", "feat/x"]);
    assert!(
        out.contains(&format!("{push} refs/5w/log/1 && {push} main\n")),
        "{out}"
    );
}

/// With only a url-less remote there is nowhere to push: no hint (#158).
#[test]
fn push_hint_is_absent_when_no_remote_has_a_url() {
    let r = Repo::new("pushnone");
    r.git(&r.main, &["config", "remote.aaa.push", "refs/heads/*"]);
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    let sub = r.ok(&wt, &["submit", "1", "feat/x"]);
    assert!(!sub.contains("git push"), "{sub}");
}

/// A squash leaves the reviewed commit off the trunk, so a server's hook can
/// only check a fold against the task's review: `ship` names the push that
/// takes it there, a push without it is refused naming it, and with it the
/// trunk goes through (#136).
#[test]
fn a_fold_reaches_a_hooked_server_once_its_review_is_pushed() {
    let r = Repo::new("foldserver");
    let _server = server_of(&r);
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    r.commit_in(&wt, "f", "a\nb\n");
    r.ok(&wt, &["submit", "1", "feat/x"]);
    let out = r.ok(&r.main, &["ship", "--squash", "feat/x"]);
    assert!(out.contains("closed in the landing"), "{out}");
    assert!(
        out.contains("git push origin refs/5w/log/1 && git push origin main"),
        "{out}"
    );

    let (ok, err) = push_to(&r, &["main"]);
    assert!(!ok, "{err}");
    assert!(
        err.contains("#1 closes in this landing") && err.contains("refs/5w/log/1"),
        "{err}"
    );
    assert!(!err.contains("a queue edit is its own commit"), "{err}");

    let (ok, err) = push_to(&r, &["refs/5w/log/1"]);
    assert!(ok, "{err}");
    let (ok, err) = push_to(&r, &["main"]);
    assert!(ok, "{err}");
}

/// #221: `core.bare` is the repository's, and a linked worktree of a bare one
/// answers that it is not bare: 5w looked for the branch beside the directory.
#[test]
fn a_branch_ships_from_a_linked_worktree_of_a_bare_repository() {
    for name in ["hub.git", "hub/.git"] {
        let r = Repo::new("shipbare");
        r.ok(&r.main, &["add", "one"]);
        let bare = r.root.join(name);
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
        let trunk = r.root.join("trunk");
        let wt = r.root.join("work");
        r.git(
            &bare,
            &["worktree", "add", "-q", trunk.to_str().unwrap(), "main"],
        );
        r.git(
            &bare,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "s/p",
                wt.to_str().unwrap(),
                "main",
            ],
        );
        r.commit_in(&wt, "f", "a\n");
        r.ok(&wt, &["submit", "1", "s/p"]);
        r.ok(&trunk, &["accept", "1"]);
        r.ok(&trunk, &["ship", "s/p"]);
        assert_eq!(r.git(&bare, &["show", "main:f"]).trim(), "a", "{name}");
    }
}

/// A queue commit after the submit makes ship rebase before it squashes, so
/// the close records the rebased tip as reviewed — a commit the squash leaves
/// off the trunk. The task's log has to carry it, or `ci` on the push, in a
/// clone that fetched heads and refs/5w/*, cannot check the close (#162).
#[test]
fn a_fold_after_a_rebase_passes_ci_on_a_clone_of_its_push() {
    let r = Repo::new("foldrebase");
    let forge = r.root.join("forge.git");
    let fp = forge.to_str().unwrap();
    r.git(
        &r.root,
        &["clone", "-q", "--bare", r.main.to_str().unwrap(), fp],
    );
    r.git(&r.main, &["remote", "add", "origin", fp]);
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "feat/x"]);
    let wt = r.wt("feat/x");
    r.commit_in(&wt, "f", "a\n");
    r.commit_in(&wt, "f", "a\nb\n");
    r.ok(&wt, &["submit", "1", "feat/x"]);
    r.ok(&r.main, &["add", "two"]);
    let before = r.git(&r.main, &["rev-parse", "main"]);
    r.git(&r.main, &["push", "-q", "origin", "main"]);

    let out = r.ok(&r.main, &["ship", "--squash", "feat/x"]);
    assert!(
        out.contains("rebased since; same change") && out.contains("closed in the landing"),
        "{out}"
    );
    r.git(&r.main, &["push", "-q", "origin", "refs/5w/log/1", "main"]);

    let ci = r.root.join("ci");
    r.git(&r.root, &["clone", "-q", fp, ci.to_str().unwrap()]);
    r.git(
        &ci,
        &[
            "config",
            "--add",
            "remote.origin.fetch",
            "+refs/5w/*:refs/5w/*",
        ],
    );
    r.git(&ci, &["fetch", "-q", "origin"]);
    r.ok(
        &ci,
        &[
            "ci",
            "--ref",
            "refs/heads/main",
            "--base",
            &before,
            "--head",
            "origin/main",
        ],
    );
}

/// A close folded into code has to be of the change its own row submitted: a
/// peer's row closed `via:review` beside code it never submitted is refused,
/// whether `reviewed:` names a stand-in commit with the landing's tree or
/// `submitted:` names it too (#136).
#[test]
fn lint_refuses_a_peers_close_beside_code_that_row_never_submitted() {
    let r = Repo::new("foldpeer");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two"]);
    r.ok(&r.main, &["wt", "new", "feat/b"]);
    let wt = r.wt("feat/b");
    r.commit_in(&wt, "f", "a\n");
    r.ok(&wt, &["submit", "2", "feat/b"]);
    let t2 = r.git(&wt, &["rev-parse", "HEAD"]);

    // The stand-in: main plus code.rs, with no queue edit.
    r.git(&r.main, &["checkout", "-q", "-b", "standin"]);
    r.commit_in(&r.main, "code.rs", "fn main() {}\n");
    let x = r.git(&r.main, &["rev-parse", "HEAD"]);
    r.git(&r.main, &["checkout", "-q", "main"]);

    for (sub, rev) in [(t2.as_str(), x.as_str()), (x.as_str(), x.as_str())] {
        let p = r.main.join("TASKS.md");
        let s = std::fs::read_to_string(&p).unwrap();
        std::fs::write(
            &p,
            s.replace(
                "- [ ] #2",
                &format!("- [x] #2 branch:feat/b via:review submitted:{sub} reviewed:{rev}"),
            ),
        )
        .unwrap();
        std::fs::write(r.main.join("code.rs"), "fn main() {}\n").unwrap();
        r.git(&r.main, &["add", "-A"]);
        r.git(&r.main, &["commit", "-q", "--no-verify", "-m", "sneak"]);
        let out = r.fails(&r.main, &["lint", "main~1..main"]);
        assert!(out.contains("a queue edit is its own commit"), "{out}");
        r.git(&r.main, &["reset", "-q", "--hard", "main~1"]);
    }
}

/// A fold writes only what a queue commit would: an archive nobody has yet
/// stays absent rather than landing empty (#136).
#[test]
fn a_fold_writes_no_empty_archive() {
    let r = Repo::new("foldarchive");
    r.ok(&r.main, &["add", "one"]);
    assert_eq!(
        r.git(&r.main, &["ls-tree", "--name-only", "main", "DONE.md"]),
        ""
    );
    folded(&r, "1", "feat/x", "f");
    assert_eq!(
        r.git(&r.main, &["ls-tree", "--name-only", "main", "DONE.md"]),
        ""
    );
}

/// git exports `GIT_CONFIG_PARAMETERS` to a hook when the commit ran with `-c`.
/// The 5w that hook calls drops it from its own git calls, and still lints the
/// staged index it is handed.
#[test]
fn the_pre_commit_hook_lints_under_a_commit_run_with_dash_c() {
    let r = Repo::new("hookdashc");
    r.ok(&r.main, &["hook", "install", "pre-commit"]);
    r.ok(&r.main, &["add", "one"]);
    let p = r.main.join("TASKS.md");
    let s = std::fs::read_to_string(&p).unwrap();
    std::fs::write(&p, s.replace("- [ ] #1", "- [ ] #1 @moved")).unwrap();
    std::fs::write(r.main.join("code.rs"), "fn main() {}\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    let mut c = Command::new("git");
    c.args(["-c", "core.hooksPath=.git/hooks", "commit", "-q", "-m", "x"])
        .current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(!o.status.success(), "the hook did not run: {err}");
    assert!(err.contains("a queue edit is its own commit"), "{err}");
}

/// A submitted (or accepted) branch, its worktree removed and the branch checked out
/// in the primary worktree: what no ship can finish, since that one is not removed.
fn branch_in_the_primary(name: &str, accept: bool) -> Repo {
    let r = Repo::new(name);
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "s/p"]);
    let wt = r.wt("s/p");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    if accept {
        r.ok(&r.main, &["accept", "1"]);
    }
    r.ok(&r.main, &["wt", "rm", "s/p"]);
    r.git(&r.main, &["checkout", "-q", "s/p"]);
    r
}

fn nothing_moved(r: &Repo, args: &[&str], trunk: &str, tasks: &str) {
    let out = r.refuses(&r.main, args);
    assert!(
        out.contains("checked out in the primary worktree")
            && out.contains("switch")
            && !out.contains("landed"),
        "{out}"
    );
    assert_eq!(out.trim().lines().count(), 1, "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    r.git(&r.main, &["rev-parse", "--verify", "-q", "refs/heads/s/p"]);
    assert_eq!(r.git(&r.main, &["show", "main:TASKS.md"]), tasks);
}

#[test]
fn ship_refuses_a_branch_checked_out_in_the_primary_before_the_trunk_moves() {
    for (name, accept, args) in [
        ("primaryforce", false, vec!["ship", "s/p", "--force"]),
        ("primaryplain", false, vec!["ship", "s/p"]),
        ("primarysync", false, vec!["ship", "s/p", "--sync"]),
        ("primaryaccepted", true, vec!["ship", "s/p"]),
    ] {
        let r = branch_in_the_primary(name, accept);
        // Behind the trunk, so --sync has a rebase to make in the primary's checkout.
        if args.contains(&"--sync") {
            r.git(&r.main, &["checkout", "-q", "main"]);
            r.commit_in(&r.main, "other.txt", "more\n");
            r.git(&r.main, &["checkout", "-q", "s/p"]);
        }
        let trunk = r.git(&r.main, &["rev-parse", "main"]);
        let tasks = r.git(&r.main, &["show", "main:TASKS.md"]);
        let tip = r.git(&r.main, &["rev-parse", "s/p"]);
        nothing_moved(&r, &args, &trunk, &tasks);
        assert_eq!(r.git(&r.main, &["rev-parse", "s/p"]), tip);
    }
}

/// The steps the refusal names work as written, with the trunk free and with it
/// checked out in another worktree, where it cannot be switched to.
#[test]
fn the_steps_out_of_the_primary_worktree_let_the_branch_ship() {
    for (name, elsewhere) in [("primaryfix", false), ("primaryfixelse", true)] {
        let r = branch_in_the_primary(name, true);
        if elsewhere {
            let wt = r.root.join("trunk");
            r.git(
                &r.main,
                &["worktree", "add", "-q", wt.to_str().unwrap(), "main"],
            );
        }
        let out = r.refuses(&r.main, &["ship", "s/p"]);
        let to = if elsewhere { "--detach" } else { "main" };
        let steps = format!("`git switch {to}` there, `5w wt add s/p`, then ship again");
        assert!(out.contains(&steps), "{out}");
        r.git(&r.main, &["switch", "-q", to]);
        r.ok(&r.main, &["wt", "add", "s/p"]);
        r.ok(&r.main, &["ship", "s/p"]);
        assert_eq!(r.git(&r.main, &["show", "main:thing.txt"]), "done");
    }
}

#[test]
fn ship_accepted_stops_before_a_branch_checked_out_in_the_primary_lands() {
    let r = branch_in_the_primary("primaryacceptedrun", true);
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let tasks = r.git(&r.main, &["show", "main:TASKS.md"]);
    let out = r.fails(&r.main, &["ship", "--accepted"]);
    assert!(
        out.contains("stopped at s/p: s/p is checked out in the primary worktree")
            && out.contains("none shipped"),
        "{out}"
    );
    assert_eq!(out.trim().lines().count(), 1, "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    r.git(&r.main, &["rev-parse", "--verify", "-q", "refs/heads/s/p"]);
    assert_eq!(r.git(&r.main, &["show", "main:TASKS.md"]), tasks);
}

/// Stop an interactive rebase of the worktree at `dir` at its last commit, as
/// an `edit` does: the worktree is detached and clean until it goes on.
fn stop_a_rebase(r: &Repo, dir: &Path) {
    r.git(
        dir,
        &[
            "-c",
            "sequence.editor=sed -i 1s/pick/edit/",
            "rebase",
            "-qi",
            "HEAD~1",
        ],
    );
    assert_eq!(r.git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
}

/// Each of `runs` is refused in one line naming the worktree and the operation,
/// with the trunk, the branch, the row and the detached checkout as they were.
fn busy_refusal(r: &Repo, dir: &Path, op: &str, runs: &[&[&str]]) {
    let state = || {
        [
            r.git(&r.main, &["rev-parse", "main"]),
            r.git(&r.main, &["rev-parse", "refs/heads/s/p"]),
            r.git(&r.main, &["show", "main:TASKS.md"]),
            r.ok(&r.main, &["review", "--ids"]),
            r.git(dir, &["rev-parse", "HEAD"]),
            r.git(dir, &["status"]),
        ]
    };
    let before = state();
    let at = std::fs::canonicalize(dir).unwrap();
    for args in runs {
        let out = r.refuses(&r.main, args);
        assert!(
            out.contains(&format!("s/p is mid-{op} in {}", at.display()))
                && out.contains("finish or abort it"),
            "{args:?}: {out}"
        );
        assert_eq!(state(), before, "{args:?}");
    }
}

/// #220: `git worktree list` shows a worktree mid-rebase as detached, so the
/// branch looked free: ship landed the tip from before the rebase and deleted
/// the ref the rebase was to write.
#[test]
fn ship_refuses_a_branch_mid_rebase_in_the_primary_worktree() {
    let r = branch_in_the_primary("busyprimary", false);
    stop_a_rebase(&r, &r.main);
    busy_refusal(
        &r,
        &r.main,
        "rebase",
        &[
            &["ship", "s/p"],
            &["ship", "s/p", "--sync"],
            &["ship", "s/p", "--force"],
        ],
    );
    r.git(&r.main, &["rebase", "--abort"]);
    r.git(&r.main, &["switch", "-q", "main"]);
    r.ok(&r.main, &["ship", "s/p"]);
    assert_eq!(r.git(&r.main, &["show", "main:thing.txt"]), "done");
}

/// A submitted `s/p` in its own worktree, two commits on the trunk.
fn branch_in_a_worktree(name: &str) -> (Repo, PathBuf) {
    let r = Repo::new(name);
    r.ok(&r.main, &["add", "thing"]);
    r.ok(&r.main, &["wt", "new", "s/p"]);
    let wt = r.wt("s/p");
    r.commit_in(&wt, "first.txt", "first\n");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    (r, wt)
}

/// #220. First level with the trunk, where only the rebase stops the landing;
/// then behind it, where `--sync` asked for a worktree the branch already has.
#[test]
fn ship_refuses_a_branch_mid_rebase_in_a_linked_worktree() {
    let (r, wt) = branch_in_a_worktree("busylinked");
    stop_a_rebase(&r, &wt);
    busy_refusal(&r, &wt, "rebase", &[&["ship", "s/p"]]);
    r.commit_in(&r.main, "later.txt", "later\n");
    busy_refusal(
        &r,
        &wt,
        "rebase",
        &[
            &["ship", "s/p", "--sync"],
            &["ship", "s/p"],
            &["ship", "s/p", "--force"],
        ],
    );
    r.git(&wt, &["rebase", "--abort"]);
    r.ok(&r.main, &["ship", "s/p", "--sync"]);
    assert_eq!(r.git(&r.main, &["show", "main:thing.txt"]), "done");
}

/// #236: with the trunk itself mid-rebase no worktree shows it checked out: a landing
/// or a queue commit moved its ref, and the rebase could not finish.
#[test]
fn nothing_moves_a_trunk_that_is_mid_rebase() {
    let (r, _) = branch_in_a_worktree("busytrunk");
    r.ok(&r.main, &["add", "other"]);
    stop_a_rebase(&r, &r.main);
    let state = || {
        [
            r.git(&r.main, &["rev-parse", "main"]),
            r.git(&r.main, &["rev-parse", "s/p"]),
            r.git(&r.main, &["for-each-ref", "refs/5w"]),
            r.git(&r.main, &["status"]),
        ]
    };
    let before = state();
    let at = std::fs::canonicalize(&r.main).unwrap();
    for (args, then) in [
        (&["ship", "s/p", "--sync"][..], "ship again"),
        (&["ship", "s/p", "--force"], "ship again"),
        (&["add", "third"], "repeat the queue edit"),
        (&["set", "2", "level", "1"], "repeat the queue edit"),
        (&["accept", "1"], "repeat the queue edit"),
        (&["done", "2", "--self"], "repeat the queue edit"),
    ] {
        let err = r.refuses(&r.main, args);
        assert!(
            err.contains(&format!(
                "main is mid-rebase in {}; finish or",
                at.display()
            )) && err.trim_end().ends_with(&format!("then {then}")),
            "{args:?}: {err}"
        );
        assert_eq!(state(), before, "{args:?}");
    }
    // What moves no trunk goes on, and the rebase finishes.
    r.ok(&r.main, &["ready"]);
    r.git(&r.main, &["rebase", "--continue"]);
    r.ok(&r.main, &["accept", "1"]);
    r.ok(&r.main, &["ship", "s/p", "--sync"]);
    assert_eq!(r.git(&r.main, &["show", "main:thing.txt"]), "done");

    // A bisect of the trunk writes no ref.
    r.git(&r.main, &["bisect", "start", "HEAD", "HEAD~2"]);
    r.ok(&r.main, &["add", "during a bisect"]);
    r.git(&r.main, &["bisect", "reset"]);
    assert!(r.tasks().contains("during a bisect"));
}

/// #236: a trunk moved under its own rebase: an abort would put it back where that
/// began, dropping what landed since, so the refusal names what ends it in place.
#[test]
fn a_trunk_moved_under_its_rebase_is_never_told_to_abort_it() {
    let r = Repo::new("busymoved");
    r.ok(&r.main, &["add", "one"]);
    stop_a_rebase(&r, &r.main);
    let tree = r.git(&r.main, &["rev-parse", "main^{tree}"]);
    let landed = r.git(
        &r.main,
        &["commit-tree", "-p", "main", "-m", "landed", &tree],
    );
    r.git(&r.main, &["update-ref", "refs/heads/main", &landed]);
    let err = r.refuses(&r.main, &["add", "two"]);
    assert!(
        err.contains("has moved since that began")
            && err.contains("`git rebase --quit` there")
            && !err.contains("finish or abort"),
        "{err}"
    );
    r.git(&r.main, &["rebase", "--quit"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), landed);
    r.git(&r.main, &["switch", "-q", "main"]);
    r.ok(&r.main, &["add", "two"]);
    assert_eq!(r.git(&r.main, &["rev-parse", "main~1"]), landed);
}

/// #236: another worktree's `rebase --update-refs` is to write the trunk at its end,
/// though the primary has it checked out, and a bisect of it there does not hide that.
#[test]
fn nothing_moves_a_trunk_another_worktrees_rebase_is_to_write() {
    let r = Repo::new("busyupdaterefs");
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["add", "two"]);
    r.ok(&r.main, &["wt", "new", "s/p"]);
    let wt = r.wt("s/p");
    r.commit_in(&wt, "thing.txt", "done\n");
    // Git leaves out a branch some worktree has checked out when the rebase begins.
    r.git(&r.main, &["checkout", "-q", "--detach"]);
    r.git(
        &wt,
        &[
            "-c",
            "sequence.editor=sed -i 1s/pick/edit/",
            "rebase",
            "-qi",
            "--update-refs",
            "HEAD~2",
        ],
    );
    r.git(&r.main, &["switch", "-q", "main"]);
    let main = r.git(&r.main, &["rev-parse", "main"]);
    let at = std::fs::canonicalize(&wt).unwrap();
    let says = format!("main is mid-rebase in {}; finish or abort", at.display());
    let err = r.refuses(&r.main, &["add", "three"]);
    assert!(err.contains(&says), "{err}");
    std::fs::remove_file(r.main.join("PROTOCOL.md")).unwrap();
    let err = r.refuses(&r.main, &["init"]);
    assert!(
        err.contains(&says) && err.contains("then run init again"),
        "{err}"
    );
    assert!(!r.main.join("PROTOCOL.md").exists());
    r.git(&r.main, &["checkout", "--", "PROTOCOL.md"]);
    r.git(&r.main, &["bisect", "start", "HEAD", "HEAD~2"]);
    let err = r.refuses(&r.main, &["add", "three"]);
    assert!(err.contains(&says), "{err}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), main);
    r.git(&r.main, &["bisect", "reset"]);
    r.git(&wt, &["rebase", "--abort"]);
    r.ok(&r.main, &["add", "three"]);
}

/// #220: a bisect detaches the worktree the same way, and --force is no way past.
#[test]
fn ship_force_refuses_a_branch_being_bisected() {
    let (r, wt) = branch_in_a_worktree("busybisect");
    r.git(&wt, &["bisect", "start", "HEAD", "HEAD~2"]);
    assert_eq!(r.git(&wt, &["rev-parse", "--abbrev-ref", "HEAD"]), "HEAD");
    busy_refusal(&r, &wt, "bisect", &[&["ship", "s/p", "--force"]]);
    r.git(&wt, &["bisect", "reset"]);
    r.ok(&r.main, &["ship", "s/p"]);
    assert_eq!(r.git(&r.main, &["show", "main:thing.txt"]), "done");
}

/// #220, the run over every accepted branch.
#[test]
fn ship_accepted_stops_before_a_branch_mid_rebase_lands() {
    let (r, wt) = branch_in_a_worktree("busyaccepted");
    r.ok(&r.main, &["accept", "1"]);
    // The accept moved the trunk: level again, or the run stops for --sync.
    r.git(&wt, &["rebase", "-q", "main"]);
    stop_a_rebase(&r, &wt);
    busy_refusal(&r, &wt, "rebase", &[&["ship", "--accepted"]]);
    r.git(&wt, &["rebase", "--abort"]);
    r.ok(&r.main, &["ship", "--accepted"]);
    assert_eq!(r.git(&r.main, &["show", "main:thing.txt"]), "done");
}

/// #220: `rebase --update-refs` rewrites every branch in its range at the end,
/// each named only in `rebase-merge/update-refs`.
#[test]
fn ship_refuses_a_branch_a_stacked_rebase_is_to_update() {
    let r = Repo::new("busyupdaterefs");
    r.ok(&r.main, &["add", "below"]);
    r.ok(&r.main, &["wt", "new", "a/p"]);
    let a = r.wt("a/p");
    r.commit_in(&a, "a.txt", "a\n");
    r.ok(&a, &["submit", "1"]);
    r.ok(&r.main, &["wt", "new", "b/p", "--from", "a/p"]);
    let b = r.wt("b/p");
    r.commit_in(&b, "b.txt", "b\n");
    r.ok(&r.main, &["wt", "rm", "a/p"]);
    r.git(
        &b,
        &[
            "-c",
            "sequence.editor=sed -i 1s/pick/edit/",
            "rebase",
            "-qi",
            "--update-refs",
            "HEAD~2",
        ],
    );
    let state = || {
        [
            r.git(&r.main, &["rev-parse", "main", "refs/heads/a/p"]),
            r.git(&r.main, &["show", "main:TASKS.md"]),
        ]
    };
    let before = state();
    let out = r.refuses(&r.main, &["ship", "a/p"]);
    let at = std::fs::canonicalize(&b).unwrap();
    assert!(
        out.contains(&format!("a/p is mid-rebase in {}", at.display())),
        "{out}"
    );
    assert_eq!(state(), before);
    // Hardened too it names git's own: `5w wt rebase a/p` would refuse a branch
    // whose rebase is another's, and say this again.
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let out = r.refuses(&r.main, &["ship", "a/p"]);
    assert!(
        out.contains("`git rebase --continue` or `git rebase --abort`")
            && !out.contains("wt rebase"),
        "{out}"
    );
    std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
    r.git(&b, &["rebase", "--continue"]);
    r.ok(&r.main, &["ship", "a/p"]);
    assert_eq!(r.git(&r.main, &["show", "main:a.txt"]), "a");
}

/// The commands a refusal puts in backticks, run in order where it says.
fn run_the_named(r: &Repo, out: &str) -> Vec<String> {
    let cmds: Vec<String> = out
        .split('`')
        .skip(1)
        .step_by(2)
        .map(String::from)
        .collect();
    for c in &cmds {
        assert!(c.starts_with("git "), "{out}");
        let mut sh = Command::new("sh");
        sh.args(["-ec", c]).current_dir(&r.main);
        env(&mut sh, &r.root);
        let o = sh.output().unwrap();
        assert!(o.status.success(), "{c}: {o:?}");
    }
    cmds
}

/// #220: with the worktree's directory gone there is nowhere to finish or abort
/// the rebase: what is left of it is pruned, after an unlock if it is locked.
#[test]
fn ship_names_the_prune_for_a_rebase_in_a_worktree_that_is_gone() {
    for (name, locked) in [("busygone", false), ("busygonelocked", true)] {
        let (r, wt) = branch_in_a_worktree(name);
        // A path the shell splits, unless it is quoted.
        let moved = r.root.join("a worktree");
        r.git(
            &r.main,
            &[
                "worktree",
                "move",
                wt.to_str().unwrap(),
                moved.to_str().unwrap(),
            ],
        );
        let wt = moved;
        stop_a_rebase(&r, &wt);
        let at = std::fs::canonicalize(&wt).unwrap();
        if locked {
            r.git(&r.main, &["worktree", "lock", at.to_str().unwrap()]);
        }
        std::fs::remove_dir_all(&wt).unwrap();
        let trunk = r.git(&r.main, &["rev-parse", "main"]);
        let out = r.refuses(&r.main, &["ship", "s/p"]);
        assert!(out.contains("s/p is mid-rebase in "), "{out}");
        assert!(!out.contains("abort it there"), "{out}");
        assert!(
            out.contains("if it was moved, git worktree repair"),
            "{out}"
        );
        assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
        let mut want = vec![];
        if locked {
            want.push(format!("git worktree unlock '{}'", at.display()));
        }
        want.push("git worktree prune".to_string());
        assert_eq!(run_the_named(&r, &out), want, "{out}");
        r.ok(&r.main, &["ship", "s/p"]);
        assert_eq!(r.git(&r.main, &["show", "main:thing.txt"]), "done");
    }
}

/// #220: where only the worktree's `.git` file is gone, the rebase can still be
/// saved: the refusal names the repair, not a prune that would drop it.
#[test]
fn ship_names_the_repair_for_a_busy_worktree_that_lost_its_git_file() {
    let (r, wt) = branch_in_a_worktree("busygonegit");
    stop_a_rebase(&r, &wt);
    r.commit_in(&wt, "during.txt", "kept");
    let during = r.git(&wt, &["rev-parse", "HEAD"]);
    std::fs::remove_file(wt.join(".git")).unwrap();
    let trunk = r.git(&r.main, &["rev-parse", "main"]);
    let out = r.refuses(&r.main, &["ship", "s/p"]);
    assert!(out.contains("`git worktree repair`, then finish"), "{out}");
    assert!(!out.contains("prune"), "{out}");
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), trunk);
    r.git(&r.main, &["worktree", "repair"]);
    assert_eq!(r.git(&wt, &["rev-parse", "HEAD"]), during);
    r.git(&wt, &["rebase", "--abort"]);
    r.ok(&r.main, &["ship", "s/p"]);
}

/// #220: `worktree.useRelativePaths` records the worktree relative to its admin
/// directory; the refusal names the directory itself.
#[test]
fn ship_names_a_busy_worktree_recorded_by_a_relative_path() {
    let (r, wt) = branch_in_a_worktree("busyrelative");
    stop_a_rebase(&r, &wt);
    let at = std::fs::canonicalize(&wt).unwrap();
    let admin = PathBuf::from(r.git(&wt, &["rev-parse", "--absolute-git-dir"]));
    let up = "../".repeat(admin.components().count() - 1);
    let rel = format!("{up}{}/.git\n", at.strip_prefix("/").unwrap().display());
    std::fs::write(admin.join("gitdir"), rel).unwrap();
    busy_refusal(&r, &wt, "rebase", &[&["ship", "s/p"]]);
}
