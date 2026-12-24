<!-- 5w 0.1.3 protocol -->
# Task protocol

How the queue in `TASKS.md` is edited. The `5w` tool follows these rules for you; without it, you
follow them by hand, and `5w lint` (run by the pre-commit hook where installed) checks that you did.
If `5w` is installed, use it instead of editing.

## Rows

```
- [ ] #14 Short title, at most 120 characters  @area !3 >agent needs:#12,#13 branch:area/what
  Optional body. Every line indented two spaces under a row belongs to it.
```

- Marks: `[ ]` open · `[~]` submitted, waiting on review · `[x]` closed.
- A row waiting on review usually reads `[ ]`: `5w` records a submit on the row's **review ref**
  (below) and leaves the file alone, so a round of review costs the trunk no commit. `[~]` stays a
  legal mark for a queue edited by hand, and means the same thing.
- Fields follow the title, space-separated, any order: `@area`, `!1`–`!4` complexity, `>lane`,
  `needs:#a,#b`, `from:#n` (the task that raised this one; traced, never blocking), `branch:<name>`,
  `rework:"<reason>"`, `via:<how>`, `by:rule`, `answer:"<text>"`, `submitted:<sha>`, `reviewed:<sha>`. A field
  value holds no spaces; `rework` and `answer` are double-quoted with `\"` for a quote. A `branch:`
  value must be a branch name, never one starting with `-`: any other is an error, and no branch.
- Lanes are named in `.5w.toml`, each with a kind: `agent` (anything can do it), `restricted`
  (needs a machine, an account or a secret), `manual` (a person, by hand, outside the repository),
  `decision` (the owner's call). A `decision` lane closes `via:decided`, every other `via:self`.
  A decision's answer lives on its row, as `answer:"…"`, and only there.
  No `>lane` means the default lane, `>agent` unless configured.
- Open rows sit under `## Open` (or their lane's own heading); closed rows under `## Done` or in the
  archive file `DONE.md`, never in both. Lines inside ``` fences are never rows.
- A `<sha>` is the full commit name, `git rev-parse <branch>`. A shorter prefix (7 or more hex
  digits) that an older row already holds still reads, while exactly one commit starts with it.

## Edits, and what each must carry

| Change | Mark | The row must |
|---|---|---|
| Add | new `[ ]` | take an id greater than every id in `TASKS.md` and `DONE.md`, fenced ones included; carry no `via:`, `answer:`, `submitted:`, `reviewed:` or `rework:` |
| Submit (whoever did the work) | `[ ]`→`[~]` | gain `branch:` and `submitted:` = that branch's tip. The branch has no uncommitted work. `5w` writes the review ref instead, and the row does not change |
| Accept (the reviewer) | `[ ]` or `[~]`→`[x]` | gain `via:review`, `branch:`, `submitted:` = what was reviewed, and `reviewed:` = the commit you reviewed; lose `rework:`; move to `## Done` |
| Accept by rule (`5w accept --by-rule`, never by hand) | `[ ]`→`[x]` | gain what an accept gains, and `by:rule`: the owner's standing grant landed it, on evidence 5w checked |
| Reject (the reviewer) | `[~]`→`[ ]` | gain `rework:"why"`; lose `submitted:`. `5w` writes the review ref instead, and the row does not change |
| Close without review | `[ ]`→`[x]` | gain `via:` = its lane's close word, and on a `decision` lane `answer:"…"` = the owner's answer; move to `## Done`. Never for work someone else did |
| Re-accept (the reviewer, after reading the branch again) | `[x]`→`[x]` | be closed `via:review`, still in `TASKS.md`, its change not landed (`branch:` still there, neither its tip nor `reviewed:` on the trunk); change only `reviewed:` = the commit you read and `submitted:` = that commit, in a commit `chore(tasks): accept #<id>` |
| Reopen | `[x]`→`[ ]` | lose `via:`, `by:`, `answer:`, `reviewed:`, `submitted:`; move back to its open heading |
| Retitle, re-field | `[ ]`→`[ ]` | change anything but the id and the closure fields, the body included; gain no `rework:` — only a reject adds one |
| Archive | `[x]` row | move, byte for byte, from `TASKS.md` to `DONE.md` |
| Unarchive (to reopen it) | `[x]` row | move, byte for byte, from `DONE.md` back under `TASKS.md`'s `## Done`, in a commit `chore(tasks): unarchive #<id>` that changes no row |

Never:

- change or delete a closed row, other than re-accepting, reopening, archiving or unarchiving it;
- delete any row, or reuse or renumber an id;
- close, submit or accept a `decision` row unless you are the owner, or a `manual` row nobody did
  by hand;
- accept or ship your own delegated work — submit it and stop.

## Splitting a task

- Each piece is its own row, `from:#n` the task it came from, and `needs:#a` where order matters.
  File the pieces in one commit with `5w batch`.
- Do not keep the original open as an umbrella. Ship the finished part under it, or make it
  the first piece: `5w set` changes its fields and body, and a title that no longer fits is changed by
  hand as a Retitle edit. The rest are new rows.
- Stack the branches (`5w wt new <branch> --from <parent>`) when the code depends on an earlier piece.
- A worker submits the part that holds together and reports what is left, or asks with `5w ask`;
  the split is the owner's to file.
- Set each piece's `!1`–`!4` by the decisions it holds, not by its size.

## Review refs

A task's review lives on `refs/5w/review/<id>`, one commit per event, each one the child of the
event before it. The trunk keeps a row's birth and its death; what happens in between is here, so a
submit, a rejection and a re-submit move no branch and cost no queue commit.

- The commit's message is a subject a person reads, then a line per field: `Review: submit|reject|land`,
  `Task: <id>`, `Branch: <name>`, `At: <sha>` (a submit's tip), who did the work, and last
  `Rework: <why>`, read to the end of the message. A commit under the namespace that carries no
  `Review:` line says nothing and is ignored: the last event under it still holds, and the next
  event is its child.
- Who did the work is a submit's alone, each line optional and in this order: `Agent: <name>`,
  `Model: <id>`, `Param: <key>=<value>` (one line each, 8 at most, no key twice). They are the
  caller's claim: nothing checks them, and a missing one means unknown. A value is 1 to 80 ASCII
  letters, digits or `._:/@+-[]`, the first a letter or digit; a key is 1 to 32 of `a-z`, `0-9`, `_`
  and `-`, starting with a letter. A bad line is dropped and the event stands.
- A second submit at the same `At:` corrects those lines: it carries all of them, changed or not. A
  submit at a new tip, or after a reject, inherits none.
- A submit takes the commit it submits as a parent — the second where it chains onto an earlier
  event, the only one where it opens the chain — and that commit's tree as its own, so one push of
  the ref carries the work under review with it.
- `Review: land` (`At:` the commit) is written by a squashed landing that rebased the submitted
  commit first: the close records the rebased commit as `reviewed:`, the squash leaves it off the
  trunk, so the event takes it as a parent, as a submit does, and the log carries it to whoever
  checks the close. It is no verdict and changes no state.
- **A review ends.** Whatever settles the row — an accept, a close without review, or a reopen
  taking a closed row back — moves the chain to `refs/5w/log/<id>` and deletes `refs/5w/review/<id>`,
  in that order, because from there the row is the record. A new review opens on the log's tip, so a
  task's rounds are one chain. Only `refs/5w/review/` is read as state; the log is history, and what
  `5w audit` measures review by.
- **The ref has to travel.** A review only one clone holds is a review no one else can read: push
  `refs/5w/review/<id>` with the branch.
- The file, not the ref, says whether a task is closed: a `[x]` row is closed whatever a ref left
  live beside it holds, and the accept never writes an event. Anything else takes its state, `branch:`, `submitted:`
  and `rework:` from the ref's last event, and from the row itself when there is no ref. After a
  reject, a `branch:` the row names wins over the event's: that is how a task moves to another branch.
- A ref naming no row in `TASKS.md` or `DONE.md` is a review nobody can answer; `5w doctor` says so.

## Commits

- A queue edit is **its own commit**, on the **trunk**, touching only `TASKS.md` and `DONE.md`.
  **One exception, and only one:** a squashed landing may close the row it lands, in the same commit
  as the code. That commit changes exactly one row, from open or submitted to `[x] via:review`, and
  no other; the row gains only what an accept writes (`via:`, `by:`, `submitted:`, `branch:`,
  `reviewed:`, losing `rework:`), its `submitted:` is a commit its own review ref or log
  (`refs/5w/log/<id>`) records as submitted for it, `reviewed:` is that commit or the same change
  rebased (a stacked child's measured from its landed parent's `reviewed:`, as `--sync` cuts it),
  and the commit's tree is `reviewed:`'s with only the queue files changed — the close of the very
  change it carries. Where the review is not there to check against, the commit is refused
  naming the ref to push or fetch. Any other commit mixing the queue with code is refused,
  because what this rule protects is that a queue commit cannot quietly carry an edit to someone
  else's row.
  A merge carries each side's rows as they are. Resolving a conflict, a row both sides changed keeps
  every field either side changed (a close wins over edits made while open), and a row both sides
  added under one id is renumbered past both sides' highest id; any other change in a merge is a queue
  edit inside it.
  Branches carry no queue changes. Both are plain files, never symlinks — on the trunk or in its checkout —
  and no directory on the way to either is a symlink. Each is a relative path inside the checkout, with
  no `..` and no `.git` component, not starting with `-`, and the two are different files.
- Message: `chore(tasks): <verb> #<id>` — `add`, `accept`, `close`, `reopen`, `unarchive`, and
  `submit` or `reject` where a queue edited by hand carries them; the commit changes no other row.
- Several edits may share one commit (`5w batch`), each row edited at most once in it. Its subject
  names every row it changes and no other, `chore(tasks): <verb> #<id>, <verb> #<id>`; its body
  holds each edit's message.
- A branch lands squashed, as one commit built on the trunk it was verified against — the landing
  that may carry its own close — or by fast-forward of its own commits (the default under
  `gate_trunk`, where a close cannot fold), and only if what it adds is
  still exactly what was read: what `reviewed:` holds for an accepted row, what the review ref (or a
  `[~]` row) submitted for one still under review. Anything added after that needs a fresh submit,
  or an accept of what is there now. Its row is `[x] via:review` by the end of the push that lands
  it — the accept may be the commit that follows the landing on the trunk, and then `reviewed:`
  names the commit that landed.
- With `gate_trunk = true`, a landing is followed on the trunk by an empty commit
  `chore(tasks): land #<id>` whose body is `Landed: <trunk before>..<landed tip>` (full shas) and
  `Change: <change id>`; where the accept follows the landing it is that record, a commit
  `chore(tasks): accept #<id>` with the same body, differing from the landed tip in the queue files
  alone. Its task is `[x] via:review`, the range holds only commits new in the push,
  and it adds exactly what `reviewed:` added. A push to the trunk is refused when it brings code no
  such record covers, or deletes or rewinds the trunk. No accept has to predate the push: the row is
  read at the record, out of the push's own objects, so one push may carry the submit, the accept,
  the code and the record together, by hand as much as through the tool. This ties code to an
  accepted row, not to a reviewer other than the pusher: whoever may push an accept can accept their
  own change.
- A CI job may make the submit and accept edits for a change request (`5w ci --event`): the same
  edits, pushed to the trunk, from a job that runs nothing from the change request. Accept is then
  the forge's approval of the change request's tip, and the forge decides whose approval counts.
