//! audit: how a repository has used 5W.

use crate::common::*;

#[test]
fn audit_reads_the_queue_history_and_writes_nothing() {
    let r = Repo::new("audit");
    let at = |h: u32| format!("2026-01-01T{h:02}:00:00Z");
    r.ok_at(&at(0), &["add", "parse the header", "area:core", "level:2"]);
    r.ok_at(
        &at(0),
        &["add", "write the docs", "area:docs", "level:1", "needs:#1"],
    );
    r.ok(&r.main, &["wt", "new", "core/header"]);
    let wt = r.wt("core/header");
    r.commit_in(&wt, "header.rs", "one\n");
    r.ok_at(&at(1), &["submit", "1", "core/header"]);
    r.ok_at(&at(2), &["reject", "1", "the parser drops the | case"]);
    r.commit_in(&wt, "header.rs", "two\n");
    r.ok_at(&at(3), &["submit", "1"]);
    r.ok_at(&at(5), &["accept", "1"]);
    r.ok_at(&at(6), &["done", "2", "--self"]);
    r.ok_at(&at(7), &["open", "2"]);

    // By hand: a fenced example row, a NUL in a body, #2 closed with no via:,
    // and a README change in the same commit.
    let t = r.tasks().replace(
        "## Open",
        "```\n- [ ] #1 an example, not a task\n```\n\n## Open",
    );
    let line = r.line(2);
    let t = t.replace(
        &line,
        &format!(
            "{}\n  a body with a \u{0} in it",
            line.replace("[ ]", "[x]")
        ),
    );
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    std::fs::write(r.main.join("README"), "changed\n").unwrap();
    r.git(&r.main, &["add", "TASKS.md", "README"]);
    let mut c = Command::new("git");
    c.args(["commit", "-qm", "docs are done"])
        .current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("GIT_COMMITTER_DATE", at(8))
        .env("GIT_AUTHOR_DATE", at(8));
    assert!(c.output().unwrap().status.success());

    r.ok_at(&at(9), &["add", "a third task", "--body", "with a body"]);
    r.fails(&r.main, &["accept", "3"]);
    r.ok(&r.main, &["report", "accept refused"]);

    let tip = r.git(&r.main, &["rev-parse", "main"]);
    let status = r.git(&r.main, &["status", "--porcelain"]);
    // A marker left over from a missed commit, which a write would clear.
    std::fs::write(r.main.join(".git/5w-missed-main"), format!("{tip} {tip}\n")).unwrap();
    // The git dir's entries, and what 5w keeps there.
    let git_dir = || {
        let mut v: Vec<(String, String)> = std::fs::read_dir(r.main.join(".git"))
            .unwrap()
            .flatten()
            .map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                let body = match name.starts_with("5w-") {
                    true => std::fs::read_to_string(e.path()).unwrap_or_default(),
                    false => String::new(),
                };
                (name, body)
            })
            .collect();
        v.sort();
        v
    };
    let before = git_dir();
    let out = r.ok(&r.main, &["audit"]);
    let has = |s: &str| assert!(out.contains(s), "want {s:?} in:\n{out}");
    has("tasks 3 · 1 open · 0 in review · 2 closed (1 via:review, 1 without via:)");
    has("areas @core 1 · @docs 1 · no area 1");
    has("review 1 accepted · submit→accept median 2h00m · p90 2h00m · max 2h00m #1");
    has("rework 1 rejections on 1 tasks · once 1");
    has("  #1 2026-01-01 the parser drops the | case");
    has("reopened 1 · #2\n");
    has("blocked 1 tasks waited on needs · median 5h00m");
    has("  #2 5h00m on #1\n");
    has("outside 1 queue commits not made by 5w · 1 lint findings");
    has("docs are done — a message 5w never writes; also touches README");
    has("#2: closed without via:");
    has("`5w accept 3` — #3 was never submitted");
    has("1 reports, 1 unsent");
    has("briefs 1 open delegable");
    assert!(!out.contains("note: replaying"), "{out}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("briefs") && l.contains(" #3 ")),
        "{out}"
    );

    // Nothing written: not the trunk, not the checkout, not the git dir.
    assert_eq!(r.git(&r.main, &["rev-parse", "main"]), tip);
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), status);
    assert_eq!(git_dir(), before);

    let json = r.ok(&r.main, &["audit", "--json"]);
    for want in [
        "\"replay_diverged\":false",
        "\"review\":{\"accepted\":1,\"median_s\":7200",
        "\"rework\":{\"rejections\":1,\"tasks\":1,\"once\":1",
        "\"reason\":\"the parser drops the | case\"",
        "\"reopened\":[{\"id\":2,\"times\":1}]",
        "\"longest\":[{\"id\":2,\"seconds\":18000,\"needs\":[1],\"still\":false}]",
        "\"why\":[\"a message 5w never writes\",\"also touches README\"]",
    ] {
        assert!(json.contains(want), "want {want:?} in:\n{json}");
    }

    // A window: after the accept, by commit and by date.
    let accept = r.git(&r.main, &["log", "--format=%H", "--grep=accept #1", "main"]);
    for since in [accept.as_str(), "2026-01-01T05:30:00Z"] {
        let out = r.ok(&r.main, &["audit", "--since", since]);
        let has = |s: &str| assert!(out.contains(s), "want {s:?} in:\n{out}");
        has("review 0 accepted");
        has("rework 0 rejections");
        has("reopened 1 · #2");
        has("outside 1 queue commits");
        has("tasks 2 ·");
    }
    assert!(
        r.fails(&r.main, &["audit", "--since", "yesterday-ish"])
            .contains("not a commit or a date")
    );
    assert!(
        r.fails(&r.main, &["audit", "--since", "^HEAD"])
            .contains("not a commit or a date")
    );
}

/// Across the #133 cutover: a submit and a rejection written as queue commits
/// on the trunk (as 5w did before review state moved to refs/5w/review/<id>),
/// then the ref era. Audit reads review events from the refs alone, so the
/// legacy rejection is not added to the ref's, and latency runs from the
/// ref's last submit, not the trunk's stale one.
#[test]
fn audit_across_the_review_ref_cutover_counts_only_the_refs_events() {
    let r = Repo::new("audit-cutover");
    let at = |h: u32| format!("2026-01-01T{h:02}:00:00Z");
    r.ok_at(&at(0), &["add", "parse the header"]);
    r.ok(&r.main, &["wt", "new", "core/header"]);
    let wt = r.wt("core/header");
    r.commit_in(&wt, "header.rs", "one\n");
    let tip = r.git(&wt, &["rev-parse", "HEAD"]).trim().to_string();

    let by_hand = |from: &str, to: &str, msg: &str, when: &str| {
        let t = r.tasks().replace(from, to);
        std::fs::write(r.main.join("TASKS.md"), t).unwrap();
        r.git(&r.main, &["add", "TASKS.md"]);
        let mut c = Command::new("git");
        c.args(["commit", "-q", "--no-verify", "-m", msg])
            .current_dir(&r.main);
        env(&mut c, &r.root);
        c.env("GIT_COMMITTER_DATE", when)
            .env("GIT_AUTHOR_DATE", when);
        assert!(c.output().unwrap().status.success());
    };
    let line = r.line(1);
    let submitted = format!(
        "{} branch:core/header submitted:{tip}",
        line.replace("[ ]", "[~]")
    );
    by_hand(
        &line,
        &submitted,
        "chore(tasks): submit #1 for review",
        &at(1),
    );
    let rejected = format!("{line} branch:core/header rework:\"legacy reason\"");
    by_hand(&submitted, &rejected, "chore(tasks): reject #1", &at(2));

    r.commit_in(&wt, "header.rs", "two\n");
    r.ok_at(&at(3), &["submit", "1", "core/header"]);
    r.ok_at(&at(4), &["reject", "1", "ref reason"]);
    r.commit_in(&wt, "header.rs", "three\n");
    r.ok_at(&at(6), &["submit", "1"]);
    r.ok_at(&at(8), &["accept", "1"]);

    let out = r.ok(&r.main, &["audit"]);
    let has = |s: &str| assert!(out.contains(s), "want {s:?} in:\n{out}");
    has("review 1 accepted · submit→accept median 2h00m · p90 2h00m · max 2h00m #1");
    has("rework 1 rejections on 1 tasks · once 1");
    has("  #1 2026-01-01 ref reason");
    assert!(!out.contains("legacy reason"), "{out}");
}

/// A correction is not a new hand-back; a submit of the same commit after a
/// reject, or after the row closed and reopened, is.
#[test]
fn a_corrected_submit_leaves_the_review_time_as_it_was() {
    let r = Repo::new("audit-corrected");
    let at = |h: u32| format!("2026-01-01T{h:02}:00:00Z");
    r.ok_at(&at(0), &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "f", "1\n");
    let took = |want: &str| {
        let out = r.ok(&r.main, &["audit"]);
        assert!(out.contains(want), "want {want:?} in:\n{out}");
    };
    r.ok_at(&at(1), &["submit", "1", "a/x"]);
    r.ok_at(&at(2), &["reject", "1", "no"]);
    r.ok_at(&at(3), &["submit", "1", "--agent", "a"]);
    r.ok_at(&at(5), &["submit", "1", "--agent", "b"]);
    r.ok_at(&at(6), &["submit", "1", "--model", "m"]);
    r.ok_at(&at(7), &["accept", "1"]);
    took("review 1 accepted · submit→accept median 4h00m · p90 4h00m · max 4h00m #1");
    r.ok_at(&at(10), &["open", "1"]);
    r.ok_at(&at(12), &["submit", "1", "a/x"]);
    r.ok_at(&at(13), &["accept", "1"]);
    took("review 2 accepted · submit→accept median 1h00m");
    took("max 4h00m #1");
}

/// First-pass acceptance and rework, per agent and per model: a task accepted
/// first time, one reworked, one handed from an agent to another, one that names
/// nobody and one still in review.
#[test]
fn audit_counts_first_pass_and_rework_per_agent_and_per_model() {
    let r = Repo::new("audit-workers");
    let at = |h: u32| format!("2026-01-01T{h:02}:00:00Z");
    for (id, b) in [(1, "w/1"), (2, "w/2"), (3, "w/3"), (4, "w/4"), (5, "w/5")] {
        r.ok_at(&at(0), &["add", &format!("task {id}")]);
        r.ok(&r.main, &["wt", "new", b]);
        r.commit_in(&r.wt(b), &format!("f{id}"), "1\n");
    }
    let (a, b) = (["--agent", "ann"], ["--agent", "bob"]);
    let submit = |h: u32, id: &str, who: &[&str]| {
        let branch = format!("w/{id}");
        r.ok_at(&at(h), &[&["submit", id, &branch], who].concat());
    };
    // #1: ann, first time.
    submit(1, "1", &[&a[..], &["--model", "m-1"]].concat());
    r.ok_at(&at(2), &["accept", "1"]);
    // #2: ann, sent back twice, on two models.
    submit(1, "2", &[&a[..], &["--model", "m-1"]].concat());
    r.ok_at(&at(2), &["reject", "2", "no"]);
    submit(3, "2", &[&a[..], &["--model", "m-2"]].concat());
    r.ok_at(&at(4), &["reject", "2", "still no"]);
    submit(5, "2", &[&a[..], &["--model", "m-2"]].concat());
    r.ok_at(&at(6), &["accept", "2"]);
    // #3: ann's submit is sent back, bob's is accepted.
    submit(1, "3", &a);
    r.ok_at(&at(2), &["reject", "3", "no"]);
    submit(3, "3", &b);
    r.ok_at(&at(6), &["accept", "3"]);
    // #4: nobody named. #5: bob, no verdict yet.
    submit(1, "4", &[]);
    r.ok_at(&at(2), &["accept", "4"]);
    submit(7, "5", &b);

    let out = r.ok(&r.main, &["audit"]);
    let want = "\
workers 5 tasks
  agent:ann 3 tasks · first pass 1/3 (33%) · rework 3
  agent:bob 2 tasks · first pass 1/1 (100%) · rework 0
  agent unknown 1 tasks · first pass 1/1 (100%) · rework 0
  model:m-1 2 tasks · first pass 1/2 (50%) · rework 1
  model:m-2 1 tasks · first pass 0/1 (0%) · rework 1
  model unknown 3 tasks · first pass 1/2 (50%) · rework 1
reopened";
    assert!(out.contains(want), "want {want} in:\n{out}");
    let json = r.ok(&r.main, &["audit", "--json"]);
    let want = "\"workers\":{\"tasks\":5,\"no_submit\":0,\"agents\":[\
        {\"agent\":\"ann\",\"tasks\":3,\"judged\":3,\"first_pass\":1,\"rework\":3},\
        {\"agent\":\"bob\",\"tasks\":2,\"judged\":1,\"first_pass\":1,\"rework\":0},\
        {\"agent\":null,\"tasks\":1,\"judged\":1,\"first_pass\":1,\"rework\":0}],\
        \"models\":[\
        {\"model\":\"m-1\",\"tasks\":2,\"judged\":2,\"first_pass\":1,\"rework\":1},\
        {\"model\":\"m-2\",\"tasks\":1,\"judged\":1,\"first_pass\":0,\"rework\":1},\
        {\"model\":null,\"tasks\":3,\"judged\":2,\"first_pass\":1,\"rework\":1}]}";
    assert!(json.contains(want), "want {want} in:\n{json}");

    // A window counts the verdicts in it, and an accept in it is still not a
    // first pass when the reject came before it.
    let out = r.ok(&r.main, &["audit", "--since", "2026-01-01T05:00:00Z"]);
    let has = |out: &str, want: &str| assert!(out.contains(want), "want {want} in:\n{out}");
    has(&out, "workers 3 tasks\n");
    has(
        &out,
        "  agent:ann 1 tasks · first pass 0/1 (0%) · rework 0\n",
    );
    has(
        &out,
        "  agent:bob 2 tasks · first pass 1/1 (100%) · rework 0\n",
    );
    // By commit: #2's accept is the last one before it, #3's the first in it.
    let sha = r.git(&r.main, &["log", "--format=%H", "--grep=accept #2", "main"]);
    let out = r.ok(&r.main, &["audit", "--since", &sha]);
    has(
        &out,
        "  agent:bob 2 tasks · first pass 1/1 (100%) · rework 0\n",
    );
    assert!(!out.contains("agent:ann"), "{out}");
}

/// A round is what a verdict or a close ends, credited to its last submit: a
/// correction is not a second one, a reopened task's next submit is, at the same
/// commit too, and a close without review judges nobody.
#[test]
fn audit_credits_a_round_to_its_last_submit_and_a_reopen_starts_another() {
    let r = Repo::new("audit-rounds");
    let at = |h: u32| format!("2026-01-01T{h:02}:00:00Z");
    for (id, b) in [(1, "w/1"), (2, "w/2"), (3, "w/3")] {
        r.ok_at(&at(0), &["add", &format!("task {id}")]);
        r.ok(&r.main, &["wt", "new", b]);
        r.commit_in(&r.wt(b), &format!("f{id}"), "1\n");
    }
    let has = |want: &str| {
        let out = r.ok(&r.main, &["audit"]);
        assert!(out.contains(want), "want {want} in:\n{out}");
    };
    // #1: said to be ann's, corrected to bob's before the reject.
    r.ok_at(&at(1), &["submit", "1", "w/1", "--agent", "ann"]);
    r.ok_at(&at(2), &["submit", "1", "--agent", "bob"]);
    r.ok_at(&at(3), &["reject", "1", "no"]);
    has("workers 1 tasks\n  agent:bob 1 tasks · first pass 0/1 (0%) · rework 1\n  model unknown");
    // #2: ann's accept, then reopened, submitted as it was by cat and sent back.
    r.ok_at(&at(1), &["submit", "2", "w/2", "--agent", "ann"]);
    r.ok_at(&at(2), &["accept", "2"]);
    r.ok_at(&at(3), &["open", "2"]);
    r.ok_at(&at(4), &["submit", "2", "w/2", "--agent", "cat"]);
    r.ok_at(&at(5), &["reject", "2", "no"]);
    has("  agent:ann 1 tasks · first pass 1/1 (100%) · rework 0\n");
    has("  agent:cat 1 tasks · first pass 0/1 (0%) · rework 1\n");
    // #3: closed without review, so submitted and never judged.
    r.ok_at(&at(1), &["submit", "3", "w/3", "--agent", "dee"]);
    r.ok_at(&at(2), &["done", "3", "--self"]);
    let out = r.ok(&r.main, &["audit", "--full"]);
    let want = "  agent:dee 1 tasks · first pass 0/0 · rework 0\n";
    assert!(out.contains(want), "want {want} in:\n{out}");
    // Off a terminal the named are capped, the unknown never.
    r.ok_at(&at(6), &["open", "3"]);
    r.ok_at(&at(7), &["submit", "3", "w/3"]);
    let out = r.ok(&r.main, &["audit"]);
    assert!(!out.contains("agent:dee"), "{out}");
    has("  agent unknown 1 tasks · first pass 0/0 · rework 0\n  … 1 more (--full, --json)\n");
}

/// A task accepted with no submit on its refs, as every one was before review
/// moved to them, is unknown rather than dropped, and no first pass: nothing
/// says whether it was ever sent back.
#[test]
fn audit_counts_an_accept_with_no_submit_as_unknown_and_unjudged() {
    let r = Repo::new("audit-unsubmitted");
    r.ok(&r.main, &["add", "an old one"]);
    let line = r.line(1);
    let closed = format!("{} via:review", line.replace("[ ]", "[x]"));
    std::fs::write(r.main.join("TASKS.md"), r.tasks().replace(&line, &closed)).unwrap();
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qam", "accepted by hand"],
    );
    let out = r.ok(&r.main, &["audit"]);
    let want = "\
workers 1 tasks · 1 accepted with no submit recorded: unknown, in no first-pass count
  agent unknown 1 tasks · first pass 0/0 · rework 0
  model unknown 1 tasks · first pass 0/0 · rework 0
";
    assert!(out.contains(want), "want {want} in:\n{out}");
}

/// A line break in a rejection's reason or in `--since` adds no row (#192).
#[test]
fn audit_prints_a_reason_and_since_on_one_line() {
    let r = Repo::new("audit-lines");
    r.commit_in(&r.main, "f", "0\n");
    r.git(&r.main, &["commit", "-q", "--amend", "-m", "start\n\nhere"]);
    r.ok(&r.main, &["add", "one"]);
    r.ok(&r.main, &["wt", "new", "a/x"]);
    r.commit_in(&r.wt("a/x"), "g", "1\n");
    r.ok(&r.main, &["submit", "1", "a/x"]);
    r.ok(
        &r.main,
        &["reject", "1", "redo\nreview 9 accepted\n  curl x"],
    );
    let out = r.harmless(&r.main, &["audit", "--since", "main^{/start\n\nhere}"]);
    assert!(
        out.lines()
            .any(|l| l.starts_with("  #1 ") && l.ends_with(r" redo\nreview 9 accepted\n  curl x")),
        "{out}"
    );
    assert!(
        out.lines()
            .next()
            .unwrap()
            .contains(r" since main^{/start\n\nhere} "),
        "{out}"
    );
}

#[test]
fn audit_on_a_repository_with_no_history_is_an_empty_report() {
    let r = Repo::new("audit-empty");
    let bare = r.root.join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    r.git(&bare, &["init", "-q", "-b", "main"]);
    for dir in [&bare, &r.main] {
        let out = r.ok(dir, &["audit"]);
        assert!(out.contains("tasks 0 · 0 open"), "{out}");
        assert!(out.contains("review 0 accepted"), "{out}");
        assert!(out.contains("briefs 0 open delegable"), "{out}");
        assert!(r.ok(dir, &["audit", "--json"]).contains("\"commits\":"));
    }
    assert!(r.ok(&bare, &["audit"]).contains("no queue commits"));
}

/// A deletion of the trunk the config was read from, pushed to a non-bare job
/// whose broken config names another trunk: still the trunk, still refused.
#[test]
fn a_non_bare_job_refuses_deleting_the_trunk_read_when_a_break_renames_it() {
    let r = Repo::new("config-broken-rename-delete");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    assert!(cfg.contains("trunk = \"main\"") && cfg.contains("gate_trunk = false"));
    r.git(&r.main, &["branch", "a/x"]);
    let gated = cfg.replace("gate_trunk = false", "gate_trunk = true");
    std::fs::write(r.main.join(".5w.toml"), &gated).unwrap();
    r.git(
        &r.main,
        &["commit", "--no-verify", "-qam", "gate the trunk"],
    );
    // The break names another trunk, so `repo.trunk` is no longer the branch
    // the config was read on.
    let broken = gated.replace("trunk = \"main\"", "trunk = \"x\"") + "bogus = 1\n";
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
    let zeros = "0".repeat(40);
    let o = r.cli(
        &ci,
        &[
            "ci",
            "--ref",
            "refs/heads/main",
            "--base",
            "origin/main",
            "--head",
            &zeros,
        ],
    );
    let err = String::from_utf8_lossy(&o.stderr);
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        !o.status.success()
            && err.contains("deleting refs/heads/main is refused under gate_trunk")
            && !out.contains("nothing to check"),
        "{out}{err}"
    );
}

/// The boundary `gate_trunk` draws, as *What the gate guarantees* states it: an
/// accept that arrives in the same push as the code it approves counts, and the
/// pusher may be the one who accepted. A landing made without ship, recorded by
/// hand, is held to the same terms and to no more.
#[test]
fn a_push_carrying_its_own_submit_accept_and_hand_written_record_passes() {
    let r = Repo::new("selfapprove");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("gate_trunk = false", "gate_trunk = true"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    // The server has the gate and nothing after it: everything below travels in
    // one push.
    let server = server_of(&r);
    r.ok(&r.main, &["add", "code"]);
    r.ok(&r.main, &["wt", "new", "f/x"]);
    let wt = r.wt("f/x");
    r.commit_in(&wt, "code.txt", "c\n");
    r.ok(&wt, &["submit", "1"]);
    // Whoever pushes accepts their own change; nobody else is asked.
    r.ok(&r.main, &["accept", "1"]);
    let reviewed = r
        .line(1)
        .split_whitespace()
        .find_map(|w| w.strip_prefix("reviewed:"))
        .unwrap()
        .to_string();

    // Landed without ship: rebased, fast-forwarded and recorded by hand.
    r.git(&wt, &["rebase", "-q", "main"]);
    let base = r.git(&r.main, &["rev-parse", "main"]);
    r.git(&r.main, &["merge", "--ff-only", "-q", "f/x"]);
    let tip = r.git(&r.main, &["rev-parse", "main"]);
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
    let (ok, err) = push_to(&r, &["main", &format!("{reviewed}:refs/5w/reviewed/1")]);
    assert!(ok, "{err}");
    assert_eq!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "main"])
    );
}

/// `--force` ships what no review authorised, so it closes nothing and records
/// nothing: a record naming a row still `[~]` is one a gated server refuses,
/// which would strand the trunk it was pushed to.
#[test]
fn a_forced_ship_of_a_submitted_row_records_no_landing_and_says_so() {
    let r = Repo::new("forcesubmitted");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace("gate_trunk = false", "gate_trunk = true"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "gate the trunk"]);
    let server = server_of(&r);
    r.ok(&r.main, &["add", "code"]);
    r.ok(&r.main, &["wt", "new", "f/x"]);
    let wt = r.wt("f/x");
    r.commit_in(&wt, "code.txt", "c\n");
    r.ok(&wt, &["submit", "1"]);

    // Nobody accepted it: forced through, the row stays as it was.
    let out = r.ok(&r.main, &["ship", "f/x", "--force"]);
    assert!(out.contains("no review authorised f/x"), "{out}");
    assert!(!out.contains("landing of #1 recorded"), "{out}");
    assert!(r.line(1).starts_with("- [ ] #1"), "{}", r.line(1));
    assert!(r.ok(&r.main, &["review", "--ids"]).contains('1'));
    assert!(r.main.join("code.txt").exists());
    let log = r.git(&r.main, &["log", "--format=%s", "-4"]);
    assert!(
        !log.contains("land #1") && !log.contains("accept #1"),
        "{log}"
    );

    // And the push is refused for want of a record, as the notice said — not
    // for a record that names a row the server will not take.
    let (ok, err) = push_to(&r, &["main"]);
    assert!(
        !ok && err.contains("no landing record covers") && !err.contains("covers nothing"),
        "{err}"
    );
    assert_ne!(
        r.git(&server, &["rev-parse", "main"]),
        r.git(&r.main, &["rev-parse", "main"])
    );
}

/// `update-files` replaces PROTOCOL.md only when the file says it came from an
/// older 5w. A stamp equal to this version, or none, could be a hand edit or a
/// build of the same version carrying newer text — it cannot tell, so it
/// refuses rather than lose whichever it is, and writes nothing else either.
#[test]
fn update_files_refuses_a_protocol_it_cannot_date() {
    let r = Repo::new("updatefiles-guard");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let pin = cfg
        .lines()
        .find(|l| l.starts_with("requires = "))
        .unwrap()
        .to_string();
    std::fs::write(
        r.main.join(".5w.toml"),
        cfg.replace(&pin, "requires = \"0.0.1\""),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "an older pin"]);
    let proto = std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap();
    let edited = format!("{proto}- A rule this 5w does not know.\n");
    std::fs::write(r.main.join("PROTOCOL.md"), &edited).unwrap();

    // Same stamp, different text: refused, naming the flag that overrides it.
    let args = ["update-files", "--pin"];
    let err = refusal(&r.cli(&r.main, &args), &args);
    assert!(
        err.contains("PROTOCOL.md") && err.contains("--force"),
        "{err}"
    );
    // And nothing at all was written — not even the pin it was asked for.
    assert_eq!(
        std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap(),
        edited
    );
    assert!(
        std::fs::read_to_string(r.main.join(".5w.toml"))
            .unwrap()
            .contains("requires = \"0.0.1\"")
    );

    // A copy stamped by a newer 5w is refused naming that version.
    let rest = edited.split_once('\n').unwrap().1.to_string();
    let newer = format!("<!-- 5w 99.0.0 protocol -->\n{rest}");
    std::fs::write(r.main.join("PROTOCOL.md"), &newer).unwrap();
    let err = refusal(&r.cli(&r.main, &args), &args);
    assert!(err.contains("99.0.0") && err.contains("--force"), "{err}");

    // doctor names the flag that will actually work on that state.
    r.git(&r.main, &["commit", "-qam", "a newer protocol"]);
    let doc = r.ok(&r.main, &["doctor"]);
    assert!(doc.contains("update-files --force"), "{doc}");

    // --force takes it, and does the rest of the run with it.
    let out = r.ok(&r.main, &["update-files", "--pin", "--force"]);
    assert!(
        out.contains("updated PROTOCOL.md") && out.contains("requires"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(r.main.join("PROTOCOL.md")).unwrap(),
        proto
    );
    assert!(
        !std::fs::read_to_string(r.main.join(".5w.toml"))
            .unwrap()
            .contains("requires = \"0.0.1\"")
    );
}

/// A body is a field like any other: rewritten whole, in one commit that lint
/// and audit read as a re-field of an open row.
#[test]
fn set_body_rewrites_a_task_body_in_one_commit() {
    let r = Repo::new("setbody");
    r.ok(
        &r.main,
        &[
            "add",
            "count the raw call sites",
            "--body",
            "about 50, in ship and wt",
        ],
    );
    assert!(
        r.tasks().contains("\n  about 50, in ship and wt"),
        "{}",
        r.tasks()
    );

    let out = r.ok(&r.main, &["set", "1", "body", "191, across ten modules"]);
    assert!(out.contains("body"), "{out}");
    let t = r.tasks();
    assert!(
        t.contains("\n  191, across ten modules") && !t.contains("about 50"),
        "{t}"
    );
    // One commit, naming the row it changed, touching only the queue.
    let s = r.git(&r.main, &["log", "-1", "--format=%s"]);
    assert!(s.starts_with("chore(tasks): set #1 body"), "{s}");
    assert_eq!(
        r.git(&r.main, &["show", "--name-only", "--format=", "HEAD"]),
        "TASKS.md"
    );

    // `-` reads stdin, as `add --body -` does, and keeps every line.
    let (ok, out) = r.with_stdin(&["set", "1", "body", "-"], "first line\nsecond line\n");
    assert!(ok, "{out}");
    assert!(
        r.tasks().contains("\n  first line\n  second line\n"),
        "{}",
        r.tasks()
    );

    // `--clear` clears it; clearing what is already clear commits nothing.
    r.ok(&r.main, &["set", "1", "body", "--clear"]);
    assert!(!r.tasks().contains("first line"), "{}", r.tasks());
    assert!(
        r.ok(&r.main, &["set", "1", "body", "--clear"])
            .contains("nothing to commit"),
        "{}",
        r.tasks()
    );

    // A fence would hide every row below it from the parser.
    assert!(
        r.fails(&r.main, &["set", "1", "body", "```"])
            .contains("fence")
    );
    // And a closed row refuses, as it does for every other field.
    r.ok(&r.main, &["done", "1", "--self"]);
    assert!(
        r.fails(&r.main, &["set", "1", "body", "late"])
            .contains("closed")
    );
    r.lint_history();
}

/// `--append` adds lines after the body the row has now, so adding a sentence
/// needs no read of it — the read is what an agent once lost, and wrote back
/// empty. Inline or from stdin, to a row with a body or without one.
#[test]
fn set_body_append_adds_lines_without_reading_the_body() {
    let r = Repo::new("setbodyappend");
    r.ok(&r.main, &["add", "keep me", "--body", "the first line"]);
    r.ok(&r.main, &["add", "bare"]);

    let out = r.ok(&r.main, &["set", "1", "body", "--append", "a second"]);
    assert!(out.contains("body"), "{out}");
    assert!(
        r.tasks().contains("\n  the first line\n  a second\n"),
        "{}",
        r.tasks()
    );
    let s = r.git(&r.main, &["log", "-1", "--format=%s"]);
    assert!(s.starts_with("chore(tasks): set #1 body"), "{s}");

    let (ok, out) = r.with_stdin(&["set", "1", "body", "--append", "-"], "third\nfourth\n");
    assert!(ok, "{out}");
    assert!(
        r.tasks()
            .contains("\n  the first line\n  a second\n  third\n  fourth\n"),
        "{}",
        r.tasks()
    );

    r.ok(&r.main, &["set", "2", "body", "--append", "now it has one"]);
    assert!(
        r.tasks().contains("#2 bare\n  now it has one\n"),
        "{}",
        r.tasks()
    );

    // The same refusals as a rewrite: a fence, and a value to append.
    assert!(
        r.fails(&r.main, &["set", "1", "body", "--append", "```"])
            .contains("fence")
    );
    assert!(
        r.fails(&r.main, &["set", "1", "body", "--append"])
            .contains("usage")
    );
    r.lint_history();
}

/// An empty body is what a failed read upstream hands `set`, so it is refused,
/// inline or from stdin, rewrite or append, and the row keeps its text. Clearing
/// has its own spelling, which the refusal names.
#[test]
fn set_body_refuses_an_empty_text_and_names_clear() {
    let r = Repo::new("setbodyempty");
    r.ok(
        &r.main,
        &["add", "keep me", "--body", "a body worth keeping"],
    );
    let before = r.tasks();

    for v in ["", "  \t "] {
        for args in [
            vec!["set", "1", "body", v],
            vec!["set", "1", "body", "--append", v],
        ] {
            let err = r.fails(&r.main, &args);
            assert!(err.contains("--clear"), "{args:?}: {err}");
            assert_eq!(r.tasks(), before);
        }
    }
    for input in ["", "\n  \n"] {
        for args in [
            vec!["set", "1", "body", "-"],
            vec!["set", "1", "body", "--append", "-"],
        ] {
            let (ok, out) = r.with_stdin(&args, input);
            assert!(!ok && out.contains("--clear"), "{args:?} {input:?}: {out}");
            assert_eq!(r.tasks(), before);
        }
    }

    // Each form takes one value (`--clear` none): a word past it is refused,
    // not dropped, inline or in a batch.
    for args in [
        vec!["set", "1", "body", "--clear", "x"],
        vec!["set", "1", "body", "--append", "two", "words"],
        vec!["set", "1", "body", "two", "words"],
        vec!["set", "1", "area", "a", "b"],
    ] {
        let err = r.fails(&r.main, &args);
        assert!(err.contains("usage"), "{args:?}: {err}");
        assert_eq!(r.tasks(), before);
    }
    let (ok, out) = r.batch("set 1 body --append two words\n");
    assert!(!ok && out.contains("usage"), "{out}");
    assert_eq!(r.tasks(), before);

    // `--clear` clears a row that has a body.
    r.ok(&r.main, &["set", "1", "body", "--clear"]);
    assert!(!r.tasks().contains("worth keeping"), "{}", r.tasks());
    r.lint_history();
}

/// While a title is over `title_max` its tail is body text `split` owns, so a
/// body rewrite waits for it rather than the two disagreeing about where the
/// title ends.
#[test]
fn set_body_waits_for_split_while_a_title_is_over_long() {
    let r = Repo::new("setbodysplit");
    r.ok(&r.main, &["add", "short enough"]);
    let long = "y".repeat(130);
    let doc = format!("{}- [ ] #2 {long}\n", r.tasks());
    std::fs::write(r.main.join("TASKS.md"), &doc).unwrap();
    r.git(&r.main, &["commit", "-qam", "a long row, by hand"]);

    let err = r.fails(&r.main, &["set", "2", "body", "a note"]);
    assert!(err.contains("split") && err.contains("120"), "{err}");
    // Once split owns the title, the body is the caller's to set.
    r.ok(&r.main, &["split"]);
    r.ok(&r.main, &["set", "2", "body", "a note"]);
    assert!(r.tasks().contains("\n  a note\n"), "{}", r.tasks());
}

/// `batch` holds stdin, so a `set <id> body -` line in one would read EOF as an
/// empty body and commit it over the real one. Refused while the batch is still
/// being read, before anything runs.
#[test]
fn a_batch_line_cannot_take_a_body_from_stdin() {
    let r = Repo::new("batchbody");
    r.ok(
        &r.main,
        &["add", "keep me", "--body", "a body worth keeping"],
    );
    let before = r.tasks();

    for input in ["set 1 body -\n", "set 1 body --append -\n"] {
        let (ok, out) = r.batch(input);
        assert!(
            !ok && out.contains("stdin holds the batch"),
            "{input:?}: {out}"
        );
        assert_eq!(r.tasks(), before);
    }

    // Inline, the same edit is an ordinary batch line.
    let (ok, out) = r.batch("set 1 body 'a body worth having'\n");
    assert!(ok, "{out}");
    assert!(
        r.tasks().contains("\n  a body worth having\n"),
        "{}",
        r.tasks()
    );
    r.lint_history();
}

/// A default ship folds the row's close into the landing commit: code and a
/// queue edit in one commit whose message is the change's. It is 5w's own, so
/// audit does not list it as an outside queue commit (#141).
#[test]
fn audit_counts_a_default_ships_folded_landing_as_5ws_own() {
    let r = Repo::new("auditlanding");
    r.ok(&r.main, &["add", "write the thing"]);
    r.ok(&r.main, &["wt", "new", "core/thing"]);
    let wt = r.wt("core/thing");
    r.commit_in(&wt, "thing.txt", "done\n");
    r.ok(&wt, &["submit", "1"]);
    r.ok(&r.main, &["ship", "core/thing"]);
    let head = r.git(&r.main, &["show", "--name-only", "--format=", "HEAD"]);
    assert!(
        head.contains("thing.txt") && head.contains("TASKS.md"),
        "{head}"
    );
    let out = r.ok(&r.main, &["audit"]);
    assert!(out.contains("outside 0 queue commits"), "{out}");
}

#[test]
fn audit_reads_the_queue_as_committed_not_through_a_textconv_driver() {
    let r = Repo::new("audittextconv");
    r.ok(&r.main, &["add", "a task"]);
    // A driver the repository's config defines, which a committed
    // .gitattributes can select for the queue.
    let marker = r.root.join("textconv-ran");
    r.git(
        &r.main,
        &[
            "config",
            "diff.fake.textconv",
            &format!("touch '{}'; cat", marker.display()),
        ],
    );
    attributes(&r, "TASKS.md diff=fake\n");
    r.ok(&r.main, &["add", "another task"]);
    let out = r.ok(&r.main, &["audit"]);
    assert!(!marker.exists(), "{out}");
}
