# Accept by rule

Task #232. The owner grants one rule once; `5w accept --by-rule <id>` then lands a task on the
**local** trunk when 5w has checked the evidence itself. It never pushes. The rule: *independently
reviewed, and the full check passes on the result of merging into the current trunk*.

## What a session can write decides what is evidence

Agents run as the owner's user. Two cases:

- **Sandboxed**, with 5w let out as a bare call (`5w *` in `excludedCommands`): the session writes
  its checkout, its worktrees and the repository's refs and objects (`main` included), and nothing
  else. The
  environment of a bare call is the harness's: a `VAR=x 5w …` is not bare, and runs inside.
- **Not sandboxed**: the session writes everything the owner's user can: `~/.config`, `~/.local`,
  the installed `5w`, `main` itself.

So `refs/5w/review/<id>` is never evidence (either case writes it), nor is any flag, `Agent:` line
or `TASKS.md` field. And in the second case nothing owned by the user is evidence at all.

| Claim | Proved by | Sandboxed session can forge | Unsandboxed session can forge |
|---|---|---|---|
| The owner granted this | `/etc/5w/grants`, a regular file owned by root in directories owned by root, none writable by group or others. The path is fixed: no variable moves it. The `path` in it passes through nothing a listed repository's sessions write, as far as 5w knows | no | no, short of `sudo` |
| The commit is what was submitted | the branch's tip is the submitted commit, exactly; 5w reads both now | no: a new tip refuses | no |
| Someone reviewed this commit and accepts it | a line `5w reviewed` wrote in the grant's `records` directory, naming the full commit | no: it cannot write there, only through 5w | yes: it can write the file |
| The reviewer is not the author | the session id in 5w's own environment at submit and at review, both in the records. Every session that ever submitted the task counts as an author | only by using a second session (below) | yes |
| The merged result passes | 5w merges, checks the merge out whole under `records` and runs the grant's `check` on it, now; then lands only that content | no, if `check` is a jail (below) | yes: it can edit the checkout while the check runs |
| Nobody rejected it | a `rejected` record for the tip refuses, as does a commit under it that was submitted for another task; `5w reject` fails if the grant names the repository and it cannot write one | no | yes |
| Nothing else lands with it | the landed commit's files are compared with the checked ones, the queue files aside | no | no |

**In a repository whose sessions are not sandboxed, the rule stops mistakes, not a session that sets
out to forge.** 5w's own repository is one today (`.claude/settings.local.json` turns the sandbox
off). The rule gives away nothing new in either case: a session that can commit can already move
the local `main` without 5w. What it adds is that 5w does not land unproved work, and that a landing
5w did not make can be told apart: each one 5w makes is a `landed` line in the records. That line is
written after reading the trunk back, and `using` before it: a run that died, or a trunk rewound under it, leaves `using` alone.

## The check must be a jail

It runs the branch's code and the trunk's, and sessions write both. 5w runs outside the sandbox, so
an unjailed `make test` would run that code with the owner's account, and it could write a review
into the records. 5w cannot tell a jail from another program: the owner chooses one, such as
`pud run-jailed`.

## Only with the allowlist

A grant counts only while `~/.config/5w/repos` exists. Without it the trunk's `.5w.toml`, which a
session writes, picks where 5w makes worktrees, and 5w could be made to check out forged records
over the real ones.

The allowlist also says whose sessions write where. A grant whose `path` runs through a listed
repository's checkout or worktrees lands nothing: a session there could swap a directory on it for a
symlink, and hand the grant to the repository that leads to. Submits and rejections are recorded
under every grant that leads here, sound or not, so that toggling such a link hides neither.

## What stays forgeable even when sandboxed

- **A second session is not a second mind.** An author can ask another session to run
  `5w reviewed`, or to submit for it. 5w proves that two sessions took part, not that one read the
  change.
- **A subagent has its parent's session id**, so a review by the author's own subagent does not
  count. That is on purpose, and it excludes the usual practice (below).
- **The check is only as good as the tests, and the branch can change the tests.** That is what the
  review is for. `owner_paths` keeps named files for the owner.
- **A rejection is of a commit, not of what it holds.** The same change copied or rebased into
  another task's branch is a new commit, and a parent's commit made before its first submit is on no
  record. The review of that branch, whose diff shows it, is what
  stops it.
- **A submit made before the grant has no session on record.** Submitting again at the same commit
  records one, and whoever does that stands as the author.
- **`by:rule` in `TASKS.md`** is text in a file sessions edit. The `landed` line is the proof.
- **A program the caller may run outside its sandbox** and that writes files where it is told can
  write the records. Whoever lists such commands decides that.

## The grant

```toml
# /etc/5w/grants
records = "/home/me/.local/state/5w"          # where sessions' sandboxes cannot write
session_env = "CLAUDE_CODE_SESSION_ID"        # the harness's variable naming the session

[repos.5w]                                    # one table per repository, any name
path = "/home/me/r/5w"
rule = "reviewed-and-checked"
check = "/usr/bin/pud run-jailed --on desktop --timeout 3600 --offline --clean -C {dir} -- 'cargo test'"
owner_paths = ["ci", "SIGNING_KEY.asc"]       # optional; .5w.toml always is one
```

- **Root owns it** because that holds with no sandbox at all. The owner makes it with one command:
  `5w grant <repo> --check '<command>'` prints the file, and the owner pipes it to `sudo tee`.
  `sudo 5w grant` is not offered: it would run as root a binary the user's sessions may be able to
  replace.
- **The check is in the grant**, never in `.5w.toml`, which a branch changes. Its program is an
  absolute path, so `PATH` does not pick it. It runs in the merged checkout; `{dir}` is its path.
- **Withdraw it:** `sudo rm /etc/5w/grants`. 5w reads it on every run.

## The commands

- `5w submit` also records the submitting session, where a grant covers the repository.
- `5w reviewed <id> --at <commit>` records "accept" by this session for that full commit. It moves
  no state. Refused for a session that submitted the task. `5w reject` already is the other verdict.
- `5w accept --by-rule <id>` checks, merges, runs the check, and lands through `ship`, squashed.
  `--dry-run` stops before the check. Several commits of queue edits on the trunk meanwhile are
  fine; new code on it is not, because that result was not checked.
- `5w pending` lists, for every repository in `~/.config/5w/repos`, what waits for the owner:
  submitted tasks and what each lacks for the rule, accepted branches not landed, and decisions.

## The record, and undoing it

The row closes `via:review by:rule`, and the landing's message ends `Landed-by: rule
reviewed-and-checked`. The sessions and the check's log stay in the records: a message is pushed
one day, and a check can name machines. A close without `by:rule` is an accept someone made by hand. An older 5w
reads `by:rule` as a word of the title and refuses the close, so the project's `requires` must be
raised before a landing by rule is pushed.

The landing is one commit. `5w accept --by-rule` prints how to undo it: take that commit's code out,
then `5w reopen <id>`. The branch's own commits stay on `refs/5w/log/<id>`. That review does not land
it again: a new one, under a new task, can.

## Taken on recommendation, the owner can reverse

- Rule landings never close a `decision` or `manual` row, and never land a change to `.5w.toml`.
- A repository with `gate_trunk` is refused: its landing record means "accepted" to a server.
- A session unknown at submit or at review counts as no evidence.

## For the owner to decide

1. **Which repositories** get the grant, and whether one without a sandbox (5w itself) should.
2. **Does a review by the author's own subagent count?** Today's reviews were made that way. As
   built they do not count, so each waiting branch needs a verdict from another session.
3. **Which sessions may review.** As built, any other one. A list of named reviewers is possible
   only where the harness gives a name that a session cannot choose.
4. **Which paths stay with the owner.** A highest level is not offered: any session can change a
   task's level, so it would prove nothing.
5. **Who may run `--by-rule`.** As built, any session, the author included: the evidence decides.
6. **Should 5w start the reviewer itself**, from a command in the grant, as it does the check? That
   would prove that the review happened with the owner's prompt, at the cost of a model run each time.
