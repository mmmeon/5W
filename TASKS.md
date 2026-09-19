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

- [ ] #8 Run the aarch64 release binary on real arm64 hardware @release !1 >manual
- [ ] #132 Cut over to a release-only signing subkey: generate it, pin it, and stop the commit key signing releases @release !3 >restricted
  Owner decision, 2026-09-19, closing #50: yes, separate the keys. Today one [S] subkey, 3491A839212CC7DB (expires 2028-01-01), signs every commit, every tag and SHA256SUMS, so any text an agent gets signed as a commit message is a valid signature by the release key; #9's strict SHA256SUMS parsing mitigates that, a separate key removes the class. The work: generate a second [S] subkey on the owner's key, used for releases alone; update SIGNING_KEY.asc; point ci/sign-release.sh and ci/tag-release.sh at it while commit.gpgsign and user.signingkey keep the commit subkey; teach ci/install-5w.sh and self-update to accept only the release subkey; say in the README's Release binaries which key signs what. Nothing is owed to releases already out: v0.1.2 and v0.1.3 are signed by the commit key and simply stop verifying under the new pin, which needs no note and no fallback path (2026-09-19: this repository is 5W's only user and backwards compatibility carries no weight). Needs the YubiKey for generation and a release to prove the path end to end, so it pairs with the next version bump. Found reviewing #9; decided at #50.

## Done

- [x] #3 Release 0.1.3: queue commits and squashes signed when the repository signs @release !1 >restricted via:self
- [x] #21 Decide on a version-control shim over the git operations from #16 @vcs !4 >owner needs:#16 via:decided
  Whether to put an interface over #16's named operations (trunk tip, queue commit + CAS ref update, worktree add/rm/ls, rebase onto, diff fingerprint, parent record, dirty, ref validation, signing), which system is second (jj the obvious candidate), and whether git-town's config keys stay the parent record.
- [x] #50 Decide: a signing subkey used only for releases, separate from the commit-signing subkey @release !3 >owner via:decided
  Found reviewing #9: subkey 3491A839212CC7DB signs every commit and tag and SHA256SUMS. Any text an agent gets signed (a commit message) is a valid signature by the release key; #9 mitigates with strict SHA256SUMS parsing, but a release-only subkey (and self-update pinning it) removes the class. Needs key generation, SIGNING_KEY.asc update, ci/sign-release.sh and install-5w.sh changes.
- [x] #2 Create the report label on mmmeon/5W so 5w report send can apply it @report !1 >restricted via:self
- [x] #131 Tests appended at the end of tests/flow.rs collide on every parallel branch @tests !3 branch:tests/task-131 submitted:925312cd1161781fb11786fea80b4832562431a2 via:review reviewed:ff8c694bcdb5dbc3d19237323675dbb3036cf41d
  Every branch adds its tests at the same last line of a 10,000-line file, so every rebase onto main conflicts there. It happened three times on 2026-09-18 (#127, #128, #130); each resolution was placement only, no content in dispute. The cost is not the manual resolution: a round whose branches collide has to be shipped serially, because each rebase must be re-verified after the one before it lands, which forfeits `5w accept <ids...>` followed by `5w ship --accepted` — the shape that makes a round's queue edits one commit instead of one per task — and two of that day's four needed `--at` re-accepts on top. Colliding tests are what keep the chore-to-code ratio up. Two shapes to choose between, and say which: (a) a convention that a test goes beside the ones it relates to, with a line in `[review].checklist` and the delegate footer so it is checked rather than remembered — cheap, but it is another rule with nothing that fails when it breaks; (b) split tests/flow.rs by area (ship, queue, ci, wt, lint, store) so branches touch different files by construction, which removes the collision rather than asking people to avoid it, at the cost of one large mechanical move. Tests stay end to end either way, driving the binary against scratch repositories, and the helper `impl Repo` block has to stay reachable from each file.
