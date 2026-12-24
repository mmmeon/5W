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
    allowlist(r, &[r.main.to_str().unwrap()]);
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
    // The queue moved on since, next to the row.
    r.ok(&r.main, &["add", "later work"]);
    r.ok(&r.main, &["add", "more of it"]);
    let mut c = Command::new("sh");
    c.args(["-ec", git]).current_dir(&r.main);
    env(&mut c, &r.root);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{undo}: {o:?}");
    r.ok(&r.main, &reopen.split(' ').skip(1).collect::<Vec<_>>());
    assert!(!r.main.join("new").exists() && r.main.join("later").exists());
    assert!(r.line(1).starts_with("- [ ]") && !r.line(1).contains("by:"));
    r.lint_history();
    // Undone stays undone: the review was good for one landing.
    let old = log.split(' ').nth(1).unwrap();
    r.git(&r.main, &["branch", "f/x", old]);
    ok(&r, "author", &["submit", "1", "f/x"]);
    no(&r, "x", BY_RULE, "already landed by rule");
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

/// The trunk holding #1's review events (#231) neither clears the rejected
/// commit nor keeps the rework from being submitted, reviewed and landed.
#[test]
fn a_review_ref_merged_into_the_trunk_changes_no_evidence() {
    if !testable() {
        return;
    }
    for require_task in [false, true] {
        let (r, w) = submitted("rule-merged", PASS, "");
        if require_task {
            let cfg = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
            let on = cfg.replace("require_task = false", "require_task = true");
            assert_ne!(on, cfg);
            std::fs::write(r.main.join(".5w.toml"), on).unwrap();
            r.git(&r.main, &["commit", "-qam", "chore: require a task"]);
        }
        let at = tip(&r);
        ok(&r, "y", &["reviewed", "1", "--at", &at]);
        ok(&r, "z", &["reject", "1", "no"]);
        r.git(
            &r.main,
            &["merge", "-q", "-s", "ours", "--no-edit", "refs/5w/review/1"],
        );
        no(&r, "x", BY_RULE, "#1 is not submitted");
        ok(&r, "author", &["submit", "1", "f/x"]);
        no(&r, "x", BY_RULE, "was rejected at");
        r.commit_in(&w, "fix", "1\n");
        ok(&r, "author", &["submit", "1", "f/x"]);
        no(&r, "x", BY_RULE, "no review of");
        ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
        ok(&r, "x", BY_RULE);
        assert!(r.main.join("fix").exists());
    }
}

#[test]
fn a_fix_on_top_of_a_rejected_commit_lands() {
    if !testable() {
        return;
    }
    let (r, w) = submitted("rule-rework", PASS, "");
    ok(&r, "y", &["reject", "1", "no"]);
    r.commit_in(&w, "fix", "1\n");
    ok(&r, "author", &["submit", "1", "f/x"]);
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    ok(&r, "x", BY_RULE);
    assert!(r.main.join("fix").exists());
}

#[test]
fn a_grant_file_that_does_not_concern_this_repository_stops_no_reject() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-foreign", PASS, "");
    let text = std::fs::read_to_string(grant_file(&r)).unwrap();
    // Someone else's repository, in a file 5w would not trust.
    let other = text.replace(&r.main.display().to_string(), "/nowhere");
    std::fs::write(grant_file(&r), other).unwrap();
    std::fs::set_permissions(grant_file(&r), std::fs::Permissions::from_mode(0o666)).unwrap();
    let out = ok(&r, "y", &["reject", "1", "no"]);
    assert!(!out.contains("note:"), "{out}");
    // Naming this one, the same file does.
    ok(&r, "author", &["submit", "1", "f/x"]);
    std::fs::write(grant_file(&r), text).unwrap();
    no(&r, "y", &["reject", "1", "no"], "is not sent back");
    // Unreadable as a grant: said, and no more.
    std::fs::write(grant_file(&r), "nonsense").unwrap();
    let out = ok(&r, "y", &["reject", "1", "no"]);
    assert!(out.contains("not recorded for accept --by-rule"), "{out}");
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
    // Under a file, where no directory can be made.
    let nowhere = format!("{main}/README/x");
    let text = r.ok(
        &r.root,
        &[
            "grant",
            main,
            "--check",
            "/bin/echo \"a\\b\"",
            "--records",
            &nowhere,
        ],
    );
    std::fs::write(grant_file(&r), &text).unwrap();
    std::fs::set_permissions(grant_file(&r), std::fs::Permissions::from_mode(0o644)).unwrap();
    // Read: it gets as far as the records directory, which it cannot make.
    no(&r, "x", BY_RULE, &format!("cannot make {nowhere}/repo"));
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

#[test]
fn a_grant_needs_the_allowlist() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-soft", PASS, "");
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    std::fs::remove_file(r.root.join("config/5w/repos")).unwrap();
    no(&r, "x", BY_RULE, "only with the repository allowlist");
}

/// #235: a path the owner granted, a directory in a checkout, swapped by a session there
/// for a symlink to this repository.
#[test]
fn a_grant_whose_path_a_session_can_swap_lands_nothing() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-path", PASS, "");
    let other = r.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    r.git(&other, &["init", "-q", "-b", "main"]);
    let main = r.main.to_str().unwrap();
    let list = || allowlist(&r, &[main, other.to_str().unwrap()]);
    let granted_at = |p: &Path| {
        let text = std::fs::read_to_string(grant_file(&r)).unwrap();
        let line = format!("path = \"{main}\"");
        assert!(text.contains(&line));
        let text = text.replace(&line, &format!("path = \"{}\"", p.display()));
        std::fs::write(grant_file(&r), text).unwrap();
    };
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    let before = trunk(&r);
    std::os::unix::fs::symlink(&r.main, other.join("app")).unwrap();
    list();
    granted_at(&other.join("app"));
    no(
        &r,
        "x",
        BY_RULE,
        "the grant repos.r counts for nothing here: ",
    );
    // From this one's own checkout as well.
    std::os::unix::fs::symlink(&r.main, r.main.join("self")).unwrap();
    grant(&r, PASS, "");
    list();
    granted_at(&r.main.join("self"));
    no(&r, "x", BY_RULE, "where a session can swap it");
    std::fs::remove_file(r.main.join("self")).unwrap();
    // A recorded worktree, which whoever writes beside it can replace.
    let away = r.root.join("away");
    std::fs::create_dir(&away).unwrap();
    let foo = away.join("foo");
    r.git(
        &r.main,
        &["worktree", "add", "-q", "--detach", foo.to_str().unwrap()],
    );
    std::fs::remove_dir_all(&foo).unwrap();
    std::os::unix::fs::symlink(&r.main, &foo).unwrap();
    grant(&r, PASS, "");
    list();
    granted_at(&foo);
    no(&r, "x", BY_RULE, "counts for nothing here");
    std::fs::remove_file(&foo).unwrap();
    r.git(&r.main, &["worktree", "prune"]);
    // What cannot be read is not taken for sound: a worktree that is a link to itself.
    let lost = away.join("lost");
    r.git(
        &r.main,
        &["worktree", "add", "-q", "--detach", lost.to_str().unwrap()],
    );
    std::fs::remove_dir_all(&lost).unwrap();
    std::os::unix::fs::symlink(&lost, &lost).unwrap();
    grant(&r, PASS, "");
    list();
    no(&r, "x", BY_RULE, "the owner makes that readable");
    std::fs::remove_file(&lost).unwrap();
    r.git(&r.main, &["worktree", "prune"]);
    assert_eq!(trunk(&r), before);
    // A link of the owner's, where no session writes, is the owner's word.
    std::os::unix::fs::symlink(&r.main, r.root.join("owners")).unwrap();
    grant(&r, PASS, "");
    list();
    granted_at(&r.root.join("owners"));
    ok(&r, "x", BY_RULE);
    assert_ne!(trunk(&r), before);
}

/// #235: with two grants leading here, one by a link a session can take away, a rejection
/// is on record where the landing looks once it is gone.
#[test]
fn a_rejection_is_recorded_under_every_grant_that_leads_here() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-two", PASS, "");
    let at = tip(&r);
    let sub = r.main.join("sub");
    let text = std::fs::read_to_string(grant_file(&r)).unwrap();
    let table = text.find("[repos.r]").unwrap();
    let (head, own) = text.split_at(table);
    let other = own
        .replace("[repos.r]", "[repos.sub]")
        .replace(r.main.to_str().unwrap(), sub.to_str().unwrap());
    std::fs::write(grant_file(&r), format!("{head}{other}{own}")).unwrap();
    ok(&r, "y", &["reviewed", "1", "--at", &at]);
    std::os::unix::fs::symlink(&r.main, &sub).unwrap();
    // Neither can be told sound meanwhile: a worktree is a link to itself.
    let lost = r.root.join("lost");
    r.git(
        &r.main,
        &["worktree", "add", "-q", "--detach", lost.to_str().unwrap()],
    );
    std::fs::remove_dir_all(&lost).unwrap();
    std::os::unix::fs::symlink(&lost, &lost).unwrap();
    // Said of the grant that names this repository, not of the link's.
    no(
        &r,
        "x",
        BY_RULE,
        "the grant repos.r counts for nothing here: 5w cannot tell",
    );
    ok(&r, "z", &["reject", "1", "no"]);
    std::fs::remove_file(&lost).unwrap();
    r.git(&r.main, &["worktree", "prune"]);
    std::fs::remove_file(&sub).unwrap();
    ok(&r, "author", &["submit", "1", "f/x"]);
    no(&r, "x", BY_RULE, "was rejected at");
}

#[test]
fn a_reject_that_cannot_be_recorded_is_refused() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-lost", PASS, "");
    let f = r.root.join("records/r/1");
    std::fs::remove_file(&f).unwrap();
    std::fs::create_dir(&f).unwrap();
    no(&r, "z", &["reject", "1", "no"], "#1 is not sent back");
    assert!(r.ok(&r.main, &["review", "--ids"]).contains('1'));
}

#[test]
fn another_tasks_commits_do_not_land_through_a_stacked_branch() {
    if !testable() {
        return;
    }
    let (r, w) = submitted("rule-stack", PASS, "");
    r.ok(&r.main, &["add", "the child"]);
    r.git(&w, &["branch", "f/y", "f/x"]);
    r.ok(&r.main, &["wt", "add", "f/y"]);
    let y = r.wt("f/y");
    r.commit_in(&y, "child", "1\n");
    let submit = || {
        ok(&r, "author", &["submit", "2", "f/y"]);
        let at = r.git(&y, &["rev-parse", "HEAD"]);
        ok(&r, "y", &["reviewed", "2", "--at", &at]);
    };
    submit();
    let child = &["accept", "--by-rule", "2"];
    no(&r, "x", child, "of #1; land #1 first");
    // Whatever becomes of #1 later: more commits, a rejection of those.
    r.commit_in(&w, "more", "1\n");
    ok(&r, "author", &["submit", "1", "f/x"]);
    ok(&r, "y", &["reject", "1", "no"]);
    no(&r, "x", child, "of #1; land #1 first");
    // #1 lands, the child is rebased and read again.
    r.commit_in(&w, "fix", "1\n");
    ok(&r, "author", &["submit", "1", "f/x"]);
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    let old = r.git(&y, &["rev-parse", "HEAD~1"]);
    ok(&r, "x", BY_RULE);
    no(&r, "x", child, "land #1 first");
    r.git(&y, &["rebase", "-q", "--onto", "main", &old]);
    submit();
    ok(&r, "x", child);
    assert!(r.main.join("child").exists() && r.main.join("fix").exists());
}

#[test]
fn the_check_sees_every_file() {
    if !testable() {
        return;
    }
    let (r, _) = submitted(
        "rule-sparse",
        "/bin/sh -c 'test -f README && test -f new'",
        "",
    );
    r.git(&r.main, &["config", "core.sparseCheckout", "true"]);
    std::fs::create_dir_all(r.main.join(".git/info")).unwrap();
    std::fs::write(r.main.join(".git/info/sparse-checkout"), "/README\n").unwrap();
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    // Merged and checked whole, or refused: never checked without a file.
    let o = as_session(&r, "x", BY_RULE);
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(!err.contains("the check exited"), "{err}");
    assert!(
        std::fs::read_to_string(r.root.join("records/r/1.log")).is_ok(),
        "{err}"
    );
}

#[test]
fn a_landing_whose_cleanup_fails_is_still_recorded() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-cleanup", PASS, "");
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    // Locked once the trunk has moved, the worktree cannot be removed.
    let hook = r.main.join(".git/hooks/post-merge");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, format!("#!/bin/sh\nunset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE\ngit -C '{}' worktree lock '{}'\n", r.main.display(), r.wt("f/x").display())).unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    let o = as_session(&r, "x", BY_RULE);
    assert!(!o.status.success(), "{o:?}");
    let log = std::fs::read_to_string(r.root.join("records/r/1")).unwrap();
    assert!(r.line(1).contains("by:rule"));
    assert!(
        log.contains("\nlanded ") && !log.contains("unused"),
        "{log}"
    );
    assert!(
        String::from_utf8_lossy(&o.stdout).contains("To undo it"),
        "{o:?}"
    );
}

#[test]
fn a_killed_runs_checkout_is_cleared_and_a_live_one_refuses() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-killed", PASS, "");
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    let left = r.root.join("records/.check/r-1");
    std::fs::create_dir_all(left.parent().unwrap()).unwrap();
    let left = left.to_str().unwrap();
    r.git(
        &r.main,
        &["worktree", "add", "-q", "--detach", left, "main"],
    );
    let lock = r.root.join("records/r/1.lock");
    let h = std::fs::File::create(lock).unwrap();
    h.lock().unwrap();
    no(&r, "x", BY_RULE, "another accept --by-rule 1 is running");
    drop(h);
    // Its directory gone, or git's record of it: either is cleared too.
    std::fs::remove_dir_all(left).unwrap();
    grant(&r, "/bin/false", "");
    no(&r, "x", BY_RULE, "the check exited 1");
    std::fs::create_dir_all(Path::new(left).join("junk")).unwrap();
    grant(&r, PASS, "");
    ok(&r, "x", BY_RULE);
    assert_eq!(r.git(&r.main, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn a_branch_moved_during_the_check_does_not_land() {
    if !testable() {
        return;
    }
    let (r, w) = submitted("rule-swap", PASS, "");
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    grant(
        &r,
        &format!(
            "/usr/bin/env git -C {} -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m x",
            w.display()
        ),
        "",
    );
    no(&r, "x", BY_RULE, "not at the submitted");
    assert!(!r.main.join("new").exists());
}

#[test]
fn a_decision_and_a_gated_trunk_stay_the_owners() {
    if !testable() {
        return;
    }
    let (r, _) = submitted("rule-lanes", PASS, "");
    ok(&r, "y", &["reviewed", "1", "--at", &tip(&r)]);
    r.ok(&r.main, &["set", "1", "lane", "owner"]);
    no(&r, "x", BY_RULE, ">owner: the owner's");
    r.ok(&r.main, &["set", "1", "lane", "agent"]);
    let toml = std::fs::read_to_string(r.main.join(".5w.toml")).unwrap();
    let gated: String = toml
        .lines()
        .filter(|l| !l.contains("gate_trunk"))
        .fold("gate_trunk = true\n".into(), |s, l| s + l + "\n");
    r.commit_in(&r.main, ".5w.toml", &gated);
    no(&r, "x", BY_RULE, "gate_trunk is on");
}

/// #220: a landing by rule goes through ship's preflight, before the check runs.
#[test]
fn a_branch_mid_rebase_does_not_land_by_rule() {
    if !testable() {
        return;
    }
    let (r, w) = submitted("rule-busy", PASS, "");
    ok(&r, "reviewer", &["reviewed", "1", "--at", &tip(&r)]);
    let (before, at) = (trunk(&r), tip(&r));
    r.git(
        &w,
        &[
            "-c",
            "sequence.editor=sed -i 1s/pick/edit/",
            "rebase",
            "-qi",
            "HEAD~1",
        ],
    );
    no(&r, "x", BY_RULE, "f/x is mid-rebase in ");
    assert_eq!((trunk(&r), tip(&r)), (before, at));
    assert!(r.line(1).starts_with("- [ ]"), "{}", r.line(1));
    let log = std::fs::read_to_string(r.root.join("records/r/1")).unwrap();
    assert!(!log.contains("using"), "{log}");
}
