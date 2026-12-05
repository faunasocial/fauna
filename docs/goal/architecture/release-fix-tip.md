# The fix tip — public summary

> The full document records how the maintainers' private release tooling takes
> the fix of a failed check into a release that is already in progress, and is
> not published. This abridged summary covers what a contributor needs; other
> documents in `docs/goal/` that reference `release-fix-tip.md` resolve here.

## What a contributor needs to know

Nothing in this repository requires any of it. It concerns only how the
maintainers prepare a release.

Two facts from it describe the shape of the work rather than the private setup:

- A release starts from one commit of the main branch that has passed every
  check. When a check fails later, the fix is made on the main branch first,
  and the release then takes that fix alone: the starting commit plus the
  fixes, and nothing else that was added to the main branch in the meantime.
- The commit a release is published from is made by a tool from main-branch
  commits, and every check that reads it makes it again from them and compares
  the result, so it cannot contain anything that was not on the main branch.

Everything else — the tool, its records and the checks it runs again after a
fix — is private.
