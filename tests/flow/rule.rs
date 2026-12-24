//! accept --by-rule, reviewed, grant and pending. The grant is root's file at a
//! fixed path; a debug build alone reads it from FIVEW_TEST_GRANTS, so these
//! tests do nothing against a release build.

use crate::common::*;
use std::os::unix::fs::PermissionsExt;

const PASS: &str = "/bin/true";

fn testable() -> bool {
    cfg!(debug_assertions) && std::env::var_os("FIVEW_TEST_BIN").is_none()
}

fn grant_file(r: &Repo) -> PathBuf {
    r.root.join("grants")
}

/// Write the grant for `r`, with `check` and `extra` lines in its table.
fn grant(r: &Repo, check: &str, extra: &str) {
    let text = format!(
        "records = \"{0}/records\"\nsession_env = \"SESSION\"\n[repos.r]\npath = \"{1}\"\nrule = \"reviewed-and-checked\"\ncheck = \"{check}\"\n{extra}\n",
        r.root.display(),
        r.main.display()
    );
    std::fs::write(grant_file(r), text).unwrap();
    std::fs::set_permissions(grant_file(r), std::fs::Permissions::from_mode(0o644)).unwrap();
}

/// `5w args` as `session` runs it.
fn as_session(r: &Repo, session: &str, args: &[&str]) -> Output {
    let mut c = Command::new(bin5w());
    c.args(args).current_dir(&r.main);
    env(&mut c, &r.root);
    c.env("FIVEW_TEST_GRANTS", grant_file(r));
    if !session.is_empty() {
        c.env("SESSION", session);
    }
    c.output().unwrap()
}

fn ok(r: &Repo, session: &str, args: &[&str]) -> String {
    let o = as_session(r, session, args);
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success(), "5w {args:?}: {out}");
    out
}

fn no(r: &Repo, session: &str, args: &[&str], why: &str) {
    let o = as_session(r, session, args);
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(!o.status.success(), "5w {args:?} should refuse");
    assert!(err.contains(why), "{args:?}: wanted {why:?} in {err}");
}

/// Task #1 on `f/x`, one commit adding `new`, granted and submitted by `author`.
fn submitted(name: &str, check: &str, extra: &str) -> (Repo, PathBuf) {
    let r = Repo::new(name);
    r.ok(&r.main, &["add", "the change"]);
    r.ok(&r.main, &["wt", "new", "f/x"]);
    let w = r.wt("f/x");
    r.commit_in(&w, "new", "1\n");
    grant(&r, check, extra);
    ok(&r, "author", &["submit", "1", "f/x"]);
    (r, w)
}

fn tip(r: &Repo) -> String {
    r.git(&r.main, &["rev-parse", "f/x"])
}

fn trunk(r: &Repo) -> String {
    r.git(&r.main, &["rev-parse", "main"])
}

const BY_RULE: &[&str] = &["accept", "--by-rule", "1"];

#[test]
fn a_reviewed_and_checked_task_lands_and_is_undone() {
    if !testable() {
        return;
    }
    // The check sees the merge: the branch's file and the trunk's later one.
    let (r, _) = submitted(
        "rule-lands",
        "/bin/sh -c 'test -f new && test -f later'",
        "",
    );
    r.commit_in(&r.main, "later", "1\n");
    ok(&r, "reviewer", &["reviewed", "1", "--at", &tip(&r)]);
    let out = ok(&r, "anyone", BY_RULE);
    assert!(out.contains("not pushed"), "{out}");
    let row = r.line(1);
    assert!(
        row.contains("via:review") && row.contains("by:rule"),
        "{row}"
    );
    assert!(r.main.join("new").exists() && r.main.join("later").exists());
    let msg = r.git(&r.main, &["log", "-1", "--format=%B"]);
    assert!(
        msg.ends_with("Landed-by: rule reviewed-and-checked"),
        "{msg}"
    );
    r.lint_history();
    let log = std::fs::read_to_string(r.root.join("records/r/1")).unwrap();
    let whats: Vec<&str> = log.lines().filter_map(|l| l.split(' ').next()).collect();
    assert_eq!(whats, ["submit", "reviewed", "using", "landed"]);
    assert!(
        log.contains(&format!("landed {} anyone", trunk(&r))),
        "{log}"
    );
    // Nothing of the check is left: no worktree, no second checkout.
    assert_eq!(r.git(&r.main, &["worktree", "list"]).lines().count(), 1);
    // The printed undo works as printed.
    let undo = out.split("on main: ").nth(1).unwrap().trim();
    let (git, reopen) = undo.rsplit_once(" && ").unwrap();
    let mut c = Command::new("sh");
    c.args(["-ec", git]).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{undo}: {o:?}");
    r.ok(&r.main, &reopen.split(' ').skip(1).collect::<Vec<_>>());
    assert!(!r.main.join("new").exists() && r.main.join("later").exists());
    assert!(r.line(1).starts_with("- [ ]") && !r.line(1).contains("by:"));
    r.lint_history();
}

#[test]
fn without_a_grant_it_refuses_and_says_how_to_make_one() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-none", PASS, "");
    std::fs::remove_file(grant_file(&r)).unwrap();
    no(
        &r,
        "x",
        BY_RULE,
        "sudo sh -c 'mkdir -p /etc/5w && cat > /etc/5w/grants'",
    );
    // One for another repository is none for this one.
    grant(&r, PASS, "");
    let text = std::fs::read_to_string(grant_file(&r)).unwrap();
    let other = text.replace(&r.main.display().to_string(), "/nowhere");
    std::fs::write(grant_file(&r), other).unwrap();
    no(&r, "x", BY_RULE, "grants nothing for");
    // One others can write is no one's word.
    grant(&r, PASS, "");
    std::fs::set_permissions(grant_file(&r), std::fs::Permissions::from_mode(0o666)).unwrap();
    no(&r, "x", BY_RULE, "writable by no one else");
}

#[test]
fn a_review_counts_only_from_another_session_at_the_submitted_commit() {
    if !testable() {
        return;
    }
    let (r, w) = submitted("rule-review", PASS, "");
    let at = tip(&r);
    let review = ["reviewed", "1", "--at", &at];
    no(&r, "x", BY_RULE, "no review of");
    no(&r, "author", &review, "this session submitted #1");
    no(&r, "", &review, "no session to record");
    no(
        &r,
        "y",
        &["reviewed", "1", "--at", &trunk(&r)],
        "is not the submitted commit",
    );
    no(
        &r,
        "y",
        &["reviewed", "1", "--at", "f/x"],
        "is not the submitted commit",
    );
    ok(&r, "y", &review);
    ok(&r, "x", &["accept", "--by-rule", "1", "--dry-run"]);
    // A commit after the review, then submitted: not what was read.
    r.commit_in(&w, "more", "1\n");
    no(&r, "x", BY_RULE, "not at the submitted");
    ok(&r, "author", &["submit", "1", "f/x"]);
    no(&r, "x", BY_RULE, "no review of");
    // The reviewer who then submits is an author too, at the same commit or a later one.
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    ok(&r, "y", &["submit", "1", "f/x", "--agent", "z"]);
    no(&r, "x", BY_RULE, "no review of");
    r.commit_in(&w, "again", "1\n");
    ok(&r, "y", &["submit", "1", "f/x"]);
    no(
        &r,
        "y",
        &["reviewed", "1", "--at", &tip(&r)],
        "this session submitted #1",
    );
}

#[test]
fn a_rejected_commit_stays_rejected_when_submitted_again() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-reject", PASS, "");
    let at = tip(&r);
    ok(&r, "y", &["reviewed", "1", "--at", &at]);
    ok(&r, "z", &["reject", "1", "no"]);
    ok(&r, "author", &["submit", "1", "f/x"]);
    no(&r, "x", BY_RULE, "was rejected at");
    no(&r, "y", &["reviewed", "1", "--at", &at], "was rejected at");
}

#[test]
fn a_submit_without_a_session_is_recorded_by_submitting_again() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-late", PASS, "");
    std::fs::remove_file(r.root.join("records/r/1")).unwrap();
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    no(&r, "x", BY_RULE, "no session on record for the submit");
    ok(&r, "author", &["submit", "1", "f/x"]);
    ok(&r, "x", BY_RULE);
}

#[test]
fn a_failing_check_or_one_that_edits_lands_nothing() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-check", "/bin/sh -c 'echo why; exit 3'", "");
    let (at, before) = (tip(&r), trunk(&r));
    ok(&r, "y", &["reviewed", "1", "--at", &at]);
    no(&r, "x", BY_RULE, "the check exited 3");
    let log = std::fs::read_to_string(r.root.join("records/r/1.log")).unwrap();
    assert_eq!(log, "why\n");
    grant(&r, "/bin/sh -c 'echo 2 > new'", "");
    no(&r, "x", BY_RULE, "changed while it ran");
    assert_eq!((tip(&r), trunk(&r)), (at, before));
    assert_eq!(r.git(&r.main, &["worktree", "list"]).lines().count(), 2);
}

#[test]
fn only_what_was_checked_lands_when_the_trunk_moves_meanwhile() {
    if !testable() {
        return;
    }
    // The check itself moves the trunk, as another session would.
    let (r, _) = submitted("rule-moved", PASS, "");
    let at = tip(&r);
    ok(&r, "y", &["reviewed", "1", "--at", &at]);
    let script = r.root.join("move.sh");
    let main = r.main.display();
    std::fs::write(
        &script,
        format!("cd '{main}' && echo 1 > late && git add late && git -c user.name=t -c user.email=t@example.com commit -qm late\n"),
    )
    .unwrap();
    grant(&r, &format!("/bin/sh {}", script.display()), "");
    no(&r, "x", BY_RULE, "not what the check passed on");
    assert_eq!(tip(&r), at, "the branch is back where it was");
    assert!(r.line(1).starts_with("- [ ]") && !r.main.join("new").exists());
    // Queue commits alone change nothing that was checked.
    std::fs::write(
        &script,
        format!("cd '{main}' && '{}' add another\n", bin5w()).replace("&& '", "&& export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com; '"),
    )
    .unwrap();
    ok(&r, "x", BY_RULE);
    assert!(r.main.join("new").exists() && r.tasks().contains("another"));
}

#[test]
fn some_changes_and_rows_stay_the_owners() {
    if !testable() {
        return;
    }
    let (r, w) = submitted("rule-owner", PASS, "owner_paths = [\"ci/\"]");
    std::fs::create_dir(w.join("ci")).unwrap();
    r.commit_in(&w, "ci/gate", "1\n");
    ok(&r, "author", &["submit", "1", "f/x"]);
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    no(&r, "x", BY_RULE, "changes ci/gate: the owner's");
    grant(&r, PASS, "");
    ok(&r, "x", &["accept", "--by-rule", "1", "--dry-run"]);
    let toml = std::fs::read_to_string(w.join(".5w.toml")).unwrap() + "\n# x\n";
    r.commit_in(&w, ".5w.toml", &toml);
    ok(&r, "author", &["submit", "1", "f/x"]);
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    no(&r, "x", BY_RULE, "changes .5w.toml: the owner's");
    no(
        &r,
        "x",
        &["accept", "--by-rule", "1", "--force"],
        "takes no --force",
    );
}

#[test]
fn by_rule_is_only_for_a_reviewed_close() {
    let r = Repo::new("rule-lint");
    r.ok(&r.main, &["add", "one"]);
    hand_edit(&r, "- [ ] #1 one", "- [ ] #1 one by:rule");
    r.git(&r.main, &["add", "TASKS.md"]);
    let o = r.cli(&r.main, &["lint", "--staged"]);
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(
        out.contains("by:rule is only on a row closed via:review"),
        "{out}"
    );
}

#[test]
fn grant_prints_a_file_5w_reads_and_writes_nothing() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-print", PASS, "");
    let main = r.main.to_str().unwrap();
    let text = r.ok(
        &r.root,
        &[
            "grant",
            main,
            "--check",
            "/bin/echo \"a\\b\"",
            "--records",
            "/x",
        ],
    );
    std::fs::write(grant_file(&r), &text).unwrap();
    std::fs::set_permissions(grant_file(&r), std::fs::Permissions::from_mode(0o644)).unwrap();
    // Read: it gets as far as the records directory, which it cannot make.
    no(&r, "x", BY_RULE, "cannot make /x/repo");
    r.refuses(&r.root, &["grant", main]);
    r.refuses(&r.root, &["grant", main, "--check", "cargo test"]);
}

#[test]
fn pending_lists_every_allowed_repository() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-pending", PASS, "");
    let b = Repo::new("rule-pending-b");
    b.ok(&b.main, &["add", "which colour", ">owner"]);
    b.ok(&b.main, &["add", "after it", ">owner", "needs:1"]);
    allowlist(&r, &[r.main.to_str().unwrap(), b.main.to_str().unwrap()]);
    let out = ok(&r, "x", &["pending"]);
    assert!(
        out.contains("#1 accept [f/x] the change — not by rule: no review of"),
        "{out}"
    );
    assert!(
        out.contains("#1 decide which colour") && !out.contains("after it"),
        "{out}"
    );
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    let out = ok(&r, "x", &["pending"]);
    assert!(out.contains("by rule: `5w accept --by-rule 1`"), "{out}");
}
