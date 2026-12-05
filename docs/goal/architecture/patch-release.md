# The patch release — public summary

> The full document records how the maintainers' private release tooling
> releases a security fix between two weekly releases, and is not published.
> This abridged summary covers what a contributor needs; other documents in
> `docs/goal/` that reference `patch-release.md` resolve here.

## What a contributor needs to know

Nothing in this repository requires any of it. It concerns only how the
maintainers prepare a release.

Two facts from it describe the shape of the work rather than the private setup:

- When a security hole in a released version is known to be exploited and the
  affected code is in use in something that was shipped, the fix is not held
  for the next weekly release. A release is made from the newest released
  version's source plus the smallest change that closes the hole, and it ships
  only the parts the hole reaches; the other parts keep the version they have.
- The fix is made on the main branch first, and the release takes it from
  there, so the next weekly release contains it as well.

The design is not built yet. Everything else — the evidence that starts such a
release, the tool that makes and checks it, and its time budget — is private.
