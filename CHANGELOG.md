# Changelog

What changes for someone who runs 5W. The queue's own history is in [DONE.md](DONE.md).

## Unreleased

- New worktrees go in `../.<repo>` by default, not `../<repo>-wt`. A root set in `5w.worktreeRoot`,
  `worktrees.root` or `$FIVEW_WT_ROOT` stands, and a repository with worktrees in `../<repo>-wt`
  keeps that default until the last of them is gone. So does one directly in your home directory, or
  whose `../.<repo>` is something else already. Nothing is moved. With an allowlist, a listed
  repository at or below the `../.<repo>` of another listed one is now refused as inside it.
- `wt new` and `wt add` refuse `../.claude`, `../.github` and any folder below them as the worktree
  root, since other programs read them, and `doctor` reports such a root. A repository called
  `claude` or `github` names another, `../claude-wt` say. Worktrees already there go on working
  until it does; with an allowlist, finish or move them first (the manual's *Worktrees*).
- `ship --sync` that conflicts names the commands that resolve it from a sandbox, and `wt rebase`
  names the one that frees a submitted or accepted branch. With another branch stacked on it, they
  say what the owner runs.
- `ship --sync` and `wt rebase` replay only a stacked branch's own commits when its parent was
  itself rebased as it shipped.
- `5w wt merge` merges branches into a trial worktree, `trial/<what>`, from a sandbox too, to test
  them together before they land. See the manual's *Committing from a sandbox*.
- `wt rebase --continue` refuses a rebase begun with `--signoff`, `--trailer` or a date option, which it
  dropped.
- `ship` names the submodule when the uncommitted files are only in one.
- `init` ends by naming `5w hook install` where the hook is missing, or why it cannot be installed.

## 0.1.4

### Before you upgrade

- `5w ship` lands one squashed commit that also closes the task. `--ff` keeps the branch's commits,
  and stays the default where `gate_trunk` is on.
- Reviews are kept on `refs/5w/review/<id>`, and on `refs/5w/log/<id>` once the task has landed.
  Push a task's log before the trunk: `ship` prints the command. `5w init` and `5w update-files` set
  the fetch refspec.
- `--json` lists carry only what the text row shows. Pass `--full` for `lane`, `kind` and `needs`.
- A `.5w.toml` is refused when `file`, `archive` or `worktrees.links_file` is absolute, holds `..`
  or `.git`, or starts with `-`, or when `trunk` isn't a valid branch name. On a gated server, push
  the fix before you upgrade its 5w.
- Commands refuse flags they don't take, and revisions that don't resolve to a commit.
- `5w reject` refuses a task that was never submitted.
- An older 5w refuses a task closed by rule. Raise `requires` before you push one.

### New

- `5w self-update` installs the version a project pins, or the newest with `--latest`, after
  checking the release key's signature. `5w version --latest` only looks.
- `5w status` lists the open tasks by who they wait on, with the state of each branch.
- `5w batch` makes several queue edits in one commit, and `accept` takes several ids.
  `ship --accepted` lands every accepted branch, bottom of the stack first.
- `5w ask` files a question for the owner, linked to the task that raised it.
- `5w set <id> body` writes, appends to or clears a task's body.
- `5w audit` reports how a repository has used 5W, with first-pass acceptance and rework per agent
  and model. `submit` records the agent, model and parameters.
- `5w wt prune` removes worktrees and branches with nothing left in them; `wt reparent` changes a
  branch's recorded parent.
- Accepting by rule: with a grant that root owns, `5w accept --by-rule` lands work that another
  session reviewed, once the full check passes on the merge. See the manual's *Accepting by rule*.
- `gate_trunk`: a server takes code on the trunk only as the recorded landing of a reviewed change.
- `5w ci --event` turns a forge's change request events into queue transitions, with templates for
  GitHub and GitLab.

### Sandboxed agents

- An allowlist, `~/.config/5w/repos`, says which repositories 5w works in. While it exists, 5w reads
  the settings that choose what it runs and where it writes from git config alone.
- `5w commit` and `5w wt rebase` do what a session with a read-only `.git` can't.
- 5w refuses symlinks, FIFOs and paths outside the checkout where it reads or writes the queue,
  config, hooks and refs. The manual says what is left.

### Fixed

- `ship` refuses a trunk or branch that is in the middle of a rebase, and a review log it can't read
  in full.
- `wt rm`, `ship` and `wt prune` check submodules and nested repositories for work that would be
  lost.
- A checkout that missed a queue commit is caught up, so the next commit doesn't undo it.
- `archive` leaves alone a row that is closed only in the checkout, and archives none twice.
- A `.5w.toml` that doesn't parse can be repaired through 5w, a hook or a server.
- `init` takes the checked-out branch as the trunk, not always `main`.
- `update-files` no longer replaces a `PROTOCOL.md` that could be the newer one.
