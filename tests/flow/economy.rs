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
    let b = r.ok(&r.main, &["delegate", "1"]);
    assert!(
        b.contains("refs: client/FINDINGS.md #779, PLAN.md, faces/SCHEMA.md sect4, faces/FINDINGS.md #483 #509 #521"),
        "{b}"
    );
    assert!(
        b.contains("5w wt new work/task-1") && b.contains("5w submit 1 work/task-1"),
        "{b}"
    );
    assert!(b.lines().count() < 15, "{b}");
}
