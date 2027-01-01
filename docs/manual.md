# 5W manual

The full reference: every rule, refusal and guarantee, and why it is so. The short version is the
[README](../README.md); the queue file's own rules are [PROTOCOL.md](../PROTOCOL.md).

A task queue that lives in a markdown file on your trunk, a review gate between "finished" and
"landed", one worktree per stacked branch, and a ship command that refuses to land anything other
than the change that was reviewed. One static binary, no dependencies, no daemon, no database.

Built for a supervisor handing work to agents (or people) in parallel: the queue says what is ready
and for whom, `delegate` prints the brief, workers `submit`, the supervisor `accept`s or `reject`s
with a reason that travels into the next brief, and `ship` lands it on the trunk as one commit.

Extracted from the `bin/tasks`, `bin/wt` and `bin/ship` scripts of a research repo, where it ran
several hundred tasks across forty-branch sessions. Every rule here was bought by a failure there;
the source comments say which.

```
cargo install --path .        # installs `5w`
cd your-repo && 5w init       # writes .5w.toml, TASKS.md, PROTOCOL.md; commits them
```

`init` commits on the trunk and writes its name as `.5w.toml`'s `trunk`: `FIVEW_TRUNK` or
`git config 5w.trunk` when set, else the branch the primary worktree has checked out, else the one
`origin/HEAD` names (then `git-town.main-branch`, then `main`) when it is detached. `origin/HEAD`
and `git-town.main-branch` count only when the branch they name exists (a remote's rename leaves
`origin/HEAD` stale). On a branch they contradict it refuses, naming `git switch <trunk>` — the
queue does not live on a feature branch — unless that trunk is checked out in another worktree,
where it commits. A trunk other than `main` is also recorded as `git config 5w.trunk <trunk>` (init
prints it): commands find `.5w.toml` on `main` or in the primary checkout. The pin is local, so
where neither has the file (a clone whose primary checkout is on another branch) they read `trunk`
from the `.5w.toml` committed on the branch `origin/HEAD` names, then on `main` or `master`, local
then `origin/`, counting only a `trunk` that names an existing branch. Where the trunk exists only
as `origin/<trunk>` (no local branch), reads show the queue committed there and writes, `submit` and
`ship` refuse, naming `git branch <trunk> origin/<trunk>`.

`init` installs no hook: hooks are local to a clone and run at every commit, so that is your choice.
Where 5w's is missing, its last line names `5w hook install`, or says why that would not work here
(a `.git/hooks` that cannot be written, a hook that is not 5w's).

To uninstall: `cargo uninstall fivew` (the package is `fivew`, the binary `5w`), or delete the release
binary from wherever you put it. A repository keeps its committed `.5w.toml`, `TASKS.md`,
`PROTOCOL.md` (and `DONE.md` once archived); `5w hook uninstall` (`5w hook uninstall pre-receive` on
a server) removes the hooks. Also left behind: worktrees under `worktrees.root` (default
`../.<repo>`), and git config from `5w wt setup` (`rebase.updateRefs`, `git-town.*` when git-town
is present) and per branch (`git-town-branch.<b>.parent` / `.branchtype`).

**Which repository 5w runs in.** Git finds a repository through files — a `.git` directory or
gitfile in the directory it runs in or any above it — that whoever writes the checkout can write: a
worktree's gitfile pointed at another repository with `core.fsmonitor` set would have every
`git status` there run that repository's command. So 5w lets git discover a repository once, to name
it, and every git call after that names its git directory and work tree outright. A linked
worktree's git directory is the `<common>/worktrees/<id>` whose `gitdir` file links back to the
worktree's path, never the one the worktree's own `.git` names; that `.git` is only checked, and a
worktree whose `.git` does not link back, whose recorded path now leads through a symlink (its
directory, or the worktree root, swapped for one), or that two records name, is refused, as is a
path through a symlink planted inside a worktree or directly in the worktree root. Each git call
checks its work tree again just before it starts; git is handed a path, not an open directory, so a
swap in the instant between that check and git's own start is not caught. A submodule 5w inspects is
read through the git directory git keeps for it under its worktree's (`modules/<name>`), never the
one its `.git` names. The kept directory is only as safe as the worktree's git directory around it,
which the caller must not be able to write (below). Git itself still opens a submodule through its
`.git` when a merge meets one, so: `merge-tree` runs without a work tree (git then uses
`modules/<name>`); `ship --sync` refuses to rebase while a checked-out submodule's `.git` is
anything but a gitfile naming that directory (move the submodule's directory out of the worktree
whole and leave an empty one, as the refusal says: git run inside such a `.git` obeys the config in
it); and no git call fetches missing objects on its own (`GIT_NO_LAZY_FETCH`), which is what a
repository set up as a partial clone would run a command for. In a partial clone of your own
repository, commands that need objects git has not fetched fail until you fetch them
(`git backfill`, or `git fetch --refetch` without a filter): `wt new` and `wt add` (the checkout,
refused before a worktree is made), `ship --sync` (the rebase) and `audit`. `git worktree remove` is
always given `--force` — without it git checks the worktree is clean by running `git status` through
the worktree's `.git` — after 5w's own checks (below). A main git directory holding a `commondir`
file, which has git read another repository's config, is refused, and so is a checkout whose git
directory is not its own `.git` (`--separate-git-dir`, or a submodule's checkout): git takes the
main work tree to be that directory's parent. Where 5w runs for a caller you do not trust with your
account (an agent let out of its sandbox for this one command), keep an allowlist in
`~/.config/5w/repos` (`$XDG_CONFIG_HOME/5w/repos` where that is set): one repository a line,
absolute or under `~/` (`~` alone is the home directory), `#` for comments. While the file exists 5w
runs only in the repositories it names, and refuses any other in one line naming the file — so a
`.git` planted in a directory the caller runs it from, or a gitfile naming one, is refused rather
than used. Without the file every repository is allowed, as before. Write it by hand: no 5w command
writes it, `init` included.

An entry is a checkout's root directory (`<root>/.git` is read as `<root>`, so older lists that
name the git directory keep working), and it admits that checkout's `.git` only while `.git` is a
real directory there — not a symlink, not a gitfile, either of which the caller could point at a
repository whose config they wrote. Symlinks in the entry's own path are followed; what is
compared is the real path. 5w then runs in: the checkout and any directory under it; its `.git`
and any directory under that (as hooks do); and its linked worktrees, each admitted only through
it — the worktree's `.git` must be a gitfile naming `<root>/.git/worktrees/<id>`, whose `gitdir`
names that worktree back. Where 5w is started counts by its real path: a symlink in the checkout to
another of its own directories is followed, and one to another repository finds that repository,
refused unless listed. A repository inside the checkout (a `git init` in a subdirectory) is a
repository of its own, found first, and refused. An entry with no `.git` in it that is a git
directory itself is a bare repository (a server's), admitted by its own path. An entry that is
both — it holds a `.git` and also `HEAD`, `objects` and `refs` — admits nothing, and 5w run there
says it "is both a checkout and a git directory". **Whoever can write a listed checkout can make it
so (add `HEAD`, `objects/` and `refs/` at its root) and so switch 5w off there for everyone**: that
harms nothing but the run, and the fix is to remove those three from the checkout's root. All of
this is read from the filesystem: with the allowlist present 5w starts no git process before the
repository is admitted, however many entries are listed — git started in a repository reads its
config (`includeIf`, `core.fsmonitor`), so nothing runs in one until it is admitted, and no other
listed repository's config is read at all. Unlike git's own search, this one does not stop at
`GIT_CEILING_DIRECTORIES` or at a filesystem boundary; it only ever admits what you listed.

**The allowlist rests on one assumption: the caller cannot replace or create `<root>/.git`, nor
write what is in it that git reads — `config`, `config.worktree`, `commondir`, `hooks`,
`worktrees`.** In a sandbox, `.git` is a mount point or otherwise protected. Where the caller can
replace `.git`, nothing 5w checks helps: it would be the caller's repository at your path. For the
same reason **a repository inside a listed checkout, its worktrees or its worktree root cannot be
listed safely**: the caller writes the directories around it, and can swap it for a symlink to a
repository of theirs, or write its `.git/config` directly. Such an entry admits nothing; 5w run in
it says it "lies inside" the other, and `doctor` in the outer repository notes it. Keep such a
repository outside, and list it there. An entry is judged by every path its symlinks pass through,
not only as written and where it ends: `~/a`, your symlink to `<root>/vendor/n`, admits nothing
wherever `vendor/n` leads now ("passes through"), as does one that enters `<root>` and leaves it by
`..`. A symlink that passes through no other entry's territory admits what it leads to. An entry's
territory is its root, each worktree its `.git` records, `$FIVEW_WT_ROOT` and the defaults
`../.<repo>` and `../<repo>-wt`, each both as written and as real path: a directory of the caller's that is swapped
for a symlink claims where it leads, and can have an entry there refused. Every entry claims its
territory, whether or not it admits anything itself. One written inside another's checkout is
reached through directories the caller writes, so a caller who swaps it for a symlink can have your
other entries refused wherever it leads: list that repository's real path instead, if that is
outside every listed checkout. Removing the line, or the caller removing what it names, drops its
claim too, and an entry inside where it led is then admitted: take such an entry off the list with
it.

**A territory that 5w cannot read refuses every other entry.** When it cannot look for
`<root>/.git`, read the worktree records there, or follow a path of the territory, for any reason
but that nothing is there (no permission, a symlink loop, an I/O error from a dead mount), 5w does
not know which entries that repository's worktrees hold. So every other entry admits nothing until
the owner makes the path readable or takes that root off the list; the refusal names the root and
the path, and `5w pending` prints it for each entry. The repository itself still runs if its own
`.git` can be read. So a caller can switch 5w off for the whole list with one `chmod 000` of its
checkout, and with it every `git commit` in a listed repository that has the pre-commit hook (and
every push to one with the pre-receive hook), as the hook runs 5w; and so does a sandbox that shows
another listed repository as an unreadable directory rather than an empty or missing one. A listed
repository that is gone (removed, or on a disk not mounted, its mount point empty) refuses no other:
only its written path, and the default root beside it, are claimed then, not its worktrees
elsewhere, so take an entry inside one of those off the list with it. A record whose directory is
gone claims its written path only. A record itself lasts until `git worktree prune` (or `git gc`,
months later) drops it, which a caller brings about by deleting the `.git` file in its worktree:
list nothing in, or through, a worktree.

**Listing `~`** (a dotfiles
repository) makes everything under your home directory its territory, so every other entry there is
refused: leave `~` out, or keep that repository's checkout in a directory of its own. A root set
with `git config 5w.worktreeRoot` is not part of an entry's territory: 5w cannot see it without
reading every listed repository's config on every run. So a repository kept inside another
repository's configured worktree root must not be listed: `doctor` in the outer repository flags it
("lies inside this repository's worktree root", or "passes through" it, where a symlink of the entry
does), but unless that root is the default, 5w admits it
(only a repository inside one of the worktrees there is refused). A worktree you add by hand
elsewhere (`git worktree add ~/src/x`) is territory itself, but the directory it is in is not: do
not keep a listed repository inside a directory the caller writes.

**Each worktree's own git directory, `.git/worktrees/<n>`, is trusted like `.git/config` and
`.git/hooks`, so the sandbox must keep it read-only for the caller, the worktrees a session made
itself included.** Git reads config from inside it (`modules/<name>/config` for a submodule, and
`config.worktree` once `extensions.worktreeConfig` is on), and that config can name commands
(`core.fsmonitor`, filter drivers): a session that can write the git directory of a worktree it
created can run code through a 5w outside the sandbox, at `5w submit` for one. 5w does not defend
against that; its checks on a submodule's git directory and on a forged index are a second line, not
a substitute. It is why an agent does not commit from inside the sandbox, which needs that directory
writable: the owner commits, or `5w commit` does ([Committing from a
sandbox](#committing-from-a-sandbox)). `5w doctor`, run hardened inside the sandbox (where
`.git/config` is on a read-only bind mount), notes `.git/worktrees` when it can write it (a session
could add a worktree of its own there), else each worktree's git directory, or the `modules` in it,
that it can write. Outside one everything is writable and that says nothing about the sandbox, so
doctor says nothing: run it inside, as the agent would.

Refused as well, while the file exists: a checkout whose git directory is kept elsewhere — `.git`
a symlink, or a gitfile as `git init --separate-git-dir` leaves (move the git directory into the
checkout as `.git`); a `core.worktree` naming any directory but the checkout that holds `.git`
(`git config --unset core.worktree`), or a `.git/config`, `core.worktree` or `core.bare` git
cannot read (an unreadable file is not taken for one that sets nothing); and a
`.git/config.worktree` with anything in it. Git reads that file as config once
`extensions.worktreeConfig` is on (`git sparse-checkout` turns it on), and a sandbox that protects
only `.git/config` may let the caller create it; 5w cannot ask git whether the extension is on
without git reading it, so any content refuses it, unread. An empty regular file is accepted: a
sandbox that protects the path (as it should) mounts an empty read-only stub over it, which leaves
an empty file behind. The check is made once, when 5w starts: it catches a file already there, not
one created during the run, so the sandbox must protect the path. Hardened mode does not support
settings in the main git directory's `config.worktree`: move them into `.git/config` and empty or
remove the file, and use sparse checkouts in linked worktrees, whose
`.git/worktrees/<id>/config.worktree` is under the protected `.git`.

While the file exists 5w is also *hardened*: the worktree settings that pick where it writes and
what it runs are read only from git config (the repository's own `.git/config`, which the owner
keeps) — never from `.5w.toml`, which a branch landed with `ship --force` can change, nor from the
links file in the checkout, which the caller edits. **From the moment the file exists until you set
these keys, worktrees go in the default `../.<repo>` (or `$FIVEW_WT_ROOT`, which still wins when
set), nothing is linked and nothing is installed.** Before or right after creating it, run in the
primary checkout, as your `.5w.toml` and links file had them:

```sh
git config 5w.worktreeRoot ../<repo>-wt       # was worktrees.root
git config 5w.install '<command>'             # was worktrees.install
git config 5w.installMarker <file>            # was worktrees.install_marker
git config --add 5w.link '<pattern>'          # once per line of .worktree-links
```

Worktrees already made under another root keep working — git's own records locate them for `wt
path`, `wt ls`, `wt rm` and `ship` — but `wt prune` keeps each as "worktree outside the worktree
root (the default)" — naming whichever key set the root — until `5w.worktreeRoot` names that root.
The root, wherever it comes from (the default, `5w.worktreeRoot`, `$FIVEW_WT_ROOT`), must be a
directory directly inside the repository's parent directory — `..` taken by name, then symlinks
resolved — and not the repository itself; any other is refused in one line naming the fix, by `wt
new` and `wt add` before the branch is made, and by `doctor` as a problem. (`../.claude` and
`../.github` are refused too, but only to new worktrees: see *Worktrees*.) `wt prune` then removes
no worktree and keeps each such branch, saying why, but still removes branches that have none: it
cannot tell which worktrees are 5w's without a root it trusts. It says so on stderr, and exits 1
when it kept a worktree for that reason (`wt prune kept 1 worktree: worktree root …`), so a
scheduled `5w wt prune --yes` notices; with no worktree kept, the run did all a trusted root would
have, and exits 0 with the line as a warning. A `.5w.toml` or links file that still sets one of
these, with git config not setting it, gets one line (from `wt new`, `wt add`, `wt link`, `wt
install`, and as a `doctor` note) naming the `git config` command — never the value the checkout
holds. No 5w command writes these keys, `init` and `wt setup` included. Without the allowlist they
are not read, and `.5w.toml` and the links file work as described below.

Hardened, the install also runs only where it cannot reach past a sandbox, or for a person. The
command is yours, but it runs the worktree's own scripts (`package.json` scripts, `build.rs`), which
the caller writes: run by a 5w let out of the sandbox, that is the caller's code with your account.
So `wt install`, `wt new --install` and `wt add --install` run it only when 5w is *confined* — the
repository's `.git/config` is on a read-only bind mount, as a sandbox that protects it mounts it —
or when stdin and stdout are both terminals. Confined is asked of the kernel, not of the
permission bits: the file is opened with no symlink followed anywhere on its path, and then that
open file must be a regular file on a read-only mount whose entry in `/proc/self/mountinfo` is
read-only over a read-write superblock — a bind mount. A caller who owns `.git` can
`chmod a-w .git` or put a directory at `.git/config.lock`, and neither reads as confined; a
gitfile or `commondir` pointing 5w at another repository's git directory is refused before, and
the allowlist names the repositories probed; a bind mount does not outlive the sandbox that made
it. A repository on read-only media (a read-only file system, not a bind mount) reads as not
confined; a repository bind-mounted read-only for another reason (a container volume) reads as
confined. Only Linux: on macOS, which has no bind mounts, and where any user can attach a disk
image read-only that outlives them, 5w is never confined. The no-symlink open is `openat2`
(Linux 5.6 or later), with no fallback: on an older kernel, or where a seccomp filter denies the
call, 5w reads as not confined. A sandbox 5w cannot see this way (Landlock, macOS's own) reads as
not confined, so the install is refused there too.
Otherwise `wt install` is refused in one line naming `5w wt install <dir>` to run inside the
sandbox (5w writes nothing under `.git` to install, so it runs where `.git` is read-only);
`wt new` and `wt add`
still make the worktree and its links, print that line instead of installing, and succeed. **The
terminal test tells a person from a harness that pipes a command's output, not from one that runs
it in a pseudo-terminal:** a caller whose harness gives its commands a terminal, or who can run 5w
under `script` outside the sandbox, passes it. If yours does, do not let `5w wt` out of the sandbox.
Without the allowlist the install runs as before, wherever 5w does.

## The file

```
## Open

- [ ] #14 decode the header  @faces !3 >agent needs:#12,#13
  Optional body. Every line indented two spaces under a task belongs to it
  and moves with it — for briefs too long for one line.

## Done

- [x] #12 capture samples  @faces !1 >restricted via:self
- [x] #13 read the spec  @faces !2 branch:faces/spec via:review reviewed:3f9c2a1b7d04e5a6b8c9d0e1f2a3b4c5d6e7f8a9
```

| Field                    | Meaning                                                                                       |
| ------------------------ | --------------------------------------------------------------------------------------------- |
| `@area`                  | groups the backlog; `delegate` lists the docs that exist under that directory                 |
| `!1`–`!4`                | complexity — the _decision content_, not the size. Picks which model can be trusted with it   |
| `>lane`                  | who can execute it at all: a configured name with a kind — `agent`, `restricted`, `manual`, `decision` (defaults: `>agent` `>restricted` `>manual` `>owner`) |
| `needs:#a,#b`            | blocked until every one is `[x]`; never itself                                                        |
| `from:#n`                | the task that raised this one (never itself); traced, never blocking. `show` lists both ends, archived rows too |
| `branch:`                | the branch doing the work; `ship` keys the gate on it                                         |
| `rework:"…"`             | why the last attempt was rejected; `delegate` opens with it                                   |
| `via:`                   | how it closed — `review`, or the lane's close word (`self`, `decided`)                        |
| `answer:"…"`             | a closed decision's answer, in the owner's words; `show` prints it                            |
| `submitted:` `reviewed:` | the commits submit and accept saw, as full shas (text output shows 12 digits, `--json` all); `accept` and `ship` check them |

A decision answered in part is closed with what was decided, and the open part is filed as a new row
`from:#n` the closed one, rather than held in a partial state. `from:` is the link:
`5w add <text> from:#n` or `5w set <id> from #n` (`-` clears it); lint checks the id is in the queue
or the archive.

**Splitting a task.** A task too big for one review is split into rows, not into a row that stays open
over its pieces. Each piece is `from:#n` the original, so `show` traces the split, and `needs:` only
where one must land first; `5w batch` files them as one commit, so a signing key is touched once. The
original is not kept as an umbrella, for the reason a decision answered in part is not held in a partial
state: an open row that is half done reads as work waiting, and nothing says when it ends. Either the
finished part ships under it and the rest are new rows, or it becomes the first piece (`5w set` changes
its fields and body; a title that no longer fits is changed by hand, as a Retitle edit). When the code of
a later piece builds on an earlier one, its branch is stacked (`5w wt new <branch>
--from <parent>`), so each piece is reviewed as its own diff and ships parents first. A worker does not
file the split: that is the owner's call on where the seams are. It submits the part that holds together
and reports what is left, or asks with `5w ask` when it cannot tell where to cut. Each piece's
complexity level (`!1`–`!4`) follows the decisions in it, not its lines: a large mechanical change is
a `!1`, and a small one that settles a design is not, since the level decides who is trusted to do it.

**Asking the owner mid-task.** `5w ask <from-id> <text> [--rec <text>]` files the question on the
first lane of kind `decision` in the config (refused with a line naming the fix if there is none),
`from:#<from-id>` the task that raised it (and its `@area`, so area filters keep the question), the
recommendation in the body. It is `add <text> >owner from:#n --body …` with the lane read from the
config, so a worker need not know what the repository calls it. Work that waits on the answer says
`needs:#<question>`: `blocked` lists it as blocked by the open row, and the owner's
`done <question> --decided <answer>` frees it and keeps the answer on the row.

`[ ]` open · `[~]` submitted · `[x]` closed. A row out for review usually reads `[ ]`: submit and
reject write the task's **review ref**, not the file (*Review on a ref*). Lines inside ```fences are
never tasks. Ids are permanent. Fields are order-free, and the *last* token of a kind is the field — an earlier`>manual` in the prose stays prose.

### Lanes

A lane says who can execute a task at all. Its name is the project's own word; its **kind** is what
the work needs, and 5W's behaviour follows the kind:

| Kind | The work needs | Delegable | Closes without review |
|---|---|---|---|
| `agent` | nothing but the repository | yes | `done --self` |
| `restricted` | access an agent may not have: a machine, an account, a secret | yes | `done --self` |
| `manual` | a person, by hand, outside the repository | no | `done --self` |
| `decision` | the owner's call | no | `done --decided <answer>` |

The defaults are `>agent`, `>restricted`, `>manual` and `>owner`. A project renames freely —
`[lanes.game]` with `kind = "manual"` is a game-client capture lane. `delegate` refuses a manual or
decision task; `submit` and `accept` warn on one, since nothing can check who did the work.

## The loop

```bash
5w ready                        # delegable, unblocked, grouped by complexity
5w delegate 14                  # the brief: body, rework note, docs, branch, what to do when done
5w wt new faces/header          # branch + worktree, child of whatever you stand on
cd "$(5w wt path faces/header)"
# … work, commit (from a sandbox that cannot, hardened: 5w commit -m <msg> --all) …
5w submit 14                    # worker: hands it back; records the tip (--agent, --model, --param: who did it)

5w status                       # who each open row waits on, and the state of its branch
5w review                       # supervisor: diffstat, drift since submit, the checklist
5w ship faces/header            # verify, land one commit that closes the row, clean up — or:
5w reject 14 the parser drops the | case    # back to open, reason attached
5w accept 14                    # records the reviewed commit, to ship later
```

**Submit and reject cost the trunk nothing.** They write `refs/5w/review/14`, a commit per event
chained onto the one before it, and leave the row `[ ]` — `5w review`, `ready` and `delegate` read
the ref, so the queue reads the same as it always did (*Review on a ref*). The trunk keeps a row's
birth and its death, and nothing else.

**Status is the whole queue by who it waits on.** `5w status` groups the open and submitted rows:
*needs you* (submitted, or in a lane no agent is given: decisions, manual work, what `ask` filed),
*in motion* (its branch exists, the one the row names or the one its brief suggests) and *on deck*
(ready, not started). What waits on another task is one line of ids at the end. Under a row with a
branch: commits ahead of the trunk and whether they are merged, commits behind, the files its
worktree has uncommitted, the age of its last commit, and whether it is submitted, moved since, or
sent back. It reads only git and the queue, so it cannot say whether an agent is still at work; the
age is the hint. `--json` gives a row a line, with `group` and a `git` object (null with no branch):
`name`, `tip`, `ahead`, `behind`, `merged`, `committed` (epoch seconds), `worktree`, `dirty`,
`review`, `moved` (since the submit) and `since`, by how many commits. `moved` and `since` are null
on a row not submitted; `since` is also null when the branch was rewritten, and both are when
`submitted:` names no one commit (a prefix several share, or no sha). A sha this clone lacks counts
as moved.
`dirty` is null with no `worktree`, and with one that git could not read. `--json` and `--ids` list
the waiting rows too, last, with `group` `blocked`.

**Ship closes what it lands.** A branch whose row is still `[~]` is checked against what was
submitted, landed, and *then* closed by a commit on top of it: the reviewer is whoever runs ship,
and `reviewed:` names the commit that landed, which is on the trunk for anyone to read. `accept`
stays for a reviewer who is not the one shipping — a restricted lane, a landing that waits on a
machine — and ship lands an already-accepted row exactly as before. Neither closes a row someone
never submitted; both refuse a branch that gained commits after it was read.

A round of reviews batches: `5w accept 14 15 16` checks each id as it would alone and commits them
as one, `chore(tasks): accept #14, accept #15, accept #16`, which `lint` and `audit` read as three
edits. **All or nothing**, as `5w batch` is: a refusal anywhere names the id it stopped at and
commits nothing, so a round read as a whole is never half-landed (`--at` names one commit, so it
takes one id; a row named twice is refused, since a commit edits a row once). `reject` keeps its
single id — its reason is free text, and a second number before it would be swallowed by it — and
needs no batching: it writes a ref, not a commit. `5w batch` below is for a round's new rows, since
`add` takes one text. `5w ship --accepted --sync` then ships every branch an
accepted task names that still exists, parents before their children (from the recorded stack),
each exactly as `ship <branch>` would, and stops at the first refusal with the branch it stopped at
and what already landed. The run reaches a server in one push, judged by the trunk's config before
it: after a branch that changes `.5w.toml` the rest ship under the new config, recording landings
if either gates the trunk, but a change to the trunk, queue file, archive or commit prefix stops
the run there — push the trunk, then run it again. It takes `--sync`, `--ff` and
`--discard-ignored` for every branch; not `-m` or `--force`, which belong to one branch.

Where every commit is signed with a hardware key, a commit per edit is a touch per edit. `5w batch`
reads write commands from stdin, one per line as they would follow `5w`, and commits them as one:

```bash
5w batch <<'EOF'
accept 14
accept 15
add "follow-up: cover the | case" area:faces
EOF
```

Each line runs with every check it has alone, under one lock held for the whole batch, against the
queue as the trunk and the lines before it leave it; the first refusal names its line and nothing is
committed or written. `add`, `set`, `accept`, `done`, `open` and `reopen` are taken, and each row
once per batch — a commit is linted row by row, and two edits of one row in it would read as the
last alone. `submit` and `reject` are not among them: they write `refs/5w/review/<id>` and commit
nothing, so a batch would have nothing to hold. The subject names every edit (`chore(tasks): accept
#14, accept #15, add #16`), the body holds each edit's own message, and `lint` and `audit` read it
as that many edits; `lint` finds a batch subject that names a row the commit leaves alone, or misses
one it changes. An edit that changes nothing (`set` to the value a row has) is left out. A batch of
one commits under its edit's own message, and a batch whose every edit is a no-op commits nothing
and says so.

Ids need no quoting: `14` and `'#14'` are the same. Filters and fields have shell-safe spellings —
`lane:owner` for `'>owner'`, `level:3` for `'!3'`, `area:x` for `@x` — because an unquoted `>agent`
is a redirect that silently creates a file called `agent`.

## Review on a ref

A task costs the trunk three queue commits: the row before the work exists, `[~]` while review is
pending, and the closure. The middle one is the only one that cannot be batched — a round's rows
are added together and a round's accepts commit as one, but a submit is one task's alone, and a
rejection and the re-submit that answers it are two more. Across this repository's first 750
commits, submits and rejections were 267 of 548 `chore(tasks)` commits: half the queue's noise, all
of it transient.

So it is not in the file. `5w submit` and `5w reject` write `refs/5w/review/<id>`:

```
refs/5w/review/14 ── submit ── reject ── submit ──┬── refs/5w/log/14, the rounds before it
                        │         │               └── the commit submitted
                        │         └── Rework: the parser drops the | case
                        └── the commit submitted, when the chain opens on one
```

Each event is a commit whose message is a subject and then a line per field (`Review:`, `Task:`,
`Branch:`, `At:`, who did the work, and last `Rework:`, read to the end), chained onto the event
before it. A submit takes the submitted tip as a parent — the second where it chains onto an earlier
event, the only one where it opens the chain — and that tip's tree as its own, so one push of the
ref carries the work under review with it, and `git diff main refs/5w/review/14` is the change.

**A submit can say who did the work**, so `5w audit` can compare acceptance and rework across agents
and models:

```bash
5w delegate 14 --agent general-opus --param effort=medium      # puts them in the brief, stores nothing
5w submit 14 --agent general-opus --param effort=medium --model claude-opus-5-6
```

They are lines of the submit's event (`Agent:`, `Model:`, a `Param:` each), so every round keeps its
own and they move to the log with it. All are optional, and one left out reads as unknown. **They are
the caller's claim: nothing checks them.** Flags are the only source, because a subagent inherits its
parent's environment and would record the wrong agent. The delegator knows the agent's name and the
worker its exact model, so every brief has a `record:` line asking for both; an alias such as `opus`
changes meaning over time. Params (8 at most) hold whatever else is known of the run, and 5w gives no
key a meaning. A value that is not 1 to 80 letters, digits or `._:/@+-[]` is refused before anything
is written. While the task is in review, `submit` again at the same commit with a flag corrects what
was said and keeps the rest; a submit at a new commit inherits nothing. `submit`, `review` and `show`
print them while the task is in review; afterwards, `git log refs/5w/log/14` has them.

**A review ends.** An accept, a close without review, or a reopen taking a closed row back moves
the chain to `refs/5w/log/14` and drops the live ref: from there the row is the record. Without
that the last submit would be overlaid straight back over a reopened row, and `refs/5w/review/`
would grow with every task the repository ever had — only the live namespace is read as state, and
it holds what is in flight. The log is history: a new review opens on its tip, so a task's rounds
are one chain, and it is what `audit` measures review by. In a batch the move waits for the commit,
since a refusal on a later line takes the close back and the review is still in flight.

Every read of the queue puts the refs over the file: `review`, `ready`, `next`, `delegate`, `show`
and `ship` see the same `[~]`, `branch:`, `submitted:` and `rework:` they always did (after a
reject, a `branch:` the row itself names wins, so `5w set 14 branch parser/second` moves the task
to another branch; `ship` still refuses the one sent back without `--force`), and `doctor`
notes the rows that are out so a queue reading `[ ]` never looks idle while a branch waits. The
file stays the authority on closure: a `[x]` row is closed whatever a ref left live beside it
holds, and `doctor` says when one was. **The accept is
still a commit** — a row's death belongs on the trunk, where the gate, the archive and everyone
else already read it — and it is where `branch:`, `submitted:`, `via:review` and `reviewed:` land,
so an archived row reads exactly as it did when the submit had committed. `ship` closes the row it
lands, so the common path is two commits per task: the row, then the landing that closes it.

**The ref has to travel.** A review only one clone holds is a review no one else can read, so
submit and reject print the push, and a task's branch should go with it:

```bash
git push origin refs/5w/review/14 faces/header
```

5W never pushes, here as anywhere: `submit` and `reject` print the push rather than refusing for
want of one. Fetching is set up for you — `init` and `update-files` give every remote that lacks it
`+refs/5w/*:refs/5w/*`, once each and idempotently — and `doctor` names one added since, because in
a clone that leaves `refs/5w/*` behind every submitted task reads open. It also reports a ref naming
no row. A queue edited by hand, without the tool, keeps the old path: `[~]` in the file still means
submitted, and `PROTOCOL.md` carries both.

## Accepting by rule

An accept is the owner's word. The owner can instead grant one rule, once, and let 5w apply it:
*reviewed by another session, and the full check passes on the merge into the trunk as it is now*.

```bash
5w grant ~/r/app --check '<jail> make -C {dir} test'      # prints the grant; the owner installs it
5w submit 14                                              # author's session
5w reviewed 14 --at <commit>                              # another session, once it has read it
5w accept --by-rule 14                                    # any session: checks, merges, tests, lands
5w pending                                                # what waits for the owner, in every repository
```

**5w takes nobody's word for it.** The grant is `/etc/5w/grants`, which counts only while root owns
it and nobody else can write it; no variable moves it. Its `path` counts only where no session could
have led it: not through a listed repository's checkout, its recorded worktrees, `../.<repo>` or `../<repo>-wt`,
whose sessions could swap a directory there for a symlink to another repository (a worktree root set
elsewhere is not seen: keep the path out of it). 5w prints it and never installs it: root should not
run a binary your sessions may be able to replace. Which session submitted and which reviewed comes
from the environment variable `session_env` names, written by 5w to the directory `records` names
(and only while the allowlist, `~/.config/5w/repos`, lists the repository), never from the review
refs or the queue, which any session can write. Every session that ever submitted the task counts as
its author. A rejected commit never lands by rule, nor does a branch that moved after its submit,
nor one that holds commits submitted for another task: that task lands first. Run `5w reject` as a
bare call too: a sandbox that hides the grant loses the record. A review is good for one landing, so
what the owner undid stays undone: it takes a new commit, or a new task, and a new review. 5w then
merges the branch into the trunk, checks the merge out under `records`, runs `check` there (`{dir}`
is its path), and lands only the files that passed: new code on the trunk meanwhile refuses, queue
commits do not.

**Three assumptions carry it.** Sessions run in a sandbox that cannot write `records`, and 5w runs
outside it as a bare call, so its environment is the harness's. Without a sandbox a session can
write the records, and the rule stops mistakes, not a forger. **`check` jails what it runs**
(`<jail>`, by absolute path): it runs the branch's code, and the trunk's, both written by sessions;
unjailed, that code writes the records with your account. And two sessions are not two minds: an
author can ask another session to vouch. A subagent has its parent's session, so its review does not
count. [docs/accept-by-rule.md](accept-by-rule.md) lists each piece of evidence and what could
still forge it.

It lands on the local trunk, squashed, and never pushes. The row reads `via:review by:rule`, the
message ends `Landed-by: rule reviewed-and-checked`, and the last line printed undoes it. `>decision`
and `>manual` rows, a change to `.5w.toml` or to a path in the grant's `owner_paths`, and a
repository under `gate_trunk` stay the owner's. An older 5w refuses a close with `by:rule`: raise
`requires` before pushing one. `sudo rm /etc/5w/grants` withdraws every grant.

`5w pending` starts a 5w in each repository of the allowlist (`~/.config/5w/repos`; without one,
only here) and lists submitted tasks with what each lacks for the rule, accepted branches not landed,
and open decisions. Whoever can run it reads those titles, whichever repository they stand in.

## What the gate guarantees

**Every queue change is its own commit on the trunk, and holds nothing else.** The edit is applied
to the trunk's committed file and committed with plumbing — a private index, `commit-tree`, and a
compare-and-swap `update-ref` — then mirrored into the trunk's checkout, wherever that is: its
working file, and its index entry, on top of anything already staged there. A peer's uncommitted row
stays uncommitted; it is never swept into your commit, never makes your command decline, and the
next ordinary `git commit` in that checkout does not revert the queue. An edit whose committed row
already reads so commits nothing but still mirrors into the checkout, fixing a stale working or
staged row (`checkout fixed: #1 matches main`), or moving a peer's staged row in both files
(`checkout updated: #3`). Both working files are written aside (in the git dir, or beside the file
where a rename from there is refused, as across bind mounts) before the commit and renamed into
place after it, the archive first, so a moved row is never in neither: one that cannot be written (a
directory in its place) refuses with nothing committed, and an archive in a directory the checkout
lacks creates it. A queue or archive the trunk tracks as a symlink refuses every queue command,
reads too (read through, a link shows whatever it points at), naming the git commands that put the
file in its place, with the content the trunk tracks where the link leads (rows not committed there
stay there). When that is not a queue, or no file the trunk tracks (one outside the checkout, in
`.git` or ignored), they are instead a checkout of `TASKS.md` alone from before the first-parent
commit that set the link, so a merge that took the link from a side branch restores the trunk's own
rows; by hand when that commit's parent has no such file. Lint flags a commit that makes either a
symlink or points one elsewhere: a retargeted link would aim queue writes at another file. A commit
that turns such a link back into a file is linted against the file as the first-parent history last
held it, not the link's empty reading, so a restore that drops rows is flagged. A link only the
trunk checkout holds refuses too, naming where it points (rows edited through it live there) and the
`rm` and `git checkout` that restore the file, and so does a symlinked directory on the way to
either (`docs` when the archive is `docs/DONE.md`): nothing is committed or written through it.
Every such fix is `git -C <checkout>` with absolute paths, so typed in a worktree it still lands in
the trunk checkout; and `5w ci --branch` reports a queue or archive that is a symlink on the trunk
rather than reading the link as an empty queue. A temporary file or private index a killed run left
in the git dir (`5w-write-<pid>-<n>-<file>`, `5w-index-<pid>`) is removed by the next write, under
the lock. If the checkout cannot take a change the trunk already has (its `index.lock` held, or its
files read-only, as a sandbox mounts them), the edit has landed: it exits 0, since a caller that
reads a failure repeats the edit and an `add` adds twice, and says on stderr which rows were
committed and a fix. A commit that did not land still exits 1. The fix is one command for every
commit the checkout missed so far, the same one `5w doctor` names: it applies the trunk's diff to
the working files and index, each where it is behind. Where a working file is edited by hand a diff
can meet the edit (and `git apply --3way` refuses a file that is not as the index has it), so the
message names a write instead: any 5w edit made where the checkout can be written takes the missed
rows in and keeps the hand edits; both index entries change in one `update-index`, so a failure
leaves neither moved and that diff applies. Left so, the next write usually catches the checkout up
first (`checkout caught up:
#2`): where its index entries are, exactly, the files of a trunk commit since the marker's (with no marker, one of the last ten before the tip), the index takes the
trunk's, and each working row changed since takes the trunk's version unless edited there by
hand.

Until then the checkout's files are behind the trunk, and a marker says so: `5w-behind-<trunk>` in
the git dir, holding the trunk's tip before the first commit the working files missed and after the
last. A write puts both markers down before it moves the trunk and takes them away once the checkout
has the change, so a run killed between the two leaves them to tell. With no marker, a read takes the working file as before and pays one file lookup for the queue and one for the archive, and no git
command, to know it. With one, the working files are compared, byte for byte, with the trunk's versions
from its tip back to that commit and no further, however long the history. Files that are one of those versions
hold no edit, so every command, reads and edits, takes the trunk's committed copy. With a hand edit in either
file (a row added on top of an old copy), both are read as the checkout has them, the archive without the rows
the checkout's queue still holds. The checkout is behind while a row the missed commits changed reads there
otherwise than the trunk has it, and one line on stderr says so: the rows it lacks, which the next write that can reach the
files takes in, and the rows it differs on (an id both took, a row reworded or deleted), which stay as they are and
are named, and the marker kept, until they are settled by hand. A marker whose first commit is not on the trunk's history
(reset, rewritten), or that is garbage or no regular file, is not trusted: the trunk's last 1000 commits are looked through instead, and a file
that is none of their versions is read as it is. An older version put back by hand while no commit
was missed has no marker, and is read as it is, like any other hand edit; put back while a marker stands, it
cannot be told from the miss, and reads as the trunk. `5w doctor` notes files left behind. It also looks
through the trunk's last 1000 commits where there is no marker, for a checkout an older 5w left behind, so it notes
such a hand revert too. The next write that reaches the checkout, or `5w lint --staged`, removes a
marker the checkout has caught up with.

After a missed first archive the checkout reads as above, but its index lacks the archive too, so an ordinary `git commit` there
would take the archive off the trunk (after a later archive, its new rows): `5w doctor` names
what catches it up as well (that diff, or a write), and `lint` (the pre-commit hook, a push) refuses the closed rows it would move back into
the queue. The hook cannot see the commit's subject yet, and a missed archive stages exactly what a
deliberate unarchive does, so a commit the checkout's index missed leaves a marker,
`5w-missed-<trunk>` in the git dir, holding the trunk's tip before and after: the hook reads an
archived row back in the queue as the missed commit, naming the same, only while the marker stands
for the checkout — while a row those commits changed or moved reads, in its staged queue and
archive, otherwise than the trunk has it. Other staged edits do not matter: a row added by hand
over a missed archive is still refused. Once the checkout is fixed by hand (the diff applied, or
the files restored), the marker is left over and a deliberate unarchive staged after passes; its
limit is a row the missed commits archived themselves, which reads as the miss while the marker
stands (`5w lint --staged` before staging that unarchive clears it). A write removes `5w-missed-<trunk>` once the staged copy neither lacks nor differs on a missed row, and so does the hook
(`5w lint --staged`) once it no longer stands. The hook leaves every marker as it is while it cannot take the
queue's lock (a 5w write under way has it), and the next run clears one left over. `5w doctor` names
what catches it up while it stands and notes one left over, removing nothing.

The working files lag the same way, and `git commit -am` stages them. So on the trunk the hook
refuses to commit an older copy of its queue or archive while a marker stands, naming the rows it
would undo and what catches the checkout up: either file, byte for byte, one of the trunk's versions
back to the marker's commit; or a pair edited by hand on top of one, where all that the missed
commits changed on a row (its fields, title, body, place) still reads as before them, whatever else
was edited there: a row reworded in the old copy is refused until its branch, say, is the trunk's.
Where any of it reads as the trunk has it the copy is taken to have caught up, and what reads as
neither tells nothing. So these undoings pass: an old copy brought only part of the way and then
edited, a missed change edited to a third value, and a row added by hand under the id of a missed
`add`, which cannot be told from that row reworded. An old copy that was staged is still known once
the files have caught up: the hook, or a write, then leaves the index's own marker. Where an edit
was staged on an old copy, the fix is to unstage it and let a write take the missed rows in (files
that are plain old copies are caught up first); what is staged that the files lack is named before
that, to be copied there. The limit is an older version, or a
single missed change, put back on purpose over a left-over marker, which reads as the miss: `5w lint
--staged` before making that edit clears the marker, as any commit with the hook does (neither while a
5w write is under way), and `5w set` makes the change without it. A commit that leaves both files alone, one on another
branch, and one with a detached HEAD (a rebase) are not judged by this.

While the queue or archive is in conflict in the trunk checkout
(unmerged, mid-merge), writes refuse until it is resolved and `git add`ed: one would collapse the
conflict to a single entry and leave the markers in the file. `5w doctor` names such a conflict, a git conflict
marker line in either file (outside ``` fences), and an id repeated within the archive as well as
within the queue — duplicates in the archive stop reads just as the queue's do. Writers take a lock, so
parallel `add`s mint distinct ids, and state checks read the committed queue under that lock — a
hand-edited `[~]` in a working copy does not make a task acceptable. A command that names an
uncommitted row commits it; `add` mints past uncommitted rows, so when a higher id is committed
by then, that command refuses rather than commit a reused id, and names the id to renumber it to.

**Closing says how.** `accept` records `via:review`. `done` refuses without the flag its lane
names — `--decided` on a decision lane, `--self` on the rest — so closing an owner decision is never
a reflex. Nothing can check who is typing; the flag makes it a deliberate, recorded act.

**A decision carries its answer.** `5w done 14 --decided the small host, CX23` closes the row with
`via:decided answer:"the small host, CX23"`; `show` and `show --json` print it, and the archive keeps
it because archiving moves the row byte for byte. A bare `--decided` is refused: an answer kept
anywhere else — a questions file beside the queue — takes two writes, and when only one happens the
queue and the file disagree about whether the decision is open. The answer is a field rather than
body text because it belongs to the closure, like `via:`: it is written by the close, read without
parsing prose, and dropped by `open`, which makes the question open again (history keeps the old
answer). The body stays the question — its evidence and any recommendation. `lint` holds hand edits
to the same rule: a decision closed without `answer:`, or an `answer:` on any other row, is a finding.

**Accept is of what was submitted.** A branch that gained commits after `submit`, or was rebased
into anything but the same change (as ship compares it, below), is not accepted until you say which
commit you reviewed (`--at`); a rebase that is the same change is accepted at its new tip. A task
whose branch does not exist is not accepted at all without `--force`, and a closed task's fields
cannot be changed without reopening it — otherwise a closure could be pointed at a branch it never
saw. The one exception is a **re-accept**: `accept <id> --at <commit>` on a row closed `via:review`
whose change has not landed (its branch still there and off the trunk, the row not archived) moves
only `reviewed:` and `submitted:` to the commit you read, in one `accept` commit — what a changed
branch costs instead of reopen, submit, accept (#153). A worker who submits such a row again is
refused with that command, which is the reviewer's to run. Field values are validated
(branch names by `git check-ref-format`, no whitespace or control characters), so no value can
write a second line into the file.

**Ship lands what was accepted.** `ship` compares the exact diff the branch adds now with the one it
added at the reviewed commit — whitespace, modes and bytes included, only blob ids and hunk line
numbers normalised away, and read with plumbing and every diff setting pinned, so a textconv driver,
a `-diff` attribute, `diff.context` or `diff.ignoreSubmodules` cannot hide a change. Not
`git patch-id`, which ignores whitespace and would pass an indentation change made after review. A
line number gives way to a position among identical copies: how many copies of the hunk's lines (its
context and removed lines) start above it in the file it applies to. In a file that holds the same
lines twice, the reviewed hunk moved to the other copy is a different change, while a rebase that
only shifts lines keeps it. The count is taken in each diff's own pre-image, so it pins the copy's
number, not the block: when the trunk has since added a copy above, the change in the same-numbered
copy — which may be the new one, where `git rebase` can put it — still reads as the reviewed one. A
clean rebase passes. A commit added after review, or a rebase that changed the lines next to the
change, does not: what lands is exactly what was read, so changed context is a fresh look. The look
is one step — the refusal names the `git range-diff` to read and `accept <id> --at <branch>`, then
ship. A refused `--sync` puts the branch back where it was, so its refusal names the rebased commit
instead, and `ship --sync` after accepting it: a reviewed commit that is not on the branch is judged
after the rebase, not before. The check runs before anything rewrites the branch, and again after
the rebase. A stacked branch was reviewed on top of its parent; once the parent has landed, the
change compared is what the branch added on top of the parent's reviewed commit — allowed only when
that parent's branch is gone and the trunk holds the parent's version of every path the parent
changed.

**With `gate_trunk`, code reaches the trunk only as a recorded landing of an accepted change.** What
it proves is that each landing has an accepted row in the queue and matches that row's reviewed
change on the server — not that anyone but the pusher reviewed it: whoever may push queue accepts
can accept their own change. Ship's check runs where
ship runs; a plain `git push origin main` of commits nobody shipped skips it. So with `gate_trunk =
true`, ship follows each fast-forward with a *landing record*, an empty commit on the trunk:

```
chore(tasks): land #11

Landed: <trunk before>..<what landed>
Change: <the change id ship compared>
```

Where ship closes the row it landed, that close **is** the record — one commit, not two: the same
body under the subject `chore(tasks): accept #11`, differing from what landed in the queue files
alone. The server holds it to every check below, and reads the row it names from its own tree, so
the accept it carries is the accept the record stands on. This is why a squash does **not** fold
the close into the landing under the gate: a record names its own parent in `Landed:`, and a commit
cannot name itself. Gated, the close stays the commit after the landing, which is the commit the
server is asking for — and so a gated ship fast-forwards unless told `--squash` (#140, below).

and `5w ci --ref refs/heads/<trunk>` — the pre-receive hook, a push job — reports every commit the
push brings to the trunk that no record in the push covers. The record is where to look, not
evidence: the server recomputes everything from the pushed objects, and `Change:` is for a reader.
A record covers every commit in its `Landed:` range only when its one parent is the range's end and
its tree that parent's (it adds nothing), the range's start is an ancestor of its end, every commit
in the range is new in this push (a start reaching back over what the trunk already has could make
"the trunk plus #1" out of taking a later landing back out), the queue at
the record holds its task `[x] via:review` with a `reviewed:` commit the server has, and the range
adds exactly what that commit added over the range's start — or, for a stacked branch, over a
landed parent's reviewed commit, by the rule above (the parent's branch may still be on the
server). So a record naming another task, a wider or narrower range, or a change no accepted row
records covers nothing; a hand-written one (`git commit --allow-empty`), for a landing made without ship,
passes on the same terms. How it landed changes nothing here: the range is what landed,
compared with the review as ship compared it, and several ships pushed at once are several records.
Rebasing the trunk over a record (`git pull --rebase`) breaks it, since its range names the old
commits; merge instead, or ship again.

- **Needs no record:** a commit that changes only the queue and archive, or nothing; a two-parent
  merge whose tree is the clean merge of its parents (`git merge-tree`) outside those files. The
  commits a merge brings in are judged themselves, under the merge's setting.
- **Which commits:** every one a push brings when the trunk it moves has `gate_trunk = true`, and
  in a push that enables it, those whose first parent's `.5w.toml` has it (a config that does not
  parse is read as the newest one on its first-parent line that does, and as on when none does; one
  the config rejects counts as on unless it says `gate_trunk = false`). History from before the
  enabling commit, and that commit, pass as they are;
  a branch from before it is still new to the trunk, and turning the gate off is a gated change. A
  record counts for the judged commits it covers even when itself not judged (a push that turns
  the gate on, then off, lands the gate-off commit under a record made after it).
- **The reviewed commit must be on the server.** Shipped as reviewed — a gated ship's default, a
  fast-forward — it is what landed, and a plain `git push origin main` carries it. After `--sync`
  or `--squash` it is not on the trunk: keep its branch pushed, or push it with the trunk
  (`git push origin main <sha>:refs/5w/reviewed/11`) — ship names it, and the push without it is
  refused naming the ref.
- **Only a `via:review` row lands under the gate.** `--force`, or a task closed without review,
  records no landing, and the push is refused. A row `--force` leaves submitted authorises nothing
  either: a record naming a row that is not `[x] via:review` is one the server refuses, and the
  trunk it reached could then not be pushed at all.
- **The trunk cannot be deleted or rewound** under the gate: a push re-creating it would have no
  trunk to be judged against, and a force push to an older commit judges nothing, drops landings the
  server has, and can reset to before the gate was on. A trunk update whose old tip is not below the
  new one is refused when the old tip has `gate_trunk` on (read as above). Turn
  the gate off through a shipped change first.
- **The accept may ride in the same push.** The server never asks that an accepted row predate the
  push. It reads the row at the record, out of the push's own objects, so one push may carry the
  submit, an accept naming the pusher's own commit, the code, a matching record and
  `refs/5w/reviewed/<id>` together, and pass — written by hand for a landing made without ship as
  much as written by ship, which makes the accept the record itself. That is the boundary, not a
  hole in it: `gate_trunk` ties code on the trunk to an accepted row and to nothing about who wrote
  that row. A second pair of eyes is bought elsewhere — by who may push the trunk at all, by a
  forge's required approvals, by a server hook that judges who signed the accept.
- **What it does not check.** Who reviewed: who may push an accept is the queue's own trust (see
  *Forge events*). A forge's merge button records no landing; its
  push job goes red after the fact, which only a server hook prevents. Coverage is of the range's
  net change, as ship's check is, and one accepted change may land more than once.

**Ship refuses before it acts**, naming the fix: trunk or perennial branch; a row nobody submitted,
or more than one row still `[~]` on the branch; stacked on an unshipped parent (ship the bottom
first; children are reparented after); behind the trunk by anything but queue commits (use
`--sync`); a branch a rebase (`--update-refs` included) or bisect in any worktree is working on
(finish or abort it first; `--force` does not skip it); a trunk mid-rebase, which could not finish
once the trunk has moved (a queue edit refuses then too, a bisect of the trunk stops neither); a
dirty branch worktree (files only inside a submodule: it names the submodule); tracked changes in
the trunk's checkout (uncommitted queue rows excepted). Untracked strays do not block it.

**A `--sync` that conflicts is aborted**, the branch as it was. Where `5w wt rebase` can run
(hardened, in a worktree it acts in, with no hook, driver or signing it refuses, nothing stacked on
the branch, the task not archived) the refusal names the commands that resolve it, in order:
`5w reject` or `5w open`, `5w wt rebase`, its `--continue`, `5w submit`.
Elsewhere it says to rebase by hand in the worktree. With another branch stacked on this one that is
the owner's to do, outside any sandbox, since no 5w command moves both: this branch first, then each
one on it with `git rebase --onto <branch> <this branch's old tip>`, which the refusal spells out,
and so on up the stack, each from its parent's old tip. Then submit each again, or
`5w accept <id> --at <branch>` an accepted one.

**Behind by queue commits alone, ship syncs itself.** A branch carries no queue changes, so
replaying it over an accept, an archive or another task's row can conflict with nothing (its own
submit no longer moves the trunk at all). Ship says the trunk is ahead only by
queue commits, rebases, and verifies the change again afterwards as `--sync` does. Behind by code,
it still refuses and names `--sync`: that replay is one to ask for.

**Removing a worktree deletes its gitignored files**, so ship lists them and refuses — an
extraction's output or a local database dies silently otherwise. Symlinks `wt` made and anything in
a directory `worktrees.disposable` names (default `node_modules`, `target`, `.next`) are exempt: a
bare name is a directory of that name at any depth, an entry with a slash (`app/build`) one path
from the worktree's root. A file so named, or a sibling like `app/build2`, is still listed.
`--discard-ignored` accepts the loss. A sandbox's empty placeholders are passed over (*Worktrees*,
below).

**The trunk moves first.** The fast-forward to what lands happens before the worktree is removed or
the branch touched, so a fast-forward git refuses leaves everything exactly as it was. Where git
refuses it and the trunk checkout's queue is behind the trunk (it missed a queue edit), the refusal
gives git's reason and what catches the checkout up, not git's advice to commit the file, which
would undo that edit. Only where a row reads as neither side has it is a commit the way on, once it
is settled by hand.

**Ship squashes unless told `--ff`.** By default what lands is one commit: the branch's tree, its
message composed from the branch's commits (or `-m`), and — ungated — the row's close in it, so the
cheap shape is the one typing nothing gets (#138). A one-commit branch is rebuilt the same way when
there is a close to fold; with nothing to fold it lands as it is. `--ff` (or `--no-squash`) lands
the branch's own commits by fast-forward and closes the row in a commit after them — for a branch
whose commits are meant to be read one by one on the trunk.

**Under `gate_trunk` the default is `--ff`** (#140). The squash earns its place by folding the close
into the landing, and a gated close cannot fold (a record cannot name itself, above): squashed, a
gated task still costs the trunk the landing and its record, saving only the branch's extra
commits, while it leaves the reviewed commit off the trunk — so the trunk's push is refused until
that commit is pushed too. Fast-forwarded, what landed *is* the reviewed commit, and a plain push of
the trunk goes through. `--squash` (or `-m`) still squashes under the gate, and ship prints the push
it then needs.

**A squash cannot revert the trunk.** The squash commit is built from the branch's own tree and
parented on the trunk _sha_ the branch was just verified against — never on the trunk by name, which
is how a `reset --soft main` after main moved once deleted a row from the queue.

**A squash closes the row in its own landing.** The squash is a commit `ship` builds, so the
accept's queue edit goes in its tree rather than in a commit after it: a task costs the trunk one
commit, the `chore(tasks): add` that started it, and the landing is its close (#36, #136). A plain
fast-forward cannot do this — it lands a commit that already exists, and a branch carries no queue
changes — so `ship --ff` keeps the two, and so does a gated one (above). `5w lint` allows exactly
this shape and no other mixture of queue and code: one row, open or submitted to `[x] via:review`
with `reviewed:`, no other row touched, and nothing but the queue files different from the tree
`reviewed:` names — so a close cannot ride in beside code that is not its branch's. And `reviewed:`
has to be what the row's own review submitted (or that change rebased), read from
`refs/5w/review/<id>` or the `refs/5w/log/<id>` ship ends it into: otherwise a row could close
beside any commit with the right tree. The squash leaves the reviewed commit off the trunk, so a
server's pre-receive (or a clone fetching only the trunk) can check the fold only with that log,
which carries the reviewed commit too — after a rebase, the rebased commit the close records, on a
`land` event ship writes before the review ends (#162). `ship` prints the push —
`git push <remote> refs/5w/log/<id> && git push <remote> <trunk>`, with a `--` before a remote whose
name starts with a dash, the log first, since a hook sees only refs already there — and a push
without it is refused naming the ref. `<remote>` is the trunk's `branch.<trunk>.remote`, else
`remote.pushDefault`, else the only remote with a url (a remote without one is never named); with
none of those the hint is left out, here and on `submit`. Where `ship` cannot fold a close lint
could check (a branch that landed under another task's change), it closes after the landing as
before.

**`--sync` replays only the branch's own commits.** A child of a parent that landed squashed — the
default — or was rebased as it shipped, still holds the parent's old commits, which are not on the
trunk; replaying them onto the trunk that has their change conflicts with itself. So when an
accepted parent has landed (by the rule above: its branch gone, the trunk holding its version of
every path it changed), `--sync` runs `git rebase --onto <trunk> <parent's reviewed commit>`. For a
parent rebased as it shipped, its row's `reviewed:` is the rebased commit, which the child does not
hold; the cut is then its `submitted:`, if the trunk holds that one's paths, or if it is the same
change as the reviewed one and the trunk holds that one's (landed with `--ff`, that is the last
commits up to the reviewed one, as many as were submitted; a merge among them, or one the rebase
dropped as already on the trunk, makes them differ, and nothing is cut). Nor is anything cut once the
trunk has changed those paths again, by another branch of the stack too: a third branch on two that
edited one file may be refused as another change, to be read again and accepted `--at` its new tip. The
reviewed commit is the parent's last known tip that the queue itself records, and the one the gate
compares the child against; with no such parent the rebase is a plain `git rebase <trunk>`. The gate
runs after the rebase as before, so cutting away a parent can never land less, or more, than was
reviewed. The child's close still folds into its landing: `lint` measures the child's submitted
commits from that same cut — the reviewed commit of a parent the queue records as landed, below
the submitted tip, its paths held by the trunk — so what it trims is only code the trunk already
has, and a row still cannot close beside code it never submitted.

`--force` overrides the review gate only, never a safety check.

## Without the tool

[PROTOCOL.md](../PROTOCOL.md) is the spec the binary implements, written as instructions: the row format,
each edit and what it must carry, and the commit rules. `5w init` copies it into the repo, so a
contributor or agent without `5w` edits `TASKS.md` by hand and gets the same result.

Review is the one place the two paths differ in where they write, not in what they mean: the tool
keeps a submit and a rejection on the task's review ref (*Review on a ref*), and by hand they are
`[~]` and `rework:` in the file, as they always were. 5W reads both — a row's ref when it has one,
the row itself otherwise — and `lint` still judges the hand path's transitions.

Hand edits are checked, not trusted:

- **`5w lint`** compares the queue before and after — `--staged`, one commit, or a range — and
  judges every row that changed by its transition: `[ ]→[~]` carries `branch:` and `submitted:`,
  `[~]→[x]` carries `via:review` and `reviewed:`, a close carries its lane's `via:`, a reject its
  `rework:`, and nothing else gains one. A `submitted:` or `reviewed:` written or changed is a full
  sha (a 12-digit prefix passes only in a submit or accept commit, as releases through 0.1.3 wrote
  them); a prefix is read only while it names exactly one commit, and one under 7 digits never.
  Closed rows are immutable except to reopen, reflow (`split`) or archive, and an archived row moves
  back to the queue only unchanged, in a commit whose subject names each
  (`chore(tasks): unarchive #4`, or several joined by `, `) and that changes no row — how an
  archived row is reopened, which is what `reopen` of one names; no row is deleted, no id reused and
  none in both files; a queue edit is its own commit on the trunk. A merge is judged by the tree it
  makes against its first parent (the trunk's side). A row it holds as another parent does passes
  when the first parent left that row as at one of their merge bases (all of them: a criss-cross
  history has several) — a feature merged into the trunk carries the trunk's queue, the trunk merged
  into a feature brings rows the feature never touched. A row both sides changed is a resolved
  conflict, merged field by field against a merge base: a field neither side changed keeps the
  base's value, one a single side changed takes that side's, one both changed takes either's. The
  result is then judged as a change from the parent whose state it keeps (the first parent's when
  both), so a closed row gains no field and an open one no `via:`. Taking a row whole from the side
  discards the trunk's edit and is refused — except a close, which wins over edits the other side
  made while the row was open. The first parent's row whole always passes: it is no change to the
  trunk, as `lint --staged` sees it. A merge trusts what its sides' own commits did: a range lint
  judges those inside it, and a hand edit on a side outside the linted range goes unseen. A row no
  parent holds is an add, judged as one — two clones that both added an id renumber one past both
  sides' highest. Any other change (a row dropped, a row neither side changed edited in the
  resolution) is judged against the first parent and flagged as a queue edit inside a merge.
  `lint --staged` judges a merge being committed the same way, so the pre-commit hook and a range
  lint in CI agree. A single edit's subject (`chore(tasks): set #4 level 1`) names the only row its
  commit may change, and a batch's names exactly the rows it changes; a line rewritten to read the
  same is no change. Every commit `5w` itself makes passes it — a `reject` commit may gain `rework:`
  from any state, as releases through 0.1.3 rejected unsubmitted tasks, and a `set` to the value a
  row has (which now commits nothing, and says so, unless it moves the row to its lane's section or
  fixes the checkout's copy) may rewrite its row's line — and the test suite lints its own history.
- **`5w hook install`** (also run by `5w wt setup`) adds a pre-commit hook running `5w lint --staged`.
  It judges a queue commit under the `.5w.toml` the trunk commits, as `ci` does — not the trunk
  checkout's working copy or the staged one, so an uncommitted lane edit does not let a close skip
  the review the committed config asks for: commit the config change first, on its own. Nor does
  an uncommitted `trunk` edit: the trunk is the one the committed config names. `5w lint
  <rev>` and `<from>..<to>` in a checkout judge under that committed config too, and so do the queue
  commands and `audit`: lanes and their kinds (`add`/`set` validation, `delegate`, `done`'s close),
  `default_lane`, `commit_prefix`, sections, the queue and archive files and the trunk they commit
  to — as do the texts a brief prints, and `audit`'s doctor block — and `ship` and the `wt`
  commands: the queue and archive they read, `commit_prefix`, `require_task`, `gate_trunk` and the
  `worktrees` settings (`wt path` reads none). `5w doctor` reads
  the checkout as it stands. While the trunk checkout's copy differs from the committed one, these
  commands say so (on stderr, or on a refusal's line) and `doctor` notes it; a queue file only that
  copy names is refused with the fix, committing `.5w.toml`, not `init`. A trunk that commits none,
  or one that does not parse, is read under the checkout's.
  Where `5w` is not installed the hook lets the commit through with a warning to follow
  PROTOCOL.md; `5w lint <range>` catches what that let through, later.
  `hook install` writes only where there is no hook or 5w's own: a hook it cannot read, a FIFO or a
  directory is refused, and any other hook, text or not, is left as it is. The new hook is written
  beside the old one and renamed over it, so an install cut short leaves what was there. `doctor`
  notes a 5w hook that is not executable, which git skips, and one it cannot read; `update-files`
  and `hook install` mend the former. A hook holding 5w's mark (`# installed by 5w`) is 5w's and is
  replaced whole, so a check of your own belongs in another file.
- **A hook's environment.** git runs a hook with `GIT_DIR` set in a linked worktree and
  `GIT_INDEX_FILE` set for every commit — for `git commit -a` or `git commit <path>` a temporary
  index holding what is being committed. `lint --staged` reads that index. Every other git call 5w
  makes names its directory and clears `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`,
  `GIT_INDEX_FILE` and `GIT_NAMESPACE`, so a call in another worktree reads that worktree, not the
  hook's; `GIT_OBJECT_DIRECTORY` and `GIT_ALTERNATE_OBJECT_DIRECTORIES` are kept only inside a
  pre-receive quarantine, where the pushed objects are. A `GIT_DIR`, `GIT_WORK_TREE` or
  `GIT_COMMON_DIR` naming another repository than the one 5w runs in is refused.
  The git 5w runs also does without `GIT_CONFIG` (which redirects every `git config` read and
  write), `GIT_CONFIG_COUNT` with its `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>`,
  `GIT_CONFIG_PARAMETERS` (which git itself exports to a hook when the commit ran with `-c`),
  `GIT_EXEC_PATH`, `GIT_EXTERNAL_DIFF`, `GIT_SSH`, `GIT_SSH_COMMAND`, `GIT_ASKPASS`, `GIT_EDITOR`,
  `GIT_SEQUENCE_EDITOR`, `GIT_PAGER`, `GIT_TEMPLATE_DIR` and every `GIT_TRACE*` (each names a file
  git appends to): settings passed that way are not honoured, but for one. A `safe.directory`
  passed through `GIT_CONFIG_COUNT` (as a sandbox does for a checkout another user owns) is handed
  back to git with `-c`: it only lets git open a repository, and runs nothing. Without one, such a
  checkout is refused naming `git config --global --add safe.directory <path>`. That narrows what
  the environment reaches, it does not close it: git still reads the global config `HOME`,
  `XDG_CONFIG_HOME` or `GIT_CONFIG_GLOBAL` names and the system one, as an identity or signing setup
  needs. Revisions, branch and path names reach git after `--end-of-options` (and paths after
  `--`), so one that starts with `-` is a name, not a flag; where a command takes no
  `--end-of-options` the value is the argument of an option, or never starts with `-`. A queue
  row's `branch:` that is not a branch name is no branch at all, and no title may hold such a word;
  `wt new`, `wt add`, a `--from` parent and `submit` take only a name a `branch:` field could hold.

A hook is a convenience, not a gate: `--no-verify` skips it. When adopting 5W on an existing queue,
lint from the adoption commit onward — earlier rows predate `submitted:` and `reviewed:`.

## CI and servers

One command holds every check, and takes everything as arguments — no forge's variables are read, so
the same command runs under any CI, in a server hook, and by hand:

```
5w ci --base <old> --head <new> --ref refs/heads/<name>   # a push
5w ci --base <old> --head <new> --branch <name>           # a change request into the trunk
```

`ci` prints its usage only when `help`, `-h` or `--help` comes first. One further on that is no
flag's value is refused, and so is a flag whose value is another flag's name: an unquoted empty
variable does not turn a check into a pass.

- **A push to the trunk:** every commit in the range is linted as landing on the trunk, and under
  `gate_trunk` each one that adds code is covered by a landing record (*What the gate guarantees*).
  A new tip whose `.5w.toml` the config rejects is refused, naming its line and error (a `requires`
  newer than the checking 5w: upgrade that 5w): landed, it would make every later push fail.
- **A push to any other branch:** its commits carry no queue edits. Commits the trunk already holds —
  brought in by `git merge <trunk>` — are the trunk's and are not judged again. The trunk they are
  judged against is the server's before the push: a hook cannot know whether git will apply a trunk
  update in the same push (a non-fast-forward, an `update` hook), so push the trunk first, then a
  branch that merged its new tip. That holds for a new server too: `git push origin main feat` into
  an empty repository judges `feat` against no trunk, and git can still refuse the trunk's creation
  after the hook (an `update` hook), so the trunk's queue commits read as
  `feat`'s and the push is refused, naming the fix — push `main`, then the branches.
- **A change request:** no queue edits, plus the ship check — an accepted task names the branch, and
  what the branch adds is exactly what was reviewed (a clean rebase passes). The check is red until
  the task is accepted; re-run it after `5w accept`.
- **A plain range** (neither `--ref` nor `--branch`): every commit in it carries no queue edits,
  whether or not the trunk holds it.

A missing or all-zero `--base` means the merge-base with the trunk. The checkout needs full history
(`fetch-depth: 0` on GitHub Actions, `GIT_DEPTH: "0"` on GitLab, as the examples in `ci/` set): in a
shallow clone the branch's tip reads as a commit adding every file and merge-bases go missing, so a
check there refuses, naming the fix, instead of reporting findings a full clone would not.
`--head`, `--base` and `--trunk` must each name one commit: a negation such as `^HEAD` or a range is
refused, not read as an empty range that passes having checked nothing, or as a trunk with an empty
queue that passes an unreviewed branch (`accept --at` and `audit --since` refuse it too). Without
`--trunk`, the trunk is `refs/heads/<trunk>`, else `refs/remotes/origin/<trunk>` — over a broken
trunk config, the tip of the branch it was read from (the pin, or the branch guessed for it), not a
trunk it names. The queue file, archive and `require_task` a `--branch` check reads are that
commit's (a broken one's names, with `require_task` on unless it says `false`), not a stale local
branch's or the checkout's own `.5w.toml`, as is whether its config broke renaming the queue or archive
in place — refused with the repair, not read as no task. Its summary names that trunk.

| Where                                                                           | How                                                                                                                                                                                                                                  |
| ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Any git server you run — bare repo over SSH, Gitea, Forgejo, self-hosted GitLab | `5w hook install pre-receive` in the bare repo ([ci/pre-receive](../ci/pre-receive)). A real gate: bad pushes are refused. Without `5w` on the server it refuses rather than waves through (`git config 5w.allowMissing true` to relax) |
| GitHub, Forgejo, Gitea Actions                                                  | [ci/github-actions.yml](../ci/github-actions.yml)                                                                                                                                                                                       |
| GitLab CI                                                                       | [ci/gitlab-ci.yml](../ci/gitlab-ci.yml)                                                                                                                                                                                                 |
| Anything else                                                                   | map its before/after SHAs, ref and change-request branch onto the flags                                                                                                                                                              |

A change request's check reads the queue and `require_task` at the default branch, whatever branch
the change request targets: the examples pass `--trunk refs/remotes/origin/<default branch>`
(`github.event.repository.default_branch`, `CI_DEFAULT_BRANCH`), never the target branch — its
author picks that, could point it at a branch with a weak or fake queue, and can retarget after the
check passed — nor the change request's own `.5w.toml`. So the forge's default branch must be the
trunk; a change request into any other branch is checked against the default branch's queue too. A
`--trunk` naming a branch (`refs/heads/<name>`, `refs/remotes/<remote>/<name>` or a short form) whose
`.5w.toml` names another trunk is refused in one line naming both — make that trunk the forge's
default branch, or pass `--trunk` for it — rather than read a queue that is not the trunk's; a sha
is not compared. The head checked is the change request's own tip: GitLab's merged-results
pipelines run on a merge into the target, whose commits the trunk lacks (a stacked change
request's parent) would read as the branch's, so the example passes
`CI_MERGE_REQUEST_SOURCE_BRANCH_SHA` when GitLab sets it.

**Which branch is the trunk on a server.** `FIVEW_TRUNK`, else `git config 5w.trunk`, else the
branch the bare repository's `HEAD` names (then `git-town.main-branch`, then `main`); `.5w.toml`'s
`trunk` read from that branch has the last word, except over a pin (`FIVEW_TRUNK` or `5w.trunk`): a
committed rename must not move the gate off the branch the server guards. A push to the pinned trunk
whose `.5w.toml` names another trunk is refused, naming both and the pin to change (`FIVEW_TRUNK`
when that is the pin, since `git config` cannot outrank it) — renaming the trunk on a server is its
admin's step. `5w hook install pre-receive` records `5w.trunk` when it is unset or empty (a
re-install too), from `FIVEW_TRUNK` when that is set, else from `HEAD` (a config that cannot be
written is refused before the hook is written; a 5w hook that not everyone who can read it can run,
which git ignores for those who cannot, is made executable again by the install) — set it by hand if
the trunk is renamed. `HEAD` itself is no pin (a stale one would refuse every push): while
`gate_trunk` is on and nothing pins the trunk, every push warns, naming `git config 5w.trunk
<HEAD's branch>`, and a push to `HEAD`'s branch whose `.5w.toml` renames the trunk away from it is
refused, landed or not. A server with branches but no
branch of that name refuses every push to another branch, naming `git config 5w.trunk <name>`: a
wrong guess would judge no push as landing on the trunk. A pushed ref that is a symbolic ref (an
alias left by a rename) is judged as the branch it points at.

**A trunk whose `.5w.toml` broke** (landed with the hook off, or from before this check) does not
lock the server: `5w ci` refuses every push naming the error and the fix — push a commit that fixes
`.5w.toml` to the trunk, or upgrade the server's 5w when the config `requires` a newer one. A push to
the trunk whose new tip commits a config that parses (or none) is the repair, judged under that
config — except the queue file, archive and commit prefix, which the gate tells queue edits and
landings by: those come from the broken config where it says them, so a repair cannot call its
code the queue. Broken past parsing, it says nothing: they and `gate_trunk` come from the newest
config on the trunk's first-parent line that parses (defaults, gated, when none does), so a trunk
gated before the break stays gated. A config the parser reads but rejects counts as gated unless it
says `gate_trunk = false`. Under the gate the repair needs a landing record like any code. A
broken config naming a trunk an unpinned server has no branch for names the pin instead:
`git config 5w.trunk <HEAD's branch>`, then the repair. A server cloned after the break still installs
the hook: `5w hook install pre-receive` notes the broken config and that only the repair will be
accepted (`5w hook install` in a checkout still refuses — fix the file there). A checkout's
pre-commit hook takes the repair commit the same way: while the trunk's `.5w.toml` does not parse
(committed so, even when the checkout's copy is fixed),
`5w lint --staged` refuses a commit whose staged `.5w.toml` does not parse either, naming the fix,
and judges one whose staged config parses (or is absent) under it — so the repair can be committed on
a branch in its worktree. It must keep the queue file, archive and commit prefix the broken config
gives (rename in a later commit) — but for a break that renamed the queue or archive in place,
below — and its queue edits are checked as any.

In a checkout, the repair goes through the queue like any change. When the trunk's committed
`.5w.toml` is what is broken (not an edit in the trunk's working copy), the queue commands, `wt` and
`ship` read the newest config on the trunk's first-parent line that 5w accepts, with the trunk,
queue file, archive and commit prefix as the server reads them (from the newest config that parses,
even one 5w rejects; a name it does not give is the default), and `gate_trunk` and `require_task` on
unless the config says `false`; they note on stderr that the trunk's config is broken — upgrade 5w
(the key may be a newer one's), or ship the repair; for a name 5w refuses, edit it and ship that. So
`add`, `wt new`, `submit`, `accept` and `ship` land the reviewed repair with its landing record, and
one push of the trunk (with `refs/5w/reviewed/<id>` when the server lacks the reviewed commit) takes
it. `ship` judges what would land — the branch merged onto the trunk — and refuses it unless its
`.5w.toml` parses (or is gone) and keeps the trunk's queue file, archive and commit prefix (rename
in a later commit): a branch from before the break, which still commits the old config, is not a
repair; a repair whose merge conflicts with the trunk lands nothing, and is refused naming the
rebase onto the trunk. `ship --accepted` ships the repair first and stops after it, so the trunk is
pushed with the repair alone. `lint` (but for the repair commit, see `lint --staged`), `audit`,
`doctor`, `hook`, `update-files` and a `requires` newer than this 5w still refuse on the broken
config. A break that renames or drops the queue file's name while the file stays put has no such
path: the server wants the landing record in a file the trunk lacks. Queue commands then refuse
naming the broken config and both names; the repair is a `.5w.toml` that parses with the old `file`,
committed on the trunk and pushed — under the gate by an admin, past the server's hook, which
refuses that push naming this step, since no landing record can cover it. A break that renames the
archive while the file stays put is refused the same way, by queue commands, ship, the server's
landing check and a forge's `5w ci --branch` alike (not blamed on the task), with the old `archive`
as the repair: read as empty, its closed tasks would drop out, their ids be reused and their
accepted rows stop authorising a ship. The repair restores, from the trunk's last config that
parsed, each of `file` and `archive` the trunk's tip holds nothing under by its broken name but
holds under the old one, and then `commit_prefix` too; a name whose file moved with it stays. The
refusals, the server's included, name every one of them; the pre-commit hook takes that repair, and
no other name. One giving back only some of them is refused naming them all, by the hook and `ship`,
not told to keep the rest; `ship` of a branch holding the whole repair refuses naming the same admin
push, not a rename.

A forge's check is judged the same way: `5w ci --branch` on a change request whose head commits a
config that parses (or none) runs the ship check under that config, with the trunk's queue file,
archive and commit prefix as above, and `require_task` read from the trunk like `gate_trunk` (on,
unless the trunk's config says `false`) — so the change request that repairs the config can pass
its required check, and one that renames the queue or drops `require_task` gains nothing. Any
other `--branch` is refused naming the fix: fix `.5w.toml` on the branch, or on the trunk. Off a
server, that trunk — for a push job's `--ref` too, a deletion of it included — is the branch the
config was read from, not one the break names. `--event
submit|accept` stays refused until the trunk is repaired: an event writes the queue with every
setting but those few at its default, and a server whose `5w ci` guards the trunk refuses the queue
commit anyway, as a push that does not repair it.

The wrappers install exactly the version the project pins (see *Staying current*), verified —
[ci/install-5w.sh](../ci/install-5w.sh), inlined.

### Forge events

A change request can drive the queue itself: opening it submits its task, an approval accepts it.
A job maps its forge's events onto two generic transitions:

```
5w ci --event submit --branch <name> --head <tip>                 # opened, or pushed to
5w ci --event accept --branch <name> --head <tip> --at <reviewed> # approved
```

The task is the one unclosed row naming the branch; `--task <id>` names one when no row does, and is
refused when that row names another branch. Each event is the ordinary `submit` or `accept`, with
every check. A submit writes `refs/5w/review/<id>` and names no agent or model, since the change
request's text is its author's (a later `5w submit <id> --agent …` adds them); an accept commits to
`refs/heads/<trunk>` and moves the review to `refs/5w/log/<id>`. So the job fetches the trunk as a
local branch first (`git fetch origin +main:main`), fetches the review refs with it, and **pushes
back itself** what the event wrote: 5w never pushes. The templates push a review ref the events
created or moved before the trunk, since a server's pre-receive sees only refs already there, and an
ended review (the log, and the live ref's deletion) in one `--atomic` push with the trunk, so a
refused trunk leaves the review live rather than ended.

```bash
5w init                            # sets +refs/5w/*:refs/5w/* on every remote that lacks it
git push origin refs/5w/review/14  # after a submit or a reject
```

`5w init` and `5w update-files` set that refspec, so a fresh clone needs no raw git for it;
`5w doctor` names a remote added since whose refspecs leave the review refs behind — in that clone
every submitted task reads open.

- **What is accepted** is `--at`, the approved commit, and only when it is `--head`, the change
  request's tip now, and contains the submitted commit. A push after the approval needs its own. The
  ship check (`5w ci --branch`) then passes on that change and nothing else.
- **Re-runs are no-ops.** Submitting at the recorded commit, accepting at the recorded reviewed
  commit, or either on a closed task prints one line and exits 0. A push after submit leaves the row
  as it is; review reads the drift, and the approval names the commit. A re-run at a head that was
  rejected does not resubmit it; a new commit does. A branch no task names is a note, not a failure
  — the change request's check fails it under `require_task`.
- **Races.** Events in one clone are serialised by the queue lock and a compare-and-swap; jobs in
  separate clones race at the push, and the second is refused as non-fast-forward — a review ref
  as much as the trunk, since each event chains onto the one it read. Fetch again, dropping the
  local commit or ref, and re-run the events; the wrappers retry three times.
- **Signing.** A queue commit is signed when the runner's git config asks for it (`commit.gpgsign`,
  `user.signingkey`). A runner usually has no key, so event commits are unsigned; where the trunk
  requires signed commits, give the job a key or leave events to people.

**Trust rules.** 5w cannot tell who approved or who runs it; the wiring around it must.

1. **The job that edits the queue never runs code from the change request.** A forge runs a change
   request's pipeline from the change request's own copy of the CI file, which its author can edit to
   accept anything. So the check on the change request stays read-only, and submit and accept run
   in a separate job defined on the default branch. That job checks out nothing from the change
   request and reads none of its files — not its `.5w.toml`, not its `requires`: its 5w version is
   pinned in the job (`FIVEW_VERSION`, which `ci/install-5w.sh` also honours) and must be a release
   that has `ci --event` — the templates name 0.1.4, the first one planned to; check before enabling.
   The change request's commits are fetched as objects only.
2. **Whatever wakes the job is not evidence.** It reads the change request again from the forge's
   API: open, into the trunk, from the repository itself (not a fork), and its current head. An
   approval counts only if it is of that head, and from someone with write access by the API's
   permission check (not a display field such as `author_association`) who neither opened the change
   request nor authored or committed any of its commits. Any outstanding "changes requested" blocks
   it.
3. **The push credential belongs to that job alone.** A token allowed to push the trunk lives in an
   environment only that job uses, restricted to the default branch. Never give the forge's general
   job token (`GITHUB_TOKEN`, `CI_JOB_TOKEN`) push to the trunk: every writer's pipeline holds it.
   Each token reaches only the git command that needs it, through its environment — never its
   arguments, and never stored in the clone. Nobody but owners may set pipeline variables: one that
   overrides the API or server address would send the token elsewhere.
4. **Forks are done by hand**, and a fork's pipeline must never run with the parent's secrets.

The wiring follows them:

- **GitHub:** [ci/github-actions.yml](../ci/github-actions.yml) is the read-only check
  (`contents: read`). [ci/github-queue-events.yml](../ci/github-queue-events.yml) runs from the default
  branch on `workflow_run` of it (the change request into the default branch, when the run lists
  several), reads the reviews, the commits and the approver's permission from the API, fetches with
  the read-only `GITHUB_TOKEN` (so a private repository works), pushes with `FIVEW_PUSH_TOKEN` (a
  GitHub App or fine-grained token) from the `5w-queue` environment, and re-runs the check after an
  accept. Its author and committer check cannot see past two limits, so it does not accept then
  (accept by hand): a commit whose author or committer is no GitHub account has no login to exclude,
  and the API lists at most 250 commits of a change request.
- **GitLab:** the `5w` job in [ci/gitlab-ci.yml](../ci/gitlab-ci.yml) is the read-only check. The
  `5w:queue-events` job runs on a schedule on the default branch, reads merge requests and approvals
  from the API, and pushes with `FIVEW_QUEUE_TOKEN` from the protected `5w-queue` environment. GitLab
  records who approved but not which commit, so it refuses while approvals survive a push, and counts
  an approval only if given after the current head last arrived (the merge request's latest version
  with that head, so a force-push back to an earlier head does not revive an older approval). It
  also reads each reviewer's state, since `detailed_merge_status` names only the first failing
  check: a reviewer's changes requested, or reviewers it cannot read, stop an accept. Set
  "Minimum role to use pipeline variables" to Owner or no one: a pipeline or schedule variable
  overriding `CI_API_V4_URL` or `CI_SERVER_URL` would redirect the token. Commit authors are matched
  by the emails GitLab shows the token, so that check is only as good as those; an approver whose
  user record cannot be read, or who has no email the token can see, is not counted. A project
  access token sees only public emails: approvers need one, or the job an administrator's token.
  Every list the job reads is read to its last page, and a failed page, a page that is not a JSON
  array or a list longer than 100 pages fails the job.

This repository's own [.github/workflows/ci.yml](../.github/workflows/ci.yml) runs `cargo fmt`, `cargo
clippy` and `cargo test` on every push and change request, then the same `5w ci` check against 5W's
own history — built from source rather than installed, since the commit under test is 5w itself.

### Release binaries

```
ci/release.sh        # dist/5w-<version>-{x86_64,aarch64}-unknown-linux-musl + dist/SHA256SUMS
```

Static musl executables, about 1 MB, runnable on any Linux. The build runs in a pinned
`rust:<version>-alpine` container (podman or docker), so the host needs no Rust toolchain, and it is
reproducible: the same commit gives the same bytes on any machine (compiler pinned, paths remapped,
`--locked`, commit timestamp). Before writing `SHA256SUMS` it runs the full test suite against the
artifact the host can execute (`FIVEW_TEST_BIN`), so what ships is what was tested.
`5w --version` names the commit.

Releasing ties the published binaries to the release key without the key leaving the maintainer's
machine:

1. `ci/tag-release.sh` builds, then makes a **signed tag whose message is `SHA256SUMS`**.
2. Pushing it runs [the release workflow](../.github/workflows/release.yml): it checks the tag is signed
   by the key in [SIGNING_KEY.asc](../SIGNING_KEY.asc) (fingerprint pinned in the workflow), rebuilds,
   tests, and **refuses to publish unless its sums equal the signed ones** — possible because the
   build is reproducible.
3. `ci/sign-release.sh v<version>` checks the published sums against a local build and attaches
   `SHA256SUMS.asc`, which installers verify.

**What is and is not gated.** Queue commits land directly on the trunk, and hosted CI runs after a
push is accepted: there a bad queue edit turns the build red rather than being refused. For a hard
gate on a hosted forge, protect the trunk, require change requests for people, and let only the
account that runs `5w` push queue commits. The ship check runs on change requests; a push of
unreviewed _code_ straight to the trunk is linted for queue edits but not matched to a review — keep
the trunk protected so code arrives by change request.

## Keeping context small

The queue is read by agents, so every read is priced in tokens.

- **`5w archive`** moves closed tasks to `DONE.md` in one commit — the tasks closed on the trunk; a
  row closed only in the checkout moves there uncommitted, in the staged copy too (a `DONE.md` the
  trunk lacks is staged new with just those rows; an untracked one with more than archive's header
  is refused). A row closed on the trunk but open in the checkout (reopened by hand) is not
  archived, and a note names it; one the checkout deleted by hand still lands in its `DONE.md` as the
  trunk has it. A closed row that a copy's `DONE.md` has already (reworded in a checkout that missed
  its archiving) stays where it is and is named, to settle by hand. On a 900-task queue that took `TASKS.md` from 649 KB to 52 KB.
  Archived ids stay taken, still satisfy `needs:`, still show under `5w show`, and ship still reads
  their `branch:` and `reviewed:`. `5w` edits no archived row — not even where the checkout's
  `TASKS.md` still holds it; a reopen or edit of one says to move its block back by hand.
- **Titles are short; detail is body.** Text over `title_max` (120) is split at the first sentence
  into a title and an indented body, by `add` and, for existing rows, by `5w split`. Both refuse a
  text whose split would leave a word in the title that reads as a field (`needs:#9;` cut at its
  `;`); `split` lets one through where the row's own field of that kind follows it, and when it
  refuses an open row it splits none. A closed row it would refuse, `split --all` names and leaves
  long. Lists print titles; `show`, `next` and `delegate` print bodies. `5w set <id> body <text|->`
  rewrites one whole — `-` reads stdin as `add --body` does — in a commit like any other re-field,
  refusing a closed row. `5w set <id> body --append <text|->` adds lines after the body the row has,
  so adding a sentence needs no read of it first: an agent that read a body with `show --json`,
  rebuilt it in the shell and wrote it back once got an empty value from a failed read and wiped the
  text. It is a spelling of `set` rather than a separate `note` command because it is the same edit
  of the same field — the same commit, the same refusals, the same place in `batch` — and one more
  verb would be one more thing to learn. For the same reason an empty or whitespace-only body,
  inline or from stdin, is refused and names `5w set <id> body --clear`, the one way to empty a
  body; `--clear` on a row with none commits nothing, as setting any field to what it already says
  does. A body whose whole text is `--clear` or `--append` comes from stdin, and a word past a
  form's one value is refused rather than dropped: quote a value that has spaces. Inside `5w batch`,
  which is itself reading stdin, every `-` spelling (`add --body -`, `set <id> body -`,
  `set <id> body --append -`) is refused while the batch is still being read: give the text inline
  there. While a title is still over `title_max` it refuses and names `split`, whose job the tail of
  that title is: otherwise the two would disagree about where the title ends, and `split` would
  prepend the old tail to the body that replaced it.
- **Output is compact off a terminal**, or with `FIVEW_AGENT=1`: one line per task
  (`#14 !3 @faces title + [branch] >lane — note`, `+` marking a body; a title still over `title_max`
  ends `…(+53 chars: 5w show 14)`), no headers, one-line refusals naming the fix (a usage mistake
  points at `5w <cmd> --help` rather than printing the usage; git's own stderr is folded onto the
  line). `FIVEW_AGENT=0` or `--full` gives the human layout. `ready`'s summary line ends with the
  next step (`→ 5w delegate 14`) and `review` closes with the one that lands and closes the first
  submitted row, `→ 5w ship faces/header` (`→ 5w accept 14` for a row with no branch to ship), as
  `next` does; `--json` and `--ids` carry no hint.
- **What a terminal acts on is printed escaped.** A path, a branch name, a title or a config value
  may be anyone's, so every message, on stdout and stderr, writes a control character in one as
  `\n`, `\x1b` or `\x9b` (C0, DEL and C1), and a line separator, a bidirectional control or a tag
  character (U+E0000 to U+E007F, text only an agent sees) as `\u{202e}`; a refusal or a row stays
  one line whatever it names. Tabs, a body's line breaks and all other text print as they are, the
  marks U+200E and U+200F and zero-width characters in prose included. In a command to paste, a name
  that is not plain is quoted as one exact word (`'a b'`, `$'a\x1bb'`: bash, zsh and ksh read the
  second form, plain `sh` may not). `wt path` and `branch`, whose output a script takes, refuse a
  value they would have to escape.
  `--json` holds the exact value, those characters as `\u001b` (a worktree's path and its dirty
  files in `status --json` are escaped as text prints them). What a command 5w runs prints itself,
  `worktrees.install` say, is not touched.
- **`--json`**, **`--ids`**, **`--limit N`** on every list; **`5w next [filters]`** returns just the
  first ready task with its body. A list's `--json` prints one object per line with what its text
  row shows — `id`, `state`, `level`, `area`, `title`, `branch`, `unmet` (what blocks it) and
  `rework` (null when absent); `--full` adds `lane`, `kind` and `needs`. Changed after 0.1.3: the
  default row carried every field, so a reader of `lane`, `kind` or `needs` now passes `--full`.
  `show --json` and `next --json` print one task, so always every field, with `body`, `via`,
  `submitted`, `reviewed` and `archived`. `review --json` adds each submitted task's
  `tip`, `moved` (commits since submit), `diff` (shortstat against the trunk) and `behind` to the
  short row, and to every field with `--full`. For a task in review, `show --json` and
  `review --json` also carry `agent`, `model` and `params` (an object), each left out when unknown.
- **A flag a command does not take is refused** (`unknown flag --jsn for ready (5w ready --help)`),
  not ignored: an agent that invents a flag learns so, instead of trusting output the flag never
  shaped. So are `wt`, `report`, `init` and `lint` (`unknown flag --x for wt ls (5w wt ls --help)`;
  `lint` also refuses `-x`, a second argument and a revision that is not a commit, such as `^HEAD`,
  since it takes one of `--staged`, `<rev>` or a range; `wt` and `report` subcommands print their
  usage for `--help`). `done`'s flags are the lanes' close words; text (`reject`'s reason, `--body`)
  may still start with `--`.
- **Colour only for a person:** styling is off when stdout is not a terminal, under `NO_COLOR` or
  `TERM=dumb`, and with `--no-color`. That flag is global — any command, any position — except where
  it is text: a `--body`, `--expected` or `-m` value, any value of a `ci` flag, `reject`'s reason
  and `report`'s text once they begin, and anything after `--`.
  A refusal (`5w: <error>`) is red by the same rules, judged on stderr: coloured only when stderr is
  a terminal, byte-identical otherwise.
- **The brief is the worker's only document.** `delegate` prints the task, the rework note, the
  steps and the rules, and names the sections the text cites (`refs: client/FINDINGS.md #779`) so
  the worker reads those rather than whole files. One grammar: a section counts only when marked,
  `X.md §17`, `X.md#17`, `X.md #1183`, `X.md sect4` or `X.md R7` (several may follow one another); a
  bare number or a parenthesised size (`X.md (895 KB)`, `X.md 22`) cites the file alone. A section's
  id is the first token of a heading's text without its marker or trailing dot, so `§17`, `#17` and
  `17.` all match `## 17. Faces`, and `#1183` matches `## #1183 — …`; a dotted id (`17.2`) matches
  its own heading. The brief resolves each section against the doc — the task's worktree copy if
  there is one, else the checkout's (in a bare repository, here and wherever briefs and `doctor`
  read a cited document: as the trunk's tip commits it) — and prints its heading and lines,
  `refs: PLAN.md §17 "17. Faces" (lines 4410–4630)`; the text is there because lines drift. A
  section runs from its heading to the line before the next heading of the same or a higher level,
  or the file's end, so §17 holds §17.1 and §17.2 stops at §17.3. Only ATX headings (`## 17. Faces`)
  outside code fences count; setext (underlined) headings are not read. Headings sharing an id: the
  first wins, and the range says so (`lines 12–30; 5 headings share §2`). A section no heading has
  prints `PLAN.md §895 — no such section`, never a guess. `add` and `set <id> body` warn on stderr,
  one line per such citation, and write the row anyway — a task may cite a section it is about to
  write. `doctor` notes, never as problems, what open tasks' citations resolve to: each cited
  section no heading has, each cited id several headings share
  (`#7 cites FINDINGS.md §2, which 5 headings share (lines 4, 9, 14, …) — the brief takes the first`),
  and once per doc a doc cited by section none of whose headings opens with an id. Ids nothing cites
  may repeat — a doc may number subsections afresh under each parent — and how a doc numbers its
  headings is not checked. `review` prints its checklist once, on `--checklist`.
- **A document too big to cite whole becomes a directory.** A `delegate.context` or `area_docs`
  entry ending `/` (`context = ["plan/"]`, `area_docs = ["findings/"]`) cites, per task, the file
  named for its area (`plan/faces.md`), else the directory's `README.md` or `index.md` — never the
  whole directory. The area is the key: a task that needs another section names its file in the body
  (`auth.md §3`), and the `refs:` line cites it inside the directory (`plan/auth.md §3`). `doctor`
  measures what an entry resolves to against `doc_max_kb`. Where to cut the prose is the project's
  call; `5w` splits nothing. Docs resolve against the primary checkout (a bare repository: the
  trunk's tip), so a branch cut before the split may lack a cited file: the brief then adds
  `rebase: <branch> lacks plan/faces.md — git rebase main in its worktree first` (hardened, it names
  `5w wt rebase <branch>`, which a sandboxed worker can run; for a branch stacked on another, which
  that would not bring the file to, it says to read it with `git show <trunk>:<path>`). A brief cites
  nothing outside the checkout: a citation in a task's text that is absolute, holds `..`, or leads
  out through a symlink is left out, and so is a doc that is not there (a link to nothing too), so a
  brief never tells whether a path outside exists; `doctor` notes a `delegate.context` entry left
  out so, in the same words either way. A cited doc is resolved once and read at that path as a
  regular file of at most 32 MB, so a link swapped in for the file meanwhile is not followed. The
  directories on the way are checked only in that resolving: one swapped for a link during the run
  is still followed.
- **Help is per command.** `5w <command> --help` prints that command's entry from the listing (and
  the `filters`, `out` or `ids` line it refers to), not the whole listing; bare `5w --help` prints
  all of it, ending with a `docs` line linking the README on the web (the `repository` field in
  `Cargo.toml`, so a fork's build links the fork). `wt`, `ship`, `lint`, `ci`, `report` and `audit`
  print their own usage.

### Measuring output

`tests/bench.rs` prices what every read costs. It generates queues of 10, 100 and 1000 tasks — open,
submitted and blocked tasks, bodies, rework notes, every lane kind, half as many again archived —
runs `ready`, `next`, `ls`, `all`, `review` (each with and without `--json`), `show`, `delegate`,
`doctor`, `lint` and four common refusals off a terminal, and records stdout+stderr bytes, estimated
tokens and wall time:

```
tasks  case                          bytes  ~tokens  exact     ms
 1000  ready                         40884    10642      -   10.5
 1000  ready --json                  89611    24897      -   10.9
 1000  review                        16834     5078      -  384.4
 1000  delegate <id>                   488      143      -   11.2
 1000  refuse: done <id> (no flag)     118       40      -   11.3
```

Bytes and tokens are compared with [tests/bench.baseline](../tests/bench.baseline); a row that grows
more than 2% (and more than 2 bytes or tokens) fails `cargo test`, as does a case added or removed
without the baseline. So output grows only as a deliberate change: rerun with
`FIVEW_BENCH_UPDATE=1 cargo test --test bench` and the baseline's diff shows the cost in review. A
row that shrank passes with a note, to be locked in the same way. Time is printed, never checked:
it depends on the machine and the load, and a flaky check teaches people to ignore it. Every byte
is deterministic — fixed identity and commit dates, so shas repeat, and the scratch path replaced by
a fixed one. Shas are still priced as a fixed stand-in of the same length: any unrelated commit (a
change to the protocol template `init` commits) moves every later sha, and a sha's estimated tokens
depend on its digits.

It is a test rather than a `5w bench` subcommand so that it ships nothing: the binary stays the tool,
and the measurement runs wherever the tests do — `cargo test` locally and in CI, with no extra step,
and against a release artifact with `FIVEW_TEST_BIN`. To see the table:
`cargo test --release --test bench -- --nocapture`. `FIVEW_BENCH_TOLERANCE=<percent>` loosens the
check.

**Tokens are estimated** by [src/tokens.rs](../src/tokens.rs), since no tokenizer can ship without a
dependency and every model family has its own vocabulary. It prices the pieces a byte-pair encoder
cuts text into: a run of letters 1 token per 7, digits 1 per 3, punctuation 1 per 3, a line break
or a run of indentation 1, any other character 1, and a single space joins the piece after it.
Against o200k_base and cl100k_base it is within 10% on both the benchmark's output and this
repository's prose — good for comparing one output with another, not for billing. For exact
counts, `FIVEW_TOKENIZER` names a command that reads text on stdin and prints a count; it fills the
`exact` column and is never checked against the baseline:

```
FIVEW_TOKENIZER='uvx -q --with tiktoken python -c "import sys, tiktoken; print(len(tiktoken.get_encoding(\"o200k_base\").encode(sys.stdin.read())))"' \
  cargo test --release --test bench -- --nocapture
```

## Auditing how a repository uses 5W

```
5w audit [--since <rev|YYYY-MM-DD>] [--json] [--full]
```

`audit` reports how a repository has used 5W, from what 5W already records: nothing new is logged,
no transcripts are read, and nothing is written. The queue's history is the record — the trunk's for
a row's birth and its death, each task's review ref for the submits and rejections in between
(*Review on a ref*), so a clone that does not fetch `refs/5w/*` reports no review times. The refs
are the only source: a submit or rejection written as a queue commit, as 5w did before review moved
to refs, is not counted, so older history reports no review time for those rows. When git cannot
read a review ref, or a shallow clone holds only the end of one, `audit` goes on without any of them
and says so (`reviews_unread` in `--json`); `ship` refuses then, `--force` aside, since a rejection
may be missed. Of the fetch that refusal names, `<remote>` is the one the reviews came from, and the
`refs/restored/*` it leaves can be deleted afterwards. Two gaps stay: rounds below a submit whose
recorded commit a history rewrite changed, once those are on the trunk, and a review ref made a
symbolic ref to nothing, which git passes over; 5w writes neither. Replaying `TASKS.md` and
`DONE.md` commit by commit gives the rest of each task's transitions and their dates. One `git log
-p` over the two files, along the trunk's first-parent line, rebuilds both files at every commit;
rows are compared by id, so an archive is a move, and a hand edit counts the same as one `5w` made.
Git runs a handful of times, not once per commit: on a queue of 815 tasks with 1,705 queue commits,
348 of them by hand, `audit` takes 1.5 s, most of it linting those 348.

`--since` narrows every section to what happened after a commit (the commits in `<rev>..<trunk>`)
or a date (UTC); the state the window starts from is still read from the whole history. A
repository with no queue history gets the same sections, empty. Compact off a terminal with capped
lists; `--full` lists more, `--json` everything.

| Section | Shows | Why |
|---|---|---|
| `tasks` | tasks by state, closure (`via:`), lane, level and area | where the work is, and whether lanes and levels are used as configured |
| `review` | submit→accept time per accepted attempt: median, p90, the slowest — the submit from the task's review ref, the accept from the trunk | how long finished work waits on a reviewer, the bottleneck once the queue grows |
| `rework` | rejections (from the review refs), how many tasks were sent back once, twice, three or more times, and the reasons | a reason that repeats points at a brief, a convention or a level that is wrong |
| `workers` | per agent and per model, as submits name them: tasks submitted, how many were accepted first time out of those judged, and the rejections (below) | which agent or model suits the work. The counts stand beside each rate, since most groups are small |
| `reopened` | closed tasks opened again, and how often | work that was closed too early |
| `blocked` | time open tasks waited on `needs:`, the longest waits and what held them | dependencies that stall delegable work |
| `outside` | queue commits 5W does not make — a message it never writes, a subject naming other rows than it changes, or other files in the same commit — with lint's findings on them | hand edits, each judged against PROTOCOL.md. 5W's own commits pass lint by construction and are not linted again |
| `doctor` | `5w doctor`'s findings on the queue as it is now | a problem in the file now, beside the history that made it |
| `failures` | the last failure 5W recorded (`.git/5w/last-failure.md`) and the saved reports, sent or not | refusals and crashes agents met. Only the last failure is kept, so this is a pointer, not a rate |
| `briefs` | the `delegate` brief of every open delegable task, in bytes and estimated tokens, largest first | a worker's context starts with its brief; the estimator is the benchmark's |

**How `workers` counts.** A round is a run of submits ended by a reject or a close, and belongs to
the last submit in it, which corrects or replaces the ones before. A reject belongs to the agent
whose submit it answers, so a task handed from one agent to another counts once under each: the
first has the rework, and the second a first pass if its own submits were never sent back. Models
are counted the same way, on their own, so the groups can add up to more than the tasks. *Judged*,
the number after the slash, leaves out tasks with no verdict yet and those closed without one. A submit
that names nobody is `unknown` (`null` in `--json`), never dropped. So is a task accepted with no
submit on its refs, such as one from before review moved there or closed by hand; nothing says whether
it was ever sent back, so it is counted (`no_submit`) but not judged. `--since` picks the rounds by
when they ended, and a task rejected before the window is still not a first pass in it. The names
are the submitters' claims: nothing checks them.

**Cut: branches shipped without a task.** Ship lands the branch and deletes it, so a
shipped branch's name survives nowhere 5W records — not in the commits, and in the reflog only
locally and until it expires. Matching landed commits to `reviewed:` shas instead fails on every
ship that rebased. A section built on either would be wrong in both directions, so there is none;
`require_task = true` is the enforcement.

Durations are between commit times (the committer date) — a review event's on its ref, an accept's
on the trunk: a task submitted a day after the work was finished is measured from the submit, and
one submitted again at the same commit, to correct who did it, from the first of the two. Blocked
time still running is measured to now.

## Worktrees

```bash
5w wt new <branch> [--from <parent>] [--install]
5w wt add <branch>        # worktree for an existing branch
5w wt ls | path | rm | link | install | setup
5w wt reparent <branch> <parent>   # change the recorded parent (a stale one blocks ship)
5w wt rebase | merge | unstage    # for a sandbox that cannot (Committing from a sandbox, below)
5w wt discard-copy <branch>   # drop the trunk checkout's uncommitted copy of <branch>'s diff
5w wt prune [--yes]       # list, then remove, branches and worktrees left with nothing in them
```

Worktrees go in `worktrees.root`, or `$FIVEW_WT_ROOT` (an empty value of either counts as unset).
The default is `../.<repo>`, `<repo>` being the name of the repository's directory (a bare one's
own). It is `../<repo>-wt` instead:

- while a worktree is in that directory, the default up to 0.1.4: new ones go beside it until the
  last is gone, and 5w moves none;
- where `../.<repo>` is there already and holds something other than this repository's worktrees;
- where the repository is directly in your home directory (`~/config` would give `~/.config`), is
  called `git`, or has a name that starts with a dot (`hub/.git-wt` for `hub/.git`). A hidden
  directory there is one other programs read, and a branch would put its files in it. The same goes
  for any `../.<repo>` a tool of yours looks for: name a root there.

`../.claude` and `../.github` are such folders too, so `wt new` and `wt add` refuse either, and any
folder below it, as the root, whether it is the default (a repository called `claude` or `github`)
or a setting names it, in any letter case or through a symlink, and `doctor` reports it. Name
another, `../claude-wt` say. A repository that is itself `.claude` or `.github` cannot have its root
inside itself for the same reason. Worktrees already there go on working until another root is named
(hardened, only those directly in the two: a root below them is not beside the repository, which the
commands that act inside a worktree refuse as well). From then on they are worktrees under another
root, as after any change of it: `wt ls`, `wt path`, `wt rm` and `ship` take them, and `wt prune`
keeps them. Hardened, the commands that act inside a worktree (`5w commit`, `wt rebase`, `wt merge`,
`wt unstage`, `wt link`, `wt install`) refuse them. Finish them first, or make the new root and move
each into it: `git worktree move ../.claude/<name> ../claude-wt/<name>`.

With no root named, 5w takes a worktree in either of the two for one of its own. To stay with
`../<repo>-wt`, or to change over earlier, name the root (hardened: `git config 5w.worktreeRoot`);
worktrees outside it go on as described above (*Worktrees already made under another root*). A
relative root, from the setting or the variable, is read from the primary checkout whatever
directory 5w runs in (a subdirectory, another worktree), and its `..` is resolved as written
(symlinks are kept) so every path 5w prints is clean. `wt new` and `wt add` refuse a root that is
`/` or leads through a symlink to nothing or one that cannot be followed (a target in a directory 5w
may not search), before the branch is made, and `doctor` reports such a root as a problem, with or
without the allowlist. Hardened (an allowlist in `~/.config/5w/repos`, above), the root, the install
command and the link list come from git config instead (`5w.worktreeRoot`, `5w.install`,
`5w.installMarker`, `5w.link`) and the root must sit beside the repository. `.worktree-links` lists
gitignored paths or globs to symlink in from the primary — `.env`, a dev database, large samples;
the list itself is read only as a regular file (a symlink or FIFO in its place links nothing, with
one line saying why). **Links are shared, not copied**; a branch that must change one copies it.
Globs expand file by file so a directory with tracked content is never shadowed. A link is local by
definition, so `submit`, `ship` (even with `--force`) and `lint` over a range refuse a change that
adds a symlink at a path `.worktree-links` lists (hardened: a `5w.link` pattern), or whose target is
absolute and inside the primary checkout or the worktrees root: one line naming the first three
paths and a count, and the fix (`git rm --cached <path>`, then add it to `.gitignore`). A relative
symlink, or an absolute one pointing elsewhere, is untouched. `wt link` and `wt new` only warn when
a path they link is not gitignored: refusing would block a worktree for a missing ignore rule, while
the refusal at `submit` already stops the commit, and the warning arrives when the mistake becomes
likely. `node_modules` is never linked; set `worktrees.install` (hardened: `git config 5w.install`,
run only confined or at a terminal, above) to run a real install per worktree.

`wt link [<branch>|<path>]` and `wt install [<branch>|<path>]` act in a worktree: the one the branch
has, the path named, or (with neither) the one holding the current directory. The destination must
be the top of a worktree git records for this repository, matched by its real path against git's own
records (so a recorded path that now leads through a symlink, a worktree of another repository, or
any other directory matches nothing), and never the primary checkout; hardened, it must also sit
under the worktree root. Anything else is refused in one line naming `5w wt ls` and `5w wt link
<branch>`: called by a sandboxed agent, an unsandboxed 5w told to link into `~/.local/bin` would
otherwise plant on PATH whatever the checkout holds. Unhardened, a worktree made by hand outside the
root still takes links — the root then comes from the checkout, which proves nothing, and git's
record is what stops the exploit. A link pattern with a `..` component is refused in one line (by
`wt new` and `wt add` before the branch is made); a leading `/` anchors a pattern at the checkout's
top, as in `.gitignore`, so an absolute path never reaches outside it. The directory is opened
through no symlink, and links are made and removed, and the install started, from the open handle:
swapping its path for a symlink while 5w runs moves nothing outside (git's own removal of the
worktree still goes by path). Hardened, a directory in the checkout that resolves outside it (a
symlink) is not looked into: listing it, an unsandboxed 5w would show the caller names its sandbox
hides (the link itself would grant nothing: reading through it is still the sandbox's to allow).
Inside the worktree, the directories above a link are made or passed a component at a time without
following a symlink: a link whose parent is a symlink or a file is skipped with a note, unless it is
a link an earlier pattern made to that directory, and anything already at a link's own path, a
symlink included, is left as it is, never followed.

`wt rm` (and the removal at the end of `ship`, and `wt prune`) takes a worktree holding checked-out
submodules, which git itself refuses to remove: it checks first, recursively into nested submodules
(named `sub/inner`), that each submodule has no uncommitted or untracked files and no commit that no
remote-tracking ref holds (the gitlink the branch records does not count, since the branch outlives
the worktree), then removes each one's `.git`, drops the worktree's copy of their git directories
and removes it. Each is read through the git directory git keeps for it under the worktree's
(`modules/<name>`), never the one its own `.git` names, and not with `git submodule deinit`, which
runs git inside each submodule wherever that `.git` points; a submodule whose history sits in a
`.git` directory inside the worktree is not read at all. Otherwise it refuses in one line naming the
submodule, with the links still in place; `wt prune` instead lists such a worktree as kept, naming
the submodule, and removes the rest. `--force` discards both the files and those commits (they stay
in the object store until git prunes them, but nothing names them), but never a checked-out
submodule's history kept in a `.git` directory inside the worktree, which may exist nowhere else:
that refusal, at any depth, says what to do. It prints no command, because a path in a checkout is
chosen by whoever wrote it and shell text built from one is how a message becomes an attack; the
owner acts by hand, after checking with `ls -ld` that the submodule's directory is a real directory
and not a link. For a history in a `.git` directory: move the whole directory out of the worktree
and leave an empty one in its place, after which `submit`, `ship` and a plain `wt rm` all work. For
a `.git` gitfile with no git directory kept behind it: remove the directory (this discards its
working files) and leave an empty one. 5w runs no git inside the submodule for any of this, whose
config is the checkout writer's (so not `git submodule absorbgitdirs` nor `submodule update`). A
path that runs through a symlink is named and never acted through. A submodule path or name that git
itself would refuse (empty, absolute, or with an empty, `.`, `..` or `.git` component) in the index
or in a commit being rebased stops `submit`, `ship`, `wt rm` and `wt prune` in one line, `--force`
or not: the index is corrupt or hostile, so the worktree directory is for the owner to remove, or,
if the entry is committed, the branch to be fixed. The same in `.gitmodules` is skipped, as git
skips it, and a `.gitmodules` that is not a regular file is read as absent. Paths are read and
matched as the bytes git gives, not as UTF-8, and printed escaped: anything but letters, digits and
`._+,@=:/-` becomes `\xNN` (control characters, shell-special characters, Unicode bidirectional and
zero-width characters), which stays inert if pasted into a shell. A directory with files in it where
a submodule is not checked out (git's status does not look there) refuses a plain `wt rm`,
`wt prune` and `ship` too, since removing the worktree would delete them; `--force` discards them
like any uncommitted file. A repository nested in a worktree — an embedded clone, a bare one, a
`.git` beside files the worktree tracks, one ignored inside a submodule, one git cannot read, a
former submodule dropped from the index whose `.git` stayed — is found by walking the files, without
git run inside it, and plain `wt rm`, `wt prune` and `ship` refuse, naming it and its way out: move
it, or a `.git` beside tracked files, out of the worktree; or, for a former submodule whose commits
git keeps in the worktree's own git directory, or elsewhere in the worktree, push them first, as
they go with it; or, for a linked worktree, `git worktree move`. `wt rm --force` and
`ship --discard-ignored` discard it with its commits, as they do any ignored file, and one in a
`worktrees.disposable` directory is not asked about. A bare one the worktree tracks is taken for a
file of the project's, and an empty `.git` for none. The git directory of a submodule no longer
checked out (`git rm`, `git submodule deinit`), which git keeps in the worktree's own, is asked
about the same way while it has commits no remote has (one only a tag names is not seen) or git
cannot read it. A gitfile over 1 MB, which git does not read, is refused unread before a rebase.
Git's own status in a worktree is never asked to look inside a submodule either (it would run git
wherever that `.git` points): `submit` and `ship` read each one as above, and refuse while one has
uncommitted or untracked files, before anything lands — except one the repository asks git to ignore
(`submodule.<name>.ignore` in its config or `.gitmodules`, else `diff.ignoreSubmodules`): `all` and
`dirty` skip it, `untracked` skips its untracked files. `ship` also asks, before it lands, what the
removal at its end will: the same refusals as `wt rm`, whatever the ignore setting. A locked
worktree is refused before anything is touched, by `wt rm` and by `ship` before it lands
(`git worktree unlock`). So is a directory in the worktree, or in its own git directory, whose
entries cannot be removed (`chmod 555`) or that cannot be listed, empty or not: git would delete the
files it can, then the worktree's admin directory, and stop with the branch left. `wt rm` and `ship`
refuse naming the directory, and `wt prune` keeps the worktree; the walk follows no symlink, and
looks inside an embedded repository's `.git` too, which goes with the worktree. So is a branch
checked out in the primary worktree, which is not 5w's to remove: `ship` (`--force` and `--sync`
too, and `--accepted` when it reaches that branch) refuses before anything lands or is rebased,
naming the switch away and the `wt add` that let it ship. A worktree that only needs a submodule's
files can skip the checkout: have `worktrees.install` export them, e.g.
`git --git-dir=<common>/modules/<name> archive <sha> | tar -x -C <path>`.

A worktree that a running agent's sandbox has mounted cannot be deleted until that agent ends:
`wt rm`, `wt prune` and `ship` say so in one line instead of git's "Device or resource busy".

A worktree whose folder was deleted without git (an agent's worktree cleaned up when the agent
ended) is still listed by git as prunable. `wt rm <branch>` drops just that branch's record, says so,
and keeps the branch; `git worktree prune` would drop every stale record at once. `wt prune` leaves
such a worktree alone.

The checks for uncommitted or untracked files (`submit`, `ship`, `wt rm`, `wt prune`) skip an
untracked device, FIFO or socket: git can never record one. A sandbox mounts `/dev/null` over stub
paths (`.mcp.json`, `.bashrc`, `.vscode`, …) for the life of a command, and git lists each as an
untracked file. Where the path did not exist it makes an empty file there to mount over, which a
killed session leaves behind. The same checks, ship's for gitignored files too, pass over such a
**placeholder**: a plain file of no bytes and mode 0444 at a name Claude Code's sandbox protects, in
any directory. All three, or it is a file like any other. `submit` and a removal say how many there
were, submodules' own apart; `status` only leaves them out of `dirty`, and `commit` takes only one
named itself. They go with a worktree that is removed. 5w deletes none elsewhere: one that a running
sandbox uses is part of its write protection, and `claude doctor` names those left behind.

Stacking records the parent in git-town's own config keys, so `git town sync` and friends work on
these branches when git-town is installed, and nothing requires it when it is not. `5w wt setup`
configures both. `wt new` records the branch checked out where you run it, so stack from inside the
parent's worktree (or name it with `--from`). A branch made from the trunk and then moved onto
another branch's work by hand still records the trunk, and ship would take it for the bottom of its
stack: `5w wt ls` and `5w doctor` note each branch whose commits include another unshipped branch's
tip while its recorded parent is the trunk, with the `git config git-town-branch.<b>.parent` that
fixes it. Only branches with a recorded parent count on either side, so a backup made with
`git branch` is never named, and a branch recorded as stacked on the flagged one is its child.

`5w wt reparent <branch> <parent>` rewrites the parent a branch records, for the branch that was
made from the wrong checkout and moved (`git branch -f`, `reset`) without its lineage following: ship
refuses it as stacked on a branch it no longer sits on. It refuses a parent that is missing, the
branch itself, not an ancestor of the branch, or stacked on the branch (a cycle), and the trunk as the
branch. `wt add` and `wt prune` do not notice such a parent: the branch's own tip says nothing about
which parent was meant, so the fix stays a deliberate command.

A sandbox can mount `.git/config` read-only (Claude Code's does, and others do on purpose, so an
agent cannot set `core.hooksPath`). Claude Code's protects `.git/config.lock` too: inside the
sandbox the path is an empty read-only file or `/dev/null` mounted over it, and for that it leaves
an empty file with no write bit on disk, which stays for as long as the sandboxed session runs, so
git outside the sandbox finds its lock taken too. 5w tells the two apart. An empty
`.git/config.lock` that nobody may write is the placeholder, since git's own lock is always writable
by its owner: run the command once no sandboxed session runs in the repository, and do not remove
the file before that, as a sandbox may be mounting over it; one still there then was left behind by
a session that was killed, and can go. Any other plain file there is git's: retry once it is gone,
or remove it if it is stale, which it is only when no git process is running. `5w doctor` notes
either. While the config cannot be written the lineage is best-effort: `wt new` still makes the
branch and its worktree, and `ship` still lands and deletes the branch (with `update-ref -d`, since
`git branch -D` rewrites the config too). Each prints one note naming the `5w wt reparent` that
records the missing parent; run it where the file can be written. `wt reparent` and `wt setup` exist
only to write the config, so there they refuse, in one line naming the same fix. The notes on a
remote not fetched for review refs and on a branch stacked on another but recorded on the trunk, and
the refusal of a worktree root that `5w.worktreeRoot` would mend, say there who runs the `git
config` command they name, and where.

The same sandbox can mount `.git/worktrees` and `.git/hooks` read-only too, and what writes there
cannot carry on without it: a worktree cannot be added or removed, nor a stale hook rewritten. So
each command that writes there, once it has read its arguments and made its own checks (a usage
error or an ineligible branch is refused as such), asks whether it can write what it is about to
need, and refuses in one line naming the path, and the command to run where it can be, before its
first write. `wt new` and `wt add` need `.git/worktrees` and the worktree root; `wt rm`,
`wt prune --yes` for each branch it removes that has a worktree, and `ship` of a branch with its own
worktree need, for that worktree, `.git/worktrees`, the worktree's own directory there, the worktree
and the directory holding it, with no mount point at or under the worktree or its git directory (a
sandbox mounts stub files at a project's root; a bind-mounted `target/` or `node_modules/` would be
deleted through): the line names the mount to unmount, or to run where it is not mounted. A mount
point is one now: `/proc/self/mountinfo` also lists mounts a later mount above them has hidden, and
those are not, whether their path now names an ordinary directory or nothing at all. `wt prune`
lists a branch whose worktree alone cannot be removed as kept, with why, and removes the rest; only
`.git/worktrees` refuses the whole run (a read-only mount over it makes each worktree's own
directory there read-only too, and that is still the run's refusal, not each branch's).
`wt prune --yes` of branches with no worktree needs only refs, and is not refused. `ship --accepted`
asks of each branch in turn, before it rebases or lands it: the branches before it have landed
whole, worktree and branch gone, and the run stops there with that branch untouched. `update-files`
needs the hook files in the repository it would rewrite, and their folder (one shared read-only from
outside it is left with a note), `hook install` the same, `hook uninstall` the hooks directory;
`wt setup` needs `.git/config` — a directory that takes the lock, no lock already there, and no
mount point at the file, which git's rename cannot replace — and is refused before it installs the
hook. A read-only `.git/config` alone refuses nothing else, as above. The probes write nothing: they
ask the kernel whether the path is writable (`access`), and read the mount table. Without them those
commands stopped halfway: a branch made with no worktree, so a retry said it already existed; a
worktree stripped of its submodules and links, then kept; a branch landed and its worktree left.
`wt new` makes the worktree root before the branch, and when `git worktree add` fails takes back the
branch it made, with its git-town keys, so that a retry does not find it: only while the branch is
where it was made and no worktree has it checked out (a record whose directory is gone, and that is
not locked, is none). Git reports a failing `post-checkout` hook as its own failure once the
worktree is whole; then both stay, and the refusal says so. When `ship` cannot delete the branch
after landing, it suggests `git update-ref -d refs/heads/<branch> <tip>` (quoted for the shell),
which deletes nothing if the branch has moved.

`5w wt prune` lists the branches safe to drop, with their worktrees: no commits past the recorded
parent (the trunk when none is recorded), no task in the queue or archive naming the branch — nor
suggesting it: a task not closed keeps any `<area>/task-<id>`, which a worker creates long before
submit records it, even after `5w set <id> area` changed the suggestion — and a worktree, if there
is one, under the worktree root that is clean, unlocked and holds no gitignored files ship would
refuse to delete (`worktrees.disposable` exempt). The trunk, perennial branches and the primary
checkout are never touched, nor the worktree you stand in, a branch a rebase or bisect is working
on, or a branch another kept branch is stacked on. A branch that qualifies but for one of these is
listed as kept, with the reason. `--yes` removes them — all checked before the first goes, each
checked again just before it goes (its tip, a rebase or bisect, changes and ignored files; any
difference stops the run), children before parents — with their git-town config keys.

A branch's change copied into the trunk checkout and left uncommitted — a worker that edited the
wrong directory, a patch applied to try it — blocks shipping that branch. `5w doctor` names each
branch whose whole diff (`main...branch`) the trunk checkout's uncommitted changes equal exactly,
untracked new files included, and `5w wt discard-copy <branch>` discards them. Files compare as git
would stage them (so a line-ending conversion is not a difference), each path's before and after and
its mode. It refuses on any other change in the checkout, a partly staged file, a path that becomes
a directory or back, anything on disk (an ignored file, a directory) where a deleted file would
come back or in place of a parent directory — restoring would take it along — a submodule, or
anything it cannot hash — checking all of that before it touches a file — then restores those files from
`HEAD` and deletes the ones the branch adds. Doctor stays quiet about what it cannot compare, and
narrows hundreds of branches to the possible copies in one git call.

### Committing from a sandbox

```bash
5w commit [<branch>] -m <message> (--all | -- <path>...)
5w wt rebase [<branch>] [--continue | --abort]
5w wt merge [--into trial/<what>] (<branch>... | --continue | --abort)
5w wt unstage [<branch>]
```

With `.git` read-only to the caller, git still reads (`status`, `diff`, `log`, `show`, `blame`,
`grep`) and `git apply` still writes files; whatever writes the index or a ref fails. Each common
task has a way, and `5w delegate` gives the worker the same in one `sandbox:` line, with the
branch named, where the repository is hardened. The two git recipes are run at the worktree's top:
below it, `git apply` takes only the files under where it stands.

| Task | For a caller who cannot write `.git` |
|---|---|
| a branch and its worktree; removing one | `5w wt new`, `wt add`, `wt rm`, `wt prune` |
| commit | `5w commit -m <msg> --all`, or `-- <path>...` |
| rename, delete | on the files, then `5w commit --all` |
| discard an edit | `git show HEAD:<path> > <path>` |
| undo or pick a commit | `git diff --binary --no-ext-diff <c>~ <c> \| git apply -R` (without `-R` to pick), then `5w commit` |
| bring the branch up to date, resolve a conflict | `5w wt rebase`, then `--continue` or `--abort` |
| test several branches together before landing | `5w wt new trial/<what>`, then `5w wt merge --into trial/<what> <branch>...` |
| drop what a killed `5w commit` left staged | `5w wt unstage` |
| stash | none: commit the work in progress |
| amend | none, on purpose: a fix is a commit on top |
| a worktree of the harness's own (under `.git/worktrees`, outside the worktree root) | not made from a sandbox, and `5w commit` refuses one: `5w wt new` |
| a submodule's pin | yours: `5w commit` passes over a submodule at its recorded commit, whatever a build left in it, and refuses one checked out elsewhere; `submit` does look inside, and names the submodule to clean first |
| a commit on the trunk in the primary checkout | yours; 5w commits only its own there (queue edits, what `init` writes) |
| fetch, pull, push, tag | yours |

A sandbox that keeps `.git/worktrees` read-only (above) lets an agent edit a worktree's files but
not commit there: git writes the worktree's index, HEAD and reflog under
`<common>/worktrees/<name>`. `5w commit`, run as a bare call outside the sandbox, commits for it, in
the worktree that holds `<branch>` (default: the one you stand in), so it works from the primary
too. It is a commit made with your account for a caller you may not trust, so **it runs only
hardened**: without `~/.config/5w/repos` listing the repository (above) it refuses in one line and
runs no git at all. Unhardened, the repository is whatever the caller's directory and a worktree's
`.git` file lead git to — a repository the caller built, with its own `core.fsmonitor` and hooks —
and nothing 5w could check afterwards makes that safe. (The gate is `commit::gate`, one function.)

`-m` may be given again for another paragraph, as with `git commit`; the message reaches git on
stdin, so one that starts with `-` is a message. `--all` takes every change git lists — tracked
files, deletions, and untracked files no ignore rule covers (`git add -A`, not `-u`: an agent's work
is mostly new files) — and paths after `--` take only those, relative to where you stand inside the
worktree, else to its top. A sandbox's empty placeholder (*Worktrees*) is taken only where the path
itself is named, not its directory. A path must stay inside the worktree by its text, is never read
as a glob or pathspec magic, and nothing ignored is taken. Git is never handed a path to read: 5w
opens each file itself, one directory at a time from a handle on the worktree, never following a
symlink (a directory swapped for a link while it runs is refused, not followed), hashes what it read
(`hash-object --stdin --no-filters`), and sets the index entry (`update-index --index-info`); a
symlink is recorded as a link, and only if it points inside. The commit is written from the index
(`write-tree`, `commit-tree`, then `update-ref` of `refs/heads/<branch>` itself, from the tip it
read), so no worktree file is read for it; the reflog says `5w commit`, never the message, which is
the caller's text. One run at a time per worktree: an advisory lock (`flock`) on `5w-commit.lock` in
its git directory, which ends with the process, so a killed run blocks nothing (the file stays; a
symlink or FIFO in its place is refused, not followed or waited on). A tracked file replaced by a
directory commits as the file's deletion plus what the directory holds; a submodule's entry is still
refused, gone or not. It prints one line: the branch, short sha and subject, and the `submit` to run
next when a task names the branch; and one more where it left placeholders out.

It refuses, each in one line: the primary checkout (the queue lives there, and 5w commits queue
edits itself), the trunk, a perennial branch, a branch ref that is a symbolic ref, a worktree
outside the worktree root (`5w.worktreeRoot`) or not registered with git, one whose directory is now
a symlink or whose `.git` no longer links back to its own git directory, a detached HEAD, a rebase,
merge, cherry-pick, revert or bisect under way, submodules and repositories inside the worktree,
anything but a file, symlink or directory, a change staged before it ran that it did not stage
itself (unless it is exactly what it would stage), a repository whose refs are not files
(`extensions.refStorage` other than `files`, as reftable: its directory, linked elsewhere, would be
followed), an empty message, and nothing to commit. If the commit fails after the index was set,
the entries it changed are put back as they were. A run that is killed puts nothing back: what it
staged stays staged, and `5w wt unstage` drops it; a later run refuses a staged entry it would not
stage itself. Git reads the worktree's ignore files to list it, so a FIFO named
`.gitignore` there makes a run wait until it is killed. There is no `--amend`, `-F`, editor or
`--author`: the identity comes from git config, and amending would rewrite a commit a reviewer may
already have read; commit a fix on top. Like the other commands that write `.git`, it asks first
whether it can write the worktree's git directory, the object store and the branch.

**`5w wt rebase`** replays the branch on its recorded parent (the trunk when it has none, or when
that branch is gone) for a caller who cannot, git keeping a rebase's state in the same directory. It
is run as `5w commit` is, through the same gate, checks and lock, and refuses what that refuses. The
commits replayed are those `ship --sync` replays: past a parent that landed squashed, only the
branch's own. The worktree has to be clean, untracked files included. It prints one line, and on a
conflict it exits 1 with the rebase open, naming the files. Edit them in the worktree, then
`--continue`: every change there is the resolution, new files included, and 5w reads each file
itself as `5w commit` does. A file that still holds the markers git left is refused; one git leaves
without any (a binary file, one side's deletion) is taken as it stands. `--abort` puts the branch and
its tracked files back as they were, dropping the edits; a new untracked file made meanwhile stays,
and the next `wt rebase` wants it committed or removed. `--continue` goes on with a rebase you began
too, unless it does more than pick commits (an `exec` line would run in files the caller wrote) or
was begun with `--signoff`, `--trailer` or a date option, which the commit 5w makes itself would lack.

A run that is killed leaves git's own rebase state, which the next `wt rebase` sees. `--abort` ends
it, and `--continue` goes on where it had stopped at a conflict or between two commits; killed
within a commit, with changes left that belong to none, `--continue` refuses and names only
`--abort`. Killing `5w` alone can leave the git it started running, as with `5w commit`: let that end
before you run it again.

Each replayed commit keeps its author and message. 5w makes the commit that stopped at a conflict
itself, so `git commit` cleans nothing out of the message (a line that starts with `#`, say),
whatever `commit.cleanup` is set to. Git drops blank lines before the subject of one it replays
without a conflict, and records a message in another encoding in `i18n.commitEncoding`.

It never replaces a commit somebody was asked to read: a branch whose task is submitted, or accepted
and not landed, is refused, also by `--continue` when the submit came in between, and `ship --sync`
brings it up to date as it lands. Where that conflicts, the review ends first: `5w reject` for a
submitted task, `5w open` for an accepted one, then `wt rebase` runs, and the result is submitted
again. The refusals of `wt rebase` and of `ship --sync` name these commands. A branch another one is
stacked on is refused, naming it; `rebase.updateRefs` is off for the run, so no other branch moves.
Nothing git config names runs: no hook, filter, merge driver, editor or diff program. A hook that would have run,
or a filter or merge driver the worktree's attributes name, is refused as `5w commit` refuses it; a
merge driver only the parent's attributes name leaves a conflict, and `--continue` refuses it, for
you to finish. A filter only the parent's attributes name is skipped without a word: after a clean
replay the files it applies to are in the worktree unfiltered (as LFS pointers), until you check them
out again. With `core.autocrlf` or `eol=crlf`, a resolved file is stored as git wrote it, CRLF
included. `merge.default` is read as `text`. 5w's own pre-commit check does not run, as git
runs none in a rebase; `submit` and `ship` judge the branch as ever.

**`5w wt merge`** merges branches into a trial branch, to test them together before any lands:
`5w wt new trial/<what>`, then `5w wt merge --into trial/<what> <branch>...` (without `--into`, the
branch of the worktree you stand in). A trial branch is known by its name, which starts with
`trial/`, and by no task naming it: any other branch is refused, the trunk among them, as is one a
task names in any state or would be given (`5w branch <id>`), since work to be reviewed gains no
merge commits. The branches merged stay as they are. Each is merged in the order given, by the
commit it was at when the run began, as a merge commit of its own; one the trial already holds is
passed over.

It runs as `wt rebase` does: only hardened, through the same gate, checks and lock, refusing the
same hooks, filters, merge drivers and `commit.gpgsign`, in a clean worktree under the worktree
root, never the primary checkout. The merge is always git's own `ort`: the strategy, options
(`branch.<name>.mergeOptions`) and signature check git config asks for are switched off. At a
conflict it exits 1 with the merge open, naming the files, what the trial holds by then and the
command for the branches left. Edit the files, then `--continue` takes every change in the worktree
as the resolution; or `--abort` drops that merge and the edits, and keeps the merges before it; a
new untracked file made meanwhile stays. Both also end a merge of one branch you began by hand. It
keeps no list of its own: run the command it named for the rest. A merge of several branches at
once, or one that put a stash aside, was begun by you and is yours to end; so is one between
branches with more than one merge base. A run killed while git wrote the files leaves them
uncommitted, with no merge to abort: `5w wt rm trial/<what> --force` removes it, to
make another. What a filter or merge
driver named only by a merged branch's attributes meets is as for `wt rebase`.

A trial is thrown away: `5w wt rm trial/<what>`, then `git branch -D trial/<what>`. The branches
land one by one, each as it was reviewed.

**`5w wt unstage`** puts the worktree's index back to its HEAD and touches no file: for what a killed
`5w commit` left staged. It is refused while a rebase, merge or the like is under way.

Unlike a commit, a rebase or merge has git write the worktree's files, by path. Git writes through no symlink
it finds there, but it looks before it writes: a caller who swaps a directory for a link at that
instant can have a file of the branch's written where the link leads, with your account. `ship
--sync` and `wt new` write files the same way.

**It never signs.** A signature is your key vouching for content the caller wrote, and a caller that
can have 5w sign anything has your key. So the commit is written with `--no-gpg-sign`, and where git
config sets `commit.gpgsign` it refuses before staging anything — an unsigned commit in a history you
sign would be the odd one out — and you commit there yourself (`git commit -S`), or set
`commit.gpgsign false` for the repository.

**A symlink on the way to what git writes is refused.** The caller can write `.git` itself, apart
from `config`, `hooks` and `worktrees`, and git follows a link it finds there: a directory under
`refs/heads` linked into another repository moves that repository's branch, one under `logs`
appends the reflog line to a file outside the repository, and an `objects/<xx>` fan-out directory
linked elsewhere receives the caller's blobs, as does `objects/pack`, where git streams a blob over
`core.bigFileThreshold`. So before staging it `lstat`s every component of `refs/heads/<branch>` and
`logs/refs/heads/<branch>` in the common git directory, the leaf included, and `objects` and
everything directly in it, and refuses a link (`git::refuse_linked_ref`,
`git::refuse_linked_objects`); a ref or reflog there that is no regular file — a FIFO, which git
would wait on forever with the entries staged — is refused too. This is check-then-use: git opens
those paths afterwards, by name, so a link put there between the check and git's write is not seen.
It closes the planted link, not the race; an untrusted caller that can write `.git` while 5w runs
can still win it.

Every other 5w command that writes `.git` (queue commits, review refs, `ship`, `wt new`, `wt rm`,
`wt prune`) asks more, hardened, before each git call that writes: a symlink at anything directly in
the common git directory (`MERGE_MSG`, where a rebase writes the commit's own message, as much as
`HEAD` or `index`), anywhere under `refs`, `logs`, `reftable`, `info` (your own link at
`info/exclude` too), `objects/info` or a rebase's state, at the index over all packs
(`objects/pack/multi-pack-index`), or as `objects` or directly in it, is refused in one line naming
it. Not asked of: `config`, `hooks` and `worktrees`, which the sandbox protects; `lfs` and
`rr-cache`, which git does not write (hardened, 5w turns rerere off: a conflict would be recorded
under names the caller can work out; it turns git's automatic maintenance off too, which would write
among the packs once 5w is gone: run `git gc` yourself); and an editor's lock link, `.#<name>`. A
directory there that cannot be listed is refused too. A FIFO at any of those places, or a link there
to one or to a directory that could hold one, is refused before the first git call, reads included,
since git would wait on it. Git is told not to refresh the index on a read (`GIT_OPTIONAL_LOCKS=0`).
The reflog line of a ref 5w moves itself says `5w`, not the edit's own text; those of git's commit,
rebase and merge are git's, and can hold a commit's subject.

What is left: the same race, so **the complete fix is a sandbox that keeps all of `.git`
read-only**; a link at one loose object (`objects/<xx>/<oid>`) or an `objects/info/alternates`
entry, which can have git refresh the modification time of a file elsewhere; a FIFO in place of an
object or a pack, which makes git wait, as does one in the `info` of a store that
`objects/info/alternates` names, or at a `.gitignore` or `.gitattributes` where a command asks git
for a status (`doctor`, `audit`, `ship`); a submodule's git directory under `modules`, which is not
looked through; and `.git/5w/last-failure.md`, where 5w writes the command and its message after a
failure, refusing a link there by the same kind of check before the write.

**What a commit can run: git itself, and no signing program.** Every git call it makes in the
worktree from staging on, those of 5w's own pre-commit check included, points hooks at a directory
that does not exist, switches off each hook event (`hook.<event>.enabled=false`, which also stops
hooks git config defines), turns `core.fsmonitor` off, and empties every filter driver git config
defines (`filter.<name>.clean=` and the rest), so a `.gitattributes` written mid-run cannot start
one; content is hashed with `--no-filters`. On top of that it refuses, rather than silently
skipping, any hook the owner set up — in the hooks directory or git config — except 5w's own
pre-commit hook, whose check it runs itself (so the queue rule still gates), and a worktree whose
attributes name a filter git config defines (committing such a file unfiltered is not what your
setup would store: with git-lfs, a `filter=lfs` file is refused, so an lfs repository commits those
itself). Diff and merge drivers and `textconv` are never reached: nothing here diffs content.

## Configuration

`.5w.toml` at the repo root, read from the trunk. An edit takes effect for queue commands, `audit`,
`ship`, the `wt` commands and the hook once it is committed on the trunk: until then they read the
committed copy and say
`.5w.toml on <trunk> has uncommitted edits; 5w reads the committed one — commit it first` — before
the command changes anything (a queue write, a worktree, a link, the install command, a rebase), or
at the end of one that changes nothing, or on a refusal's one line — and a lane only the edit names
is refused as such. Every key is optional; see [templates/5w.toml](../templates/5w.toml) for the
defaults and [examples/ara.toml](../examples/ara.toml) for a full configuration with an extra
non-delegable lane that keeps its own section, a custom brief footer and a review checklist. A key
given twice in the same table reads as its last, everywhere: the config, the version check, the
gate, `self-update` and the CI install script; `update-files --pin` rewrites that last `requires`
and drops the others. A string value that can become a ref, a path, a name or refusal text is one
line: a control character in one (`trunk = "ma\nin"`) is refused, naming the key. Free text —
`levels`, `lanes.<name>.note`, `delegate.conventions`, `delegate.footer`, `review.checklist` and
`worktrees.install` — may hold tabs and run to several lines. Where the committed trunk config is
broken so, or names a queue, archive or trunk the table below refuses, the queue, ship and the gate
read that key from the trunk's last config that gives it a value they take (else the default): a
config that does not parse never hands them a name a parsing one would refuse.

| Key                                         |                                                                                       |
| ------------------------------------------- | ------------------------------------------------------------------------------------- |
| `trunk`, `file`, `archive`, `commit_prefix` | where the queue and its archive live, how commits read; `file` and `archive` are two different relative paths inside the checkout (no `..`, no `.git` in any case, no leading `-`), `trunk` a name `git check-ref-format --branch` takes, without a leading `-` |
| `title_max`                                 | longest task line text before it is split into title and body (0: off)                |
| `perennial`                                 | branches never shipped, rebased or deleted (git-town's list is honoured too)          |
| `require_task`                              | refuse to ship a branch no task names                                                 |
| `gate_trunk`                                | ship records each landing; a trunk push's code needs a record matching a review       |
| `[sections]`                                | `open`, `done` headings; created if missing                                           |
| `[levels]`                                  | the tier text per complexity                                                          |
| `[lanes.<name>]`                            | `kind`, `section`; `delegable`, `close`, `note`, `refuse` override the kind            |
| `[worktrees]`                               | `root`, `links_file` (a relative path inside the checkout, like `file`), `install`, `install_marker`, `disposable`; hardened, only `disposable` is read (the rest from git config: see the allowlist above) |
| `[delegate]`                                | `context`, `area_docs` (relative paths inside the checkout; one that is empty, absolute, or holds `..`, `.git` or a control character is skipped by every brief and noted by `doctor`, never read; an entry ending `/` is a directory: a brief cites its `<area>.md`, else its `README.md` or `index.md`), `doc_max_kb` (default 100: about 25k tokens, one worker's whole read; `doctor` notes a cited doc over it, 0 is off), `conventions`, `footer` (`{tasks} {ship} {wt} {id} {branch}`; `{branch}` is one shell word, quoted already where the name needs it) |
| `[review]`                                  | `checklist`, printed under `5w review`                                                |
| `[commands]`                                | how briefs spell the tools: `tasks`, `wt`, `ship`                                     |

Symlink the binary as `tasks`, `wt` or `ship` and it behaves as that tool, so a repo can keep its
existing spellings.

## Adopting it in a repo that used the shell scripts

The file format is a superset: existing `TASKS.md` files parse unchanged (checked against an
810-task queue — the only differences are words the shell version wrongly stripped out of task
text). Differences in behaviour to know about:

- `add` commits. It used to leave the row uncommitted.
- `accept` requires the task to be submitted (`--force` to override), and refuses when the branch
  moved after submit or no longer exists.
- `set` refuses closed tasks; `open` them first.
- `ship` refuses when the worktree holds gitignored files it would delete (`--discard-ignored`).
- A fenced example's id counts toward the next id, so no two lines ever share a number.
- `ship` needs no cwd, needs no git-town, can `--sync` itself, and squashes unless `--ff`
  (fast-forwards under `gate_trunk` unless `--squash`).
- `reject` requires the task to be submitted, takes the reason as the remaining arguments and accepts
  any character in it.
- The branch scans that read rework notes, submissions and ids off every branch are gone: they
  existed for a layout where every branch carried its own queue, which the scripts had already
  abandoned.
- Reads take milliseconds; the shell version took ten seconds on the same queue.

## Staying current

A project using 5W drifts in three places, and each is covered:

- **The binary.** `.5w.toml` pins the oldest 5w the project works with: `requires = "0.1.2"` (`init`
  writes it). An older binary refuses with the version to get and where, before reading anything
  else in the config — so a key it does not know cannot hide the real problem. Newer binaries run:
  releases only add config keys.
- **CI.** [ci/install-5w.sh](../ci/install-5w.sh), inlined in both wrappers, reads that same pin,
  downloads that release, checks it against `SHA256SUMS`, and — when the release carries
  `SHA256SUMS.asc` — that the sums are signed by the release key, whose fingerprint the script pins.
  `FIVEW_REQUIRE_SIGNATURE=1` makes an unsigned release fatal. Upgrading a project, locally and in
  CI, is one reviewed line.
- **Files 5W installed.** PROTOCOL.md and the hooks carry the version that wrote them.
  `5w doctor` notes a stale or hand-edited copy and a pin older than the running binary;
  `5w update-files` rewrites them in the worktree you stand in (a hook where it is, by a new file
  renamed over it), and `--pin` raises
  `requires` — left uncommitted, to review like any change. It also sets `+refs/5w/*:refs/5w/*` on
  any remote missing it, as `init` does: local like the hooks, needing no commit, and without it
  this clone reads every submitted task as open. Where `.git/config` does not take it (read-only,
  or locked), it says so in one line naming the `update-files` to run where it can be, and does
  not call the clone up to date. A stale hook in a `core.hooksPath` outside the repository that
  cannot be written (a hooks directory shared read-only) is left as it is with a note naming the
  `5w hook install <kind>` (`pre-commit` or `pre-receive`) whoever can write it runs, and the rest
  is refreshed: no place a caller can run 5w writes it.
  **It replaces PROTOCOL.md only when that file says it came from an older 5w.** A stamp equal to
  this binary's is another build of the same version — a repository's own against a released one —
  and no stamp is a hand edit; either could hold the newer text, so it refuses, names what the
  replacement would move (`-12 +3 lines`) and leaves the whole run undone, the pin included.
  `--force` replaces it anyway. `doctor` names `--force` wherever that is the command that would
  work, since its own advice must not cause the drift it reports.
- **Names a config may give.** Releases after 0.1.3 refuse a `.5w.toml` whose `file`, `archive` or
  `worktrees.links_file` is absolute, holds `..` or `.git`, or starts with `-`, whose `file` and
  `archive` name one file, or whose `trunk` is a name `git check-ref-format --branch` refuses or one
  starting with `-`, so a repository with one stops loading on upgrade: move the file inside the
  checkout and commit its relative path under that key, or rename the trunk. A `delegate.context` or
  `area_docs` entry that is empty, absolute, or holds `..`, `.git` or a control character is not
  refused: no brief cites it, and `doctor` notes each by key and value (a sibling repository's doc
  is read there, not through 5w). On a server gating the trunk (`5w hook install pre-receive`), push
  the fix before upgrading the server's 5w: the upgraded hook reads such a config as broken and
  judges pushes by the last one it takes. In a checkout, a broken config's message says whether
  upgrading 5w or editing the named value is the fix.

Nothing checks for new releases in the background: agents often run offline, and a private
repository should not call out on its own. Asking is explicit:

- **`5w version --latest`** prints this binary's version and the newest release's, and changes
  nothing (`5w version` alone is `5w --version`).
- **`5w self-update`** installs the version the project pins (`requires` in the `.5w.toml` of the
  worktree you stand in) when this binary is older — it runs even where that pin makes every other
  command refuse. `--latest` takes the newest release instead. It downloads the binary for this
  machine, `SHA256SUMS` and `SHA256SUMS.asc`, and installs only if all of these hold:
  - `SHA256SUMS.asc` is exactly one good signature, not expired or revoked, over `SHA256SUMS`, by
    the release key built into the binary ([SIGNING_KEY.asc](../SIGNING_KEY.asc)): `gpg` checks it in
    a keyring holding nothing else, and the signing subkey's fingerprint must be
    `1125DC32ECA09CA21A1810DE3491A839212CC7DB`, as [ci/install-5w.sh](../ci/install-5w.sh) pins. A
    release not signed yet is not installed.
  - `SHA256SUMS` is exactly what `ci/release.sh` writes — every line
    `<64 hex>  5w-<version>-<arch>-unknown-linux-musl` (or `-apple-darwin`, for a macOS binary),
    newline-terminated, one version (the one asked for), no name twice — or the whole file is
    refused. On macOS the `-apple-darwin` binary is the one installed, where a release has one. The
    same key signs the maintainer's commits, so a signature alone does not make a text a release: a
    signed commit carrying a sums line in its message is refused here.
  - the binary's SHA-256 matches its line.

  Only then is the running binary replaced: written beside it, synced, and renamed over it, so an
  interrupted update leaves the old binary whole; any failed check writes nothing. Downloads are
  https only (redirects too), size-capped and time-limited.

  It needs `curl` and `gpg` on PATH and refuses in one line naming the one missing. Releases are
  read from the repository's `/releases` (`Cargo.toml`'s `repository`); `FIVEW_RELEASES_URL` points
  at a mirror laid out the same way (`latest/download/SHA256SUMS`, `download/v<version>/…`).
  `FIVEW_RELEASE_KEY` names another armored public key to trust (its primary key must make the
  signature), and is honoured only when `FIVEW_RELEASES_URL` is a `file://` directory — a local
  mirror or a test — so the environment cannot redirect trust for a network download.

## Reporting problems with 5W

Most people using 5W are agents, so the path is built for them:

```
5w report "accept refused a task I had just submitted" --expected "it accepts"
5w report list | show <n>
5w report send <n> --print     # the prefilled issue URL; or --gh to create it, or no flag for a browser
```

`send --gh` creates the issue with your `gh` login, in the repository `FIVEW_ISSUES` names (default
this project's), so it needs stdin and stdout to be terminals, whoever runs 5w; off one it is
refused in one line naming `--print`. With no flag the browser opens only when stdout is a
terminal, and the issue is filed only when you submit it there; otherwise the URL is printed.

`report` saves a Markdown report under `.git/5w/reports/` with the environment (5w version and
commit, OS, git) and the **last failure 5w recorded** — the exact command and message — so the
reporter does not reconstruct it. A crash is recorded the same way and says how to report it.
**Nothing is sent** until `send`: a report can quote task text or branch names from a private
repository, so read it first. Briefs from `delegate` tell workers to use `report` when a refusal
itself looks wrong. `report` refuses a `.git/5w` or `reports` that is a symlink, lists only plain
files, and reads the failure record and each report without following a symlink in its place. The
queue and archive, `init`'s and `update-files`' files, the lock, the failure record and the reports
are never written through a symlink in the file's place either: those paths may be written by
whoever runs 5w, which can run with more reach. Nor are the queue, the archive, `.5w.toml`, the
links file and `PROTOCOL.md` read through one in the file's place: 5w would print what it read there
(as rows, as `bad value`, as `no match for`), and that may be a file its caller cannot read. Each
must be a regular file in real directories; a file the owner keeps elsewhere on purpose and links in
is refused in one line naming the fix: for the queue or archive the `rm` and `git checkout` (or, for
a link the trunk tracks, the git commands) above, for the others the link's `rm` and, where the
trunk has the file, a `git checkout` of it from there — never a copy through the link, which would
bring what it points at into the checkout. The directories on the way are checked once, before the
read, so a directory swapped for a link during the run is still followed. A FIFO or device in place
of any of them, the lock, or the failure record is refused before it is opened (`rm` it), rather
than waited on, and in place of a missed-commit marker it is not opened either (the marker counts as
unusable); only a swap in the instant between that check and the open can still make 5w wait. None
is read past a size no honest one reaches: 32 MB for the queue, the archive and a doc a brief cites,
1 MB for `.5w.toml`, the links file and `PROTOCOL.md`, 16 MB for a report or the failure record; a
larger one is refused. What an error quotes from them is escaped and cut short. The hooks follow the
same rule wherever `core.hooksPath` puts them inside a checkout, a worktree or the git directory but
not in its `hooks` (`.githooks`, `.husky`, `.git/5w`): `hook install` and `uninstall` refuse a
symlink at the hook or on the way to it from the root, and `update-files` leaves such a hook as it
is, which `doctor` notes. Which tree a path lies in is decided from the top down, resolving each
folder on the way, so a path that reaches a checkout through a linked parent (a linked home or
projects folder, `/tmp` on macOS, `~` under a linked `HOME`) is judged as that checkout. Only
`<common git dir>/hooks`, or a `core.hooksPath` outside every checkout, is the repository owner's,
and a hook there may be a link on purpose: it is written where the link points (the same through
`<link>/.git/hooks`). Where a link of the owner's, at the hook or its folder, leads into a checkout,
the rule holds from there on: a script the project tracks is kept current, and no symlink in the
checkout is followed.

5w installs the hook where `core.hooksPath` leads from the primary checkout, whatever worktree you
run it in. A relative `core.hooksPath` is read by git from the worktree a commit runs in, so a
linked worktree runs its own `.githooks`, which 5w did not install: `wt setup` and `update-files` in
a worktree install and refresh the primary's. A bare repository has no primary checkout: there a
relative one is taken from the worktree you run 5w in for `pre-commit`, else the trunk's, else the
first (passing over one whose directory was replaced by a link or another repository), and for
`pre-receive` from the repository itself, as git does. A hook inside a worktree is one
its sessions can change, so `5w commit` refuses there: where agents use it, set `core.hooksPath` to
an absolute folder outside the repository, its worktrees and their root folder, or unset it. A
`core.hooksPath` set with `git config --worktree` in a linked worktree is not where 5w installs: 5w
reads the primary checkout's setting.

Issues go to `mmmeon/5W`; `FIVEW_ISSUES=owner/repo` points them at a fork.

## Development

```
cargo test        # unit tests + end-to-end tests against scratch git repos, and the output benchmark
```

Two of the tests make a gpg key, which needs a Unix socket for gpg-agent. In a sandbox that forbids
those they fail, saying so, and are not skipped: they cover signed queue commits and release
verification. Under `pud run-jailed`, whose default jail is one, run the suite as
`pud run-jailed --offline -- cargo test`; there is nothing to download.
