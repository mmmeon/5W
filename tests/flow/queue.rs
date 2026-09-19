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

    // From inside the worktree, no branch argument, no quoting.
    r.ok(&wt, &["submit", "1"]);
    assert!(r.line(1).starts_with("- [~] #1"));
    assert!(r.line(1).contains("branch:core/thing"));
    assert!(r.ok(&r.main, &["review"]).contains("#1"));

    r.ok(&r.main, &["accept", "1"]);
    let l = r.line(1);
    assert!(
        l.starts_with("- [x] #1") && l.contains("via:review") && l.contains("reviewed:"),
        "{l}"
    );

    // Each state change is one commit touching only TASKS.md.
    for sha in r
        .git(&r.main, &["log", "--format=%H", "-4"])
        .lines()
        .take(3)
    {
        assert_eq!(
            r.git(&r.main, &["show", "--name-only", "--format=", sha]),
            "TASKS.md"
        );
    }

    // The submit and the accept moved main, but only by queue commits: ship
    // replays the branch over them unasked, and lands what was reviewed.
    let out = r.ok(&r.main, &["ship", "core/thing"]);
    assert!(out.contains("ahead only by queue commits"), "{out}");
    assert!(out.contains("rebased since; same change"), "{out}");
    assert!(r.main.join("thing.txt").exists());
    assert!(!wt.exists());
    assert_eq!(r.git(&r.main, &["branch", "--list", "core/thing"]), "");
    assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
    r.lint_history();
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

    // A prefix could come to name another object; the row holds the whole name,
    // and text output shows 12 of it.
    let out = r.ok(&wt, &["submit", "1"]);
    assert!(out.contains(&format!("a/x at {}\n", &tip[..12])), "{out}");
    assert!(
        r.line(1).ends_with(&format!(" submitted:{tip}")),
        "{}",
        r.line(1)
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

    // Rows holding 12-hex prefixes, as earlier versions wrote them, still
    // review, show, accept, audit and ship.
    r.ok(&r.main, &["wt", "new", "b/y"]);
    let wt = r.wt("b/y");
    r.commit_in(&wt, "y.txt", "y\n");
    r.ok(&wt, &["submit", "2"]);
    let tip2 = r.git(&r.main, &["rev-parse", "b/y"]);
    let t = r
        .tasks()
        .replace(&tip, &tip[..12])
        .replace(&tip2, &tip2[..12]);
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    r.git(&r.main, &["commit", "-qam", "chore(tasks): shorten"]);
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
    assert!(r.line(1).starts_with("- [~] #1"), "{}", r.line(1));
    assert!(r.line(2).starts_with("- [~] #2"), "{}", r.line(2));
    assert!(r.line(4).starts_with("- [~] #4"), "{}", r.line(4));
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
    let (ok, out) = r.batch(
        "accept 1\n\naccept '#2'\nreject 3 'the \"why\" goes' here\nadd \"from a batch, with a comma\" area:core\n",
    );
    assert!(ok, "{out}");
    // One commit on top of the trunk, naming every edit; the body keeps each message.
    assert_eq!(r.git(&r.main, &["rev-parse", "main~1"]), before);
    assert_eq!(
        r.git(&r.main, &["log", "-1", "--format=%s", "main"]),
        "chore(tasks): accept #1, accept #2, reject #3, add #4"
    );
    let body = r.git(&r.main, &["log", "-1", "--format=%b", "main"]);
    assert!(
        body.contains("chore(tasks): accept #1\n")
            && body.contains("chore(tasks): reject #3\n")
            && body.contains("chore(tasks): add #4 — from a batch, with a comma"),
        "{body}"
    );
    assert!(r.line(1).starts_with("- [x] #1") && r.line(1).contains("reviewed:"));
    assert!(r.line(2).starts_with("- [x] #2"));
    assert!(
        r.line(3).starts_with("- [ ] #3")
            && r.line(3).contains("rework:\"the \\\"why\\\" goes here\"")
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
    let (ok, out) = r.batch("submit 3 a/three\naccept 3\n");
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
            && j.contains("\"behind\":1}")
            && j.contains("\"unmet\":[],\"rework\":null,\"tip\"")
            && !j.contains("\"lane\"")
            && !j.contains("\"body\""),
        "{j}"
    );
    let full = r.ok(&r.main, &["review", "--json", "--full"]);
    assert!(
        full.contains("\"lane\":")
            && full.contains("\"body\":[]")
            && full.contains("\"behind\":1}"),
        "{full}"
    );
    assert_eq!(r.ok(&r.main, &["review", "--ids"]), "1\n");
    let plain = r.ok(&r.main, &["review"]);
    // The next step is the one that lands and closes it.
    assert!(plain.contains("\n→ 5w ship a/x\n"), "{plain}");
    assert!(!out.contains('→'), "{out}");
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
    r.ok(&r.main, &["done", "1", "--decided"]);
    assert!(r.line(1).contains("via:decided"));
    r.ok(&r.main, &["open", "1"]);
    r.lint_history();
    assert!(r.line(1).starts_with("- [ ] #1") && !r.line(1).contains("via:"));
    // Open moves it back out of Done.
    let t = r.tasks();
    assert!(t.find("#1 decide").unwrap() < t.find("## Done").unwrap());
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
        "5w: duplicate ids — fix before anything else: #1 lines 17 and 18 of TASKS.md; \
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
