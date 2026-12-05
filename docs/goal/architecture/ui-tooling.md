# UI tooling — public summary

> The full document describes part of the maintainers' private development
> setup and is not published. Other documents in `docs/goal/` that reference
> `ui-tooling.md` resolve here.

## What a contributor needs to know

Nothing in this repository requires any of it. The maintainers keep a set of
development tools that read the UI specification, the use cases and the test
records together, to answer questions such as which elements a use case
touches and where a page shows more than its use cases need. Two of them go
further: one computes where elements would sit if a kind of person's use cases
alone decided, and one has a reader who knows nothing of the product walk a use
case's screens and say what it would do next. Both only propose changes; what
an app shows is decided by the specification and the documents that own it,
[`../ui/README.md`](../ui/README.md) and
[`../behavior/main-use-cases.md`](../behavior/main-use-cases.md). How the
tools are built and run is private infrastructure and out of scope for this
repository.
