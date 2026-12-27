//! Context economy: what the output costs a reader.

use crate::common::*;

#[test]
fn over_long_text_becomes_title_and_body() {
    let r = Repo::new("titles");
    let long = "Build the thing on the site so that every reader sees it. Then explain in detail why the thing matters, which takes a lot of words that do not belong on one line of a queue.";
    let out = r.ok(&r.main, &["add", long]);
    assert!(out.contains("went to the body"));
    let t = r.tasks();
    assert!(
        t.contains(
            "- [ ] #1 Build the thing on the site so that every reader sees it.\n  Then explain"
        ),
        "{t}"
    );
    // An old-style long row is split by `split`, fields kept.
    let t = t.replace(
        "- [ ] #1 Build",
        &format!("- [ ] #2 {long} @x !2\n- [ ] #1 Build"),
    );
    std::fs::write(r.main.join("TASKS.md"), t).unwrap();
    // The hint spells the tool as the repository does.
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap()
        + "\n[commands]\ntasks = \"tasks\"\n";
    std::fs::write(r.main.join(".5w.toml"), cfg).unwrap();
    r.git(&r.main, &["commit", "-qam", "old row"]);
    // Until split, a listed row says how much it cut and where the rest is.
    let out = r.ok(&r.main, &["ready"]);
    let cut = long.chars().count() - 120;
    assert!(
        out.contains(&format!("…(+{cut} chars: tasks show 2)")),
        "{out}"
    );
    r.ok(&r.main, &["split"]);
    let t = r.tasks();
    assert!(t.contains("- [ ] #2 Build the thing on the site so that every reader sees it. @x !2\n  Then explain"), "{t}");
    r.ok(&r.main, &["doctor"]);
}

/// Over-long text for a hand-written row: the split cuts at the first `; `.
const CUT_TAIL: &str = "then enough further words follow to push the whole line well past the title limit of one hundred and twenty characters";

/// Write `rows` into the queue's open section as a hand edit would, and commit them.
fn commit_rows(r: &Repo, rows: &str) {
    let queue = r.tasks();
    assert!(queue.contains("## Done"), "{queue}");
    let with = queue.replacen("## Done", &format!("{rows}\n## Done"), 1);
    std::fs::write(r.main.join("TASKS.md"), with).unwrap();
    r.git(&r.main, &["commit", "--no-verify", "-qam", "rows by hand"]);
}

/// `split` drops the punctuation it cuts at, so it can make a field of prose as
/// `add` could: a row that waits, or one moved to another lane without a word.
#[test]
fn split_refuses_a_title_that_would_make_a_field_of_prose() {
    for (name, word) in [("splitneeds", "needs:#99"), ("splitlane", ">owner")] {
        let r = Repo::new(name);
        // The row that could be split comes first: it must not be, alone.
        commit_rows(
            &r,
            &format!(
                "- [ ] #2 a row with nothing in the way; {CUT_TAIL}\n- [ ] #1 this one waits on {word}; {CUT_TAIL}\n"
            ),
        );
        let head = r.git(&r.main, &["rev-parse", "HEAD"]);
        let tasks = r.tasks();
        let err = r.refuses(&r.main, &["split"]);
        assert!(
            err.contains("#1 ") && err.contains(&format!("{word:?}")) && err.contains("and commit"),
            "{err}"
        );
        assert_eq!(err.trim().lines().count(), 1, "{err}");
        assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head);
        assert_eq!(r.tasks(), tasks);
        assert_eq!(r.git(&r.main, &["status", "--porcelain"]), "");
        // Reworded as the refusal says, both split.
        let reworded = tasks.replace(&format!("{word};"), &format!("`{word}`;"));
        std::fs::write(r.main.join("TASKS.md"), reworded).unwrap();
        r.git(&r.main, &["commit", "--no-verify", "-qam", "reword"]);
        r.ok(&r.main, &["split"]);
        r.ok(&r.main, &["doctor"]);
    }
}

/// A closed row is not reworded, and opening it would drop how it was closed: it is
/// named and left long, and every other row, closed ones too, is split.
#[test]
fn split_all_names_a_closed_row_it_cannot_split_and_splits_the_rest() {
    let r = Repo::new("splitclosed");
    commit_rows(
        &r,
        &format!(
            "- [x] #1 this one waited on needs:#99; {CUT_TAIL}\n- [ ] #2 an open one; {CUT_TAIL}\n- [x] #3 a closed one; {CUT_TAIL}\n"
        ),
    );
    let out = r.ok(&r.main, &["split", "--all"]);
    assert!(
        out.contains("#1 is closed and stays long") && out.contains("split 2 titles"),
        "{out}"
    );
    assert!(r.line(1).contains(CUT_TAIL), "{}", r.tasks());
    assert!(!r.line(2).contains(CUT_TAIL), "{}", r.tasks());
    assert!(!r.line(3).contains(CUT_TAIL), "{}", r.tasks());
    // With only that one left, nothing is written.
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    let out = r.ok(&r.main, &["split", "--all"]);
    assert!(
        out.contains("#1 is closed") && out.contains("no other titles over"),
        "{out}"
    );
    assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head);
}

/// A field of the row's own comes after the title, so the same word before it
/// stays prose: such a row splits, and its fields read as they did.
#[test]
fn split_passes_a_word_the_rows_own_field_follows() {
    let r = Repo::new("splitown");
    commit_rows(
        &r,
        &format!(
            "- [ ] #2 the blocker\n- [ ] #1 this one waits on needs:#99; {CUT_TAIL} @x !2 >agent needs:#2\n- [ ] #3 this one is handed to >owner; {CUT_TAIL} >agent\n"
        ),
    );
    r.ok(&r.main, &["split"]);
    let t = r.tasks();
    assert!(
        t.contains("- [ ] #1 this one waits on needs:#99 @x !2 >agent needs:#2\n  then enough"),
        "{t}"
    );
    assert!(
        t.contains("- [ ] #3 this one is handed to >owner >agent\n  then enough"),
        "{t}"
    );
    r.ok(&r.main, &["doctor"]);
    let ready = r.ok(&r.main, &["ready", "--ids"]);
    assert_eq!(ready, "2\n3\n");
}

#[test]
fn compact_json_ids_limit_and_next() {
    let r = Repo::new("compact");
    r.ok(&r.main, &["add", "hard one", "level:3", "area:core"]);
    r.ok(
        &r.main,
        &["add", "easy one", "level:1", "--body", "the details"],
    );
    r.ok(&r.main, &["add", "a decision", "lane:owner"]);
    let out = r.ok(&r.main, &["ready"]);
    assert_eq!(
        out,
        "#2 !1 easy one +\n#1 !3 @core hard one\n2 ready · 1 >owner · 0 blocked → 5w delegate 2\n"
    );
    assert_eq!(r.ok(&r.main, &["ready", "--ids", "--limit", "1"]), "2\n");
    let hint = r.ok(&r.main, &["ready", "level:3"]);
    assert!(hint.ends_with("→ 5w delegate 1\n"), "{hint}");
    let none = r.ok(&r.main, &["ready", "area:nowhere"]);
    assert!(!none.contains('→'), "{none}");
    // A list's JSON row carries what the text row shows; --full adds the rest.
    let json = r.ok(&r.main, &["ready", "--json"]);
    assert_eq!(
        json.lines().next(),
        Some(
            "{\"id\":2,\"state\":\"open\",\"level\":1,\"area\":null,\"title\":\"easy one\",\"branch\":null,\"unmet\":[],\"rework\":null}"
        ),
        "{json}"
    );
    for cmd in ["ready", "ls", "all", "blocked"] {
        let rows = r.ok(&r.main, &[cmd, "--json"]);
        assert!(!rows.contains("\"needs\""), "{cmd}: {rows}");
    }
    let full = r.ok(&r.main, &["ready", "--json", "--full"]);
    assert!(
        full.starts_with("{\"id\":2,\"state\":\"open\",\"level\":1,\"area\":null,\"lane\":")
            && full.contains("\"kind\":")
            && full.contains("\"needs\":[],\"unmet\":[],\"rework\":null}"),
        "{full}"
    );
    // A blocked row names what blocks it.
    r.ok(&r.main, &["add", "waits", "needs:#1"]);
    assert_eq!(
        r.ok(&r.main, &["blocked", "--json"]),
        "{\"id\":4,\"state\":\"open\",\"level\":null,\"area\":null,\"title\":\"waits\",\"branch\":null,\"unmet\":[1],\"rework\":null}\n"
    );
    // next and show print one task: always every field, body included.
    assert!(
        r.ok(&r.main, &["next", "--json"])
            .contains("\"body\":[\"the details\"]")
    );
    let next = r.ok(&r.main, &["next"]);
    assert!(
        next.contains("#2") && next.contains("the details") && next.contains("delegate 2"),
        "{next}"
    );
    assert!(
        r.ok(&r.main, &["show", "1", "--json"])
            .contains("\"body\":[]")
    );
}

#[test]
fn a_closed_pipe_ends_quietly() {
    let r = Repo::new("pipe");
    for i in 0..30 {
        r.ok(&r.main, &["add", &format!("task {i}")]);
    }
    let mut c = Command::new(bin5w());
    c.args(["ls"])
        .current_dir(&r.main)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    env(&mut c, &r.root);
    let mut child = c.spawn().unwrap();
    drop(child.stdout.take()); // the reader is gone, as after `| head` exits
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn briefs_point_at_sections_and_carry_the_steps() {
    let r = Repo::new("brief");
    r.ok(
        &r.main,
        &[
            "add",
            "fix the parser",
            "--body",
            "Evidence in client/FINDINGS.md #779 section 4 and PLAN.md. See faces/SCHEMA.md sect4 and faces/FINDINGS.md #483 #509 #521.",
        ],
    );
    for (f, body) in [
        ("client/FINDINGS.md", "# #779 crash\n"),
        ("PLAN.md", "x\n"),
        ("faces/SCHEMA.md", "## 4. Schema\n"),
        ("faces/FINDINGS.md", "# #483\n# #509\n# #521\n"),
    ] {
        let p = r.main.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        b.contains("refs: client/FINDINGS.md #779 \"#779 crash\" (lines 1–1), PLAN.md, faces/SCHEMA.md sect4 \"4. Schema\" (lines 1–1), faces/FINDINGS.md #483 \"#483\" (lines 1–1) #509 \"#509\" (lines 2–2) #521 \"#521\" (lines 3–3) —"),
        "{b}"
    );
    assert!(
        b.contains("5w wt new work/task-1") && b.contains("5w submit 1 work/task-1"),
        "{b}"
    );
    assert!(b.lines().count() < 15, "{b}");
}

/// A repository whose `[delegate]` cites `plan/` and each area's `findings/` as
/// directory entries, beside the file entry `README.md`.
fn with_doc_dirs(name: &str) -> Repo {
    let r = Repo::new(name);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace(
            "context = []\narea_docs = [\"README.md\", \"DESIGN.md\"]",
            "context = [\"plan/\"]\narea_docs = [\"README.md\", \"findings/\"]",
        ),
    );
    r
}

fn docs_line(b: &str) -> &str {
    b.lines().find(|l| l.starts_with("docs: ")).unwrap_or("")
}

#[test]
fn a_directory_entry_cites_the_areas_file_else_the_index() {
    let r = with_doc_dirs("doc-dirs");
    for d in ["plan", "ara/findings", "faces/findings"] {
        std::fs::create_dir_all(r.main.join(d)).unwrap();
    }
    for f in [
        "plan/ara.md",
        "plan/README.md",
        "ara/findings/ara.md",
        "ara/findings/index.md",
        "faces/findings/index.md",
    ] {
        std::fs::write(r.main.join(f), "section\n").unwrap();
    }
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    r.ok(&r.main, &["add", "one", "area:ara"]);
    r.ok(&r.main, &["add", "two", "area:faces"]);
    r.ok(&r.main, &["add", "three"]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert_eq!(
        docs_line(&b),
        "docs: plan/ara.md, ara/findings/ara.md",
        "{b}"
    );
    let b = r.ok(&r.main, &["delegate", "2"]);
    assert_eq!(
        docs_line(&b),
        "docs: plan/README.md, faces/findings/index.md",
        "{b}"
    );
    // No area: the index. No index either: nothing, never the directory.
    let b = r.ok(&r.main, &["delegate", "3"]);
    assert_eq!(docs_line(&b), "docs: plan/README.md", "{b}");
    r.git(&r.main, &["rm", "-q", "plan/README.md"]);
    r.git(&r.main, &["commit", "-qm", "no index"]);
    let b = r.ok(&r.main, &["delegate", "3"]);
    assert!(!b.contains("docs:") && !b.contains("plan/"), "{b}");
}

#[test]
fn a_file_the_body_names_in_a_directory_entry_is_cited_there() {
    let r = with_doc_dirs("doc-dir-refs");
    std::fs::create_dir_all(r.main.join("plan")).unwrap();
    std::fs::create_dir_all(r.main.join("ara/findings")).unwrap();
    std::fs::write(r.main.join("plan/auth.md"), "## 3 Auth\n").unwrap();
    std::fs::write(r.main.join("ara/findings/crash.md"), "section\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    r.ok(
        &r.main,
        &[
            "add",
            "fix it",
            "area:ara",
            "--body",
            "Needs auth.md §3, crash.md #12 and NOWHERE.md.",
        ],
    );
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        b.contains("refs: plan/auth.md §3 \"3 Auth\" (lines 1–1), ara/findings/crash.md #12 — no such section —"),
        "{b}"
    );
    assert!(!b.contains("NOWHERE.md —"), "{b}");
}

#[test]
fn a_brief_cites_no_md_that_is_absent_from_the_repository() {
    let r = Repo::new("refs-absent");
    r.ok(
        &r.main,
        &[
            "add",
            "fix it",
            "--body",
            "Compare QUESTIONS.md and README.md.",
        ],
    );
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(!b.contains("refs:"), "{b}");
    std::fs::write(r.main.join("README.md"), "x\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "readme"]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(b.contains("refs: README.md —"), "{b}");
}

#[test]
fn a_brief_cites_no_file_outside_the_checkout() {
    let r = Repo::new("refs-outside");
    std::fs::write(r.root.join("secret.md"), "# hidden heading\n").unwrap();
    std::os::unix::fs::symlink(r.root.join("secret.md"), r.main.join("leak.md")).unwrap();
    std::fs::write(r.main.join("README.md"), "# 1 here\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    let abs = r.root.join("secret.md");
    let body = format!(
        "See ../secret.md #1, {} #1, leak.md #1 and README.md #1.",
        abs.display()
    );
    r.ok(&r.main, &["add", "fix it", "--body", &body]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    let refs = b.lines().find(|l| l.starts_with("refs: ")).unwrap_or("");
    assert!(refs.starts_with("refs: README.md #1 \"1 here\""), "{b}");
    assert!(!refs.contains("secret") && !refs.contains("leak"), "{b}");
    assert!(!b.contains("hidden heading"), "{b}");
}

#[test]
fn reading_a_plain_queue_asks_git_nothing_about_links() {
    let r = Repo::new("queue-read-git-calls");
    r.ok(&r.main, &["add", "first"]);
    let (path, log) = recording_git(&r.root);
    for cmd in [&["ready"][..], &["ls"]] {
        let _ = std::fs::remove_file(&log);
        let mut c = Command::new(bin5w());
        c.args(cmd).current_dir(&r.main);
        env(&mut c, &r.root);
        let o = c.env("PATH", &path).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(!calls.contains("git ls-tree"), "{cmd:?}:\n{calls}");
        // Nor whether the checkout is behind: its marker says so.
        assert!(!calls.contains("git hash-object"), "{cmd:?}:\n{calls}");
        assert!(calls.lines().count() <= 13, "{cmd:?}:\n{calls}");
    }
}

#[test]
fn a_brief_never_tells_whether_a_path_outside_exists() {
    let r = Repo::new("refs-oracle");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace("context = []", "context = [\"docs/x.md\", \"docs/z.md\"]"),
    );
    std::fs::create_dir_all(r.main.join("docs")).unwrap();
    let probe = r.root.join("probe.md");
    std::os::unix::fs::symlink(&probe, r.main.join("docs/x.md")).unwrap();
    r.ok(&r.main, &["add", "fix it", "--body", "See docs/x.md #1."]);
    let run = || {
        [&["delegate", "1"][..], &["doctor"], &["audit"]]
            .map(|cmd| (cmd, r.cli(&r.main, cmd)))
            .map(|(cmd, o)| (cmd, o.status.code(), o.stdout, o.stderr))
    };
    let absent = run();
    std::fs::write(&probe, "# 1 SECRET heading\n").unwrap();
    let present = run();
    for (a, p) in absent.iter().zip(&present) {
        assert_eq!(a, p, "{:?}", a.0);
        let out = String::from_utf8_lossy(&p.2);
        let cites = |l: &&str| l.starts_with("docs: ") || l.starts_with("refs: ");
        assert!(
            !out.lines().filter(cites).any(|l| l.contains("docs/")),
            "{out}"
        );
        assert!(!out.contains("SECRET"), "{out}");
    }
}

#[test]
fn doctor_notes_a_context_doc_briefs_leave_out_alike_whether_missing_or_outside() {
    let r = Repo::new("context-missing");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace(
            "context = []",
            "context = [\"docs/x.md\", \"docs/z.md\", \"docs/y.md\", \"plan/\"]",
        ),
    );
    std::fs::create_dir_all(r.main.join("docs")).unwrap();
    std::fs::write(r.main.join("docs/y.md"), "# y\n").unwrap();
    let probe = r.root.join("probe.md");
    std::os::unix::fs::symlink(&probe, r.main.join("docs/x.md")).unwrap();
    let note = |d: &str, what: &str| {
        format!(
            "delegate.context lists {d}, which is no {what} in the checkout (missing, or a link out of it or into .git), so briefs leave it out"
        )
    };
    let absent = r.ok(&r.main, &["doctor"]);
    for (d, what) in [
        ("docs/x.md", "file"),
        ("docs/z.md", "file"),
        ("plan/", "directory"),
    ] {
        assert!(absent.contains(&note(d, what)), "{d}: {absent}");
    }
    assert!(!absent.contains("lists docs/y.md"), "{absent}");
    // The link's target there or not, doctor says the same.
    std::fs::write(&probe, "# 1 SECRET heading\n").unwrap();
    assert_eq!(r.ok(&r.main, &["doctor"]), absent);
}

/// A directory named without its `/` is no file: the brief leaves it out, as
/// doctor says.
#[test]
fn a_directory_context_entry_without_a_slash_is_not_cited() {
    let r = Repo::new("context-dir-no-slash");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace("context = []", "context = [\"docs\"]"),
    );
    std::fs::create_dir_all(r.main.join("docs")).unwrap();
    std::fs::write(r.main.join("docs/y.md"), "# y\n").unwrap();
    r.ok(&r.main, &["add", "first"]);
    let doctor = r.ok(&r.main, &["doctor"]);
    assert!(
        doctor.contains("delegate.context lists docs, which is no file"),
        "{doctor}"
    );
    let brief = r.ok(&r.main, &["delegate", "1"]);
    assert!(!brief.contains("docs:"), "{brief}");
}

/// A bare repository has no checkout for an entry to be missing from, and with no
/// worktree nobody to brief: no note speaks of briefs.
#[test]
fn doctor_in_a_bare_repository_notes_no_missing_context_doc() {
    let r = Repo::new("context-bare");
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace("context = []", "context = [\"README\", \"../x.md\"]"),
    );
    let out = r.ok(&r.main, &["doctor"]);
    assert!(out.contains("is skipped by every brief"), "{out}");
    let server = server_of(&r);
    let out = r.ok(&server, &["doctor"]);
    assert!(!out.contains("delegate.context"), "{out}");
}

/// #229: a linked worktree of a bare repository has no primary checkout, and the
/// docs were looked for in the bare directory: briefs cite them as the trunk
/// commits them, whether or not it has a worktree.
#[test]
fn a_brief_in_a_worktree_of_a_bare_repository_cites_the_docs_the_trunk_commits() {
    let r = Repo::new("context-hub");
    let before = r.git(&r.main, &["rev-parse", "HEAD"]).trim().to_string();
    std::fs::create_dir_all(r.main.join("docs")).unwrap();
    std::fs::write(r.main.join("docs/README.md"), "# area\n").unwrap();
    let long = format!("# 1 here\n\n{}\n", "word ".repeat(500));
    std::fs::write(r.main.join("README.md"), long).unwrap();
    std::fs::write(r.root.join("outside.md"), "# 1 SECRET\n").unwrap();
    std::os::unix::fs::symlink("README.md", r.main.join("alias.md")).unwrap();
    std::os::unix::fs::symlink("../outside.md", r.main.join("out.md")).unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    r.commit_in(
        &r.main,
        ".5w.toml",
        &cfg.replace(
            "context = []",
            "context = [\"alias.md\", \"out.md\", \"./docs/\", \"nope.md\"]\ndoc_max_kb = 1",
        ),
    );
    r.ok(
        &r.main,
        &[
            "add",
            "fix it",
            "--body",
            "See README.md #1, README.md #9 and out.md #1.",
        ],
    );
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
    // A server briefs nobody: the clones' doctor says it.
    let server = r.ok(&hub, &["doctor"]);
    for note in ["delegate.context lists", "KB and every brief", "#1 cites"] {
        assert!(!server.contains(note), "{server}");
    }

    // No worktree has the trunk.
    let work = r.root.join("work");
    r.git(
        &hub,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "s/p",
            work.to_str().unwrap(),
            "main",
        ],
    );

    let brief = r.ok(&work, &["delegate", "1"]);
    assert!(
        brief.contains("docs: alias.md, ./docs/README.md\n"),
        "{brief}"
    );
    assert!(brief.contains("README.md #1 \"1 here\""), "{brief}");
    assert!(brief.contains("#9 — no such section"), "{brief}");
    assert!(!brief.contains("SECRET"), "{brief}");

    let doctor = r.ok(&work, &["doctor"]);
    for gone in ["out.md", "nope.md"] {
        let want = format!("delegate.context lists {gone}, which is no file in main's commit");
        assert!(doctor.contains(&want), "{doctor}");
    }
    assert!(
        !doctor.contains("delegate.context lists alias.md"),
        "{doctor}"
    );
    assert!(
        !doctor.contains("delegate.context lists ./docs"),
        "{doctor}"
    );
    assert!(doctor.contains("alias.md is 2 KB"), "{doctor}");
    assert!(
        doctor.contains("#1 cites README.md #9, which no heading has"),
        "{doctor}"
    );

    // The trunk's worktree reads the commit too, not its working copy; and the
    // write that cites a missing section warns.
    let trunk = r.root.join("trunk");
    r.git(
        &hub,
        &["worktree", "add", "-q", trunk.to_str().unwrap(), "main"],
    );
    std::fs::write(trunk.join("nope.md"), "# uncommitted\n").unwrap();
    let again = r.ok(&trunk, &["delegate", "1"]);
    assert!(
        again.contains("docs: alias.md, ./docs/README.md\n"),
        "{again}"
    );
    let added = r.cli(&trunk, &["add", "two", "--body", "See README.md #7."]);
    let err = String::from_utf8_lossy(&added.stderr);
    assert!(err.contains("README.md #7 — no such section"), "{err}");

    // A branch cut before the docs is told to rebase.
    let branch = brief
        .split_once("wt new ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .unwrap();
    let old = r.root.join("old");
    r.git(
        &hub,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            branch,
            old.to_str().unwrap(),
            &before,
        ],
    );
    let brief = r.ok(&work, &["delegate", "1"]);
    let want = format!("rebase: {branch} lacks alias.md, ./docs/README.md, README.md");
    assert!(brief.contains(&want), "{brief}");
}

#[test]
fn a_brief_asks_who_did_the_work_and_carries_what_the_delegator_knows() {
    let r = Repo::new("brief-record");
    r.ok(&r.main, &["add", "one"]);
    let record = |args: &[&str]| {
        let b = r.ok(&r.main, args);
        let lines: Vec<&str> = b.lines().filter(|l| l.starts_with("record: ")).collect();
        assert_eq!(lines.len(), 1, "{b}");
        (lines[0].to_string(), b)
    };
    let asks = "--model <your exact model id, if you know it>";
    let (plain, b) = record(&["delegate", "1"]);
    assert!(plain.contains("--agent <") && plain.ends_with(asks), "{b}");
    assert!(
        b.find("record: ") < b.find("steps:"),
        "before the footer: {b}"
    );
    let known = [
        "delegate",
        "1",
        "--agent",
        "p:fixer",
        "--param",
        "effort=low",
        "--param",
        "ctx=x[1m]",
    ];
    let want = format!(
        "record: add to submit: --agent p:fixer --param effort=low --param 'ctx=x[1m]' {asks}"
    );
    assert_eq!(record(&known).0, want);
    // Nothing is stored: the next brief does not know.
    assert_eq!(record(&["delegate", "1"]).0, plain);
    assert_eq!(r.git(&r.main, &["for-each-ref", "refs/5w"]), "");

    for bad in [
        &["--agent", "a b"][..],
        &["--agent"],
        &["--param", "effort"],
        &["--param", "k=1", "--param", "k=2"],
        &["--model", "m"],
    ] {
        let mut args = vec!["delegate", "1"];
        args.extend(bad);
        r.refuses(&r.main, &args);
    }

    let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    std::fs::write(
        r.main.join(".5w.toml"),
        format!("{cfg}\n[delegate]\nfooter = \"mine: {{id}}\\n\"\n"),
    )
    .unwrap();
    r.git(&r.main, &["commit", "-qam", "footer"]);
    let (line, b) = record(&known);
    assert_eq!(line, want);
    assert!(b.ends_with(&format!("{want}\nmine: 1\n")), "{b}");
}

#[test]
fn a_doc_link_inside_the_checkout_is_still_cited() {
    let r = Repo::new("refs-inside-link");
    std::fs::write(r.main.join("README.md"), "# 1 here\n").unwrap();
    std::os::unix::fs::symlink("README.md", r.main.join("alias.md")).unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    r.ok(&r.main, &["add", "fix it", "--body", "See alias.md #1."]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(b.contains("refs: alias.md #1 \"1 here\""), "{b}");
}

#[test]
fn a_cited_doc_swapped_for_a_link_outside_is_never_read() {
    let r = Repo::new("refs-swap");
    std::fs::create_dir_all(r.main.join("docs")).unwrap();
    std::fs::write(r.main.join("docs/y.md"), "# 4 inside\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    r.ok(&r.main, &["add", "fix it", "--body", "See docs/y.md #4."]);
    let outside = r.root.join("outside.md");
    std::fs::write(&outside, "# 4 SECRET heading\n").unwrap();
    // Swap a regular file and a link outside over docs/y.md, as fast as it goes.
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let swapper = {
        let (stop, docs) = (stop.clone(), r.main.join("docs"));
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let _ = std::fs::write(docs.join("y.reg"), "# 4 inside\n");
                let _ = std::fs::rename(docs.join("y.reg"), docs.join("y.md"));
                let _ = std::os::unix::fs::symlink(&outside, docs.join("y.lnk"));
                let _ = std::fs::rename(docs.join("y.lnk"), docs.join("y.md"));
            }
        })
    };
    let mut leaked = None;
    for _ in 0..60 {
        let o = r.cli(&r.main, &["delegate", "1"]);
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        if out.contains("SECRET") {
            leaked = Some(out);
            break;
        }
    }
    stop.store(true, Ordering::Relaxed);
    swapper.join().unwrap();
    assert_eq!(leaked, None);
}

#[test]
fn a_cited_doc_over_its_size_cap_is_not_read() {
    let r = Repo::new("refs-too-big");
    std::fs::write(r.main.join("BIG.md"), "# 1 big\n").unwrap();
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    // Sparse past 32 MB: the heading is there, but 5w reads none of it.
    let f = std::fs::OpenOptions::new()
        .append(true)
        .open(r.main.join("BIG.md"))
        .unwrap();
    f.set_len((32 << 20) + 1).unwrap();
    r.ok(&r.main, &["add", "fix it", "--body", "See BIG.md #1."]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(b.contains("refs: BIG.md #1 — no such section"), "{b}");
}

#[test]
fn a_brief_for_a_branch_cut_before_a_split_says_to_rebase() {
    let r = with_doc_dirs("doc-dir-rebase");
    r.ok(&r.main, &["add", "one", "area:ara"]);
    r.ok(&r.main, &["wt", "new", "ara/task-1"]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(!b.contains("rebase"), "{b}");
    // The split lands on the trunk after the branch was cut.
    std::fs::create_dir_all(r.main.join("plan")).unwrap();
    r.commit_in(&r.main, "plan/ara.md", "section\n");
    let b = r.ok(&r.main, &["delegate", "1"]);
    let lines: Vec<&str> = b.lines().filter(|l| l.contains("rebase")).collect();
    assert_eq!(
        lines,
        ["rebase: ara/task-1 lacks plan/ara.md — git rebase main in its worktree first"],
        "{b}"
    );
    // Hardened, the command a sandboxed worker can run.
    allowlist(&r, &[r.main.to_str().unwrap()]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    let lines: Vec<&str> = b.lines().filter(|l| l.starts_with("rebase: ")).collect();
    assert_eq!(
        lines,
        ["rebase: ara/task-1 lacks plan/ara.md — 5w wt rebase ara/task-1 first"],
        "{b}"
    );
    r.ok(&r.main, &["wt", "rebase", "ara/task-1"]);
    assert!(
        !r.ok(&r.main, &["delegate", "1"])
            .lines()
            .any(|l| l.starts_with("rebase: "))
    );
    // Stacked, that command replays on the parent, which lacks the doc too.
    r.ok(&r.main, &["add", "two", "area:bee"]);
    r.ok(
        &r.main,
        &["wt", "new", "bee/task-2", "--from", "ara/task-1"],
    );
    r.commit_in(&r.main, "plan/bee.md", "section\n");
    for hardened in [true, false] {
        if !hardened {
            std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
        }
        let b = r.ok(&r.main, &["delegate", "2"]);
        let lines: Vec<&str> = b.lines().filter(|l| l.starts_with("rebase: ")).collect();
        assert_eq!(
            lines,
            [
                "rebase: bee/task-2 lacks plan/bee.md — it is stacked on ara/task-1: read them with git show main:<path>"
            ],
            "{b}"
        );
    }
}

/// A section counts only when marked (#151): a parenthesised size or a bare
/// number after a file name is not one; `§`, `#` (attached or apart) are.
#[test]
fn a_bare_or_parenthesised_number_after_a_file_is_not_a_section() {
    let r = Repo::new("refs-marked");
    for f in ["A.md", "B.md", "C.md", "D.md", "E.md"] {
        std::fs::write(r.main.join(f), "x\n").unwrap();
    }
    r.git(&r.main, &["add", "-A"]);
    r.git(&r.main, &["commit", "-qm", "docs"]);
    r.ok(
        &r.main,
        &[
            "add",
            "fix it",
            "--body",
            "A.md (895 KB) and B.md 22 and C.md §22.1 and D.md#4 and E.md #1183, then A.md §2.",
        ],
    );
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        b.contains("refs: A.md, B.md, C.md §22.1 — no such section, D.md #4 — no such section, E.md #1183 — no such section, A.md §2 — no such section —"),
        "{b}"
    );
}

fn refs_line(b: &str) -> &str {
    b.lines().find(|l| l.starts_with("refs: ")).unwrap_or("")
}

/// A brief gives each cited section its heading and lines (#152): a section runs
/// to the line before the next heading of its level or higher, or the file's end.
#[test]
fn a_cited_section_runs_to_the_next_heading_at_its_level() {
    let r = Repo::new("sections-range");
    r.commit_in(
        &r.main,
        "PLAN.md",
        "# Plan\nintro\n## 17. Faces\ntext\n### 17.1 Eyes\neyes\n### 17.2 Ears\nears\n### 17.3 Nose\nnose\n## 18. Gears ##\ngears\n",
    );
    r.ok(
        &r.main,
        &["add", "fix it", "--body", "See PLAN.md §17 §17.2 §18."],
    );
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert_eq!(
        refs_line(&b),
        "refs: PLAN.md §17 \"17. Faces\" (lines 3–10) §17.2 \"17.2 Ears\" (lines 7–8) §18 \"18. Gears\" (lines 11–12) — read these sections, not whole files",
        "{b}"
    );
}

#[test]
fn a_heading_inside_a_code_fence_is_not_a_section() {
    let r = Repo::new("sections-fence");
    r.commit_in(
        &r.main,
        "PLAN.md",
        "## 17. Faces\n```md\n## 18. Example\n```\nmore\n~~~\n# 19 Tilde\n~~~\n## 18. Gears\n",
    );
    r.ok(
        &r.main,
        &["add", "fix it", "--body", "See PLAN.md §17 §18 §19."],
    );
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert_eq!(
        refs_line(&b),
        "refs: PLAN.md §17 \"17. Faces\" (lines 1–8) §18 \"18. Gears\" (lines 9–9) §19 — no such section — read these sections, not whole files",
        "{b}"
    );
}

/// A section no heading has is said to be missing, never guessed at; the
/// task's worktree copy, where the work happens, is the one read.
#[test]
fn a_section_no_heading_has_says_so_and_the_worktree_copy_is_read() {
    let r = Repo::new("sections-missing");
    r.commit_in(&r.main, "PLAN.md", "## 17. Faces\n## 895 Near\n");
    r.ok(
        &r.main,
        &["add", "fix it", "--body", "See PLAN.md §89 and PLAN.md."],
    );
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        refs_line(&b).starts_with("refs: PLAN.md §89 — no such section, PLAN.md —"),
        "{b}"
    );
    r.ok(&r.main, &["wt", "new", "work/task-1"]);
    let wt = r.wt("work/task-1");
    std::fs::write(wt.join("PLAN.md"), "## 17. Faces\n## 89 Here\nx\n").unwrap();
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        refs_line(&b).starts_with("refs: PLAN.md §89 \"89 Here\" (lines 2–3), PLAN.md —"),
        "{b}"
    );
}

/// A cited id several headings share says so beside the first one's range.
#[test]
fn a_brief_says_how_many_headings_share_a_cited_id() {
    let r = Repo::new("sections-shared");
    r.commit_in(
        &r.main,
        "FINDINGS.md",
        "## Login\n### 1. One\n### 2. Two\nx\n## Crash\n### 1. One\n### 2. Two\n",
    );
    r.ok(&r.main, &["add", "fix it", "--body", "FINDINGS.md §2 §1."]);
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert_eq!(
        refs_line(&b),
        "refs: FINDINGS.md §2 \"2. Two\" (lines 3–4; 2 headings share §2) §1 \"1. One\" (lines 2–2; 2 headings share §1) — read these sections, not whole files",
        "{b}"
    );
}

/// The split drops punctuation, so it can leave prose (`needs:#99;`) as a field
/// `add` never checked, which `doctor` and `lint` then reject. `add` refuses it.
#[test]
fn add_refuses_a_title_split_that_would_make_a_field_of_prose() {
    let r = Repo::new("splitfield");
    let tail = "and then enough further words follow to push the whole line well past the title limit of one hundred and twenty characters";
    let head = r.git(&r.main, &["rev-parse", "HEAD"]);
    let tasks = r.tasks();
    for (word, brk) in [
        ("needs:#99", "; "),
        ("from:#99", ", "),
        (">owner", "; "),
        ("@area", ": "),
        ("!1", ", "),
    ] {
        let text = format!("this one waits on {word}{brk}then {tail}");
        let err = r.refuses(&r.main, &["add", &text]);
        assert!(
            err.contains(&format!("{word:?}")) && err.contains("reword"),
            "{err}"
        );
        assert_eq!(err.trim().lines().count(), 1, "{err}");
        assert_eq!(r.git(&r.main, &["rev-parse", "HEAD"]), head);
        assert_eq!(r.tasks(), tasks);
    }
    // Reworded, it goes in.
    let text = format!("this one waits on `needs:#99`; then {tail}");
    r.ok(&r.main, &["add", &text]);
    for cmd in ["doctor", "lint", "ci"] {
        r.ok(&r.main, &[cmd]);
    }
}
