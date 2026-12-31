# 5W

5W is a task queue for handing work to agents or people in parallel and landing only what was
reviewed. Tasks live in a markdown file on your trunk; each is worked on in its own git worktree,
submitted, then accepted or rejected; and `ship` refuses to land anything other than the change that
was reviewed. It is one static binary, `5w`, written in Rust with no dependencies, daemon or
database.

```bash
cargo install --path .     # or download a release binary
cd your-repo && 5w init    # writes and commits .5w.toml, TASKS.md, PROTOCOL.md

5w add "fix the header parser" area:parser level:1
5w ready                   # what can be started now
5w delegate 1              # the brief for whoever does it
5w wt new parser/header    # worker: a branch in its own worktree; edit and commit there
5w submit 1                # worker: hand it back
5w review                  # supervisor: what is waiting, and what changed since submit
5w ship parser/header      # land it, close the task, clean up (or: 5w reject 1 <reason>)
```

## Features

| Feature | What it does |
| --- | --- |
| **Queue** | Tasks have an area, a complexity level, a lane (who can do it) and dependencies. Each edit is its own commit on the trunk; `batch` groups several into one. |
| **Briefs** | `delegate` prints the task, its docs, its branch and the steps to finish. A rejection's reason goes into the next brief. |
| **Review** | `submit` and `reject` write to a git ref per task, not to the trunk. `accept` records the exact commit reviewed. |
| **Ship** | Lands a branch as one commit (`--ff` keeps its commits). Refuses if the branch gained unreviewed work; `--sync` rebases it first. |
| **Accept by rule** | The owner can grant one rule: reviewed by another session, and the check passes on the merge. |
| **Worktrees** | `wt` makes, lists, stacks, links and prunes one worktree per branch. |
| **CI and servers** | `ci` runs the same checks under any forge or in a `pre-receive` hook, and can turn change-request events into submits and accepts. |
| **By hand** | [PROTOCOL.md](PROTOCOL.md) says how to edit the queue without the tool; `lint` and a pre-commit hook check such edits. |
| **Sandboxed agents** | `commit`, `wt rebase` and `wt merge` do the git work for an agent that cannot write `.git`. An allowlist limits which repositories `5w` runs in. |
| **Small output** | Compact when not on a terminal; `--json`, `--ids` and `--limit` on lists; `archive` moves closed tasks out of the queue file. |
| **Upkeep** | `doctor` finds problems, `audit` reports how the queue has been used, `self-update` installs a release after checking its signature. |

`5w --help` lists every command. Settings are in `.5w.toml`, all optional:
[templates/5w.toml](templates/5w.toml) has the defaults.

## More

- [docs/manual.md](docs/manual.md): the full reference, with the guarantees, their limits, and the
  security model
- [PROTOCOL.md](PROTOCOL.md): the queue file's format and rules
- [ci/](ci): CI, hook and release scripts
- [CLAUDE.md](CLAUDE.md): working on 5W itself

MIT licensed.
