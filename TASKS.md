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

## Done

