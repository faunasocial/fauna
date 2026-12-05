# Release gate kinds — public summary

> The full document is the maintainers' record of which of their private
> post-merge checks a release reads, and what proves each on the release's own
> tree, with the wall-clock cost measured on their own hardware. It is not
> published. This abridged summary covers what a contributor needs; other
> documents in `docs/goal/` that reference `release-gate-kinds.md` resolve here.

## What a release waits on

A release is a frozen tree. What it must know is whether each claim about what
ships — it builds, its suites pass, a store build leaves out what it must, the
wire stays compatible — holds on that tree, and whether the tooling that cuts
the release passes its own tests. The state of the checks on the moving
integration branch is not that fact, so a release does not wait on it.

Every check therefore has one of three kinds: a **claim** about the product,
proven on the release's tree by a reading the release already makes or by the
check's own command run on that tree; **tooling** of the project's own, which a
release never reads; or **release tooling**, read green on the integration
branch when the release is cut. Everything else about the checks is private.
