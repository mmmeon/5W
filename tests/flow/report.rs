//! report: feedback about 5W itself.

use crate::common::*;

#[test]
fn a_crash_records_last_failure_and_says_how_to_report_it() {
    let r = Repo::new("crash");
    let mut c = Command::new(bin5w());
    c.args(["ready"]).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("FIVEW_TEST_PANIC", "1");
    let o = c.output().unwrap();
    assert!(!o.status.success());
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(
        err.contains("5w crashed — this is a bug") && err.contains("5w report"),
        "{err}"
    );

    let last =
        std::fs::read_to_string(r.main.join(".git/5w/last-failure.md")).expect("last-failure.md");
    assert!(last.contains("5w ready"), "{last}");
    assert!(
        last.contains("panic: ") && last.contains("FIVEW_TEST_PANIC"),
        "{last}"
    );

    // The crash is attached to a report exactly like any other last failure.
    let out = r.ok(&r.main, &["report", "ready crashed on me"]);
    assert!(out.contains("saved report 1"), "{out}");
    let shown = r.ok(&r.main, &["report", "show", "1"]);
    assert!(
        shown.contains("panic: ") && shown.contains("FIVEW_TEST_PANIC"),
        "{shown}"
    );
}

#[test]
fn reports_and_the_failure_record_never_follow_a_symlink() {
    let r = Repo::new("report-links");
    let outside = r.root.join("outside");
    std::fs::create_dir_all(outside.join("reports")).unwrap();
    std::fs::write(outside.join("reports/1.md"), "# keep me\n").unwrap();
    std::fs::write(outside.join("last-failure.md"), "keep\n").unwrap();
    let five = r.main.join(".git/5w");
    std::fs::create_dir_all(&five).unwrap();

    // The reports directory a link: listed, shown and removed through nothing.
    std::os::unix::fs::symlink(outside.join("reports"), five.join("reports")).unwrap();
    for cmd in [
        &["report", "rm", "1"][..],
        &["report", "list"],
        &["report", "x"],
    ] {
        let err = r.refuses(&r.main, cmd);
        assert!(err.contains("reports is a symlink"), "{cmd:?}: {err}");
    }
    assert!(outside.join("reports/1.md").exists());

    // .git/5w itself a link: a failure is not recorded through it.
    std::fs::remove_file(five.join("reports")).unwrap();
    std::fs::remove_dir(&five).unwrap();
    std::os::unix::fs::symlink(&outside, &five).unwrap();
    r.fails(&r.main, &["show", "99"]);
    assert_eq!(
        std::fs::read_to_string(outside.join("last-failure.md")).unwrap(),
        "keep\n"
    );
    let err = r.refuses(&r.main, &["report", "rm", "1"]);
    assert!(err.contains("5w is a symlink"), "{err}");
    assert!(outside.join("reports/1.md").exists());

    // A real directory, the failure record a link: left alone, never followed;
    // a report that is a link is not listed, so never shown or sent.
    std::fs::remove_file(&five).unwrap();
    std::fs::create_dir_all(five.join("reports")).unwrap();
    std::os::unix::fs::symlink(
        outside.join("last-failure.md"),
        five.join("last-failure.md"),
    )
    .unwrap();
    std::os::unix::fs::symlink(outside.join("reports/1.md"), five.join("reports/1.md")).unwrap();
    r.fails(&r.main, &["show", "99"]);
    assert_eq!(
        std::fs::read_to_string(outside.join("last-failure.md")).unwrap(),
        "keep\n"
    );
    assert!(r.ok(&r.main, &["report", "list"]).contains("(no reports)"));

    // Nor read through one: a report does not attach what the link points at,
    // so show and send never print it, and audit leaves it out too.
    let secret = "When: 2026-01-01T00:00:00Z\n\nCommand:\n\n```\n5w x\n```\n\nMessage:\n\n```\nTOPSECRET\n```\n";
    std::fs::write(outside.join("last-failure.md"), secret).unwrap();
    std::fs::remove_file(five.join("reports/1.md")).unwrap();
    r.ok(&r.main, &["report", "x"]);
    for cmd in [
        &["report", "show", "1"][..],
        &["report", "send", "1", "--print"],
        &["audit"],
    ] {
        let out = r.ok(&r.main, cmd);
        assert!(!out.contains("TOPSECRET"), "{cmd:?}: {out}");
    }
    // And still not written through.
    assert_eq!(
        std::fs::read_to_string(outside.join("last-failure.md")).unwrap(),
        secret
    );
}

/// An argument with a line break or a code fence stays on the command's line of
/// the record, so what reads it back gets the whole command and the message.
#[test]
fn a_recorded_command_is_one_line_whatever_its_arguments_hold() {
    let r = Repo::new("report-fence");
    r.refuses(&r.main, &["show", "x\n```\n\nMessage:\n\n```\nfake\x1b[2K"]);
    let file = r.main.join(".git/5w/last-failure.md");
    let last = std::fs::read_to_string(&file).unwrap();
    let command = r"5w show $'x\n```\n\nMessage:\n\n```\nfake\x1b[2K'";
    assert!(
        last.contains(&format!("\nCommand:\n\n```\n{command}\n```\n\nMessage:\n")),
        "{last}"
    );
    assert_eq!(last.lines().filter(|l| l.starts_with("```")).count(), 4);
    let out = r.harmless(&r.main, &["audit"]);
    let row = |out: &str| {
        let l = out.lines().find(|l| l.starts_with("failures ")).unwrap();
        l.to_string()
    };
    assert!(
        row(&out).contains(&format!("`{command}` \u{2014} not a task id: ")),
        "{out}"
    );
    // A record of two lines, from before or written by hand, is one row too.
    let old = "When: 2026-01-01T00:00:00Z\n\nCommand:\n\n```\n5w x\nreview 9\n```\n\nMessage:\n\n```\nno\n```\n";
    std::fs::write(&file, old).unwrap();
    let out = r.harmless(&r.main, &["audit"]);
    assert!(row(&out).contains(r"`5w x\nreview 9` — no"), "{out}");
}

#[test]
fn a_fifo_for_the_failure_record_is_never_waited_on() {
    let r = Repo::new("report-fifo");
    let five = r.main.join(".git/5w");
    std::fs::create_dir_all(&five).unwrap();
    mkfifo(&five.join("last-failure.md"));
    // A failing command records nothing, and still refuses in one line.
    refusal(&r.cli_within(10, &r.main, &["show", "99"]), &["show", "99"]);
    for cmd in [&["audit"][..], &["report", "x"]] {
        let o = r.cli_within(10, &r.main, cmd);
        assert!(o.status.success(), "{cmd:?}: {o:?}");
    }
    let shown = r.ok(&r.main, &["report", "show", "1"]);
    assert!(!shown.contains("Last failure 5w recorded"), "{shown}");
}

#[test]
fn report_send_gh_off_a_terminal_never_runs_gh() {
    use std::os::unix::fs::PermissionsExt;
    let r = Repo::new("report-gh");
    r.ok(&r.main, &["report", "x"]);
    // A gh that records being run, first on PATH.
    let bin = r.root.join("fake-gh");
    std::fs::create_dir_all(&bin).unwrap();
    let ran = r.root.join("gh-ran");
    let gh = bin.join("gh");
    std::fs::write(
        &gh,
        format!("#!/bin/sh\ntouch '{}'\necho https://x/1\n", ran.display()),
    )
    .unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), path_with_5w());
    let args = ["report", "send", "1", "--gh"];
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(&r.main);
    env(&mut c, &r.root);
    let err = refusal(&c.env("PATH", &path).output().unwrap(), &args);
    assert!(
        err.contains("needs a terminal") && err.contains("`5w report send 1 --print`"),
        "{err}"
    );
    assert!(!ran.exists(), "{err}");
    // A person at a terminal still sends with it.
    let (ok, out) = at_a_terminal(&r, &r.main, &args, Some(&path));
    assert!(
        ok && ran.exists() && out.contains("created https://x/1"),
        "{out}"
    );
}
