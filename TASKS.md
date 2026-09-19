# Tasks

The queue. One task per line, read and written by `5w`:

```
- [ ] #<id> <what to do>  @<area> !<1-4> ><lane>  needs:#<id>  branch:<area>/<what>
  An optional body: every line indented two spaces under a task belongs to it.
```

`[ ]` open · `[~]` submitted, waiting on review · `[x]` accepted or closed, with `via:` saying how.

Ids are permanent — never renumber, never reuse. Edit this file through `5w`; without it, follow
[PROTOCOL.md](PROTOCOL.md), which `5w lint` and the pre-commit hook check.

## Open

- [ ] #2 Create the report label on mmmeon/5W so 5w report send can apply it @report !1 >restricted
- [ ] #3 Release 0.1.3: queue commits and squashes signed when the repository signs @release !1 >restricted
- [ ] #8 Run the aarch64 release binary on real arm64 hardware @release !1 >manual
- [ ] #21 Decide on a version-control shim over the git operations from #16 @vcs !4 >owner needs:#16
  Whether to put an interface over #16's named operations (trunk tip, queue commit + CAS ref update, worktree add/rm/ls, rebase onto, diff fingerprint, parent record, dirty, ref validation, signing), which system is second (jj the obvious candidate), and whether git-town's config keys stay the parent record.
- [ ] #50 Decide: a signing subkey used only for releases, separate from the commit-signing subkey @release !3 >owner
  Found reviewing #9: subkey 3491A839212CC7DB signs every commit and tag and SHA256SUMS. Any text an agent gets signed (a commit message) is a valid signature by the release key; #9 mitigates with strict SHA256SUMS parsing, but a release-only subkey (and self-update pinning it) removes the class. Needs key generation, SIGNING_KEY.asc update, ci/sign-release.sh and install-5w.sh changes.
- [~] #130 no command edits a task's body, so a stale brief can only be corrected by hand @queue !2 branch:queue/task-130 submitted:474064554da752906850b6641397b752f82d3edb
  5w set takes area, level, lane, needs and branch; the body is not among them, and the protocol allows a re-field edit of an open row. #16's body was found four times low (it claims about 50 raw git call sites and per-module figures matching no current module; the worker counted 191 across 10 modules), and a supervisor has no way to correct it without editing TASKS.md by hand, which is what the tool exists to avoid. Add 5w set <id> body <text|-> (- reads stdin, as add --body does), committing chore(tasks): re-field #<id> like any other re-field, refusing a closed row. Splitting an over-long body stays split's job. Found delegating #16.

## Done

- [x] #124 A non-bare CI job lets the real trunk be deleted when a broken config renames it branch:work/task-124 submitted:c880ad8fbd36ac30d7654fa234227668a2522e8e via:review reviewed:706d870c86d8ac49f6ded78984cdf5dac1c64a97
  In a non-bare CI push job whose broken trunk config renames the trunk (trunk = "x"), deleting the real trunk passes: the deletion path in ci::run (zeros(&head), ~line 258) runs before the repair block and compares against refs/heads/{repo.trunk} (x), so --ref refs/heads/main with an all-zeros --head prints "a deletion: nothing to check" and exits 0, skipping the gate_trunk deletion refusal. Compare against read_trunk(repo) there too; verify with a test first. Found (by reading) in review of #122.
- [x] #127 Document the gate's trust boundary: an accept may ride in the same push as the code @ci !2 branch:ci/task-127 submitted:529ccba975eefa3d39c71ba7ee3726b2eeb65ac6 via:review reviewed:bd77ba72ea4ceda527bd723d19df5f3da62eba0d
  Owner decision, 2026-09-18, resolving #104: the server does not require an accept row to predate the push. An accept that arrives in the same push as the landing counts, and whoever may push an accept can accept their own change — gate_trunk ties code to an accepted row, not to a second pair of eyes, and a forge rule or a hook is what buys that. Make it the stated rule rather than the aside it is now ("the accept may arrive in the same push"), in README's "What the gate guarantees", in PROTOCOL.md's commits section and in templates/PROTOCOL.md, which must stay in step. Name the shape #104 found: a hand-written submit, an accept naming the pusher's own commit, the code and a matching land record, plus refs/5w/reviewed/N, all in one push, passes pre-receive on the trunk too — that is the boundary working as designed, not a hole. This unblocks #125, which makes the same-push accept the normal path.
- [x] #126 accept and reject of several ids commit once, as batch does @queue !2 branch:queue/task-126 submitted:d0ad94aa0068e6891e6607ac7f1e34f901ad618a via:review reviewed:b8b81a68c09b67ca73b0f661e768b64fe2f0ac6e
  From the same review as #125. `5w accept 14 15 16` runs every check but commits once per id, and so does `reject`; only `5w batch` fuses them. This history holds 119 accepts, 124 adds and 65 rejects for a far smaller number of review rounds. Make a multi-id write compose one commit under batch's rules — each row edited once, the subject naming every row it changes, the body holding each edit's own message — so lint and audit read it as that many edits. The behaviour that changes is partial success: today a multi-id accept stops at the first refusal and keeps what it already committed, while a batch commits nothing. Pick one and say which in the README's review-round paragraph; all-or-nothing is the safer default and matches batch. `add` takes one text, so a round's new rows are batch's job already — document that in the same paragraph rather than growing `add`.
- [x] #128 ship --force leaves a submitted row [~] but may still record a landing for it @ship !2 branch:ship/task-128 submitted:9c0dc194ef316360dd7e2ac793a61992c34087ab via:review reviewed:6710eddc8c9f1aa0cccaa7ba46d4c8f8e1836011
  Since #125, ship closes the row it lands; under --force it does not (closing stays None), so the code lands and the row stays [~]. But verify_reviewed now walks Review rows too and may set authorised to (id, submitted tip), so under gate_trunk ship writes a chore(tasks): land #<id> record naming a row that is not [x] via:review — a record the gated server refuses, leaving a trunk that cannot be pushed. Either --force should close the row it forced through, or it should record no landing for an unclosed one, and the refusal or notice must say which. Found in review of #125.
- [x] #16 Move git calls behind named operations in src/git.rs: no raw git argv outside it, output unchanged @vcs !3 branch:vcs/task-16 submitted:b24e0563574b454b1f47c39401fd9460c34c537b via:review reviewed:6f1c268c3e69be431e4e72fa7c9ad93a731c12ab
  About 50 call sites in 10 modules pass raw git arguments (ship 12, wt 11, lint 5, queue 4, store 3). Move each into a named function in src/git.rs. No behaviour change: tests/flow.rs and the #14 bench baseline prove it. Groundwork for the admin commands and a version-control shim.
- [x] #129 update-files silently downgrades PROTOCOL.md when the binary is older than the stamped copy @protocol !2 branch:protocol/task-129 submitted:a98c325b98dcfb0cfb6c7fc3955baf7e2ab412d6 via:review reviewed:fbaea8cee26b1b5d06e2b01bccd307ca89fb5d7d
  Reproduced 2026-09-18: PROTOCOL.md in this repository is stamped 0.1.3 and matches templates/PROTOCOL.md, but running an installed 5w 0.1.3 built before the stamp (update-files --pin) rewrote it to that binary's embedded template, dropping rework:, the unarchive row and the short-sha rule, with no warning — output was just 'updated PROTOCOL.md'. doctor recommends this very command for the pin note, so the advice can cause the drift it detects. update-files should compare what it is about to write against what is there: when the installed copy is not the binary's and was not produced by an older version of it, say what is being replaced and refuse without --force, or at least name the downgrade. A version stamp alone cannot tell them apart (both say 0.1.3), so compare content. Found repairing main's working tree after a stray run.
