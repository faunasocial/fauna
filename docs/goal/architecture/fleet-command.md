# The fleet command — public summary

> The full document is a design for how each goal the maintainers set for
> their private development machines gets a whole plan that is scheduled
> across them, and is not published. This abridged summary covers
> what a contributor needs; other documents in `docs/goal/` that reference
> `fleet-command.md` resolve here.

## What a contributor needs to know

Nothing in this repository requires any of it. The maintainers' machines are
handed their work from one scheduler; this document describes one more input to
it.

Two facts from it describe the shape of the work rather than the private setup:

- A check runs on the cheapest machine that can prove what it proves, and a
  slow or scarce machine is given only what no other machine can prove, after
  the cheaper checks of the same change have passed.
- A step that needs a maintainer's decision is part of the plan from the
  start, so the question is asked as early as it can be stated and several are
  asked together; no such decision moves to an automated session.

Everything else — the machines, the figures, the scheduler's mechanics and the
rulings it would amend — is private.
