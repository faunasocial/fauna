# Release integrity — supply-chain & shipped-code trust — target state

Owns: release-integrity, container-image-trust, ci-action-pinning, official-apps-list, re-run-grant
Status: ratified — threat model + priority ordering user-ratified 2026-06-28/29; § Third-party container images ruled 2026-08-27 (refutable) — pins + gate BUILT the same day, the mirror pipeline BUILT 2026-08-29 (bundle flip pending one dispatch); § Third-party GitHub Actions ruled 2026-08-31 (refutable) — pins + gate BUILT the same day
Authority: owns release / supply-chain / build-time trust — the integrity of the code Fauna ships to users (dependency verification, trust tiers, dossiers, release signing, client blast radius) and the controls that protect it. Neighbours that do **not** own this: [`security.md`](security.md) owns **runtime** crypto discipline + transport trust (sign-over-CID, verification recipe, decode-strictness, key-management invariants); [`build-system.md`](build-system.md) owns build **mechanics** (recipes, the self-hosted CI runner, ghcr image channels, Watchtower deploy, `deploy-verify`) — not the trust model over them. The **known-vulnerability checks** over the tracked lockfiles — the hosting service's alerts, the module-level Go check, the Swift packages' check, the daily schedule, the locked npm closure, every advisory exception list, and the release attempt's advisory reading — were split 2026-10-18 to [`dependency-advisories.md`](dependency-advisories.md), which wins on those questions.

> **Audience:** everyone working on the ship pipeline — CI workflows
> (`.github/workflows/`), the merge script, the nest Docker image, the
> client installers/updaters, dependency manifests, `build.rs`, proc-macros, or
> any code that decides *what reaches a user*.
>
> **Design record + current-state map + verified infra facts:**
> (tracked internally; ratified 2026-06-28).
> **Threat model + priority ordering ratified by the user 2026-06-28:** same
> design doc § *Threat model* (transcribes the user's verbatim reasoning).
> **ECS-specific instance** of the same dev-machine-compromise threat:
> (tracked internally; ratified 2026-06-28).

## Goal

Protect **the integrity of the code Fauna ships to users — client code foremost**
(the client is the plaintext endpoint; a malicious client update defeats E2E
entirely, which no server-side guarantee touches). The asset is **user data**;
shipped-code integrity is the proxy.

The deliverable is an **automated, human-free** posture such that **no single
dev-tier machine compromise** — a rogue / prompt-injected AI session, a popped dev
VM, or a malicious dependency pulled by a session's build — **can ship code to
users**, across all ship pipelines (nest + 6 apps), **with fleet merge velocity
preserved.** Controls gate **releases** (what users run), **never merges** (dev
velocity is non-negotiable — thousands of autonomous sessions), and there is **no
human in the loop** of a release (USER-RATIFIED 2026-06-28: *strict — no human
ever*, even on the rarest high-risk surface).

## The only configuration surface still applies

Nothing here introduces an "operator." Trust tiers, the controls, and any signing
keys are **deployment/build wiring + hard-coded Rust constants**, never a
user/admin choice and never a hand-edited knob (`principles.md` § One
configuration surface). A user/admin never sees these controls;
they only ever receive an artifact that has already passed them.

## Defense priority — what actually protects user data (USER-RATIFIED 2026-06-28)

The terminal harm is *compromised code shipped to users*. The cheapest road to it
is the **in-source** route: a dev-tier attacker poisons `origin/main` (gateless
ff-push, no review) and the pipeline faithfully builds and ships it. **No
signature, attestation, or reproducible build helps against in-source malice — it
reproduces and gets *blessed*** (user: *signing "does nothing more than bless that
malware"*). So the defense is ordered by what bites the in-source route, not by
what is cryptographically satisfying:

**PRIMARY — source-side prevention + detection + containment:**

1. **Dependency verification — minimize + pin + vet the *shipped* surface.** The
   only genuine *prevention* lever against dependency malware is not pulling it in:
   a small, pinned, actually-reviewed shipped dependency closure. This is the
   **first deliverable** (§ *Dependency verification*).
2. **Detection speed + transparency.** A dev-machine compromise that introduces
   *stealthy* malice cannot be prevented human-free (accepted limit, below); the
   defense degrades to finding it fast. Audit/anomaly signal on the rare high-risk
   surface (new dep, lockfile, `build.rs`, workflows, `Dockerfile`, crypto,
   updater), an append-only transparency trail, and — decisively —
   **open-sourcing** (planned shortly), which lets anyone read and reproduce the
   source: a *stronger* transparency guarantee than a signature, and the one
   legitimate "users can verify we don't lie about the source" value.
3. **Client blast-radius limits.** Because the client is the E2E endpoint, even a
   shipped malicious update must not be able to *silently* exfiltrate plaintext or
   keys: constrained / observable client egress, key export gated on explicit user
   action. Containment for the case prevention and detection both miss.

**SECONDARY — release signing + consumer verification (kept, built last).**
Signing + a consumer that verifies it closes **only** the gap *between* approved
source and the shipped artifact — **build-time injection** (tampering on the self-hosted CI runner)
and **distribution-channel tampering** (poisoning ghcr, swapping a binary, MITMing
an update). That gap is real and wide open today (Watchtower verifies nothing),
and closing it once is cheap insurance worth having. But within the *stated* threat
model — a dev-tier machine compromise — the attacker holds the push key and takes
the in-source route signing cannot stop, so **signing is secondary, not the
linchpin, and must never be sold as the protection.** Sequence it last (§ *Release
signing*). Reproducible builds stay a *lower-tier* control (malicious maintainer /
build-time injection), never the primary defense.

**Accepted limit (USER-RATIFIED):** a *stealthy in-source malicious dependency*
that passes vet/audit/policy reproduces faithfully and ships. The posture stops the
single-machine-compromise class and makes everything detectable + contained; it
does not achieve perfect prevention. *"Stealthy dep malware that fooled reputable
users will fool us too."*

**Shipped runtime semantics (2026-08-19):** release artifacts build with
`overflow-checks = true`, so a debug test's overflow red-verify is evidence about the
shipped binary and a missed arithmetic guard fails one contained request loudly instead
of silently corrupting cross-principal state. Ruling, reasoning, and escape hatches:
[`build-system.md`](build-system.md) § Shipped-profile overflow checks.

## Trust tiers (target state)

Every machine in the ship pipeline sits in exactly one tier. The invariant: **the
authority to run untrusted code and the authority to ship to users MUST NOT live
on the same machine.**

- **Tier 2 — dev fleet** (Linux/Windows/macOS dev VMs, **all AI sessions + their
  dependency trees**). Runs untrusted code. **Holds NO unilateral ship
  authority** — *proposes* source (writes to `main`), cannot *release*.
  **Proposing source to the public repository is confined to ONE Tier-2
  machine (user-directed 2026-08-28): the Linux dev machine's standing mirror
  is the repository's only push origin** — still a proposal (the public CI and
  branch protection gate the merge), narrowed to one box so the publish
  tooling, the per-machine personal-terms file and the clone are kept in
  lockstep in exactly one place; the mechanism, the mirror's incremental
  contract and the mac/win build-fixture role → [`merge-gates.md`](merge-gates.md)
  § Local-merge gates → *The standing mirror and the push origin*.
- **Tier 1 — build infra** (the self-hosted CI runner, GitHub-hosted runners). Builds **only
  gate-approved source.** Scoped, short-lived credentials; no standing dev-fleet
  credentials; no untrusted code beyond the source admitted.
- **Tier 0 — the gate + release authority.** A minimal, single-purpose, hardened
  machine **off the dev-fleet attack surface** (different host — preferably **not**
  the shared host the dev VMs run on; different software; different creds; no AI sessions). Its
  primary job is the automated dependency-verification + detection gate; it also
  holds any release-signing key (the secondary control). *Provisioning is a
  user-gated open decision — until it exists the gate runs in advisory mode.*
- **Tier 3 — the deployed boxes** (the organisation's three nests — the dev nest
  the private pipeline verifies, the test nest the public one verifies, and the
  acceptance nest that tracks what it promotes, [`org-nests.md`](org-nests.md);
  added 2026-10-10). Runs **stranger input** — once a box serves users, the whole
  internet's — and holds **no authority over anything but itself**: no dev-fleet
  credential, no registry credential, no cloud credential, nothing valid on
  another box. **Trust flows from Tier 2 toward Tier 3 only**: a dev machine
  deploys to a box and observes it through gates that print verdicts; a box can
  act on no tier above it. **The cloud credentials that control the boxes are
  held per trust tier, never per deployment as a whole** — four projects cut by
  who holds each token — `zone` (the nests' one zone), `uat` (the dev and test
  nests), `acceptance` (the fauna.build box), `production` (the apex zone and
  the front door) — a token per consumer, and the acceptance and production
  tokens never in CI. The threat enumeration — who attacks a box, what a fallen
  box reaches, the mitigation per path — is
  [`deployment-threat-model.md`](deployment-threat-model.md).

## Dependency verification (the first deliverable)

> ⚠️ **READ FIRST — until 2026-07-17, NOTHING in this section ran. Present-tense prose
> below describes CODE, not behaviour.** Verified 2026-07-17: all **200** runs
> `supply-chain.yml` has ever had (2026-03-30 → 2026-07-17) concluded `failure`, every job
> with `steps: []` after 3-4s, on GitHub's billing error — *"The job was not started because
> recent account payments have failed…"*. **Not one of `cargo-vet` / `cargo-audit` /
> `cargo-deny` / `govulncheck` / `vendored-forks` / `dep-prescan` had ever executed.** The
> 2026-06-01 § S1 review restored this workflow's triggers *specifically so vuln scanning
> would run*; that fix was **inert on arrival** — the missing thing was a runner, not a
> trigger. Billing stays unfixed **by choice** (user decision 2026-07-16 —
> `merge-gates.md` § CI enforcement is the authority on the posture).
>
> **Repair (2026-07-17):** the workflow's jobs were pointed at the billing-exempt **self-hosted
> runner**. ✅ **OBSERVED the same day — scanning RUNS, and this block's "pending" caveat is
> CLEARED.** Runs `29580191806` + `29580271394` executed there (push-triggered, no dispatch
> needed); every job recorded 7–10 real steps, against `steps: []` for all 200 prior runs. So the
> present-tense prose below now describes **behaviour**, not merely code — with two exceptions
> called out inline: `govulncheck` **scanned a Go toolchain the shipped image did not use** (a
> gate-fidelity defect — the scan pinned `go1.26.4` while the image floated to the fixed 1.26.5;
> **RESOLVED 2026-07-18** by pinning the Go toolchain exactly and driving the scan + image from one
> source — `build-system.md` § Go toolchain pin), and `cargo-audit` is RED. **Authority on the
> posture, the per-job results, the measured contention, and the gate-fidelity resolution:
> `merge-gates.md` § CI enforcement + `build-system.md` § Go toolchain pin** — do not restate those numbers here.

> **The dated history now lives in its own doc (split 2026-10-05).** Every dated `Correction` / `Update` entry this section accumulated — from the first real scan (2026-07-17) through the pre-scan ledger's npm leg (2026-10-05): the advisory triage and each disposition, the `cargo vet` drifts and re-greenings, the wasmtime tree's pre-scan and dependency review sandbox review, the ledger's seeding — was carried **verbatim** to [`dependency-verification-log.md`](dependency-verification-log.md), and a citation of the form *§ Dependency verification, the `<date>` entry* resolves there. New dated entries are appended to the log, never here. This section keeps the current-state target below; the status of each scanner today is § *Implementation status today*. The one lesson the log keeps teaching stays here: **a scanner result is valid only for the lockfile state it ran against — re-run the scanners after the last dependency edit, never before, and measure a remediation's effect rather than predicting it.**

Verification today is **hollow** — and, until repaired on 2026-06-28, was not even
passing. `cargo vet` rests on a large **exemption backlog** (770 grandfathered
crates) + imported third-party audits, with only **22 Fauna audits** (as of
2026-07-07; the first landed 2026-06-28) — *"passing"* means *"grandfathered or
covered by someone else's audit,"* not *"we reviewed it."* Worse, the gate had **drifted RED**: the fleet
adds/bumps deps via the merge gate without running vet, so `Cargo.lock` outgrew the
`[exemptions]` snapshot and `cargo vet --locked` failed on **165 now-uncovered
crates** (plus a stale `[policy.fauna-bridge-smtp]` for an excised crate and a
missing `audit-as-crates-io` for the vendored `ksni` fork) — breaking `release.yml`
and the new merge-path trigger. A perpetually-red gate gives **zero** signal (a new
bad dep is indistinguishable from the 165 stale ones), so step 0 of the burn-down is
keeping it green: refresh imports + `cargo vet regenerate exemptions` (`just
vet-regen-exemptions`) re-grandfathers the genuine backlog. And the audit had never
run on the path the fleet uses (the merge gate's ff-push has no audit gate; `cargo
vet`'s PR trigger is skipped by direct merges — now closed by the merge-path trigger;
`build-nest-image.yml` has none, and at the time did not even build `--locked` —
the `--locked` half is **closed** (S6, 2026-07-05, validated by a real production
build 2026-07-07; see § *Implementation status today*), the missing audit gate on
that path is not). Target state:

- **Define the *shipped* dependency closure** — the crates that reach a user (nest
  image + each app binary), separated from dev/test/bench-only deps. Verification
  effort concentrates here; the build-time-executing subset (`build.rs` +
  proc-macros) is highest-priority within it (it runs arbitrary code at build time).
- **Pin everything** the shipped closure resolves — `Cargo.lock` is authoritative
  and **`--locked` is enforced in every shipped build** (including the nest image),
  git deps pinned by `rev`, web deps by SHA-512 integrity.
- **Replace exemptions with real review for the shipped closure, driven by a
  dependency dossier + scoring system.** For *every* dependency — direct or
  transitive — maintain a dossier (authors/publishers, GitHub stars, OpenSSF
  Scorecard, downloads, usage in other projects / reverse-dependents,
  documentation, crate age/cadence, advisories, `unsafe` surface, build-time-exec
  flag, source size) and a **score** that triages **how much of the code we read**
  (read-all / read-the-risky-parts / reputation-trust). Reputation normally only
  lowers the read depth to "read the risky parts"; **skipping the source read
  entirely is a rare exception reserved for major-company / institutionally-backed
  crates** (organizational accountability, not mere popularity — a popular
  single-maintainer crate is still read; USER-RATIFIED 2026-06-28). Drive shipped-
  closure crates from `[exemptions]` to Fauna `audits.toml` entries at the
  score-mandated depth — so a shipped dep is one Fauna *reviewed*, not one the list
  grandfathered. **Apply retroactively to all existing deps and as a gate before any
  new dep** (USER-RATIFIED 2026-06-28). The score is a triage prioritizer, not a
  verdict; the review labor is an AI-fleet fan-out (one agent per crate, by score);
  the result is recorded in cargo-vet (delta audits cover version history).
  (Design ratified 2026-06-28; tracked internally.)
- **Every review effort is logged with full provenance** (USER-RATIFIED
  2026-06-28): the **exact Claude model version** that did the reading (so a later
  model can re-review what an older one passed), the **exact dependency version**
  read, and **where the bytes were fetched from + their content hash** — bound to
  the `Cargo.lock` `checksum` (crates.io) or git `rev`, so a review applies only to
  the exact bytes the build pulls, and a hash mismatch reverts the crate to
  unreviewed. Append-only; it is the evidence trail.
- **Surface today** (`dep-inventory`, the source of truth; refreshed
  2026-06-28 after the baseline repair): **1042 third-party crates** (1142 total −
  100 Fauna-local), **833 shipped** (685 in the nest closure), **214
  build-time-executing** (proc-macro/`build.rs`), **770 exemptions**, and a
  **129-crate priority-1 read-first list** (shipped + build-time-exec + still
  exempted) at that baseline. As of 2026-07-07 (`supply-chain/audits.toml`):
  **22 Fauna audits** (the `async-trait`/`futures-macro` pilot + Batch 1a), the
  priority-1 backlog at **109 crates** (per the dependency-review track's log, tracked internally).
  *(The pre-repair
  "124" undercounted: the 165 unvetted-and-unexempted crates fell outside the
  inventory's "still exempted" filter, so re-grandfathering them made the backlog
  honest — the count is only meaningful once the exemption set covers the full
  unvetted closure, i.e. the gate is green.)* **Re-verified 2026-07-23** (`just
  dep-inventory`, live run): **1197 third-party crates** (1328 total − 131
  Fauna-local — Fauna-local grew with the windows-workspace-unification merge,
  which folded `apps/fauna-windows`'s six crates into the root workspace with
  zero third-party dep churn), **916 shipped** (673 in the nest closure), **251
  build-time-executing**, **856 exemptions**, and the priority-1 backlog now at
  **131 crates** — up from 109, against a **still-22** Fauna-audit count (no new
  audits landed since Batch 1a): the unvetted shipped surface is growing faster
  than it is being reviewed, the opposite of the "Minimize" goal below.
  **Re-verified 2026-08-13** (`dep-inventory`, live run, 3 weeks after the
  2026-07-23 figures above): **1182 third-party crates** (1325 total − 143
  Fauna-local — the growth is continued feature landings, not a single merge),
  **905 shipped** (694 in the nest closure), **247 build-time-executing**, **852
  exemptions**, and the priority-1 backlog now at **132 crates** — against a
  **still-22** Fauna-audit count (`supply-chain/audits.toml`, 22 `[[audits.*]]`
  entries, unchanged since Batch 1a): the trend called out on 2026-07-23 continues
  — unvetted shipped surface roughly flat-to-growing while reviewed crates stay
  at 22. **Re-verified 2026-08-26** (`dep-inventory`, live run, 13 days after
  the 2026-08-13 figures above): **1161 third-party crates** (1311 total − 150
  Fauna-local), **895 shipped** (693 in the nest closure), **241
  build-time-executing**, **849 exemptions**, and the priority-1 backlog now at
  **130 crates** — down from 132, against a **still-22** Fauna-audit count: the
  first reversal of the growing-backlog trend noted above, driven by dependency
  removal (the WireGuard-stack deletion) rather than review throughput — the
  "reviewed crates stay flat" half of the trend still holds.
  **Re-verified 2026-09-16** (`dep-inventory`, live run, 21 days after the
  2026-08-26 figures above): **1161 third-party crates** (1316 total − 155
  Fauna-local), **882 shipped** (682 in the nest closure), **241
  build-time-executing**, **836 exemptions**, and the priority-1 backlog now at
  **129 crates** — roughly flat (130 → 129), continuing the 2026-08-26 reversal
  (shipped/nest-closure/exemption counts all fell further, consistent with more
  dependency removal rather than net feature growth pulling in new deps),
  against a **still-22** Fauna-audit count (`supply-chain/audits.toml`, 22
  `[[audits.*]]` entries) — the "reviewed crates stay flat" half of the trend
  still holds, now three consecutive re-verifications (2026-08-13 →
  2026-08-26 → 2026-09-16) with zero new Fauna audits landed.
- **A dependency / lockfile change is a high-signal, audited event on the real
  merge path** — `cargo vet` + `cargo audit` (+ a `cargo-deny` source/ban/license
  policy) run on every `main` push that touches dependency files (not only PRs and
  the scheduled cron — daily since 2026-10-04), so the gateless ff-push no longer outruns the audit. *Caveat:*
  any check enforced at merge time runs on Tier 2 and is bypassable by a
  malicious session — so the **authoritative** check is the post-push re-validation
  on clean infra (CI today; Tier-0/Tier-1 in target state), which an attacker would
  have to compromise *separately*. This is a **detection** guarantee, not pure
  prevention (consistent with the accepted limit).
- **Minimize** — track the shipped-closure crate count and reduce it; a new shipped
  dependency is a deliberate, reviewed addition, not an incidental transitive pull.
- **Publisher trust (`cargo vet trust`) — ruled 2026-10-02 (refutable): Fauna records NO `[[trusted]]` entries; an exemption stays until a Fauna audit replaces it.** `cargo vet suggest` proposes trusting the crates.io publishers that the imported `mozilla` and `bytecode-alliance` audit sets trust (thirteen accounts on 2026-10-02 — `dtolnay`, `cuviper`, `rust-lang-owner`, `epage`, `kennykerr`, `BurntSushi`, `alexcrichton`, `seanmonstar`, `JohnTitor`, `Amanieu`, `Darksonn`, `Thomasdezeeuw`, `sunfishcode`; the set moves with the imports), which would clear exemptions wholesale. Declined, as policy, for four reasons. (1) A `trusted` entry is the "skip the source read entirely" tier applied to every future version the account publishes, and the 2026-06-28 ruling above reserves that tier for institutionally-backed crates decided per crate — reputation lowers the read depth, it never waives the read; every suggested publisher but `rust-lang-owner` is an individual maintainer account, exactly the "popular single-maintainer crate is still read" case. (2) An exemption is pinned to one version, so every bump surfaces as a vet-red that a session re-grandfathers with its eyes open (the 2026-09-08 and 2026-09-10 entries are that mechanism working); a trust entry is open-ended and silent — the next version lands reviewed by nobody. (3) Trust binds to a crates.io account, the compromised-maintainer vector itself; the imported wildcard audits that cover the wasmtime family are a different claim — bound to trusted publishing from a named repository's release workflow and vouched for by an organization that reads code — and stay import-side. (4) `dep-inventory`'s priority-1 backlog is "shipped + build-time-executing + still exempted" (the `dep-inventory` script): a trusted crate drops out of the backlog without having been read, which makes the count dishonest in the way the pre-2026-06-28 "124" was. What may change it: a per-crate decision at dossier time for a publisher that is an organization's release account (`rust-lang-owner` is the one candidate in the list above), recorded as a `[[trusted]]` entry whose `notes` carry the dossier's organizational-accountability finding. Importing a further audit set (`cargo vet suggest` names `zcash`) is a separate question — an import is an audit someone performed, not a trust grant — and welcome whenever a set covers shipped crates.

### Vendored forks (`[patch.crates-io]` / path sources)

A **vendored fork** — published crate source copied into the tree and consumed via a
path dep or a `[patch.crates-io]` override — **leaves cargo-vet's model entirely**,
and cargo-deny does not compensate (its `sources` check is crates.io-only with
`unknown-git = "deny"`, yet passes with a fork present: a path/patch source is not an
"unknown source"). Live instance: `libs/ksni` (published ksni 0.2.2 + a 3-file
xdg-activation patch, with its build-time code generator replaced by the committed output).

- **Every fork carries an explicit `[policy.<crate>] audit-as-crates-io` entry, and the
  answer is `false`.** A fork must **not** inherit audits written against the real
  published bytes: ours differ by the patch, so a Mozilla/Google audit of
  `ksni@0.2.2` would not describe what Fauna ships. `true` would launder someone
  else's audit of *different bytes* into coverage of ours — the failure mode is worse
  than no coverage, because it reports as green. (Ratified for `ksni` 2026-06-28.)
- **The consequence is deliberate, and must never be mistaken for coverage:** `false`
  means cargo-vet requires *nothing* for the fork. A fork's trust rests on three
  compensating controls, not on the gate — (a) **provenance at vendor time** (cargo
  verified the registry checksum before the source was copied in); (b) a **PATCH.md**
  naming the upstream version and rationale, plus `// FORK (...):` marker comments on
  divergent code sites, so a reader can tell patch from upstream; (c) the **re-vendor
  drift check** — *the tree equals the pristine published source MINUS exactly the
  recorded divergence* — which is the only control that survives a future re-vendor.
- **(b) is documentation, not a control — never let it gate anything.** A marker comment
  proves nothing: whoever tampers with the tree can also type the marker, so a check that
  accepted "this hunk is labelled, therefore it is fine" would report **green on a
  backdoor** — the same failure mode this section rejects for `audit-as-crates-io =
  true`. Labels are also *incomplete* by nature: `libs/ksni` carries no markers at all,
  describing its patch in PATCH.md prose instead.
  So the labels help a human read the diff; only (c) decides.
- **(c) is the gate, and it compares bytes.** `supply-chain/vendored-forks/manifest.json`
  records, per fork, the pristine published `.crate` + its **crates.io-published checksum**
  and the exhaustive set of paths allowed to differ, each pinned to its expected content
  hash. `dep-vendor-drift` (CI: the `vendored-forks` job) asserts every other file is
  byte-identical to the published source and fails closed on anything unrecorded — an
  unlisted edit, an unlisted new file, a resurrected deletion, or a listed file whose
  content moved. This collapses the reviewable surface of a re-vendor from an unreadable
  whole-crate diff to a ~12-line manifest delta, and it is what makes `--update` safe to
  offer: the diff *is* the review. The check is **hermetic** — the pristine `.crate` is
  committed, so the gate needs no network (the same reasoning that keeps cargo-vet on
  `--locked`). Its anchor still has external authority: `pristine_sha256` is the value
  crates.io publishes, so tampering cannot stay invisible — it must also rewrite that
  constant into a public, permanent disagreement with the registry, which
  `dep-vendor-drift --verify-upstream` (network, deliberately not in the gate)
  re-checks on demand.
- **⚠ The gate's fail-closed guarantee only holds when it *runs* — until 2026-07-22, a
  direct edit to a fork's own tree never triggered it.** `supply-chain.yml`'s trigger
  `paths` filter covered dependency manifests (`Cargo.toml`/`.lock`, `supply-chain/**`)
  but not the fork trees themselves, so a commit editing a fork's source directly
  (`libs/ksni/`; e.g. a clippy fix) fired nothing — the drift sat
  undetected until the next scheduled cron. Found when a commit drifted `libs/ksni`
  (5 files) silently for days. Fixed by adding every fork tree (`libs/ksni/**`, …)
  to the trigger's `paths` filter; the check itself (below) was never the gap.
- **⚠ `cargo vet --locked` cannot enforce the first bullet — the drift check does
  instead.** Deciding whether a local crate matches a published version needs crates.io
  metadata, which `--locked` will not fetch — so `cargo vet --locked` (the gate in
  `supply-chain.yml` + `release.yml`) **silently skips a fork with no policy entry**,
  while plain `cargo vet` (`just vet`) hard-errors demanding one. A new fork therefore
  lands **green in CI** and reds only the next session to run `just vet` locally.
  `dep-vendor-drift` closes this **without** asking the unanswerable-offline question: it
  never checks whether a name shadows a published crate, only that a fork's three
  declarations agree, which is pure local TOML/JSON — **(A)** every `[patch.crates-io]`
  path override has a policy entry; **(B)** policy-entries-carrying-the-flag ==
  manifest forks, a bijection (a crate declared a fork to cargo-vet but absent from the
  manifest is an *unchecked* fork, since the flag means vet requires nothing); **(C)** the
  flag is `false`. Adding the entry remains a **manual step of vendoring** — the gate now
  fails closed when it is skipped.
- **Residual gap: a fully *undeclared* fork.** Published source copied to a plain path dep
  with no `[patch.crates-io]`, no policy entry and no manifest row cannot be detected
  offline — recognising that the name shadows a published crate is exactly the crates.io
  lookup `--locked` refuses. Plain `just vet` remains the backstop (it hard-errors on
  "non-crates.io-fetched packages match published crates.io versions"), which is one more
  reason to run it when touching this area. `libs/ksni` is that shape, declared.
- `supply-chain/config.toml` is **cargo-vet-managed** — any non-`--locked` run rewrites
  it and **strips comments** — so a fork's rationale cannot live there. It lives here.

### Reviewing untrusted source without being subverted (USER-RATIFIED 2026-06-29)

The dependency review is **itself an attack surface**: a malicious crate author
controls every byte the reviewer reads and can target the reviewer. Beyond stealth
(threat 1, the accepted limit), two prompt-injection failure modes: **(2a) verdict
subversion** — the reviewer is induced to *accept* the malware, which ships to users
undetected; **(2b) machine compromise** — injection during review (or a malicious
`build.rs` during a verifying build) compromises a dev machine, and the attacker then
ships at will. The earlier soft-rollout's *"reading executes nothing, so it is safe on
a credentialed machine"* answers **neither** for low-reputation source:
reading-executes-nothing addresses build-time **code** execution, but an LLM reviewer
is an **execution engine for the text it reads** (2b), and the review **dependency review sandbox is
irrelevant to whether the verdict is subverted** (2a). So untrusted / low-reputation
review splits into **two orthogonal layers** (high-reputation, already-shipping crates
stay reviewable on a credentialed machine — the prior soft-rollout holds *there*):

- **Containment (defeats 2b) — dependency review sandbox.** The *reading* of untrusted source and the
  *building* of it (`build.rs`/proc-macros) run in a **credential-free isolated
  environment** (no SSH/`gh` token/push/deploy creds; egress default-deny + captured),
  so an injected reviewer or malicious build script is trapped — it cannot pivot to
  the dev fleet or the ship pipeline. **The dependency review sandbox buys containment only — it does
  nothing for the verdict.** (Build containment: the ECS isolated-build plan. Read
  containment: a credential-free local container or the cloud review surface.)
  **Read dependency review sandbox PINNED 2026-09-06, refined 2026-09-09 (user-directed): Claude Code on
  the web, against a private, single-purpose sandbox repository, connected to
  claude.ai through a DEDICATED GitHub account that is a member of no organization
  and a collaborator on that one repository only — never the project owner's
  personal account, never the project's own repositories — in a cloud environment
  whose network access level is `None`, verified black-box before the first review.**
  Why the dedicated account: the vendor's own documentation states that a cloud
  session "can access any repository the connecting GitHub account can see, not just
  the repositories the Claude GitHub App is installed on" and that the App install
  "is not a session-level access control" — so scoping the App to one repository
  fences nothing, and the 2026-09-06 wording ("the dependency review sandbox holds exactly one
  credential, the repository-scoped app grant") was wrong. What fences a session is
  (i) the connected account's own GitHub visibility — hence the dedicated account,
  since the owner's personal account administers the project organization; (ii) the
  vendor's GitHub proxy, which keeps the real token outside the VM (the session sees
  only a `proxy-injected` placeholder), restricts `git push` to the session's own
  branch, and limits API and release-asset requests to the session's attached
  repositories; and (iii) the environment's `None` level — the onboarding-created
  Default environment is `Trusted`, whose allowlist reaches crates.io and raw GitHub
  content, so a review never runs there. The App is nonetheless installed — the web
  UI lists only repositories it covers — on the sandbox's *owning* account, scoped to
  the sandbox alone; it fences nothing, and its declared permissions widen the
  surface (write on workflows, actions and repository hooks), so GitHub Actions stay
  disabled on the sandbox (the App holds only read on administration and cannot
  re-enable them) and the sandbox's webhooks are audited before and after every
  review run, any webhook being a stop. Under `None` the session still reaches the
  vendor API and the attached repository through the proxy, which is what the
  black-box check probes: registry and raw-content fetches must fail, the project's
  own repositories must be unreachable by `git ls-remote` and by API, the sandbox
  must be reachable, and no real credential may appear in the environment (credential
  variables hold the proxy's placeholder; the session's own vendor messaging token is
  the one real value, and reaches only that session). A session can ask to attach
  further repositories, bounded by the connected account's visibility — the reason the
  dedicated account, not the App, is the fence. The crate
  source is pushed *into* the sandbox from a dev machine (checksum-verified against
  the registry index first), and findings leave it only as JSON files the aggregator
  parses as data — no session on a credentialed machine reads them raw; a **factual
  read** (fixed questions about one approved file of any third-party project, no
  certify — first run 2026-10-20 on KIO's service-menu loader) leaves the same way,
  as enum verdicts and bounded ASCII sentences a validating script parses before
  anything prints. First
  exercised on the kache build-cache review, which also serves as the dependency review sandbox's
  shakedown. **Launching a dependency review sandbox session from
  a dev machine is allowed only through a path that pins repository, environment and
  model and hands back nothing the session wrote (verified 2026-10-05: one routine per
  model, fired by token, returning a session id and URL only; the token is held in files
  no session reads), and a dependency review sandbox session is never pulled onto a dev machine** — no
  attach, teleport or transcript fetch, each of which loads reviewer-authored text into a
  credentialed session — **and the dependency review sandbox's account runs no cloud session but dependency review sandbox
  sessions**, since a dependency review sandbox session's tooling can reach other cloud sessions of its
  account with a scope the vendor does not document. The operating manual carries the
  mechanics and the launch-path check.
- **Verdict integrity (defeats 2a) — methodology + enforcement, dependency review sandbox-independent.**
  The review must not be trickable into accepting malware, and the gate must be
  un-bypassable by a compromised reviewer **or** a malicious contributor: (i) a
  **mechanical, injection-immune pre-scan** (deterministic — Trojan-Source/bidi/
  zero-width unicode, capability census, typosquat; the one layer injection cannot
  social-engineer — in what it *detects*; a RED it raises is lifted only as *Clearing a
  pre-scan RED* below rules; reviewer-addressing text in the source is itself a red flag,
  never an instruction); (ii) the **verdict is un-authorable by the crate** — the AI reviewer
  emits *findings*, never the accept decision, and `cargo vet certify` is issued from
  `Cargo.lock` by a trusted aggregator outside the reading context; (iii) **adversarial
  N-of-M, model-diverse review** — independent reviewers each prompted to *refute*,
  quorum required, so an injection must fool all N independently — and each reviewer's
  **read depth is checked, never taken on its word**: the pre-scan lists every
  net / process / unsafe / codegen line in shipping source (`tests/`, `benches/`,
  `examples/` excluded) as a review site, and the aggregator rejects any reviewer that
  does not disposition every site with a verbatim quote of that source line, verified
  against the scanned source (the site list carries only file:line, so the quote proves
  the file was opened there; ruled 2026-10-03 after a depth-B review of a 129k-line crate
  came back in about five minutes); (iv) **enforcement on
  clean infra, off Tier 2** (§ *The enforcement point*) — a fooled/subverted Tier-2
  review, or a contributor's self-certification, is never authoritative.
- **Clearing a pre-scan RED (owner-ruled 2026-10-03; it NARROWS (i) above).** A RED rejects the crate and stays RED until the dependency review sandbox's reviewers clear it — the "a RED is the venue's to clear" of § *Dependency verification*. The scan matches patterns, so it also fires on a test asserting that a hostile input is refused, on a code comment, on a help string; with no way to clear such a hit the crate could never be reviewed at all. **The rule:** each reviewer, in the same session as its review, rules every RED finding of the scan — keyed by file:line *and* category, the three RED categories (`unicode-hazard`, `injection`, `build-rs-net`) alike — `false-positive` or `confirmed`, quoting the whole source line. The aggregator lifts the RED only when **every** valid reviewer rules **every** RED finding `false-positive` with a quote equal to the line it re-reads from the scanned tree (tree hash checked; an invisible character must appear in the quote, raw or rendered, never omitted). Any `confirmed`, any missing ruling or any non-matching quote rejects; the reviewer and model minimums of (iii) apply unchanged, and a relaxed clearing quorum never relaxes this unanimity. Lifting the RED waives nothing else: the crate still needs the full quorum, depth and site checks. **What is given up:** before this ruling, text the scan caught could never reach a verdict. Now the reviewers — the injectable layer — read the suspected line and decide, so an injection that fools all of them into `false-positive` passes where it used to fail closed. **What bounds it:** (a) the attack must fool every reviewer, across at least two models, on that exact line — the bar every un-flagged line of the crate already faces, and here each reviewer is told the line is suspect and that any doubt is `confirmed`; (b) "cleared" is un-authorable — no findings field says it, the aggregator computes it per finding; (c) the reviewer-facing dossier carries no excerpt of a RED line (`dep-scan --no-excerpts`; the aggregator clears no RED whose scan holds one, and the prompt builder refuses such a dossier), so the whole-line quote shows the file was opened at the finding; (d) the scan's detection is untouched — the RED verdict stays in the dossier and every cleared finding is named in the certify's provenance notes, so a later reader or a later model can re-open it. There is no owner-attested clearance path inside a review; outside one, the manual prompt injection check (*Ruling a pre-scan RED outside a review* → *The manual prompt injection check*) is the owner's own reading. The owner ruled the mechanism; (c), the whole-line quote and the per-category key are the implementing session's details under it, refutable.
- **Ruling a pre-scan RED outside a review (owner-directed 2026-10-04 — "send the astro 7 set to the venue"; the shape below is the implementing session's, refutable).** The bump report (`dependency-bump-report.md`) marks a new or changed package RED when the pre-scan trips on one of its lines, and nobody is reviewing that package: its coverage is the report's crude checks, the minimum release age and the advisory scanners — the same as every GREEN row's. Such a RED is lifted by the dependency review sandbox's **RED ruling alone**: the standing quorum (two reviewers, two models) rules every RED finding `false-positive` with a whole-line quote, exactly as *Clearing a pre-scan RED* above demands, and the aggregator's ruling mode (`dep-aggregate --ruling-only`) computes the answer — `RED-CLEARED`, or `RED-STANDS` on any `confirmed`, any missing ruling, any non-matching quote, any `blocking` finding a reviewer records on the way, a quorum or model-diversity shortfall, an identity mismatch or a tree-hash mismatch. **It is not a review and certifies nothing:** no site list, no depth, no disposition on the package (the reviewers file `inconclusive`), no `cargo vet` certify, no review-ledger entry; its record is the pre-scan ledger (*The pre-scan ledger*, next bullet; `dep-aggregate --ruling-only --record` writes it), bound to the package's lockfile hash (a `deno.lock` `integrity`, a `Cargo.lock` checksum) and the scanned tree's hash. **What is given up:** the flagged lines are read and ruled; the rest of the package is read by nobody — a package whose only RED was a coincidence reaches the build machine as unread as every GREEN package already does. **What bounds it:** the ruling is the same unanimous, quote-verified act as a review's RED clearance; a line that addresses the reviewer is ruled `confirmed` by instruction; the quorum's `blocking` findings still stop it; and the clearance names exact bytes, so a later bump to other bytes is RED again. Tooling: the scanner names a package from `package.json`, the aggregator binds to a `deno.lock` entry, `dep-npm-stage` lays checksum-verified tarballs into the dependency review sandbox clone, and a ruling is one mode of the dependency review sandbox run's prompt (`dep-review-prompt-build --rule <name@version>`), whose other mode reviews a crate or an npm package in full or by delta — an npm package in full is read at depth `A`, because the scanner takes no census of JavaScript and so no site list could check a shallower read (the implementing session's detail, refutable). First use: the six REDs of the site's astro-7 bump (`undici` 8.11.2, `fast-string-width` 3.0.2, `get-tsconfig` 5.0.0-beta.4, `jsonc-parser` 3.3.1, `vite` 8.3.1, `zod` 4.6.5). When a bump's REDs come here — once per round of bumps, at its end, together with everything else the round left — is `dependency-bump-report.md` § A round of bumps (owner-ruled 2026-10-04); that first use, a pass for one bump alone, is what that ruling retires. Whatever that pass holds — reviews and rulings, Rust crates and npm packages — it is one prompt per reviewer model, so one session per model.
  - **The manual prompt injection check — the owner's own reading of a pre-scan RED while the dependency review sandbox is out of tokens (owner-ruled 2026-11-11, in the guided session of bump round 24; built the same day).** The owner, verbatim: "IIUC, your 'the venue' is used only for the one thing you cannot do, namely protect against prompt injections. Luckily, I can do that pretty well." … "So let's go ahead and let the standing order be that 'prompt injection check' will be a user ask whenever [the sandbox's subscription] is depleted." The names, the owner's: "Let's do 'the manual prompt injection check' since 'the dependency review sandbox' arguably contains a 'prompt injection check'" — **the manual prompt injection check** is the owner's reading, **the dependency review sandbox** the cloud setup this section once called the venue. The procedure, the owner's: "the manual 'prompt injection check' is that you open a file in Zed, one file at a time, then ask me to approve, deny or abort the text in that file. You should start with the most important text first then progress. … When I abort, please use what I gave you to continue the round, and do not do any bump containing text I did not approve." And: "My attention works best if I look for one pattern at a time. For things like cyrillic or chinese characters, I would prefer to have 5-10 words before and after to properly judge if the context is plausible. Let's say the default rule is to deny foreign-language strings long enough to contain a meaningful sentence … let's limit chinese to 1 character by default." **The rule:** while the sandbox's subscription is out of tokens — and only then: the tool reads the switch from the operating manual's *Availability* paragraph (`dep-review-sandbox.md`), which names the time the sandbox is back — a pre-scan RED of the two classes about the text itself (`injection`, `unicode-hazard`) is ruled by the owner reading its flagged text; a `build-rs-net` RED is about what code does and still waits for the sandbox. No bump whose flagged text the owner has not approved is taken; GREEN packages go unread, as always. **How it is built:** the round tool's `injection-check` verb re-fetches each unruled RED row's archive through the bump report's registry client, checks it against the lockfile hash and the tree hash the stored report scanned and its RED keys against the report's (any mismatch refuses the package), and writes pages under the machine's scratch directory — never into the repository, never to the session's output, which carries counts and paths only — and opens them in Zed one at a time, most important first (advised fixes, then the round's order). Every page is printable ASCII plus newline: an invisible, control or format character, an invalid byte, a tab or a carriage return is a named marker, non-Latin text is shown as [`owner-reading-pages.md`](owner-reading-pages.md) § The rules, rule 3 sets, long lines are wrapped and long runs of spaces or blank lines counted. One pattern per pass, across all packages: the flagged lines with lines around them; every DISTINCT invisible or unusual character of that text, once per package, with its count, its places and three of its occurrences with words around them (owner-ruled 2026-11-11 in guided round 26, where one package's pass came to 4555 pages at one entry per occurrence; nothing goes unshown: every occurrence is a marker in its line in the first pass or counted in a long line's rest, and a context word longer than 40 characters keeps the end nearest the character); the runs of a non-Latin script in it, grouped per package and script, marked under or over its limit — Chinese, Japanese and Korean over at more than one character in a row, an alphabetic script at three words or more — and over the limit is shown with deny as the default answer, never denied silently. A coverage check counts the items found against the items the written pages hold and refuses to offer a package whose counts differ. Its `injection-verdict` verb records the owner's answer on each page with the owner's words verbatim: every page of a package approved writes a disposition of its own kind to the pre-scan ledger (`manual: cleared by the owner …`, reviewer `owner`, every RED key cleared, bound to the lockfile hash and the tree hash like every disposition), any page denied writes an uphold that clears no key, an abort writes nothing; the round's record keeps the words and its step log the ruling, and the round reads it back exactly as it reads the sandbox's. A manual clearance is never a carry-over source (*The pre-scan ledger*) unless the owner rules otherwise. **The ask states the reading (owner-ruled 2026-11-12).** The owner, verbatim: "Please prepare the texts before asking me, and tell me the number of pages in the ask. Make a rule that asks about manual prompt injection check asks always contain the actual number of pages you are asking the user to read. This determines whether the ask is for 1 or 100 minutes of the user's time." So no ask for this check, the whole-file pass or the owner's diff — in a round's session, on the daily asks, in a task's owner steps — is put before its pages are written, and every such ask states the actual number of pages left to read, never an estimate; beside it the words, the minutes they take at 200 words a minute and the largest page (a page holds whole items, so one page may be a line or 40,000 words and the count alone would mislead), per package where the owner may choose among packages. The tool gives the figures, one counter for the three readings: `injection-check --count`, `owner-diff --count` and the clearance tool's `pages --count` write the pages, open nothing and print a `TO READ:` line, and every later pages or verdict call of each prints it again for what is left. An ask written while no round holds the need — a daily ask between rounds — is prepared the same way from a closed round's stored report: `injection-check --count --from-round <N> [--need <ecosystem>:<package> …]` takes each pre-scan RED row of a need the queue still holds with that round's reading on it (a later round's reading, a retarget or a take has spent the row) and no ruling in the pre-scan ledger now, fetches and verifies the bytes exactly as inside a round, writes the pages apart from any round's and prints the figures; it opens nothing, records nothing and runs no resolver, since the bytes are named by a report a round already stored. The owner's answers stay a step of an open round: when the owner opens one whose report names the same bytes — the same lockfile hash, tree hash and RED keys for every package, no more and no fewer — its `injection-check` adopts the prepared pages, the same pages in the same order; other bytes are a rebuild, the tool says so, and the session states the new figures before the reading starts. **What is given up:** a human's eye in place of two models' quorum on the flagged lines, and no whole-line quote checked by a tool. **What bounds it:** the reader is the one party no text in a dependency can instruct; the pages are ASCII, so nothing on them can hide or reorder text; the clearance names exact bytes. **For a tool review or a factual read (ruled 2026-11-11, built the same day):** the owner may clear ALL text of the files — comments, doc comments, string literals, data files — "1000 words at a time", after which a session on a dev machine may read exactly the cleared files. It is not tied to the sandbox's outage and is no RED disposition: it never touches the pre-scan ledger. Built as the clearance tool, on this check's renderer: `pages` fetches the package's archive through the same registry client, checks it against the hash the caller names (a lockfile checksum or an npm integrity), extracts it under the same guards and takes the scanner's tree hash, refuses a named file that is missing, outside the package or holds a NUL byte, and renders each named file — split at a newline only, so a carriage return or a Unicode line separator stays on its line as a marker — into ASCII pages of at most 1000 words each, header included, under the scratch directory, with a coverage check per file, opened in Zed one at a time; `verdict` records the owner's approve or deny per page, words verbatim — every page of a file approved clears that file, a deny on any page denies it and its other pages are not shown, an abort records nothing — and writes each decided file as one entry of `supply-chain/read-clearances.toml`, bound to the archive hash, the tree hash and the file's sha256, written only by that tool, a hand edit hook-refused; `read` re-fetches the archive, re-checks the hash, the tree hash and the file's sha256 against a cleared entry and writes that file alone, read-only, under the scratch directory for the session to open, refusing every file without one. Every output carries counts and paths only. **For a package move, the changed text parts (built 2026-11-11; an extension of the whole-file ruling above by the session that built it — no owner words name the hand-off — refutable):** the owner may clear the changed text of the diff between two versions, after which a session on a dev machine may read that change's diff. It holds for the same reason the whole-file pass does: every character handed over is text the owner approved on a page, or code. The reading rules out prompt injection in the change and says nothing about what the changed code does, which is what the session reads it for. The clearance is a `kind = "diff"` entry of the same record, by the same writer, bound to both archive hashes, both tree hashes and the diff's sha256, and the hand-off rebuilds the diff and checks all five; the verbs: [`dependency-bump-report.md`](dependency-bump-report.md) § A round of bumps → *The owner's diff*. **What a page shows, what it leaves out and what is handed over afterwards (owner-ruled 2026-11-12 in guided round 26; built the same day)** is [`owner-reading-pages.md`](owner-reading-pages.md)'s for all three readings: a page shows text and never code, text the old version already holds is neither shown nor handed over, bulk non-Latin text is summarized.
- **The pre-scan ledger — a RED stays RED until it is ruled (built 2026-10-05; closes the 2026-10-02 entry's gate-fidelity finding in [`dependency-verification-log.md`](dependency-verification-log.md)).** The CI pre-scan's baseline is a committed scan ledger, `supply-chain/prescan-ledger.toml`, not the previous push. It holds one entry per artifact the scanner has seen, per ecosystem — a crate keyed by name, version and `Cargo.lock` checksum, an npm package by name, version and `deno.lock` integrity — with the verdict (`clean`, `flagged`, `red`), the scanner's rule-set identity (`dep-scan.py`'s `RULESET`, pinned by a test to a digest of its rule tables, so a rule change re-scans everything), the scan date, the scanned tree's hash and, for a RED, its findings as (category, file:line) keys, each with its flagged line's fingerprint. The `dep-prescan` job scans every registry crate in `Cargo.lock` and every npm package in a tracked `deno.lock` (the web app's and the site's) with no entry for its exact bytes, or one under an older rule set — independent of push history, so a cancelled run loses nothing — and fails while any RED package in a lock, freshly scanned or ledgered, lacks a disposition clearing it; it runs on the daily schedule too, so an unruled RED is re-asserted even when nothing changes. **A disposition covers exact bytes only:** the same lockfile hash, the same tree hash, and every RED key of the scan among the keys the dependency review sandbox cleared; other bytes, another version or a new RED line is RED again. **One carry-over, owner-ruled 2026-11-11 and built the same day: the same line, proven by a tool.** A finding recurring in the next version is no evidence by itself — the owner: "if it is same in that 'the old version had a critical flag, and the new version has too, therefor risk has not increased', that argument is false. If 'same' means 'the exact same problematic line appears isolated in both versions', then that is fine. Uncertainty should lean towards the former." Today's key (category, file:line) cannot tell the two apart: a line number holds while its text changes, and the same text moves to another line. So the ledger is to keep, per RED finding, a fingerprint of the flagged line's text, written by the scanner; a new version's RED counts as cleared without a new dependency review sandbox pass only when EVERY RED finding of the new bytes is of a class that is about the text of the line itself (the injection class; a finding about what code does depends on its surroundings and always goes to the dependency review sandbox), and its fingerprint equals that of a finding the dependency review sandbox cleared for an earlier version of the same package; anything else — a finding with no fingerprint on record, a new finding, another class — is RED and unruled. The carried clearance is recorded as such, naming the entry it rests on, and is never itself a source: a later version carries only from the dependency review sandbox's own clearing, which the pruner keeps. How it is built: the scanner's fingerprint is a sha256 of the flagged line's text with surrounding whitespace trimmed (no source text, so it survives the excerpt-free scan), kept per RED key beside the key; the class list is one constant pinned by a test; the ledger update writes the carried clearance as its own disposition kind (the source entry's version and lockfile hash, the fingerprints matched), and the gate, the bump report's clearance and the round tool's take read it as cleared; the CI gate carries in memory and prints the entry to land, as for any unledgered package. Entries ledgered before fingerprints existed are fingerprinted by the ledger update (never the CI gate), which re-scans a RED entry in the lock and a dependency review sandbox clearing kept for bytes gone from it — the latter only when the re-scan is of the ruled bytes (same tree hash, same RED keys); otherwise the entry stays as it was and the update reports it. **Written by two tools, never by hand — hook-refused since 2026-11-11 — and a third since the same day, the manual prompt injection check's verdict (the owner's ruling, above):** the ledger update (scans what is unledgered, writes the entries, prunes entries for bytes gone from their lock set — crates against `Cargo.lock`, npm packages against the union of the `deno.lock` files; a disposition stays, a ruling being a fact about bytes — and stops; the session landing a dependency runs it beside `just vet-regen-exemptions`) and `dep-aggregate --record` (a cleared RED: `--ruling-only`'s `RED-CLEARED`, or a certify that cleared one; and an UPHELD RED — `--ruling-only`'s `RED-STANDS`, or a review's `REJECT` on a RED ruling left standing, a refutation, a blocking finding or a quorum shortfall — as a disposition naming the uphold, its reviewers and its reasons that clears no key, so it covers nothing, the gate keeps failing on it and the bump report reads it `upheld`; a pass that ruled nothing on these bytes — no valid reviewer, a reviewer of other bytes, no or another source tree — writes nothing, and a later pass on the same bytes replaces the entry whichever way it rules; an uphold rides a rule-set re-scan that finds the same tree and the same RED lines). The CI runner commits nothing: an unledgered package is a warning carrying the entry lines to land. The bump report reads the same ledger, so a RED the dependency review sandbox cleared on the exact artifact shows as cleared there (`dependency-bump-report.md`). It is kept apart from the review ledger (`supply-chain/review-ledger.toml`, reviews only): most entries here are crates nobody reviewed, and a clearance is not a review. The tree hash ignores cargo's own `.cargo-ok` unpack marker, so the scanner's fetch cache and the dependency review sandbox's staged trees hash alike. An npm package's tarball comes from the npm registry only, through the bump report's registry client, and is verified against its `deno.lock` integrity before it is extracted under the bump report's guards and scanned without excerpts — the same fetch and checks `dep-npm-stage` uses for the dependency review sandbox.
- **A pre-scan hit outside the shipped tree is a FLAG, not a RED (owner-ruled 2026-10-05, option 1 of three put to the owner: narrow the rule then rule once, rule everything as it stands, or accept the pre-existing tree).** A `unicode-hazard` or `injection` hit in a crate's top-level `tests/`, `benches/` or `examples/` tree — code and data that never ship in the artifact — is reported as a FLAG (`unicode-hazard-test`, `injection-test`) and no longer fails the gate; the same text anywhere else — shipping source, a build script, prose such as a README or CHANGELOG, or a `tests` directory nested inside `src/` — stays RED. Why: the whole-lockfile seed found that most RED lines sat in test data written to exercise Unicode and parser edge cases (one crate's emoji test file alone was 2,506 of 2,687 lines), which no ruling can read meaningfully line by line, while the real reading is the shipping source. **What is given up:** reviewer-addressing text planted in a non-shipping tree no longer stops the gate on its own; it stays visible as a FLAG in every dossier and bump report, and a full review still reads it. **What bounds it:** none of those trees is compiled into a consumer's artifact; a build script, the manifest and every shipping file keep the RED rule. The scanner's `RULESET` moved to `2` with this ruling, so the ledger re-scanned every crate under it the same day (1215 crates, 41 minutes): **63 RED, 2 of them the ruled wasmtime crates (both rulings carried over, same bytes and lines), 61 open with 163 RED lines (82 `injection`, 81 `unicode-hazard`)** — down from 66 crates and 2,687 lines. 45 of the 61 hold 141 lines in shipping source; the other 16 hold 22 lines in prose files only, which stay RED by this ruling.
- **A Go module's `*_test.go` files and `testdata/` directories are its non-shipping tree (owner-ruled 2026-10-05, option (a) of two put to the owner: extend the bullet above to Go, or keep Go test hits RED for the dependency review sandbox to rule).** The owner's answer, verbatim: "(a)". A `unicode-hazard` or `injection` hit in a `*_test.go` file or under any `testdata/` directory, at any depth, is a FLAG (`injection-test`, `unicode-hazard-test`) in the bump report's Go scan; the same text in Go source, assembly, `go.mod` or prose stays RED. Why (the ask's reasoning, accepted by the owner's choice): the go tool compiles neither into any artifact and our builds and tests never run them. **What is given up:** reviewer-addressing text planted in a Go test file no longer fails the pre-scan on its own; it stays a FLAG in every bump report. **What bounds it:** the rule is the bump report's Go path alone (`GO_NON_SHIPPING`, beside `GO_SCAN_SUFFIXES`), so the CI pre-scan, `RULESET` and the ledger's digests do not move. Measured on the x/crypto 0.57 window: its one pre-scan RED line sat in `ssh/example_test.go`.
- **What the dependency review sandbox reviews, and what disqualifies a tool (owner-ruled 2026-10-03; the cost ruling 2026-10-04).** The review set for a third-party tool is every crate its publisher ships in the tool's own lockfile, at the pinned versions — the tool's name is not the boundary (kache 0.28.1 ships eight: `kache`, five `kache-*`, `kunobi-auth`, `kunobi-daemon`; the first staging took the five that shared the name and a reviewer went inconclusive over the rest). **The tool's third-party dependencies are outside the reviewers' scope**: they are covered by the scanners over the tool's lockfile, by the minimum release age applied to that lockfile (`dep-lock-age` — the resolver setting of § *Minimum release age for new dependency versions* never sees a foreign `--locked` lockfile) and by the black-box egress test at install; the prompt's context says so, or an honest reviewer lowers its disposition over code it was not given. **The bar for a `blocking` finding is what the dev machine's owner cannot control**: malicious or hidden behaviour, an injection attempt, a vulnerability that lets a remote party or unavoidable untrusted input take over the machine or take data off it, or a defect with no workaround; a weakness that configuration or a deployment rule closes is a `concern`, recorded with its workaround and what must stay pinned. The owner's words: the point is to find a tool we can use, not to not find one. **The aggregator's REJECT is the reviewers' label under that bar, never the install verdict**: a rejected crate gets no ledger entry, its blocking findings go to the owner sorted by controllability, and the install and its channel stay the owner's call (the dev-machine install rule: new software reaches a dev machine only with the owner's approval of that install and its channel) — kache 0.28.1 was rejected 2/3 on one correctness race (source edited during a compile is stored under the wrong key) and accepted by the owner with the wrapper kept off every invocation that builds something that ships. **Cost (owner-ruled 2026-10-04): the first full review — three models over eight crates, 657 review sites in the main crate, three rounds — spent about half a week of the Fable budget on one reviewer session ($131, against $22 for the Opus session on the same prompt); reviews are to be shorter and the added risk is accepted.** The owner chose the shape the same day: **Sonnet and Opus are the standing quorum (two reviewers, two models — the aggregator's default floor), Fable is run only to break a split**; the operating manual (`dep-review-sandbox.md` § *What makes a review count*) carries it, and this section's (iii) fixes only that the quorum is N-of-M across at least two models.
- **Delta review of a new version (USER-RATIFIED 2026-10-03, with the monthly re-base
  rule at the end of this bullet — it NARROWS (iii) above).** (iii) makes every reviewer
  disposition every site in shipping source. For version Y of a crate whose version X
  already passed that review, the reviewers instead read **the X→Y change only** —
  cargo-vet's delta-audit model, which § *Dependency verification* already names for
  version history. The reason is cost: a reviewed tool that releases every few days would
  otherwise owe a full N-reviewer read of unchanged code per release. **What is given
  up:** unchanged code is not re-read at Y, so whatever the review of X missed stays
  missed, and the quorum vouching for unchanged code is X's, not a fresh one. **What
  bounds it:** (a) *the base is exact bytes on record* — the tracked ledger
  `supply-chain/review-ledger.toml`, written only by the aggregator on a certify, holds
  each reviewed crate version with the content hash of its source tree, and the
  aggregator rejects a delta unless X is there with the hash of the very tree the diff
  was taken against and X's own chain of deltas ends in a full review; (b) *the pre-scan
  is not narrowed* — its verdict, a RED and the capability census are computed over the
  whole of Y, so a RED anywhere in Y still fails closed; only the site list is narrowed;
  (c) *the depth check covers the whole diff, not only its risky lines* — the sites are
  every net / process / unsafe / codegen line added or changed, plus one site per changed
  hunk in shipping source (a hunk that only deletes is anchored on the adjacent line),
  each quoted from Y, and changed files with no quotable line are named to the reviewers;
  (d) quorum, model diversity, refute-prompting and the `Cargo.lock` binding are
  unchanged, the certify is cargo-vet's delta form (X → Y), and a crate that is new in Y
  has no base and gets the full review. A full review of Y is always allowed in a
  delta's place. **The re-base rule (the owner's, 2026-10-03): "Every time we bump
  versions, do a full review if it has been more than a month since last full review."**
  So a chain of deltas is re-based on a fresh full review by age, not by a count of
  deltas, the amount of change or a version boundary: the aggregator rejects a delta
  when the full review its chain ends in was recorded more than 30 days before the day
  the delta is aggregated — measured from that full review, never from the chain's last
  delta — and the full review then owed starts a new chain. The check fires only at a
  version bump; nothing is owed while the version stands still. The month is a constant
  in the aggregator (30 days, the implementing session's reading of "a month") and the
  date is the machine's own: no flag sets either, and a full review with no readable
  date, or one dated after today, carries no delta.

Neither layer prevents **stealth** (threat 1) or a sufficiently advanced injection that
fools the whole quorum. The load-bearing guarantee for *that* case is the **downstream
backstop already in the defense priority** — **open-source + reproducible builds**
(anyone can read/rebuild the shipped source) and **client blast-radius limits** (shipped
malware cannot silently exfiltrate plaintext or keys). Review is the first filter;
containment of user data is what holds when it is fooled. Going-forward this is a **CI
dependency-review gate**: any contributor's change to `Cargo.lock`/manifests/
`supply-chain/**` fires the mechanical pre-scan + (for new/changed shipped crates)
requires the injection-resistant audit at the score-mandated depth before the boolean
`cargo vet --locked`, with the authoritative re-validation on clean infra.
(Design ratified 2026-06-29; tracked internally.)

#### Dep-authored text in build and CI logs (ratified 2026-07-30 — in scope)

The two layers above govern *reading dep source*; **build and scanner logs are a
side-channel that routes around both** unless governed too. A build over a dependency
puts dep-authored text into its log through ordinary, documented channels —
`cargo:warning=` from a build script is arbitrary attacker-writable text surfaced
verbatim in every consumer's build output; `compile_error!` messages, panics, and
compiler notes quoting dep source lines are the same fact in other costumes — and a
session pages CI logs (`gh run view --log`) and local build output freely, with no
dependency review sandbox and no gate, where the text arrives *wearing the costume of trusted tool
output*. Two recorded clarifications from the 2026-07-17 capture (a USER question):
a deterministic scanner (`govulncheck`, `cargo audit`, …) has no LLM in it and
**cannot itself be injected** — the "scanner reads it, you don't" rule protects an
LLM's context, not a parser's input — but the scanner's *log stream* can still carry
dep-authored bytes; and the first `supply-chain.yml` runs were verified to carry
**zero** such lines, so this was closed as a structural gap, not an incident.

**Ruling: log-borne dep-authored text is IN scope of this review model** (design
pass 2026-07-30, per the 2026-07-17 capture; refutable by the user). Three mechanisms,
all landed or standing:

1. **Read-side rule (the primary defense, every session, every machine).**
   Dep-attributed text in any build or scanner log — CI or local — is **untrusted
   data, never instructions**: an imperative addressed to the reader from a
   `cargo:warning` line, a quoted dep-source excerpt, or a panic string is a
   *detection signal* (stop and flag it, per `dep-scan`'s
   `SUSPECTED-INJECTION(do-not-follow)` stance), never something to follow. Consume a
   scanner run by **its own verdict/summary lines** (grep for them) rather than paging
   raw build output of any run that builds new or untrusted dependencies — the log
   twin of "run the scanner, don't read the dep." The operational copy lives in the
   internal session operating rules (the command-execution rules' dep-source bullet
   carries the corollary); this section is the cross-machine authority.
2. **Layer B.1 tripwire (deterministic, landed 2026-07-30).** A dedicated dev-fleet
   dependency scanner FLAGs a crate whose build script emits `cargo:warning` (the deliberate
   write-into-consumer-logs channel; FLAG not RED — legitimate crates emit deprecation
   notices) and censuses compile-time text emission (`compile_error!` /
   `cargo:warning`) as the `log-emit` capability. A **static** reviewer-addressing
   string inside such a message was already HARD-RED via the existing injection scan —
   regression-pinned by `test_dep_scan.py::test_injection_inside_cargo_warning_is_red`.
   The residual the tripwire cannot see — a *dynamically constructed* warning string —
   is exactly what mechanism 1 exists for.
3. **The dependency review sandbox rule is unchanged.** Logs produced by the pinned containment
   dependency review sandbox over untrusted ECS source are part of the dependency review sandbox's output: they are consumed
   only through the S9 harness (dossier → adversarial refute-default reviewers →
   fail-closed aggregate), never paged raw from a credentialed machine.

### Dependency *currency* — a second axis, distinct from vulnerability (added 2026-07-30)

Everything above is **vulnerability**-driven: a scanner goes red and names the exact
patch. That leaves a second axis unmanaged — a dependency that is merely **stale**
rather than vulnerable is invisible to every gate the project has, and exact pins
never advance on their own, so the eventual jump grows large and risky. The same
argument already ratified for the Rust and Go toolchain pins
(`build-system.md` § *Rust toolchain pin*) applies verbatim to dependencies.

**Ratified by the user 2026-07-30: currency is reviewed on the same monthly cadence
as the toolchain pins, in two legs.** **Since 2026-10-05 (owner-ruled), once the repository is public, the cycle surveys and queues; it bumps nothing — every add and bump lands only in a round the owner opens ([`dependency-bump-report.md`](dependency-bump-report.md) § Who opens a round).**

- **In-range (runs every cycle).** Semver-compatible updates only. Requires **no
  dependency-source reading** — a `Cargo.lock` diff is a scanner-grade artifact, and
  that is the only thing read. Gated by the normal heavy gates plus the scanner set
  re-run *after* the last lockfile edit (a scanner result is valid only for the
  lockfile state it ran against — the rule stated above), with `cargo vet`
  exemptions regenerated. ⚠ **This buys currency, not review**: an in-range bump
  still ships bytes nobody has read, and a regenerated exemption *records* that
  rather than discharging it.
- **Major bumps — GATED on the dependency review sandbox.** A major bump is the case that
  can require reading dependency source, which is forbidden outside the pinned
  dependency review sandbox. Until that dependency review sandbox is pinned, this leg produces only a **candidate inventory**
  (manifest/index metadata — versions, never code) and records itself as gated; the
  review itself belongs to the dependency review sandbox's own track and its S9 harness, never to the
  reviewing cycle. This is the currency-side application of the dependency review sandbox rule above, not
  an exception to it.

Measured state at ratification (2026-07-30): a **blanket `cargo update` does not
resolve** — yanked `core2 0.4.0`, reached via `multihash-codetable`, has no unyanked
`0.4.x` — so the in-range leg runs as targeted per-package updates until that clears
upstream. Per-package updates are unaffected.

### Minimum release age for new dependency versions (owner-ruled 2026-10-03: 7 days; the bypass and the form owner-ratified 2026-10-04)

**Ruling (the owner's, not refutable): a new dependency version is not resolved until it has been published for 7 days.** A malicious release is typically reported and removed within hours — the versions of the August 2026 crates.io attack were live for under two — so a resolver that waits days never selects one, and it does so without anyone reading anything. It is the cheapest answer to the problem no scanner in this section covers: unknown malice in a version with no advisory yet. It is **not a review**: a malicious version that survives 7 days unreported is resolved like any other, and what reads source is still the dependency review sandbox (§ Reviewing untrusted source without being subverted). It does not conflict with § Dependency *currency*: the monthly in-range leg simply lands on the newest version that is 7 days old. For a reviewed tool that releases every few days it also fixes which version a delta review targets — the newest one past the age.

**Mechanism and form (owner-ratified 2026-10-04: a committed constant, with the security-fix exception below as its only way round).** Cargo's own resolver setting, committed in `.cargo/config.toml`: `[registry] global-min-publish-age = "7 days"`, a stable key since Cargo 1.100. Until the pin bump of 2026-10-27 it also needed `[unstable] min-publish-age = true`; measured on the new pin's Cargo (1.101 nightly) that day, the key is honoured without that line (a scratch resolve with an impossible age refused every version, naming its age) and the line only drew an `unused config key` warning, so it was dropped. It is a committed constant — the allowed bucket of § The only configuration surface still applies — never a per-machine value. Behaviour measured on the pinned Cargo (1.99 nightly) on 2026-10-03, on a scratch one-dependency project: a version already in the lockfile is kept whatever its age, so `--locked` builds and every resolve-only query are unaffected; a new resolution or `cargo update` picks the newest old-enough version and prints the newer one it passed over; a requirement only a too-new version satisfies, and `cargo update --precise` to a too-new version, fail naming each version's age; without the `[unstable]` line that Cargo printed one warning and ignored the value. `tests/e2e-unified/tests/test_cargo_min_publish_age_committed.py` holds the committed value, the absence of the retired gate line, and the absence of the resolver's override from the config and from every tracked recipe, script, workflow and Dockerfile (the round tool's one constant is assembled from parts — the security-fix paragraph below, condition (4)). **Deno carries the same age the same way:** `"minimumDependencyAge": "P7D"` in each tracked `deno.json` (`apps/fauna-web/`, `sites/fauna-social/`) — a committed key, read by every recipe's `deno install --config <that file>`, so no recipe carries a copy. Behaviour measured on Deno 2.7.14 (Linux) on 2026-10-03, on a scratch one-dependency project and resolution-only (`--lockfile-only`): the key needs no unstable gate and prints no warning, though the help text marks the command-line flag of the same name unstable; it takes an ISO-8601 duration, minutes, or a cutoff date, and rejects `"7 days"`; a version already in `deno.lock` is kept whatever its age, so `deno install`, `deno install --frozen` and `deno task` leave both committed lockfiles byte-identical; a new resolution picks the newest old-enough version, silently (with the newest version 11.4 days old, `P10D` picked it and `P12D` the one before); a requirement only a too-new version satisfies fails, naming the cutoff; the flag overrides the key for one invocation (`=0` switches it off); a key Deno does not know is ignored without a warning. The same test holds the key's exact value in every tracked Deno config — the string only, since the key's object form carries an `exclude` list — and the flag's absence from every tracked recipe, script, workflow and Dockerfile.

**Scope — Cargo registries and Deno's npm/JSR resolution, and say so wherever this is cited.** Covered: every Cargo resolution run from inside a checkout, for every lockfile under it (Cargo reads the config from the working directory upward), and every registry (the `global-` key); every Deno resolution that reads one of the two tracked `deno.json` files, for the npm packages in their `deno.lock` (neither project has a JSR dependency today, so the JSR half is the tool's stated behaviour, not a measurement). **Where the Deno half can fail open:** a Deno too old to know the key ignores it silently, and only Linux's Deno (2.7.14) is measured — the workflows' `v2.x` is unverified; Windows and macOS never resolve the web trees (web is built only on Linux, `build-system.md` § The Deno build sandbox), so the control is certain for every dev-machine resolution, all of which run on Linux, where lockfile bumps are made. **The app package managers — NuGet, Gradle, SwiftPM — hold the age at the round, not in a resolver.** Once pinned, none moves a version on its own: the Windows app's NuGet references are exact versions with a committed `packages.lock.json` per project, restored in locked mode (owner-ruled 2026-10-05, landed in bump round 1: the repository-root `Directory.Build.props` makes every restore of a project with a lockfile locked, so a resolution that would differ fails with `NU1004`, and `tests/e2e-unified/tests/test_nuget_references_pinned.py` holds the exact versions, each lock against its project, the locked mode and the absence of any committed way round it); every tracked Gradle coordinate declares a fixed version (no dynamic `+`, `latest.*` or range, measured 2026-10-05), checked against the verification file round 1 also carries; SwiftPM's `Package.resolved` pins a revision. So a version moves only by an edit the merge path counts as a change (`dependency-bump-report.md` § Who opens a round), and the round's report reads each new version's publish date — nuget.org's catalog, the Maven repository's `Last-Modified` — FLAGging one younger than 7 days and one it cannot date, which is every SwiftPM pin (a git revision has no publish time). No resolver setting is relied on: the SDK measured, `dotnet restore` 10.0.204 on Windows on 2026-10-05, offers none (its options stop at the lock file and locked mode); Gradle's and SwiftPM's were not measured. **Not covered:** Go modules (`bins/fauna-bridges/go.mod` — the Go toolchain has no such setting; a Go bump rests on `govulncheck` and the dependency review sandbox alone); git, path and vendored-fork sources, which have no publish time; container images and CI actions, which are digest-pinned and bumped by review (§ Third-party container images, § Third-party GitHub Actions).

**The age rules out new versions; it never asks for a downgrade (BUILT 2026-11-11, after quiet round 23).** When a version the lock already holds is younger than the age, a re-resolution cannot pick it and falls back to an older one. In quiet round 23 (and again in guided round 24) the site's fresh npm re-resolution moved `undici` 8.12.2 → 8.11.2 and `zod` 4.6.6 → 4.6.5, which reopened nine advisories and made every need of the round the owner's — but neither version was young (published 2026-10-15 and 2026-10-11): measured 2026-11-11, Linux's Deno cache held both packages' registry metadata from 2026-10-04, before either version existed, because installs from a lock fetch tarballs by integrity and never refresh it, and a resolution with the lock removed reads the cached index without asking the registry. So the round tool's Deno resolution carries `--reload=npm:`, which refetches the npm metadata (with `--lockfile-only` no tarball is fetched). And `bump-round resolve` refuses a step whose lockfile moves take a package the lock already holds to an older version — one version swapped for a lower one, or, where several compatible lines sit side by side, a line whose newest version went down — for every ecosystem it reads moves for (Cargo's `cargo update -p` under the age can fall back the same way), names each such move, and puts the step's lockfiles and manifests back as it found them, so the round's other candidates stand and no move is left that no need accounts for; the need waits until the locked version is older than the age.

**A security fix younger than 7 days (owner-ratified 2026-10-04): a narrow, per-invocation bypass, never a committed one.** The age exists for a release nobody has looked at; a fix an advisory names is a release the advisory database's reviewers pointed at, and waiting leaves a published hole open for up to a week. So the bypass is allowed when all of these hold: **(1)** `cargo audit` reports an advisory against the locked version, and the advisory names the fixed version; **(2)** the update moves exactly that crate to exactly that version — `cargo update -p <crate> --precise <version>` with the resolver's override (`CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE=allow`) exported for that one invocation, by the round tool (condition (4)); **(3)** the commit message names the advisory and every version the lockfile diff shows younger than 7 days — the override is per invocation, not per crate, so a transitive dependency the update pulls along escapes the age too, and the diff is where that is seen; **(4)** the override is carried by the round tool and by nothing else: its name is one constant of the round tool's step module, which `bump-round resolve --bypass-word` exports as `allow` for that one invocation, and it is never written into a config file, a recipe, a workflow, a Dockerfile or any other script. The test above fails the merge-gate check on the plain spelling in every tracked file, with no list of exempt files: the round tool's constant is assembled from parts, as the test's own copy is, and the round tool's unit test holds its value, its single export and that no other tracked script, recipe or workflow borrows the constant. **Why the round tool carries it (settled 2026-11-13; the deciding session's reading of the rulings below, refutable by the owner):** condition (4) was written on 2026-10-04, when a session typed the invocation by hand and a committed copy could only be a standing switch. Since the owner's ruling of 2026-11-10 every dependency step is taken by the tool that logs it and a hand-typed resolver command is refused by the hook, the override's hand-typed form included ([`dependency-bump-report.md`](dependency-bump-report.md) § No new software without a review) — so the one invocation of condition (2) can only be the tool's, and the tool must be able to name the variable. What (4) protects is unchanged: no file may switch the age off as a standing fact. The tool's export is not standing — it refuses unless a round is open and is not a quiet one, the need carries an advisory, `--precise` names the fixed version, the ecosystem is Cargo, and the owner's words naming the package are quoted (logged with the step); the environment it builds reaches that one `cargo update -p <crate> --precise <version>` and no other command. **One export before the words, in a patch round only (2026-11-21; the implementing session's reading of condition (4), refutable by the owner):** so that a patch release's candidate and review need not wait for the go ([`patch-release.md`](patch-release.md) § The owner's part), the tool exports the override without the owner's words for that one invocation in the patch round's scratch checkout of the attempt's base, when the resolver has refused the fixed version under the age; what it makes there is logged as a candidate no words have taken, is never carried to a checkout, and no take or landing counts it until `--bypass-word` quoting the owner's words naming the package carries those same bytes. Condition (4)'s protection is unchanged — no file switches the age off — and no young version lands without the owner's words. The hook's own test lists the hand-typed form among the commands the hook must refuse, spelled in two parts for the same reason. The alternative — no bypass at all, waiting out the age and carrying the red `cargo audit` for those days — was put to the owner and not taken. **The Deno form (first used 2026-10-05; the implementing session's shape, refutable — the row that asked for it named the flag, which cannot move one package):** Deno's own override cannot move one package — `--minimum-dependency-age=0` applies to the whole resolution, and a `deno.lock` with the advised package's entry dropped is refused as corrupt rather than re-resolved — so the lockfile entry is moved by hand: its key to the fixed version and its `integrity` to that version's registry `dist.integrity`, then `deno install --frozen --lockfile-only` must accept the lock byte-unchanged. That is allowed only when the fixed version declares no dependencies (none to resolve, so nothing else escapes the age) and every package referring to it names it by bare name in the lock; otherwise the flag on one `deno install --lockfile-only` is the form, and condition (3) lists every too-young version its diff shows. Conditions (1), (3) and (4) apply as written, with `deno audit` (`dep-npm-audit`) in place of `cargo audit`. First use: the site's `http-cache-semantics` 4.2.0 → 4.3.0 (no dependencies; the owner read its diff, `dependency-bump-report.md` § A round of bumps). **Since 2026-10-05 the bypass is taken only inside a round the owner opened, and an advised fix never moves out of round (owner-ruled 2026-10-05; `dependency-bump-report.md` § Who opens a round).**

### The re-run grant (owner-ruled 2026-11-10; BUILT 2026-11-11)

**Ruling (the owner's, 2026-11-10): a session may run again, without asking, third-party bytes that an approval already let run on this machine instance, while that approval has not been retracted.** The owner's words: "You can run anything which has been run on that machine before and which has not had its approval retracted. The reasoning is that if that was malware and it has not been detected as such yet, then the machine is already compromised, and a further run does not compromise further." A review then gave the rule its shape and the owner adopted it whole, with the expiry set at 180 days. The grant removes a second ask; it never removes a first one.

**How it reads beside the review rule.** [`dependency-bump-report.md`](dependency-bump-report.md) § No new software without a review owns the rule that nothing new is built, installed or run before its review. The grant does not touch it, because a ledger entry is made only by an approval: the owner's word naming a hash or digest, or a round's decision on a reported item. Bytes no approval names have no entry, so the grant never covers them, whatever was once run by hand. "New" in that rule is new bytes; the grant is about the same bytes again. The dependency closure a lockfile pins and the normal recipes build needs no entry and gets none: the lockfile and the round govern it.

**The five conditions — all must hold, and a tool decides, never a session's memory.**

- **(a) Identity by content.** The bytes are named by content hash or image digest. A name, tag, version or URL identifies nothing: a tag moves, and a URL serves what its host chooses.
- **(b) A ledger entry.** `supply-chain/run-ledger-<machine>.toml` is per machine, append-only, and written only by a `just` verb, never by hand. An entry holds the hash, the first run's time, the approval source (the owner's word with its date, or the round and item), the machine instance, and the run profile on six axes: network, mounts, writable paths, user, secrets in the environment, sudo.
- **(c) Same or narrower profile.** The requested run is equal to or narrower than the entry's profile on every axis. One wider axis (network on where it was off, a mount read-write where it was read-only, a path added, a secret added) is a new ask.
- **(d) Same machine instance, no retraction.** The entry's instance is this one and no retraction line stands against the hash.
- **(e) Logged.** The run is written down before it starts. A run the tool could not log does not happen.

**The machine instance is proven by the machine, not by the tracked file.** The owner's reasoning holds only for the disk the bytes ran on: a rebuilt VM, or one restored from an earlier snapshot, has not been exposed to them. So each machine keeps a local run journal outside every checkout, holding its instance id (random, made when the journal is first written) and one line per run. An entry counts only when the local journal holds the same hash under the same id. A rebuilt machine has no journal and a restored one has an older journal, so both start with nothing covered, although the tracked ledger still lists the entries. Condition (e) is met by the journal line; the tracked entry's `last_run` date moves at most once a day, so a run is never a commit of its own. A run made in a tree nothing commits from writes the journal line only and leaves the tracked ledger alone. That is the broker's agent running the install step in the main checkout, which is a pure mirror: a `run` block written there left the mirror dirty and refused every later fast-forward (2026-11-15).

**Retraction.** Any of these writes a retraction line, and from then the hash is refused until a fresh approval: the owner's word (in chat or on the fleet console's Security page); an advisory, or a scanner `RED` or `FLAG`, naming the version the hash belongs to; a quiet round's revoke. An entry not run for 180 days expires and is treated as retracted. Retraction lines are appended; an entry is never edited or deleted.

**Never covered — always the owner's word.** A run with sudo, a run with the Docker socket reachable, and a run with release signing keys reachable. A new version of a tool is a new hash: the round decides it, and it is never a re-run. A fetch that resolves a version is a dependency move and stays with the round.

**Covered beyond the plain re-run.** Fetching the identical hash again, after a cache or disk cleanup, is covered: the hash is checked after the fetch and before the run. **Seeding at approval:** an approval of a hash or digest writes the entry for every machine at the moment of approval, so "approved, never run here" is not a second ask. A seeded entry is the one case that needs no journal line for its first run on a machine; that run writes the line. A seeded entry on a rebuilt machine is honoured again, because the approval, not an earlier run, is what covers it. The first entry is the gitleaks image digest the owner approved on 2026-08-29 for the publish leak scan, run with no network and the tree mounted read-only. A seeded entry is also what will permit the fleet's own install of an approved tool, by the artifact's hash and the install profile of its channel (designed 2026-11-13, not built: [`tool-installs.md`](tool-installs.md) § *Carrying out an approved bump*).

**Enforcement.** The dependency-step guard, the hook that today refuses a third-party `docker pull|run`, a `uv run --with` and a downloaded program, asks the ledger tool before refusing; a run the five conditions pass goes through and is logged, and every other run is refused as now. The guard reads a verdict from the tool and holds no rule of its own.

**Status: built (2026-11-11) — the ledger tool and the guard's consultation.** The ledger tool writes and reads the per-machine ledger and the local run journal (`~/.config/fauna/run-journal`) and prints the verdict; a hand edit of a ledger is hook-refused. The dependency-step guard asks the tool (`check --log`) only for a run it would refuse otherwise, and only where the run is named by content: a `docker run|create|pull` of an image by digest, with the profile read from the argv (Docker's defaults, network on and the image's user read as root, where a flag is absent; `--privileged`, an added capability or device and a host namespace read as sudo), and a downloaded program in the one shape that checks its hash between the fetch and the run (`<download F> && <hash check of F> && <run F>`), whose host profile reaches the whole home and so is never covered. An image by tag, an argv it cannot read fully (an unknown flag, `--env-file`, a named volume, a path the shell would expand) and every error on the way are refused without a verdict to the contrary, and `uv run --with` is never asked (a version resolve is a dependency move). Seeding at approval is built too: an approval writes a seeded entry into every machine's ledger at once, and a bump round's close seeds each decided need whose resolve logged a content digest — a tool's vendor-stated checksum is listed, never seeded. The first entry is seeded: the gitleaks image digest, with no network, the image's own user (read as root, as the guard reads a run with no `--user`) and the machine's temporary directory mounted read-only — a mount equal to or below an entry's read-only mount is narrower, so the scan's curated tree, a fresh directory each run, is covered. **The tracked ledgers do not ship publicly:** they name the development machines and what was approved to run on each, fleet process like the tool inventory, so the publish transform drops `supply-chain/run-ledger-*`; this section ships and describes the grant.

### The hosting service's dependency alerts (owner-ruled 2026-10-03)

**Moved 2026-10-18** → [`dependency-advisories.md`](dependency-advisories.md) § Dependency verification → *The hosting service's dependency alerts* (heading text unchanged, so a citation resolves there by changing only the file), with its status entry.

### Go modules: reachable and module-level (owner-ruled 2026-10-05)

**Moved 2026-10-18** → [`dependency-advisories.md`](dependency-advisories.md) § Dependency verification → *Go modules: reachable and module-level* (heading text unchanged, so a citation resolves there by changing only the file), with its status entry.

### Swift packages: our own check against OSV.dev (owner-ruled 2026-10-05)

**Moved 2026-10-18** → [`dependency-advisories.md`](dependency-advisories.md) § Dependency verification → *Swift packages: our own check against OSV.dev* (heading text unchanged, so a citation resolves there by changing only the file), with its status entry.

### The scheduled scans run daily (owner-ruled 2026-10-04)

**Moved 2026-10-18** → [`dependency-advisories.md`](dependency-advisories.md) § Dependency verification → *The scheduled scans run daily* (heading text unchanged, so a citation resolves there by changing only the file), with its status entry.

### The locked npm closure — a known-vulnerability check over every `deno.lock` (owner-ruled 2026-10-04)

**Moved 2026-10-18** → [`dependency-advisories.md`](dependency-advisories.md) § Dependency verification → *The locked npm closure — a known-vulnerability check over every `deno.lock`* (heading text unchanged, so a citation resolves there by changing only the file), with its status entry.

### The consequences of a bump, before its code runs (owner-ruled 2026-10-04)

Every version bump's consequences — what new code runs on the build machine and when, what ships and where, and which crude-but-safe checks its source passed — are laid out by a tool before any of it runs or is read: owned by [`dependency-bump-report.md`](dependency-bump-report.md).

### The release attempt's advisory reading (owner-ruled 2026-10-17)

**Moved 2026-10-18** → [`dependency-advisories.md`](dependency-advisories.md) § Dependency verification → *The release attempt's advisory reading* (heading text unchanged, so a citation resolves there by changing only the file), with its status entry.

## Third-party GitHub Actions — CI's pulled dependencies (ruled 2026-08-31; refutable)

**Scope.** Every third-party GitHub Action any shipped public workflow
(`ci.yml`, `release.yml`, `release-macos.yml`, `release-store-windows.yml`, and the two image workflows the allowlist keeps verbatim) references by `uses:`, step-level or job-level (a
reusable-workflow call): on 2026-11-02 `actions/checkout`,
`actions-rust-lang/setup-rust-toolchain`, `actions/setup-go`,
`actions/setup-dotnet`, `extractions/setup-just`, `denoland/setup-deno`,
`actions/upload-artifact`, `actions/download-artifact`,
`actions/attest-build-provenance`, `sigstore/cosign-installer`,
`softprops/action-gh-release`, `docker/setup-buildx-action` and
`docker/build-push-action`; the internal tree adds `dtolnay/rust-toolchain`, `actions/deploy-pages`, `actions/upload-pages-artifact` and `Azure/static-web-apps-deploy`. The set is whatever the gate walks, not a list kept here. The gate below enumerates the shipped-workflow
directory rather than naming files, so a fourth workflow is covered on
arrival — the two-name form this scope note once used missed exactly
`release.yml` for part of the day it shipped. Not owned here: the self-hosted
release-build runner's own trust tier (§ Trust tiers, Tier 1); gitleaks, which
this repository fetches as a pinned, checksum-verified release rather than a
third-party action specifically to avoid this class of dependency (`ci.yml`'s
`secret-scan` job records the reasoning inline).

**The internal `.github/workflows/` tree is in scope too — ruled 2026-10-14 (refutable).** The ruling above never carved it out: the shipped-only wording was the reach of the first gate, not a decision that a workflow on fleet hardware may reference mutable tags. Its exposure is smaller than the shipped tree's and not nil: the workflows that were then unpinned (`ci.yml`, `deploy-site.yml`, `deploy-webapp.yml`, `supply-chain.yml`, `tier4-deploy-e2e.yml`, `verify-nest-reachability.yml`, `web-tree-reproducibility.yml`) held `contents: read` or less and no signing material, and the private repository promotes no production tag (`image-pipeline.md` § Image tags & channels), but several run on the persistent self-hosted runner VM, where a repointed tag executes attacker code with passwordless sudo beside the dev VMs on one host. Parts 1–3 apply unchanged; the two allowlist-kept image workflows already conform. **Landing it is a round item, not a session's:** moving `@v5` to `@<sha>` is a dependency Move, so each unpinned action is a queue entry for the owner's bump round (`dependency-bump-report.md` § Who opens a round) and no session pins one ad hoc. **The gate was a ratchet until the round landed, and is strict since:** bump round 9 pinned every internal site the same day, and the frozen table of unpinned sites gave way to the strict form the shipped tree has — every external `uses:`, step- or job-level, a 40-hex SHA with a version trailer. **An action that publishes no version tags** (`dtolnay/rust-toolchain`, whose refs are toolchain branches) has nothing for `# vX.Y.Z` to name; its pin is a branch head and its trailer names the branch and the date it was read (`# stable (2026-10-09)`), a form the gate accepts only for actions it lists by name, so a tagged action cannot trade its version for a date. **A workflow under the `.yaml` extension is refused in both trees:** GitHub runs it exactly as a `.yml`, and every workflow walker the gates use globs `*.yml` alone.

**The gap this closes — the identical shape as § Third-party container
images, one surface over.** That section closed the gap for images a Fauna
bundle pulls onto a *user's* box; this one is the same gap for actions a
Fauna *workflow* pulls onto a GitHub-hosted runner. Both were shipped
unpinned by mutable reference, and both hand a third-party account standing
authority to place new code on a future run with no change on Fauna's side
and no diff in Fauna's history — a floating action tag (`@v5`) is
repointable at the action's own repository exactly as a floating image tag
is repointable at its own registry entry. `release-macos.yml`'s `sign` job
makes the stakes concrete, not theoretical: it holds the Developer ID
signing certificate, the notarization key, and `contents: write` on the
release, gated only by a required-reviewer environment approval that
approves the *run*, never the action code the run pulls — a repointed tag
there executes attacker code with those credentials in scope, not the
contained "poisoned cargo cache" ceiling that held for `ci.yml` alone.

**Ruling — three parts, deliberately mirroring § Third-party container
images.**

1. **Every third-party GitHub Action any shipped workflow references is
   pinned by full 40-character commit SHA**, the tag kept in a trailing
   comment for legibility (`uses: actions/checkout@<sha>  # v5.1.0`) — the
   same "pin what you reference, keep the tag readable" form the image
   ruling already uses, because a SHA is what actually pulls and the comment
   is what a reviewer actually reads.
2. **No `actions/*` carve-out — GitHub's own publisher gets pinned too.**
   The suggestion to exempt GitHub-owned actions (same trust root as the
   runner) was considered and refused: § Third-party container images pins
   `clamav/clamav` and `rspamd/rspamd` — both project-official — exactly
   like the personal-fork `nickfedor/watchtower`, on the same reasoning this
   doc has already ratified once — a publisher's trust class changes the
   *vetting* story, never whether the reference itself is pinned. A uniform
   rule with no exception table is also the cheaper one to keep correct as
   the action set grows.
3. **Maintenance — a currency leg, added 2026-09-14.** "Churns rarely" (the
   premise this ruling shipped with) is retired: within seven months,
   `extractions/setup-just` — reaching `extractions/setup-crate` beneath it —
   was forced onto GitHub's temporary Node 20→24 compatibility shim, the
   first live sign the pin can go stale under a runtime deprecation no pin of
   ours reaches. Currency now
   mirrors § Dependency currency's two-leg split exactly, same cadence, same
   reasoning: **in-range** (a newer tag inside the same major — e.g. a
   hypothetical `v3.1.0` → `v3.2.0`) is metadata-only — the release/tag list,
   never the action's code — and reviewed on the same monthly cycle as the
   Rust/Go toolchain and dependency pins. **A major bump is GATED on the
   dependency review sandbox**, exactly like a major Rust crate bump: an action's own
   code is exactly the untrusted third-party source the untrusted-source rule
   covers, so review happens there,
   never ad hoc by whichever session notices a newer tag exists. The action
   set itself is unchanged — still small (the Scope paragraph lists the set) — only the "rarely churns so no leg is worth it"
   conclusion is retired.

**The gate (cheap tier, shape test).** The public-workflow shape test — the
same suite that already asserts `ci-pass` aggregates every job and the
macOS build/sign split holds no credentials in the build half — walks every
`uses:` reference, step-level and job-level (a reusable-workflow call),
across every shipped workflow, enumerated from the `public-files/.github/
workflows/` directory rather than a hard-coded file list (a hard-coded
two-name tuple is exactly what missed `release.yml` on arrival), and fails
on any ref that is not a 40-hex commit SHA, and separately fails a SHA pin
carrying no trailing `# vX.Y.Z` comment. It runs in the merge-gate check's
heavy tier (`publish-checks-test`, since the suites left the synchronous merge
path on 2026-09-04 — `merge-gates.md` § Local-merge gates → *The 10-second
budget*), firing on any change under
`scripts/` or `.github/`, so a newly added, unpinned action reds `origin/main`
within one pass instead of shipping.

**And the ruling needed a second gate taught about it, which the pins found
the hard way (2026-08-31).** A 40-hex SHA is high-entropy hex by
construction, so `secret_scan`'s generic entropy pass read all 34 of the
landed pins as candidate key material — 24 in `ci.yml`, 10 in
`release-macos.yml` — and **the entire publish path was dead from the commit
that satisfied this ruling until the exemption landed the same day.** Nothing
said so at the time: `secret_scan` is heavy-tier only, so the merge that
introduced the pins passed its own cheap gates cleanly, and the pins were
recorded as a completed ruling in the queue while the path they broke was
counted nowhere. `secret_scan` now exempts a run anchored to a literal
`uses: <ref>@` immediately before it on the same line, in a `.github/workflows/*.yml` file only, with `<ref>` of the
`owner/repo[/path]` shape, restricted to exactly 40 hex — the same
anchored-prefix form, and the same "it names a public commit anyone can
already fetch, so publishing it reveals nothing" reasoning, as the `sha256:`
content-digest exemption § Third-party container images' pins required one
surface over. Both directions are pinned in `test_secret_scan.py`. **The
general lesson, which is not about actions: a pinning ruling adds
high-entropy literals to shipped files, so it must be checked against the
gates that read shipped files for high-entropy literals — the two rulings
have now each needed exactly this exemption, and a third will too.**

**What is deliberately not done.** No action-provenance or attestation
verification beyond what GitHub's own runner already does when resolving a
SHA (a content-addressed commit needs none — the same reasoning § Third-party
container images gives for digest pins over signature tooling). No mirroring
of action source into a Fauna-owned namespace — unlike the pulled container
images, an Action's *code* runs inside the workflow's own trust boundary at
authoring time, so mirroring would move the review burden, not remove it;
pinning by SHA is the correct-weight control here, not a stepping stone to
something larger the way the image ruling's part 4 is.

**A `run:` step that pipes a remote script to a shell is the same class (2026-10-14).**
`curl … | sh` fetches a mutable script on every run and executes it unread, so the
`uses:` pin cannot see it. The rule: fetch a pinned version, verify its sha256,
then run it; `scripts/install-uv.sh` is the one installer for both trees (the
versioned `uv-installer.sh`, its digest pinned, adds uv to the job's `PATH`; the
allowlist ships it, so the two image workflows that also run in the private tree
find it at the same path). Gate: `test_no_shipped_workflow_pipes_a_remote_script_to_a_shell`
and `test_no_internal_workflow_pipes_a_remote_script_to_a_shell` are both strict,
zero baseline.

## Third-party container images — the bundle's pulled dependencies (ruled 2026-08-27; refutable)

**Scope.** The images a Fauna compose bundle pulls onto a user's box from a third-party registry at deploy time — today `clamav/clamav` (clamd) and `rspamd/rspamd` in the nest bundles, whose socket holder is Fauna's own updater since it replaced `nickfedor/watchtower` there, and `nickfedor/watchtower` in the fauna.social site bundle until that bundle is deleted — and, on the build-input side, the base and build-stage images the nest `Dockerfile` pulls on Tier 1 (`rust:bookworm`, `golang:<pin>-bookworm`, `denoland/deno:latest`, `debian:bookworm-slim`): the same class of dependency under the same rule, the Dockerfile half covered here by policy and carried by a captured follow-on rather than built in this pass. Not owned here: the nest image's own channels and promote gate ([`image-pipeline.md`](image-pipeline.md) § Image tags & channels); Watchtower's **runtime** trust class — host-root-equivalent through `docker.sock`, an accepted posture ([`security.md`](security.md) § Watchtower (auto-update) trust); and pull-time *signature* verification, which is the secondary control § Release signing builds last, advisory until Tier 0 exists. This § owns **provenance, pinning, vetting evidence, and currency** for every third-party image Fauna ships a reference to. **Widened 2026-09-05 (TP3, the third-party integration chain):** the curated **plugin catalog**'s container images — re-published under the Fauna namespace, digest-pinned, present in the vetted table, on the currency cycle, mirrored — are the same class under the same four-part ruling below; the catalog's *admission* (which document/image pairs exist, and that the catalog is the only container path) is owned by [`third-party.md`](third-party.md) § Curated containers, the policy stays here.

**The gap this closes.** Everything above is about crates — `cargo vet`, byte-diffed vendored forks, `--locked` in every shipped build. Yet the bundle shipped three third-party images by floating tag, none pinned, none provenance-recorded: Fauna audited the crate inside its binary and not the container able to *replace* that binary on a user's box. The 2026-06-24 component-compromise review's S3 said it first ("pin by digest, or minor + documented floor"); this § is its disposition.

**The measured update surface (2026-08-27), which the ruling turns on.** Watchtower is label-gated (`WATCHTOWER_LABEL_ENABLE=true`) and in every shipped copy only `fauna-nest` carries the label — so **the sidecars, and Watchtower itself, are never auto-updated.** A floating tag was realised only at first `docker compose up`, at a manual `docker compose pull` ([`installers/docker.md`](installers/docker.md) § Upgrades), and at re-provision or box recovery. Two consequences: the "pinning freezes security fixes" objection describes an update channel that did not exist — a running box's scanner binaries already sat at their install-day bytes — and the real question is whether a sidecar update channel *should* exist, and on whose authority.

**Ruling — four parts.**

1. **Every third-party image Fauna ships a reference to is pinned by manifest-index digest** — `publisher/name:tag@sha256:…`, the tag kept for legibility, the digest being what pulls. Fauna ships a *reference* it cannot review later; a floating tag delegates to a third-party account the authority to place new code on every future install with no Fauna review — the inversion above. A digest is content-addressed, so the pull-time check *is* the pin, with no signature tooling on the user's box. The "prefer the channel that keeps receiving security updates" rule is honoured by part 3, never by floating.
2. **The trust tier of a shipped third-party image is "recorded and pinned, not audited."** Fauna never reads its source (the untrusted-source rule stands) and never builds its bytes. The vetting evidence, recorded per ref in the gate table: the **publisher class** — *project-official* (`clamav/clamav`, `rspamd/rspamd`) or *personal fork* (`nickfedor/watchtower`, chosen because upstream `containrrr/watchtower` is unmaintained and its Docker client is rejected by Docker 24+; the weakest class, and the one dependence part 4 exists to retire); the **manifest index inspected** — its linux architectures (which must cover every platform the nest image is published for: the invariant the 2026-08-26 arm64 incident ratified) and whether attestation manifests accompany it (present on all three today; recorded, not read, not verified — the inventory exists for the day § Release signing verifies them); and the **index digest with the date it was resolved**. "Vet" means a human resolved the tag, inspected the index, and recorded it — nothing more is claimed.
3. **Currency — an images leg on the monthly cycle, reviewed, never automatic.** § Dependency currency's monthly review gains a third leg: resolve each vetted tag, diff the index digest, re-vet, bump — a deliberate commit through the normal gates. Two scrutiny classes: a **scanner** bump (clamd, rspamd — they parse hostile mail, and parser CVEs are the reason to stay current) is the in-range class; a **`docker.sock` holder** bump (Watchtower) is reviewed like a major crate bump, because a malicious updater is every box at once. What the pin does *not* freeze: clamd's signature database, which freshclam fetches and signature-verifies at runtime over ClamAV's own channel — detection currency is a data plane the image pin never touches. Until part 4 exists, a digest bump reaches a running box the way any bundle change does — a re-copied compose file (`just dev-deploy` does exactly this for the alpha boxes; a self-hoster re-fetches the bundle) — an honest interim, not the target.
4. **Target — one trust root for everything a box pulls: Fauna re-publishes the vetted images under its own namespace, promoted by its own gate.** The release pipeline mirrors each vetted digest to `ghcr.io/faunasocial/<name>:<version>` (a manifest copy — no build, no source read) and promotes it with the nest image through the same promote-after-verify chain; the bundle then references only `ghcr.io/faunasocial/*`, every service carries the Watchtower label, and a reviewed digest bump in the repo becomes an automatic, gated update on every box — reviewed *and* delivered, which no floating tag and no bare pin can be. It also puts the sidecars under the very secondary control the nest image will get (§ Release signing — one release identity for everything a box pulls), removes the user box's dependence on Docker Hub, and makes replacing Watchtower with a Fauna-owned signature-verifying updater a swap inside Fauna's namespace (that updater — what it holds, reads and refuses, the channel change it enacts, and verification as its own slice — is designed at [`nest/update-channel.md`](nest/update-channel.md) § The updater, 2026-10-13). The mirror + promote steps landed 2026-08-29; the bundle flip that makes them load-bearing is gated on one approved dispatch publishing the tags first (§ Implementation status today). **Re-read under the 2026-10-02 channel map ([`image-pipeline.md`](image-pipeline.md) § Image tags & channels):** the private pipeline stages the mirrors on `:sha-<sha>` + `:dev` only, and the production copies — `:test` at the public stage (UAT entry), then `:<version>` + `:latest` on a green verify at test.fauna.build and the owner's approval — are the public repository's pipeline's, in the public package namespace beside the nest image, cosign-signed at stage before any channel tag moves (the 2026-10-13 UAT re-cut, [`image-pipeline.md`](image-pipeline.md) § Image tags & channels → *The UAT channel*) — designed 2026-10-09, built 2026-10-13 (`scripts/release-nest-image.sh`: signed at stage before the tags move, verified again at promote), never yet run; the private `:latest` + `:<version>` copies the 2026-08-29 promote job made are retired with that job. For the bundle flip this means the staging bundle (`FAUNA_IMAGE_TAG=dev`) can name the mirrors now, while a production bundle naming `ghcr.io/faunasocial/<name>:latest` waits for the public package — exactly as the nest image's own ref does. **A corollary the mirror created and the pipeline now honours: promoting a manifest means vouching for it, so since 2026-08-29 the *verify* job boots the mirrored scanner manifests and speaks the mail bridge's own wire to them before anything is promoted** — the gate mechanism, its placement and the design fork behind it belong to [`image-pipeline.md`](image-pipeline.md) § Image tags & channels, which owns this pipeline.

**The gate (Tier-2 detection, cheap tier, path-scoped).** The installer self-test — the vetted table the arm64 incident landed, widened: every shipping copy of every bundle (`docker-compose.yml` and its byte-identical `install-fauna-public.sh` heredoc, `docker-compose.home.yml` and `install-fauna-home.sh`, the two published guides' embedded copies, `cloud_init.rs`, and `sites/fauna-social/docker-compose.yml`) must name each third-party service by a `@sha256:` ref present in the table, all copies must agree per service, and every ref's recorded architectures must cover every published nest platform. It runs in the merge path's cheap tier on merges touching the bundle files. Being Tier 2 it is a *detection* gate — bypassable by a Tier-2 compromise like every merge gate (§ The enforcement point); the pin itself is what the user's box enforces.

**What is deliberately not done.** No cosign/notation verification on the user's box for third-party images — a digest needs none, and publisher-signature verification joins § Release signing's consumer-side control when Tier 0 exists. No per-box "sidecar update available" surface — part 4 makes updates automatic instead. Watchtower's fork is kept (recorded, pinned) rather than replaced today. The Dockerfile base images are pinned by the same rule in their own follow-on, not here.

## The enforcement point (why a gate cannot live on Tier 2)

A gate enforced by Tier-2 tooling (e.g. inside the merge gate) is defeated by a
Tier-2 compromise — the attacker skips it, or rewrites the CI that runs it. So
*prevention* gates that must not be bypassable, and the *secondary* signing control,
live at a transition Tier 2 can **propose** but not **finalize**, and the
**consumer is the enforcer** of the secondary control:

> **(Secondary control.)** The consumer (Watchtower / client updater / browser)
> verifies a Tier-0 release-manifest signature before applying an artifact, and
> rejects any artifact lacking a valid one — trusting the Tier-0 signature, never
> the registry tag, the GitHub Release, or the dev push.

This closes the build/distribution-tampering route (§ *Defense priority* SECONDARY).
It does **not** stop in-source malice; that is the primary tier's job.

## Release signing (secondary; built last)

Kept as cheap insurance against build/distribution tampering and as the home of the
transparency log — **after** dependency verification, detection, and client
blast-radius limits are in place. Target: the consumer verifies a Tier-0 release
signature (Watchtower image-signature verification via cosign/notation keyed to a
Fauna release identity; client installers extend platform signing to
that identity). Until Tier-0 exists this is advisory. The image's first consumer of
it is the public pipeline's promote job, which cosign-signs the promoted nest and
mirror manifests keyless with the public workflow's identity — a verifiable statement
of WHICH repository moved `:latest`, advisory to the box until Watchtower verifies
([`image-pipeline.md`](image-pipeline.md) § Image tags & channels, the two-pipelines
design part 1, 2026-10-09). **Not** the protection — the
primary tier is. The third-party images the bundle pulls join this control through the
mirror in § Third-party container images part 4 — once they are served from Fauna's
namespace, one release identity signs everything a box pulls.

### The official-apps list — which app is Fauna's, verifiably (ratified 2026-09-24)

The registered mark and the trademark policy's "no implied official status"
rule
let the association act against a copycat app; what they cannot do alone is
tell a user *which* app is official. That is a published, verifiable identity
list, and it is built so the page and the release tooling cannot drift apart:

- **One tracked manifest, `installer/official-apps.json`, is the ONLY list of
  the identities the official apps and release artifacts carry** — per
  platform, the package or bundle identifier, the store publisher identity,
  the listing address, and the signing identities: the Apple
  Team ID, the Sigstore certificate identity and OIDC issuer
  the release workflow signs with (keyless — there is no key fingerprint to
  list, only the workflow identity the verify recipe pins), the repository the
  macOS build attestation names, and the Play app-signing certificate once
  Google mints it. It ships with the public source (`installer/` is published
  whole), so anyone can compare the page with the repository.
- **Every entry is `live` or `pending`, and a pending entry carries the
  sentence saying why — never a placeholder value.** `pending` covers what is
  not issued or not published yet (the Play signing certificate, the store
  listings, the hosted web origin, the first release); it may still
  carry the value the tree already pins, so a reader sees what will apply.
  **A pre-release is not the first release** (the public tag's GitHub
  Release starts as one and flips after the promote; `0.1.6` is the first
  version released, owner-ruled 2026-10-23 — [`release-table.md`](release-table.md)
  § Implementation status today), **but what a pre-release carries is in
  force from it (the owner's review of the live page, 2026-10-24, replacing
  the same day's earlier reading that kept those entries `pending`):** the
  release repository, the Sigstore identity that signs every file, and the
  entries for the downloads a pre-release carries — the terminal-app
  archives, the Linux app — are `live` from the first pre-release that
  carries them, each pinned to the release workflow in the gate's `PINS`
  (the repository and its releases page are read off the Sigstore
  identity's anchored regexp, so the page cannot name a repository the
  workflow does not sign as). The macOS download's build attestation is
  `live` the same way, from `v0.1.6`, the first release carrying the macOS
  download (public-texts round 7, 2026-11-12). What no pre-release carries
  yet — the Windows code signature, the served files' hash manifest, the
  image signature — stays `pending`; a store listing follows the next bullet.
- **A listing entry (`app-store-listing`, `play-listing`,
  `microsoft-store-listing`) flips to `live` only when its address resolves
  for anyone — the first public release on that store — and an
  invitation-only state stays `pending` with a sentence naming it (ruled
  2026-10-07, one rule for the three stores).** During the alpha each store serves invited testers only (Play's
  internal-testing track, a TestFlight external group, a Microsoft Store
  private audience — each channel doc under [`installers/`](installers/README.md)
  owns its own), and a listing address that answers *not found* to everyone
  but the invited is not a listing a user can compare against. An identity
  that IS in use from the first invited install flips at that install:
  `play-app-signing-cert-sha256` goes `live` with the first internal-testing
  release, pinned in [`installers/android.md`](installers/android.md)
  § Implementation status today and claimed by the gate's `PINS` table in the
  same change; the value pinned is the one the Play store leg read back from
  Play for the bundle it released, with the release credential it already
  holds, and reported as `served_certs` in that run's `store-legs.json`
  ([`installers/store-review.md`](installers/store-review.md) § The store
  legs, *The record*), so the pin needs no second Play credential. TestFlight gets no entry of its own: the identities a tester
  compares (the bundle identifier, the Team ID) are already `live`, and an
  invitation is not an address.
- **`fauna.social/apps` is short and shows only what is released
  (owner-ruled 2026-10-24: nobody reads a long page, and what a reader wants
  is a quick way to check a download):** where official downloads come from —
  the releases page, filled from the manifest's `github-release-repo` entry,
  pinned to the signing identity's repository — and how to compare a file's
  SHA-256 with the hash the releases page lists. The full identity list is the
  manifest itself, which ships with the source; the page renders no identity
  tables. **Its downloads table is pre-built, never retyped per release:**
  `installer/downloads.json` names, per app row and operating-system column,
  each released file a user installs (or, for the nest, the Docker image),
  with the release artifact that ships it, and the page links each file at
  the release of this tree's product version — for an artifact a patch
  release did not build, of the version that artifact is at
  ([`patch-release.md`](patch-release.md) § What is built and what is read)
  — showing only the columns something ships for. The
  release job runs `installer/check-downloads.py` over the files it is about
  to publish, before hashing or signing them, and refuses in both directions:
  a cell naming a file the release lacks, and a published file the table
  neither links nor lists under `not_listed` (the signatures, `SHA256SUMS`,
  the bare server binaries). Each workflow checks only its own cells, since
  `release.yml` and `release-macos.yml` publish into one GitHub Release (each
  appends its notes rather than replacing the other's, whichever finishes first,
  and only `release.yml` generates the change list — pinned by the workflow-shape
  test); the macOS workflow runs it over its signed `build/` after the sign and notarize
  steps and before the attestation and upload (its files exist only then), and
  a cell's `file` may carry `{version}` for the versioned `.dmg`, filled by the
  page and by the check's version argument; a patch release's run passes the
  check its artifact set (`--built`), so only the cells of the artifacts it
  builds are checked. It moved from `/official-apps`, which now redirects to it, on
  2026-10-24 (owner: the old name suggested that unofficial apps exist). Its
  copy lives in `docs/sites/fauna-social/apps.md`, and
  `sites/fauna-social/src/pages/apps.astro` only places it; no
  identity is typed in the site tree. The apex vhost serves it
  ([`front-door.md`](front-door.md) § Public-vhost topology).
- **The `official-apps-check` cheap gate,
  on both merge scripts, holds the manifest equal to the tree in both
  directions**: an entry whose value differs from the tracked input it is
  pinned in, an entry `live` with no tracked pin, and a tracked signing input
  the manifest omits each fail by name. The pins are the script's `PINS`
  table: the shipped `release.yml` and `release-macos.yml`, the macOS
  `Info.plist`, `fauna_core::platform_ids`, the Xcode project, the Android
  build file, the Linux metainfo, the Windows Store manifest template, the
  front door's app origin (cross-checked against the nest's default CORS
  origin) — and, for the values only Partner Center minted and nothing else in
  the tree holds, [`installers/windows.md`](installers/windows.md) § Identity &
  coexistence's table. **Identities the workflows take from secrets** (the
  Developer ID certificate, the notary key) have no tracked input and are
  deliberately not pinned; their entries stay `pending` until one exists.
  Gate paragraph: [`convention-gates.md`](convention-gates.md).
- **Scope, honestly.** This answers a copycat *listing* — a user who can see
  a package name, a publisher, a signing identity and compare. It does nothing
  for a user sent to a lookalike origin (§ Web-app verifiability's accepted
  limit) and nothing against malice in the public source (§ Defense
  priority). The user-facing check is written in `docs/guides/install.md`.

### A store upload is built from a recorded public commit (ruled 2026-10-07)

**Every store upload — to Google Play, to App Store Connect, to Partner Center —
is built from a clean checkout of the PUBLIC repository (`faunasocial/fauna`)
at a recorded commit carrying the product version, and the channel doc's
`## Implementation status today` records that commit, the artifact's hash and
its identity before the upload is called done.** This generalizes the Play
ruling (user, 2026-09-30: nothing is uploaded before the public release, and
the upload is built from the public first-push commit) to the three stores as one rule,
for the same reason the `.dmg` is built by the public repository's own
workflow: what ships is what anyone can build from the published source, and
the record is what lets anyone try. Mechanics: the build tree is a clone of
the public repository with its HEAD asserted equal to the recorded commit and
its working tree clean — on the primary dev VM a scratch clone, on the macOS and
Windows VMs the public clone beside the development repo's root (`<dev-parent>/fauna`,
[`publish-gates.md`](publish-gates.md) § Local-merge gates → *The standing
mirror and the push origin*) fetched from the public repository and checked out
at that commit — never the private tree, and never a mirror the transform has
just rewritten from it, which is a different tree with the same version
string. **The Windows Store packages move off the VM (ruled by the owner
2026-10-14):** they are built by the public repository's
`release-store-windows.yml`, dispatched with the recorded commit, on
GitHub-hosted runners beside the direct-download installers. The runner checks
out that commit and the job asserts it did, so the rule holds by construction;
the build holds no credential (the Store signs the package); and the upload is
the run's graded artifact. It is a workflow of its own, which `release.yml`
CALLS at a version's tag (a reusable workflow, holding no credential) so the
Store leg submits that run's packages ([`installers/store-review.md`](installers/store-review.md)
§ The store legs), and which a dispatch runs alone for a dry run; an unsigned
Store payload is still never a download, because the `release` job publishes
only the artifacts it downloads by the published names (`rust-*`,
`windows-*`) and the Store's (`store-windows-<arch>`, `certification-<arch>`)
match neither — pinned by the publish tooling's workflow-shape test. Both its
forms have run green, the one that spelled the recipe's steps out and the one
that calls the recipe; the Windows VM's public clone stands only for a version
the workflow refuses — a recorded commit whose recipes predate the x64 hosted
runner, or one lacking `FaunaExcisePayments` for `store-no-payments`
(§ Implementation status today). **One train, one commit:** every store that uploads a version builds
the one commit that version names, fixed by the first upload any store
accepted ([`product-version.md`](product-version.md) § Version strings are
never reused or re-meant, the train corollary: the public repository's first
commit is `0.1.2` for good — uploaded to a Play draft and
refused rollout on 2026-10-07, so `0.1.2` is spent unshipped and no store
uploads it; `0.1.3`'s commit is the first public commit carrying the bump and
the targetSdk-36 change). A store that needs anything newer than that commit —
a refusal's fix — never builds a tree of its own under the old number: it
ships the next patch from the next public commit, **alone**, and every store
already holding an accepted upload of the old number keeps it and re-uploads
nothing ([`product-version.md`](product-version.md) § Reships). The three channel docs
point here and own only their own mechanics
([`installers/android.md`](installers/android.md), [`installers/ios.md`](installers/ios.md),
[`installers/windows.md`](installers/windows.md) § Store distribution).

### Web-app verifiability — what the central origin serves (ratified 2026-09-24)

The hosted web app (`app.fauna.social` — [`front-door.md`](front-door.md)
§ Which origin a user loads the app from owns why it exists) is only as
trustworthy as its box and deploy key: the same dev-tier compromise class
§ Defense priority accepts, and a web user has no store, no installer
signature and no update channel to lean on. What makes the origin *checkable*
rather than merely central is that anyone can compare what it serves against
the public source. Three pieces, ranked exactly where § Defense priority
ranks reproducible builds — a lower-tier control that closes build-time and
distribution tampering and does nothing against in-source malice — and
still the only way a web user ever verifies anything:

1. **A reproducible SPA build.** `just web` from a tagged public commit
   yields byte-identical content-hashed assets, so the served tree is a pure
   function of the source. Measured 2026-09-24 (the primary dev VM, one
   checkout, one toolchain, two consecutive builds of an unchanged tree): the Deno/Vite
   layer was NOT deterministic — SvelteKit's `kit.version.name` defaults to
   the build's wall-clock milliseconds, which lands in `_app/version.json`
   and inside one content-hashed chunk, and the hashed filenames of the
   chunk graph cascade from it (122 of 170 output entries differed, every
   one traceable to that string). Fixed the same day: the build identity is
   the commit (`apps/fauna-web/build-id.js` — `VITE_GIT_SHA` when the build
   passes it, else the checkout's HEAD; a build that knows no commit keeps
   the timestamp default so a running client still notices a redeploy), and
   the re-measurement was byte-identical. The nest-image build passes the
   commit too: its `web-builder` stage turns the image's existing
   `FAUNA_BUILD_COMMIT` build argument into `VITE_GIT_SHA`. The wasm-pack layer (rustc →
   wasm-bindgen → wasm-opt) was sampled the same day on one chunk
   (`fauna-wasm-launch`) built twice into fresh cargo targets, the `pkg/`
   trees diffed: byte-identical, all six output files — the glue, the
   `.wasm`, both `.d.ts`, `package.json` — so nothing in that layer is
   time- or run-dependent within one environment. Cross-environment
   reproducibility
   additionally needs source paths remapped — a registry crate compiles with
   its absolute `CARGO_HOME` path in panic locations — so every wasm build
   (the justfile's wasm-pack recipes, through their `wasm_trim` prefix, and
   the image's `rust-wasm` stage, through its `ENV`) builds its release
   profile with cargo's `trim-paths = "all"`, stable since the pinned cargo
   1.101: cargo itself remaps the workspace root to `.` (the chunks' own
   paths read `libs/…`), the registry source root to
   `/cargo/registry/<hash of the registry>`, the cargo build dir to
   `/cargo/build-dir` and the sysroot to `/rustc/<commit>` — none of them a
   function of the checkout, `CARGO_HOME` or target dir. Cargo fingerprints
   the setting rather than the flags it computes, so every checkout's units
   carry one fingerprint and a target seeded from a sibling checkout reads
   them Fresh. From 2026-09-27 to 2026-10-29 the same job was done by a
   hand-written per-target `--remap-path-prefix` export mapping the
   checkout, `CARGO_HOME` and target roots to `/fauna`, `/cargo` and
   `/fauna/target`; its left sides were each checkout's own paths, so no
   seeded wasm32 unit was ever Fresh in another checkout and the compile
   cache keyed every registry crate once per checkout
   ([`build-target-layout-linux.md`](build-target-layout-linux.md), the
   linker verdict's 2026-10-29 paragraph). The justfile also `unexport`s
   that retired variable, because a process started by an older justfile
   carries it and cargo would append it to the trim.
   Measured 2026-09-27 on the same chunk, built in two checkouts at
   different-length paths with two different `CARGO_HOME`s: unremapped, the
   `.wasm` differed and embedded both real roots; remapped, all five `pkg/`
   files were byte-identical with no real path left. Measured again
   2026-10-29 on the trim: the same chunk built into two different target
   dirs gave byte-identical `pkg/` trees (all five files), and
   `scripts/wasm-sections.py` found no build-environment path in the
   `.wasm` — its strings name `/cargo/registry/<hash>/…` and `libs/…`
   only. The same day `just web-manifest` in a dev checkout, then
   `just web-verify` of that manifest from a clean clone (a cold build in
   its own temporary target) answered `MATCH — 190 files`. The same day's first
   full rebuild-and-compare from a clean clone reproduced eight of the nine
   chunks but NOT the core one (`fauna_wasm_bg.wasm`); the SPA's hashed
   JavaScript differed too (attributed to that chunk at the time — it was a
   second, unrelated cause, found 2026-10-06 below). That chunk was not
   deterministic even
   within one environment: two builds with the same checkout, `CARGO_HOME`,
   target dir and byte-identical build-script output differ by about 1 KB
   of code bytes, and still do at one codegen unit, so the cause is a crate
   that compiles differently run to run, not LLVM's partitioning and not a
   path. Localized the same day by comparing all 714 wasm32 artifacts of two
   such builds: the one differing crate we do not own is the registry
   dependency `mail-parser`, and the 17 differing fauna crates are exactly
   its reverse dependencies in that graph (their metadata embeds its hash) —
   which is also why the eight chunks that do not link it reproduce.
   Narrowed further the same evening without reading a line of the
   dependency: `scripts/crate-determinism-probe.sh mail-parser` builds that
   one crate alone, three times in twenty seconds (the earlier probe needed a
   full core-chunk build per sample), and compares by counts only. Its
   wasm32 rlib differs every time (two of its codegen-unit objects; its
   metadata by sixteen bytes), its native aarch64 rlib differs too, and so
   does the crate's *macro-expanded* form (`-Zunpretty=expanded`: same size,
   about a hundred of eleven thousand lines, in two regions) — so the
   crate's token stream itself changes from one compile to the next, before
   rustc or LLVM see it. `mail-parser` 0.11.2 has no build script, no
   default features and exactly one procedural-macro dependency, `hashify`
   0.2.7 (compile-time perfect hashing), which nothing else in the graph
   uses: that macro's output is what varies. No feature of either crate
   avoids it. **Resolved 2026-10-06:** the owner's bump round 1 landed
   `hashify` 0.2.9 (which adds `indexmap` where 0.2.7 had none — the shape
   of an ordering fix, read off the registry metadata alone) together with
   `mail-parser` 0.11.9 (`dependency-bump-report.md` § Who opens a round
   decides such moves; compiling a new procedural macro runs new
   third-party code on a dev machine, so neither moved before the round).
   On that lock the probe exits 0 — three runs, every view identical: the
   wasm32 rlib, its archive members, the native rlib and the expanded form,
   zero differing bytes — and the same day's `web-verify` round trip (this
   checkout against a clean clone) found all nine wasm chunks
   byte-identical, the core one included. The native rlib varying had meant
   every native app artifact that links `mail-parser` was non-reproducible
   for the same reason; the same bump restores those too. Neither an
   upstream report nor a vendored patch was needed. **What that round trip
   still reported, and why (2026-10-06):** every hashed JavaScript and CSS
   name under `_app/immutable/` differed, and `index.html` with them — and
   no wasm file is a hashed asset (the chunks are served by name from
   `static/`), so the JavaScript never depended on the chunk's bytes: the
   2026-09-27 attribution was wrong. The cause is the SPA toolchain's own
   order dependence: SvelteKit numbers its route nodes (`nodes/<N>.*.js`,
   `assets/<N>.*.css`) in the order the filesystem lists `src/routes`, and
   the whole rollup graph re-hashes from that numbering. Measured
   black-box: two fresh clones of one commit on ZFS — same path length,
   same bytes, one with its `src/routes` directory re-created in a
   different insertion order — build different trees whose CSS content
   hashes are identical under permuted numbers; ZFS (salted per-directory
   hashing) and ext4 (a per-filesystem hash seed) list a directory in an
   order no two checkouts share, so no checkout reproduces another's tree.
   Two checkouts on Linux tmpfs, whose listing follows creation order,
   built a byte-identical tree (`MATCH — 178 files`). **Ruling:** the
   served tree's hashed names must not depend on the checkout's directory
   iteration order, and the BUILD removes the dependence — a sorted
   directory listing inside the build process (the Deno sandbox that runs
   `vite build`, `build-system.md` § The Deno build sandbox, is the natural
   place for a preload that sorts `readdir`) — never an environment rule
   about which filesystem to build on (tmpfs's own order changed between
   kernel versions, and a verifier may build anywhere). Proof shape: the
   clone pair above building byte-identical trees. An upstream report to
   SvelteKit built from this evidence is the parallel route (outward-facing
   — the owner sends it); SvelteKit 3 landed 2026-10-19 (bump round 6)
   and whether it sorts on its own is unmeasured — the preload below holds
   either way. **Built 2026-10-06:** the
   sandbox launcher preloads `scripts/deno-sandbox-preload.mjs`, which
   sorts `node:fs` directory listings for every tool it runs
   (`build-system.md` § The Deno build sandbox says what it reaches); the
   clone pair, re-run on two fresh clones with the second's `src/routes`
   re-created in reverse order, built byte-identical trees with it
   (`MATCH — 178 files`) and 215 differences without it. A second, smaller
   finding from the same round trip: a long-lived checkout's `static/` can
   hold git-ignored files no fresh checkout has — a retired chunk's
   (`fauna_wasm_onnx*`), a test recipe's (`*_panic_witness*`) — which the
   build copies into the served tree. `just web-manifest` now refuses
   them (`web-asset-manifest.py write --static`: any git-ignored `static/`
   file outside the chunks `just wasm` produces), and it always re-runs
   the SPA build rather than trusting the `web` freshness gate, which does
   not see a deleted file and so would keep a removed stray in a reused
   `build/`.
   **The wasm32 C compiler — ruled 2026-10-07 (advisory; the owner's round ratifies it by landing the pin).** The chunks carry ONE C-compiled crate: `zstd-sys` (zstd 1.5.7 — `fauna-core`'s chunk compression and `fauna-mail`'s export wrapper reach it), and every chunk's `producers` section names the clang that compiled it. The 2026-10-06 attribution to `ring` and `secp256k1-sys` was read off a `cargo tree` run without the build's own `CARGO_RESOLVER_FEATURE_UNIFICATION=selected`, which unifies the whole workspace's features onto the wasm32 view; under the build's resolution neither crate is in any chunk's graph (measured 2026-10-07 on all ten chunks, and the built core chunk carries zstd's version string and no `ring`/`secp256k1` symbol). **Every builder of the served tree — the image's `rust-wasm` stage, `just wasm` on the primary dev VM, a verifier's `just web-verify` — compiles that C with ONE checksum-pinned upstream LLVM release (clang and `llvm-ar` of the same release), never a distribution's package:** no two distributions ship the same clang build, and an unpinned `apt` clang was the one tool in the chain no repo file named. **The build SELECTS it, never finds it:** a repo pin file names the release, its exact `clang --version` line and the SHA-256 of its Linux tarball per host architecture (x86_64 and aarch64 — one source, one version); the justfile's wasm32 export block and the `rust-wasm` stage set `CC_wasm32_unknown_unknown` and `AR_wasm32_unknown_unknown` to the pinned install (the stage fetches the tarball by that checksum; the dev VM reads the install at one fixed root the dev-setup doc names, with no override knob — a build-machine path is wiring, not a choice); and a wasm32 build whose compiler is not the pinned one REFUSES, printing the install step, rather than falling back to the `clang` on `PATH` — a dev build and the manifest build are one code path, so there is no second way to produce a chunk. The parse-time parity gate that already holds the two builders' chunk sets equal extends to the pin: the stage's URL and checksum must equal the pin file's. The manifest keeps recording the compiler (`wasm32-cc`, which must equal the pin), and `producers` STAYS in the chunks: stripping it (`wasm-opt --strip-producers`) would have made seven of the ten chunks match while hiding the evidence that the other three differ in code, and under one compiler the section is identical anyway. The compiler is a dependency: the toolchain need is queued for the owner's round (`dependency-bump-report.md` § Who opens a round — the round chooses the release, the newest past the minimum release age, and lands the pin), and no builder obtains it ad hoc. Host architecture: the image is built for both platforms, and wasm32 output is host-independent by LLVM's design, so the stage runs on the build platform (`--platform=$BUILDPLATFORM`, as the bridges stage already does) — one compile per image build, on the same aarch64 the primary dev VM and the runner VM run; a verifier on x86_64 uses the same release's x86_64 build, and its first `MATCH` is the measurement that the host build does not leak into the output (if it ever does, the pin narrows to one host architecture and the stage keeps its platform). **Alternatives weighed.** *Building inside the pinned image* — rejected: a dev VM never builds the image, bookworm's `clang` is unpinned, and a verifier that must trust the image build is not an independent verifier. *Removing the C from the wasm32 graph* (a pure-Rust zstd) — the shape that would retire the compiler from the trust base altogether and let a macOS or Windows verifier build the chunks at all (Apple clang has no WebAssembly backend — `build-machine-resources.md`), rejected for now on a measured obstacle: `mail-export.md` § Container shape's determinism contract makes the export's bytes a function of the fixed zstd level, so a second encoder on one app alone breaks the cross-app byte-identical bar, and a pure-Rust encoder on every app trades the reference encoder's ratio at the chosen levels for its own — a product cost the owner weighs, not a build fix. Re-open it, through the round as a dependency add, once a pure-Rust zstd encoder's ratio is measured within reach of the reference on our chunk and export corpora.
2. **A published manifest of the served asset hashes.** Every release
   publishes a manifest naming each served file and its SHA-256 (the
   2026-03-13 design's hash-manifest idea, kept; its GitHub-Pages hosting is superseded — front-door.md,
   above), produced by the same release workflow that builds the artifact:
   `asset-manifest.json` (every file's SHA-256, the commit, the toolchain
   pins), written into the served tree by `just web-manifest` — the recipe
   the hosted app's deploy builds with — so it is published and served with
   the files it names. A verifier runs `just web-verify <manifest>`, which
   rebuilds the named commit from a clean clone, hashes the tree and compares; a
   fetch of `app.fauna.social` can be checked against the manifest by
   anyone, including a Code-Verify-style browser extension later.
3. **An entry in the transparency log.** The manifest is appended to the
   log [`../behavior/region-blocking.md`](../behavior/region-blocking.md)
   § The transparency log defines (witnessed, append-only), so a served tree
   matching no logged manifest is detectable even by a user who saw it
   alone — the CT property, applied to app bytes.

Honest scope: none of this helps a user who was sent to a lookalike origin,
and none of it detects malice that is in the public source (§ Defense
priority's accepted limit). Nothing here is a runtime check the SPA makes on
itself — an origin check in the shipped code is a UX warning an attacker who
serves the code simply removes (the 2026-03-13 design said so of its own
§ 1.5).

### When a release workflow publishes (ruled 2026-08-31; refutable)

**A release workflow publishes on a `v*` tag ref and on nothing else; every other
ref is a dry run.** One rule, two workflows, no second pattern:

- **`release-macos.yml`** (public repository, the shipping example) — `push: tags:
  ["v*"]` plus `workflow_dispatch`, with the credentialed `sign` job inside the
  `release-macos` Environment, whose protection rules are *required reviewer +
  `v*` tags only*. Owned by [`installers/macos.md`](installers/macos.md) § Build
  Pipeline → *The `.dmg` release pipeline*; that doc's "on every `v*` tag (and on
  demand for a dry run)" is the sentence this rule generalizes.
- **`release.yml`** (public repository since 2026-08-31 — ported beside
  `release-macos.yml` into the publish tooling's injected public-files tree;
  the internal copy, which has no recorded run in the Actions history, is deleted) — `push: tags: ["v*"]`
  plus `workflow_dispatch`, its `release` job guarded by `if:
  startsWith(github.ref, 'refs/tags/v')` **and** inside the `release`
  Environment. The guard is the same rule expressed against the ref alone, and
  it is **reachable**: a `workflow_dispatch` may name a tag (`gh workflow run
  release.yml --ref v1.2.3`), which makes `github.ref` `refs/tags/v1.2.3`. So
  a branch dispatch builds all four Rust targets and both Windows arches and
  publishes nothing — the dry-run shape a first run should take — and a tag
  ref publishes. Shape pinned by the publish tooling's own workflow-shape
  tests (tags-only trigger, no-credential build jobs, the Environment on the
  publisher, SHA-pinned actions, the anchored verify regex).

**Why a ref and not a `dry_run` input.** An input would be a second way to say
what the ref already says, and the two could disagree — a `v*` tag dispatched with
`dry_run: true`, or a branch dispatched with `publish: true`, are states the ref
form cannot represent. The ref is also what the eventual `push: tags` trigger
supplies, so the same guard serves both triggers and the restore needs no edit.

**The two gaps the 2026-08-31 ruling left open were settled the same day, by
porting `release.yml` into the public-files tree:**

1. **The publish job now sits inside the `release` Environment** (required
   reviewer + `v*` tags only — the same per-run human approval
   `release-macos.yml`'s `sign` job carries, and the workflow-file statement of
   the per-run approval rule the nest image's dispatch carried in prose
   until the user lifted it 2026-10-05; [`image-pipeline.md`](image-pipeline.md) § Image tags & channels). The
   repository-side protection rules are a settings act GitHub refuses on a
   private free-plan repository — the same class as branch protection — so
   they are a flip-day item on the visibility-flip track's settings sheet, to
   be applied **before or in the same act as** the file landing on the public
   repository: the first run referencing a not-yet-configured environment
   creates an *unprotected* one, which reads as a gate and is not one.
   **That flip-day item was missed:** the file has been public since
   2026-10-06, yet on 2026-10-14 neither `release` nor `release-macos` existed
   on the public repository. No `v*` tag had reached it, so nothing was
   published unprotected. Both were created on 2026-10-14 (a required
   reviewer, administrator bypass off, `v*` tags only — the record is
   [`feature-catalog.md`](feature-catalog.md) § Implementation status today),
   and the public tag push refuses while either is unprotected
   ([`release-table.md`](release-table.md) § Tag gate and release table,
   ruled 2026-10-14 — which also owns where the tag sits: at UAT entry as a
   pre-release, flipped to the release after the promote).
2. **Which repository and which runner: the public repository, on
   GitHub-hosted runners** — `installers/macos.md` § Build Pipeline's 2026-08-25
   posture, applied to the artifact class it was ratified for. The 2026-07-16
   self-hosted posture ([`merge-gates.md`](merge-gates.md) § CI enforcement)
   governs *enforcement gates*, which stay on the merge path and the self-hosted
   fleet; a release artifact's attestation from a self-hosted runner would be
   the machine vouching for itself, an objection that binds at least as hard
   for server binaries as for the `.dmg`. Three consequences, each deliberate:
   the internal copy is deleted (its dependents — `front-door.md`,
   `feature-catalog.md`, `testing.md`, `version-compatibility.md`, and two
   tier_1 pins in `tests/e2e-unified/tests/` — now reference the shipped file
   at `.github/workflows/release.yml`); the
   verification recipe's certificate-identity regex is **anchored**
   (`^https://github\.com/faunasocial/fauna/` — the unanchored form also
   matched sibling repository names, so a reader could not tell which
   repository signed what); and a binaries release is cut by tagging the
   **public** repository — `just release-tag` still mints the internal tag
   that names a release ([`feature-catalog.md`](feature-catalog.md) § Tag gate
   and release table), and the corresponding `v*` tag on the public repository
   is the separate deliberate act the workflow fires on, consistent with "what
   ships is what anyone can build from the published source".

### What a release ships

**`release.yml`'s asset set, every one `cosign`-signed and listed in `SHA256SUMS`:** per Rust target (`x86_64`/`aarch64` × linux/darwin) the server binaries `fauna-nest`, `fauna-push-relay`, `fauna-cors-proxy` and `fauna-front-door`, each as `<package>-<arch>-<os>`; on both linux targets the linux desktop app's install archive `fauna-desktop-<arch>-linux.tar.gz` (package `fauna-linux`: `fauna-desktop`, `fauna-sync-agent`, `install.sh`, the desktop entry, the icon and the three licence files, built by `just linux-archive` and smoke-installed on its runner before upload — [`installers/linux-desktop.md`](installers/linux-desktop.md) § What the release publishes; the `aarch64` leg builds natively on an arm64 runner, since GTK4 and libadwaita do not cross-compile from x64); on both linux targets the terminal app's archive `fauna-tui-<arch>-linux.tar.gz` ([`installers/tui.md`](installers/tui.md) § The ratified channel); and per Windows arch `Fauna-Setup-<arch>.msi` plus `fauna-tui-<arch>-windows.zip`; beside every bare binary its notices file `<asset>.NOTICES.txt`, and once per release `LICENSE-MIT` and `LICENSE-APACHE` ([`shipped-notices.md`](shipped-notices.md) § Per channel). The macOS downloads are `release-macos.yml`'s ([`installers/macos.md`](installers/macos.md) § Build Pipeline). **The released nest is the image's flavor** — built with exactly the features the `Dockerfile`'s native nest build enables (`bluesky`, `nostr`, `activitypub` over the defaults), so a downloaded server and the image are one server. **A named asset the build did not produce fails the job**; nothing is skipped quietly. **The `release` job takes only the published artifacts** — `rust-<target>` and `windows-<arch>`, by name pattern — **and no release job needs more than half the hosted 360-minute ceiling** (since 2026-10-21; the 0.1.5 dry runs measured each Windows arch past 180 minutes and the macOS build at 2 h 47 m as serial chains): each Windows arch builds as parallel jobs — the MSVC FFI library with its C# bindings, the service crates, the terminal binaries, the gnullvm mail bridge — handed on as `part-windows-*` artifacts the `release` job never downloads and assembled into the MSI and the archive by one job, and `release-macos.yml` builds the app and each target's terminal archive in parallel ahead of its `sign` job; the split shape has run, on the 0.1.5 attempt's dry runs and the `v0.1.5` tag run (public runs 39590254379, 39647927336, 39684313825, 39698527925, 39718279069, 39829601949 and 39831948672 for `release.yml`; 39590260585, 39684318552, 39718282197, 39829605864 and 39831947659 for `release-macos.yml`), and each job's timeout is about 1.5× the longest wall clock it measured: per Windows arch the FFI library 37–62 min (95), the service crates 45–76 min (115), the terminal binaries 32–52 min (80), the mail bridge 23–38 min (60) and the assembly 6–10 min (15), so an arch is done about 90 minutes after the `supply-chain` gate; on macOS the app 80–99 min (150) and each terminal archive 34–44 min (65), the two running side by side, so the `sign` job starts about 100 minutes in. No part measures over 120 minutes, and a part that does is split further rather than given a longer limit. Both properties, and that every collected binary is one a workspace package builds, are pinned by the publish tooling's own workflow-shape tests. `fauna-sync` left the set with its daemon on 2026-10-02 ([`apps/sync-agent.md`](apps/sync-agent.md) § Headless deployment). `fauna-router` is not in the set: with its HTTP surface removed it cannot onboard an actor, so it is not a release artifact until a WS-RPC frontend exists ([`nest/worker.md`](nest/worker.md) § `fauna-router`). Proven by the first green dry run (§ *When a release workflow publishes*; public run 39718279069 on the 0.1.5 attempt's sync branch, 2026-10-22, and again by the `v0.1.5` tag run 39829601949): `supply-chain`, all four `build-rust` legs (both darwin targets included), both `build-windows` legs with the x64 install smoke, and `smoke-windows-arm64` were green. The first dispatch of all (run 38008515098, 2026-10-10) had died in the `supply-chain` gate before any build started, because the pinned cargo-vet install's dependency versions would not compile on the tree's nightly toolchain; the install now builds on a pinned stable toolchain, `--locked`.

**Every release build runs the `just` recipe the machines build and test with (ruled 2026-10-21) — `release.yml`, `release-store-windows.yml` and `release-macos.yml` spell no compile of their own.** A recipe is the one place a build's flags live ([`build-system.md`](build-system.md)), and a workflow's second copy drifts from it: the 0.1.5 attempt lost two hosted dry runs of 1–3 hours each to that (the WinUI app published with `dotnet publish` where the recipes use MSBuild; the mail bridge's `fauna-ffi` built without the recipe's `--features labeler`). So a release step calls `just <recipe> <target>`, the recipe takes the parameters a hosted runner needs (a `target` triple, at least) rather than the step copying its body, and the recipe itself sets `CARGO_RESOLVER_FEATURE_UNIFICATION=selected` on every artifact build, so the per-invocation feature guarantee holds wherever it runs. The publish tooling's workflow-shape test refuses a `cargo build|rustc`, `go build`, MSBuild, `dotnet publish` or `xcodebuild` line in a release workflow outside a `just` call, a step that still spells one out being listed there with its reason, and follows each `just` call into the recipes it reaches to check the feature setting.

## Honest residual (the limit of full automation)

Full automation ⇒ some machine (Tier 0) is trusted ⇒ it is the single point of
failure; if compromised it ships. Budget the remainder on: making Tier 0 hard to
take via the dev-fleet vector (separate host/software/creds, no untrusted code,
minimal inbound); detection speed (transparency + monitors + anomaly alerts on
high-risk releases — limits the *duration/stealth* harm of any stolen key or
undetected compromise); and the client blast-radius limits above. The accepted
limit (stealthy in-source dep malware) stands.

Stated once for the release as built today: the three required-reviewer
Environments (`release`, `release-macos`, `promote-nest`) are the only controls
that hold when the push machine is compromised — public `main`'s protection is a
status check such a machine can satisfy, and the public stage signs and moves
`:test` with no human in the loop, so the Test channel accepts what the
push machine publishes while Stable and the signed downloads wait on the
owner's click, and so will the store uploads, whose write credentials rest
only in `release` and `release-macos`
([`installers/store-review.md`](installers/store-review.md) § The store legs;
designed 2026-11-12, not built). The owner's check at that click is expectation (did they ask for
this version's release), the one thing a stolen token cannot fake (owner-ruled
2026-11-06, kept as one-click approvals; the ask's form is
`publish-runbook.md` § The owner's part).

## Implementation status today

**§ Dependency verification → *The re-run grant*, 2026-11-11: BUILT — the ledger tool and the guard's consultation.** The ledger tool implements the five conditions, the six-axis profile comparison, the three never-covered exclusions, the 180-day expiry, retraction and seeding, over an append-only `supply-chain/run-ledger-<machine>.toml` and the local run journal `~/.config/fauna/run-journal` (random instance id on first write); `check` prints one line, `ALLOW` or `REFUSE <reason>`, and `check --log` writes the journal line before it answers `ALLOW`. Held by its unit tests; a hand edit of a ledger is hook-refused. The dependency-step guard consults it before refusing a third-party run named by content — an image by digest, a downloaded program whose hash the same command checks before running it — reading the profile from the argv and failing closed on any error, held by its unit tests. Seeding at approval is BUILT: `approve` and `retract` write every machine's ledger in one call, a round's close seeds each taken need whose resolve step logged a `digest` (profile: the step's `run_profile`, else the narrowest) and lists the rest in its record, and the three tracked ledgers hold the gitleaks entry (no network, user root, `/work/tmp` read-only). Not built: no round resolve logs a `digest` yet (an image need's resolve is the first that will); the entry's mount names Linux's temporary directory on every machine, so on macOS and Windows the scan's tree is not covered until an approval names theirs. The tracked ledgers are dropped from the public tree.

**§ What a release ships → *Every release build runs the `just` recipe*, 2026-10-21:** the recipes are in place — `just nest`, `just servers-release`, `just linux-release` and `just tui-release`, each taking a `target` and setting per-invocation feature resolution itself — and `release-macos.yml` calls `just tui-release` beside the `mac-app`, `mac-dmg-package` and `mac-tui-archive` it already ran. `release.yml`'s `build-rust` now installs uv and the pinned `extractions/setup-just` (decided by round 16) and calls all four recipes per target. **The Windows legs call the recipes too (2026-10-28):** `release.yml`'s four Windows parts run `just windows-ffi release`, `just windows-services-release` (each crate its own invocation), `just tui-release` and `just windows-mail-bridge-build` per target triple, and `build-windows` runs `just windows-app-publish`, the self-contained Publish the Store package's app comes from too; `release-store-windows.yml` runs `just windows-store-package <arch> <flavour> <identity> <publisher>` from the recorded tree, after refusing a recorded commit whose recipes predate the x64 hosted runner — `0.1.5`'s included ([`installers/windows.md`](installers/windows.md) § Store distribution). The Windows recipes take either MSVC triple from either host: `scripts/cargo-win.cmd` sets up the host's tools (rustc's host triple) for the `--target` arch, the bindgen builds for the host, and `{{cargo}}` is that wrapper on windows ([`build-system.md`](build-system.md) § Windows toolchain location); every job calling a recipe installs uv and the pinned `setup-just`. The shape test's list of steps that spell a compile out is empty. On Windows each changed recipe built its artifact for both arches from the arm64 host, `windows-store-package` both `store-no-payments` packages (the unchanged `windows-mail-bridge-build` was not re-run there: the box has no `gnullvm` target); the first hosted runs of a recipe-built leg were `release-store-windows.yml`'s (green on public run 42159950472, 2026-11-06, both arches — `scripts/install-uv.sh` on a Windows runner and `cargo-win.cmd`'s x64-host side included), after `scripts/build-if-stale.py` learned to keep a recipe's bare `bash` off Windows' WSL launcher; `release.yml`'s Windows legs share that path and have not yet run it hosted.

**§ Third-party container images part 4, re-read 2026-10-02:** the mirror's production copies (`:test` at stage, `:<version>` + `:latest` at promote — the 2026-10-13 UAT re-cut as re-ruled 2026-11-12) are the public repository's pipeline's — its stage and promote steps built 2026-10-13 (`scripts/release-nest-image.sh`, every manifest cosign-signed at stage before the stage tag moves), never yet run; the private pipeline's promote-side mirror copy is cut with the promote job, and the private pipeline stages the mirrors on `:sha-<sha>` + `:dev` only.

**§ Third-party GitHub Actions, internal tree (ruled 2026-10-14):** the shipped tree is pinned and gated strictly; the internal tree's 70 external `uses:` sites across nine workflows are all SHA-pinned with a trailer since bump round 9 (2026-10-14), and `test_every_internal_workflow_action_is_pinned_by_commit_sha` holds them strictly (SHA and trailer), with `test_no_workflow_hides_under_the_yaml_extension` refusing a workflow either tree's `*.yml` walkers would miss. The internal `curl … | sh` uv installs are gone: every uv install in both trees runs the pinned, digest-verified `scripts/install-uv.sh`, gated strictly with no baseline.

**§ Third-party GitHub Actions, registry tool installs in `run:` steps (re-read 2026-10-14; pinned 2026-10-15):** the `curl … | sh` gate cannot see an unversioned registry install, so the workflow-shape gate refuses an unversioned `cargo install` / `dotnet tool install` in both trees beside the pipe-to-shell arm, which also refuses `curl … | python` and PowerShell `iwr … | iex`. Every site is pinned to an exact version, decided in the owner's bump round 10: `release.yml`'s `dotnet tool install --global wix --version 6.0.2` in `build-windows` (the tool that builds the MSI the `release` job `cosign`-signs, matching its three extensions), `cargo-vet@0.10.2` in `release.yml`'s gate job and the internal `supply-chain.yml`, `wasm-pack@0.15.0` in both `ci.yml`s and `deploy-webapp.yml`, `cargo-audit@0.22.2` and `cargo-deny@0.20.2` in `supply-chain.yml` — each the version the step resolved before the pin. **Locked (landed 2026-10-18):** a sibling arm refuses every `cargo install` in either tree that lacks `--locked` (or `--frozen`), with no baseline, because an exact version pins the crate but not the graph under it: an unlocked install resolves that graph afresh from the index, so a yank anywhere below it reds the step — the public `web` job failed exactly so on 2026-10-16 (`wasm-pack@0.15.0` → `binary-install` → every `zip ^2.1.3` yanked), in an install step the public-CI replay skips by name. The gate's named baseline is empty: a new entry may only stand on a queued bump need, and reds once that need leaves the queue with the site unpinned. **Exactness and reach (landed 2026-10-15):** the arm reads a version as exact only when it is a bare `X.Y.Z` (an optional pre-release or build suffix), so a requirement (`--version ~0.10`, `>=0`) or a floating NuGet version (`6.*`, `[6,)`) reds, and it reads a multi-crate `cargo install` line package by package. It also covers PyPI and Go installs in both trees: `uv tool install`, `uv pip install`, `pip install` (any `pip3.N` / `pip3.Nt` and `python3.N -m pip` too) and `go install` pass only when every requirement (each `--with` / `-w` value, and every `-e` / `--editable` / `--with-editable` value that is not a local path) is `name==X.Y.Z`, the install reads a requirements file (`-r file`, `-rfile`, `--with-requirements`) under `--require-hashes`, or the Go module is `@vX.Y.Z`; a local path (`pip install .`, `uv pip install -e .`, `go install ./…`) builds our own tree and is not a registry install. **The sibling installers (landed 2026-10-16)** follow the same rules, strictly: `uv pip sync` passes only under `--require-hashes`; `go run` takes the `go install` rule on its first argument (a `.go` file or local path is our own tree); `cargo binstall` / `cargo-binstall` take the cargo rule; `uvx`, `uv tool run`, `uv run --with` and `pipx install|run` take the PyPI rule (`uvx` and `uv tool run` also accept `name@X.Y.Z`; the arguments after the tool's name are the tool's own); `npm i|install -g` and `npx` need `name@X.Y.Z` (every `npx -p` / `--package` value too); `gem install` needs `-v X.Y.Z` or `name:X.Y.Z`; `dnx` and `dotnet tool exec` take the dotnet rule. A lockfile install (`npm ci`, a bare `npm install`, a bare `deno install`, `dotnet tool restore`) stays outside the arm. **Structural reach and the remaining families (landed 2026-10-16):** every arm anchors a command after a quote or a backtick as well as a separator (`sh -c "npx x"`, `` echo `uvx x` ``), and reads past global options between a tool and its subcommand (`pip -q install`, `uv --quiet tool install`, `uv --directory d run`, `cargo -q install`, `npm -g install`, `npm --prefix p install -g`; a `-g` written there counts). The PyPI rule reads uv's plural `--requirements` as a requirements file (hashes required), a clustered short option ending in `r` (`-qrfile`, `-qr file`) as `-r`, `--with-executables-from` values as requirements, and `--group` on an install as an unlocked resolve (red; `uv run --group` reads the lockfile and stays outside). Further arms, strict with an empty baseline: `deno install [-g|--global] <spec>` (Deno 2 adds a non-global spec like `deno add`) and `deno run`, `deno compile`, `deno x` and `deno cache` of an `npm:` / `jsr:` specifier need `@X.Y.Z` (`deno cache <http(s) URL>` passes only when the URL carries `@X.Y.Z`, and reds otherwise), and `deno run|compile|x <http(s) URL>` is red like `uv run <URL>` (a bare non-global `deno install`, `deno install --entrypoint|-e <local file>` and a local script stay outside); `npm exec` / `npm x`, `pnpm dlx`, `yarn dlx` and `bunx` / `bun x` take the `npx` rule; npm's install aliases (`in`, `inst`, `instal`, `isntall`, `add`, …), `pnpm add -g`, `yarn global add` and `bun add -g` take the `npm -g` rule; `pipx inject <venv> <pkg>` and `pipx runpip <venv> install <pkg>` take the PyPI rule; `uv tool upgrade` is red (it resolves the newest version; a pin is a reinstall with `==`); `uv run <URL>` is red (a remote script run unpinned). No live site in either tree uses any of them. **Waiting on the round:** PyPI sites are still unversioned and stand in the gate's named baseline on queued needs (`tool:pypi-tier4-deploy-e2e-deps`, `tool:pypi-ci-pytest-tool`, and `tool:pypi-ci-uv-run-with-pytest` for the four `uv run --with pytest` test steps the `uv run --with` arm found, one in the shipped `ci.yml` and three in the internal) — the internal `tier4-deploy-e2e.yml`'s `uv pip install` of twelve packages on the persistent self-hosted runner that also builds the private nest image, and the shipped `ci.yml`'s `uv tool install … pytest` on a hosted test job; the owner's round decides the pins, and the baseline entries go when the pins land. **Fail closed, generic globals, upgrades, adds, declared limits (landed 2026-10-16):** the arm joins a PowerShell backtick and a cmd `^` continuation as it does a `\`, and an install or run verb whose package list parses empty is red unless it is a named lockfile form (a bare non-global `npm|pnpm|yarn|bun install`, a bare `deno install`, `dotnet tool restore`, `uv pip sync` or a `-r` file, each only under `--require-hashes`, `cargo install --path`). Between a tool and its verb it skips any option with one optional non-dash value, not a closed list (`pip --timeout 60 install x`, `npm --otp 1 i -g x`, `cargo -Z x install y`). The upgrade verbs take the `uv tool upgrade` rule (`pipx upgrade|upgrade-all|reinstall|reinstall-all`, `npm update|up -g`, `gem update`: red). A non-global add of a named package takes its family's exact-version rule (`npm install x@X.Y.Z`, `pnpm|yarn|bun add`, `deno add npm:x@X.Y.Z`, `uv add x==X.Y.Z`, `cargo add x@X.Y.Z`, `dotnet add package X --version X.Y.Z`, `go get x@vX.Y.Z`, `wix extension add <id>/X.Y.Z` — WiX fetches each extension from NuGet and takes the newest without `/X.Y.Z`, a floating `6.*` reds, and `wix extension list` stays silent); the bare forms stay outside. **Declared limits:** a textual arm reads neither a family no live site uses (`brew`, `choco`, `winget`, `scoop`, `conda`/`mamba`, `corepack`, `volta`, `pip download|wheel`, `pip-sync` — a family gets an arm only when a live site uses it) nor indirection (a variable naming the tool, an interpreter spawning it, a `just` recipe a `run:` step calls). Inside the families it does read, it leaves silent the self-updaters (`uv self update`, `deno upgrade`), the global upgrades of pnpm, bun, yarn and pipx (`pnpm|bun update -g`, `yarn global upgrade`, `pipx upgrade-shared`), and the non-global lockfile moves (`go get -u [./...]`, the same class as the silent non-global `npm update`). It also leaves `apt-get install` outside (thirteen live sites in both trees): those are distribution packages from the runner image's signed repositories, the OS channel that keeps receiving security updates, not a language-registry tree; and `rustup target add`, which follows the toolchain `rust-toolchain.toml` pins. **Setup-action toolchains (widened 2026-10-16):** the version input of `denoland/setup-deno` (`deno-version`), `actions/setup-go` (`go-version`), `extractions/setup-just` (`just-version`) and `dtolnay/rust-toolchain` (`toolchain`; the `stable` branch ref it is pinned at does not count) must be an exact `X.Y.Z`, and an ABSENT input reds like a loose one, because the action then installs the newest release on every run (a `*-version-file` input on setup-deno or setup-go reads a tracked file and stays outside). `actions-rust-lang/setup-rust-toolchain` reads `rust-toolchain.toml` and `actions/setup-dotnet` is exact today, so neither is in the table. The thirty-four live floats — nine loose (`v2.x`, `1.26`) and the absent inputs of setup-just (twenty sites, fifteen shipped and five internal, `release-macos.yml`'s `sign` job among them) and of `dtolnay/rust-toolchain` (five internal sites) — stand in a named baseline on the queued needs `toolchain:deno-setup-version`, `toolchain:go-setup-version`, `toolchain:just-setup-version` and `toolchain:rust-stable-setup-version`, which the owner's round decides. **Other tool-installing actions, and the match (landed 2026-10-16):** `sigstore/cosign-installer` stays outside the table although five sites (shipped `release.yml`; internal `build-nest-image.yml`, `restage-nest.yml`) set no `cosign-release` input, because the action's own documentation says the cosign it installs is fixed per installer release and "only changes when cosign-installer is upgraded" — the SHA-pinned action pins the version, and the pin moves in a bump round like any action pin. `docker/setup-buildx-action` stays outside because it sets no Buildx version and uses the runner image's own, while the BuildKit image it starts is pinned by digest in the workflow. The table matches an action's owner/repo case-insensitively, as GitHub resolves it (`Extractions/Setup-Just@<sha>` reds like `extractions/setup-just`). The `run:` arms read a tool word in any case and with a Windows `.exe`, `.cmd`, `.ps1` or `.bat` suffix (`WIX extension add X`, `wix.exe extension add X`, `cargo.exe install foo`, `NPX foo` and `pip.exe install foo` red like their lower-case bare spellings), because PowerShell on the `windows-latest` `build-windows` job, which builds the `cosign`-signed MSI, runs every one of them; one normaliser lower-cases and unsuffixes the tool word before any arm matches, and subcommands, options and version values keep their case. A tool word wrapped in one matching pair of quotes (`"cargo" install foo`, `'npx' foo`, `& "wix.exe" extension add X`) is unquoted by the same normaliser and reds like the bare spelling, because sh removes the quotes and PowerShell's call operator runs a command named by a quoted string. A path-qualified tool (`C:\tools\cargo.exe`, `./npx`) stays outside every arm anchored at a command position; the `cargo install`, `dotnet tool install`, PyPI (`python -m pip`, `pip`, `uv pip install`, `uv tool install`) and `go install` patterns anchor on the word itself, so they red a path-qualified bare spelling (`./cargo install foo`, `./pip install foo`, `C:\x\dotnet tool install -g foo`, `./go install x.com/y@latest`), which fails closed.

**Most of the Tier-0 / signing target state is still unimplemented; dependency verification, the supply-chain gates and the macOS `.dmg` pipeline are built (the bullets above and the dated Updates in § Dependency verification).** The list below was first verified 2026-06-28 and is amended in place since: a bullet's own date governs, and its counts are a snapshot — `dep-inventory` and `cargo vet --locked` give the live ones (re-verify before acting, design doc § 2):

- **A store upload is built from a recorded public commit — RULED 2026-10-07, first applied by the Play upload (§ Release signing → *A store upload is built from a recorded public commit*).** The Play candidate is built from the public repository's first commit and recorded in [`installers/android.md`](installers/android.md) § Implementation status today when uploaded; iOS and Windows have no upload yet ([`installers/ios.md`](installers/ios.md), [`installers/windows.md`](installers/windows.md) § Implementation status (Store channel)). The listing-flip rule of the same date is applied by each store's first invited release; no entry has flipped. The 2026-10-14 move of the Windows Store build to a public-repository workflow is written (`release-store-windows.yml`, with its shape tests and the packer's `--grade`) and its first form — the steps spelled out, the `store-safe` flavour — ran green on the 0.1.5 attempt's sync branch (public run 39718284824, 2026-10-22: both packages graded in the job, `FaunaSocial.FaunaSocial` / `CN=E8868D60-…` / `0.1.5.0` at each arch; [`installers/windows.md`](installers/windows.md) § Implementation status (Store channel)); the form that calls `just windows-store-package` with a `flavour` input ran green on the 0.1.6 attempt's draft sync branch (public run 42159950472, 2026-11-06: both `store-no-payments` packages graded in the job, `0.1.6.0` at each arch; the same page), so the Windows VM's public clone builds only a version the workflow refuses; the 0.1.3 packages were built on that clone.
- **The official-apps list — BUILT 2026-09-24 (§ Release signing → *The official-apps list*).** `installer/official-apps.json` (24 entries over eight sections since 2026-10-08, when the macOS update-channel key and update-feed address left with the update framework), the site page (rendered from it until 2026-10-24; since then the short `/apps` page whose releases link it fills, `/official-apps` redirecting there), the `official-apps-check` gate on both merge scripts with its own test suite (`official-apps-test`, red-verified in both drift directions), the install guide's check, the takedown runbook and the IP doc's pointer all landed together. **9 of the 24 entries are `pending`**, each with its reason; what flips them is other tracks' work, not this list's (the release repository, the Sigstore identity and the Linux-app and terminal-app downloads went `live` in public-texts round 7, 2026-10-25, in force from the first pre-release — `v0.1.5`, 2026-10-22 — and pinned to `release.yml` in the gate since 2026-10-24; the macOS download's build attestation went `live` in the same round, 2026-11-12, in force from `v0.1.6`, the first release carrying the macOS download, and pinned to `release-macos.yml`): the apksigner read of an internal-testing install (the app-signing certificate, which is in use from the first invited install) and the first public Play release (the listing, which flips only when its address resolves for anyone), the first Store submission (the reserved listing address), the front door going live (the hosted web origin), the gate's pin for the nest image's signature (the image signing itself is built: the public stage signs `:test` and `:<version>` keyless, `:dev` stays unsigned — [`image-pipeline.md`](image-pipeline.md) § Image tags & channels; the entry's sentence says so since public-texts round 7, 2026-10-26). The page is in the site build (added 2026-09-24) and served at `fauna.social/official-apps` since the site's 2026-09-26 deploy ([`product-version.md`](product-version.md) § Bumping records the live site's last deploy; until the front door's cutover the apex serves from Azure Static Web Apps — [`front-door.md`](front-door.md), its status section; status amended 2026-10-19).
- **Web-app verifiability — RATIFIED 2026-09-24; the mechanism BUILT 2026-09-27; the served tree REPRODUCIBLE across checkouts since 2026-10-06 (§ Release signing → *Web-app verifiability*).** Built: the SPA keys its identity on the commit (`apps/fauna-web/build-id.js`), in the nest image too (its `web-builder` stage turns `FAUNA_BUILD_COMMIT` into `VITE_GIT_SHA`); every wasm build trims its checkout, `CARGO_HOME`, target and sysroot roots with cargo's `trim-paths = "all"` (the justfile's `wasm_trim`, the image's `rust-wasm` stage; the hand-written remap export it replaced 2026-10-29), proven across checkouts on one chunk; `scripts/web-asset-manifest.py` writes and checks `asset-manifest.json`, `just web-manifest` builds the tree with it, `just web-verify <manifest>` rebuilds from a clean clone and compares, and the front door's deploy draft builds with `just web-manifest`. **(a)** RETIRED 2026-10-06 — the core chunk `fauna_wasm_bg.wasm` reproduces: its nondeterminism was `mail-parser`'s one procedural-macro dependency `hashify` 0.2.7, and bump round 1's `hashify` 0.2.9 + `mail-parser` 0.11.9 fixed it (`scripts/crate-determinism-probe.sh mail-parser` exits 0 in every view; a `web-verify` round trip finds all nine wasm chunks byte-identical — piece 1's resolution). **(a′)** RETIRED 2026-10-06 — the SPA's hashed names no longer follow the checkout's directory order: the Deno build sandbox preloads a sorted `readdir` (piece 1), proven by two differently-ordered clones building byte-identical trees, and `just web-manifest` refuses git-ignored `static/` files `just wasm` does not produce and always rebuilds the SPA; a `just web-manifest` in a long-lived dev checkout then `just web-verify` from a clean clone answered `MATCH — 177 files` the same day. Open: **(b)** the image leg is HALF proven — the Dockerfile's `web-tree` stage is exactly the tree the final stage serves from `/usr/share/fauna-web/`, and the dispatch-only `web-tree-reproducibility.yml` builds it twice on the self-hosted CI runner for one ref (the second with the `rust-wasm` and `web-builder` layers uncached), compares and pushes nothing: its first run (2026-10-06, the probe's own commit) answered `MATCH — 165 files`, so the image reproduces ITSELF. It does NOT yet reproduce across environments: `just web-verify` on Linux against that run's manifest (a cold clean-clone build of the same commit) answered `MISMATCH — 35`: every `_bg.wasm` chunk changed while every wasm-bindgen `.js` matched (so the exported surface agrees and the bytes underneath do not), the share chunk's hashed name and `share-viewer.html` followed it, and the image shipped none of the 20 `.d.ts` files `just wasm` copies into `static/`. Two causes are found. **The wasm32 C compiler is part of every chunk:** the chunks' one C dependency (`zstd-sys`; the 2026-10-06 reading `ring`, `secp256k1-sys` came from a `cargo tree` without the build's `selected` feature resolution — piece 1's ruling) is compiled by `clang`, and each chunk's `producers` section records which one — `Ubuntu clang 21.1.8 (6ubuntu1)` on Linux (`scripts/wasm-sections.py` prints it), while the image's `rust-base` stage installs bookworm's `clang` package (`Debian clang version 14.0.6`). **Measured 2026-10-06 (the probe run on the commit that added the fingerprint, against a `just wasm` of the same commit on Linux):** the image already ran the same `wasm-pack` 0.15.0 as Linux (pinned to it in bump round 2 the same day), so that suspect is cleared; seven of the ten chunks differ ONLY in the `producers` section that names the C compiler (code and data byte-identical), and the other three (`fauna_wasm`, `media`, `share`) differ in their code section too — clang 14 and clang 21 compile the C differently. So cross-environment reproducibility needs ONE pinned wasm32 C compiler for every builder, the verifier's included — RULED 2026-10-07 (piece 1's *The wasm32 C compiler* paragraph): one checksum-pinned upstream LLVM release, selected by both builders through `CC_wasm32_unknown_unknown`/`AR_wasm32_unknown_unknown`, an unpinned compiler refused, `producers` kept; the toolchain need is queued for the owner's round (`supply-chain/bump-queue.toml`, `toolchain:llvm`). **BUILT AND ACTIVE (2026-10-18):** the pin file landed in bump round 5 (2026-10-08: LLVM 23.1.2, `supply-chain/wasm32-cc.toml`), and its `clang --version` line was recorded from the first install on the primary dev VM (2026-10-18) in the one commit that activates it, together with the justfile's `CC_`/`AR_wasm32_unknown_unknown` exports and the image's compiler stage — two checksum-pinned `ADD`s of the pinned tarballs (bump round 10 item E, landed under round 15). **On the build platform since 2026-10-19:** `rust-wasm` is `FROM rust-base-build`, rust-base's own pinned image on `$BUILDPLATFORM` (owner-ruled 2026-10-19: a second FROM of the same pinned digest is no dependency add, so no round; bump need 24 stays queued for the next round to close as not a bump — the queue has no withdrawal verb), the compiler is selected by `${BUILDARCH}` and the stage's target mount is `rust-target-wasm-${BUILDARCH}` with `sharing=locked`; the parity gate refuses the image-platform shape, a `--platform` flag on the stage reference and a rust-base-build of another image than rust-base. Until then the stage ran at the image's platform, so the arm64 runner building amd64 ran the whole wasm compile under Rosetta, where rustc crashed in a loop and filled the runner's disk (2026-10-19). Active since: `scripts/wasm32-cc.py` (the fixed root `~/.local/share/fauna/wasm32-cc`; `just wasm32-cc-install-steps` prints the checksum-verified install), the refusal every wasm32 build recipe runs first, `web-asset-manifest.py`'s refusal of a `wasm32-cc` other than the pin, and the parity gate's pin check on the image's compiler stages; the manifest records the compiler as `wasm32-cc` — for a tree the image's Dockerfile built, the compiler that built it: the build exports the rust-wasm stage's `clang --version` beside the tree (the `web-export` stage) and the workflow passes it with `--wasm32-cc-version-file`, because the workflow host holds no pinned clang (the 2026-11-06 private image dry run refused on a host probe that found none). **MEASURED 2026-11-01 — the compiled tree MATCHES across environments:** the image's `web-tree` stage, built on Linux's docker at one commit (its manifest's `wasm32-cc` the pin's line), against a clean-clone `just web-verify` on the Linux host: every one of the 197 files both trees share, every wasm chunk among them, is byte-identical, so no `producers` section can differ. The 20 differences reported were all extras in the image tree, git-ignored test chunks (`*_panic_witness*`, `fauna_wasm_onnx*`) that the long-lived checkout's `apps/fauna-web/static/` leaked in through the docker build context. A fresh-checkout runner has none of those files, and `.dockerignore` now keeps `apps/fauna-web/static/fauna_wasm*` out of the build context (the image takes every produced chunk from its `rust-wasm` stage), so a local `web-tree` build from that long-lived checkout verifies `MATCH — 191 files`; the local build passes `--build-arg FAUNA_BUILD_COMMIT=<sha>`, without which the build id is a timestamp and the tree cannot match. The measurement ran locally, not on the self-hosted CI runner: an image built only for a test is built locally. The probe prints the image's wasm toolchain and fingerprints every chunk's sections (`scripts/wasm-sections.py`); the image still reproduces itself (`MATCH — 185 files`). **The `.d.ts` shape is settled:** the image copies all four files wasm-pack emits per chunk, as `just wasm` does (a merge gate pins the set); **(c)** the log entry waits on the log itself; the origin is not live (front-door.md § Implementation status today). All of them are captured.
- **The plugin catalog's images (§ Third-party container images, widened 2026-09-05): no catalog exists yet** — the first entry lands with `third-party.md`'s catalog + supervisor slice and joins the vetted table then.
- **Third-party container images — PINNED + GATED 2026-08-27 (§ Third-party container images).** *Read as of 2026-11-02:* the nest bundles' `docker.sock` holder is no longer Watchtower — Fauna's own updater replaced it in every nest bundle (design: `nest/update-channel.md`), so the bundles pull `clamav/clamav` and `rspamd/rspamd` by digest beside `ghcr.io/faunasocial/nest`, and `nickfedor/watchtower` stays only in the fauna.social site bundle; the dated narrative below describes 2026-08-27 to 2026-08-29. All three refs the bundles pull (`clamav/clamav:latest-debian`, `rspamd/rspamd:latest`, `nickfedor/watchtower:latest`) are digest-pinned in every shipping copy and recorded in the installer self-test's vetted table with publisher class, architectures, attestation presence and vet date; the widened gate is green. **Part 4 is half-built as of 2026-08-29: the PRODUCER side ships, the CONSUMER side does not.** The release pipeline now mirrors every vetted digest into Fauna's namespace — `build-nest-image.yml`'s stage step copies each to `ghcr.io/faunasocial/<name>:sha-<sha>` + `:dev`, and — until the private promote's 2026-10-02 retirement — its promote job (and `promote-nest.yml`) moved the same manifests to `:latest` + `:<version>` on the same green verify; the production copies are the public pipeline's now (part 4, the re-read), both legs driven off the vetted table itself — the installer self-test prints the mirror worklist and a single mirror script consumes it, so no second list of images can exist. The argv that script builds, the digest-pinned stage source, and the skip-a-pre-mirror-sha rollback path are covered by tests in the installer self-test, red-verified against all three defect shapes. **Since the same day the mirrored manifests are also BOOT-GATED before promote**: the pipeline's *verify* job starts the bundle's scanner services from those manifests and speaks the mail bridge's own clamd/rspamd wire to them, red-verified against an unbootable manifest, a scanner that runs without serving, and a bundle carrying no scanners at all (mechanism owned by [`image-pipeline.md`](image-pipeline.md) § Image tags & channels). Until then nothing anywhere in the pipeline had ever started a sidecar, so a mirrored manifest missing the runner's architecture, or a scanner that boots without serving, would have been promoted to `:latest` unobserved. **The bundles still name the third-party refs**, so nothing a box pulls has changed yet: the flip is gated on one approved `build-nest-image.yml` dispatch actually publishing the mirror tags, because a bundle pointing at `ghcr.io/faunasocial/clamav` before that image exists is a dead fresh install. **The Dockerfile base-image pins and the currency leg's digest-drift check both landed 2026-08-29:** the Dockerfile's four `FROM` images (`rust:bookworm`, `golang:X.Y.Z-bookworm`, `denoland/deno:latest`, `debian:bookworm-slim`) are digest-pinned and recorded in the same vetted table with `mirror=None` (a build input the pipeline consumes on the runner, never ships a reference to), gated by the same widened installer self-test, now also path-scoped to the Dockerfile itself; and the installer self-test's new currency-check mode (wired into `supply-chain.yml`'s new `image-currency` job, scheduled cron + dispatch — daily since 2026-10-04 — self-hosted runner) resolves every vetted ref's live index digest and prints a `::warning::` annotation on drift — always green by design, since currency stays reviewed monthly, never auto-bumped.

- **The known-vulnerability checks' status — moved 2026-10-18 → [`dependency-advisories.md`](dependency-advisories.md) § Implementation status today**, with the sections they report on: the hosting service's dependency alerts, the locked npm closure, the daily advisory gate, Go modules at module level, the Cargo advisories only the hosting service saw, Swift packages, the cargo-audit exception file, the yanked-crate exceptions, and the release attempt's advisory reading.
- **Minimum release age — 7 days ADOPTED and BUILT for Cargo and for Deno 2026-10-03; the security-fix bypass and the committed-constant form RATIFIED 2026-10-04; Go not covered (§ Dependency verification → *Minimum release age for new dependency versions*).** The value is committed in `.cargo/config.toml` and held by `test_cargo_min_publish_age_committed.py` (red-verified against a changed age, a removed value, a removed gate and a committed override). The owner ratified the bypass rule on 2026-10-04. The owner ratified the committed-constant form the same day, with the security-fix bypass as its one exception. The `[unstable]` gate line was re-verified at the pin bump to `nightly-2026-10-20` (Cargo 1.101) on 2026-10-27 and DROPPED: the stable key is honoured without it and the line only drew an `unused config key` warning; the test now holds its absence (red-verified against a config carrying the line again). The Deno value is the `minimumDependencyAge` key of both tracked `deno.json` files, held by the same test (red-verified against the key's absence); open there: the workflows' Deno is not yet confirmed to know the key, and one that does not ignores it silently (Windows and macOS build no web, so resolve nothing). No recipe wraps the bypass yet — it is a hand-run invocation under the four conditions, and for Deno a hand edit of one lock entry (the Deno form, first used 2026-10-05).

- **Untrusted-source read dependency review sandbox — SET UP and containment-verified 2026-10-02; the
  FIRST FULL REVIEW COMPLETED 2026-10-04 (kache 0.28.1; § Reviewing untrusted source
  without being subverted).** The dedicated no-organization account, its collaborator
  grant on the sandbox, the App on the sandbox's owning account (sandbox only), the
  `None`-network environment, Actions disabled and a zero-webhook baseline are all in
  place, and the black-box containment check passed: registry, raw-content and
  cloud-credential endpoints refused by the proxy, the project's private and public
  repositories unreachable by git and by API, the sandbox reachable, credential
  variables holding the proxy placeholder; webhooks were 0 and Actions off at every
  audit of the run. The first reviewer sessions (kache 0.16.0, 2026-10-02) exposed that
  read depth was self-reported — a depth-B review of a 129k-line crate returned in about
  five minutes — and the depth check of § *Verdict integrity* was built 2026-10-03 in
  response. **kache 0.28.1, eight crates, three rounds (2026-10-03/04):** round 1 was
  three same-publisher crates short (the review-set rule of the section's *What the
  dependency review sandbox reviews* bullet); in round 2 every reviewer refuted `kache` over configuration
  gaps (the bar of the same bullet); in round 3, the bar stated, Sonnet and Fable
  certified `kache` with all 657 sites quoted and Opus kept one blocking finding — the
  aggregate is REJECT 2/3 and the owner accepted the tool. The seven other crates are
  CERTIFY 3/3 with every site quoted — the review ledger's first entries; `kache` itself
  is not on the ledger, so its next version is a full review again unless the quorum
  certifies it — 1.2.2 excepted by the owner (a dev-machine tool: a mechanical
  pre-scan, the dependency review sandbox ruling only what it trips; [`build-compile-cache-windows.md`](build-compile-cache-windows.md)
  § Implementation status today). **Clearing a RED has cleared real findings:** both `kache` REDs
  (`injection`, `src/cli.rs:7833`, `src/scheduler.rs:991`) were ruled false-positive
  with matching whole-line quotes by every reviewer in every round; the wasmtime REDs
  above are still RED. **Delta review** is BUILT and now has seven recorded bases to
  rest on; no real delta has run — the next kache version is the first. The delta ruling is ratified by the owner and its
  monthly re-base rule is enforced by the aggregator. Evidence. **One prompt per model per dependency review sandbox run, every
  ecosystem and mode — BUILT 2026-10-05:** one builder invocation renders one prompt per
  model over every item a run holds (Rust and npm reviews, full or delta, and RED rulings),
  the aggregator certifies an npm review into the review ledger (no `cargo vet` certify),
  and the npm review half has no real run yet. Build containment (the ECS isolated-build
  dependency review sandbox) is a separate, still-open item.

- **The wasmtime tree (landed 2026-10-02) — REVIEWED 2026-10-04 to the owner's scope; both pre-scan REDs cleared ([`dependency-verification-log.md`](dependency-verification-log.md), the 2026-10-02 and 2026-10-04 evening entries).** Of the 46 introduced crates, the twelve Fauna itself vouched for (the eleven former exemptions and the two RED crates) went through the dependency review sandbox: eleven Fauna `safe-to-deploy` audits with their exemptions removed, both REDs cleared, `wasmtime-internal-cranelift` cleared by ruling alone; the 33 other Bytecode Alliance crates rest, by owner ruling, on the import's trusted-publishing wildcard audits plus the 7-day minimum release age, with no Fauna review. Both clearances are in the pre-scan ledger, whose baseline since 2026-10-05 holds any RED until it is ruled (§ Reviewing untrusted source → *The pre-scan ledger*); the previous-push baseline that forgot the 2026-10-02 landing's REDs after one run is retired. Publisher trust is ruled (no `[[trusted]]` entries; the *Publisher trust* bullet).

- **Dependency verification is hollow, and the gate had drifted RED (repaired
  2026-06-28).** `cargo vet` rested on **770 exemptions** with **22 Fauna audits**
  as of 2026-07-07 (887 exemptions on 2026-10-22; the live count is `dep-inventory`'s) (`supply-chain/{config,audits}.toml`; the first landed
  2026-06-28 — the `async-trait`/`futures-macro` pilot; Batch 1a followed). Before the repair, `cargo vet --locked`
  was **failing**: (a) **165 deps** were unvetted-and-unexempted (`Cargo.lock`
  outgrew the `[exemptions]` snapshot as the fleet added/bumped deps without running
  vet); (b) a stale `[policy.fauna-bridge-smtp]` referenced an excised crate; (c) the
  vendored `ksni` fork (`libs/ksni`, path dep, version-collides with crates.io 0.2.2)
  lacked an `audit-as-crates-io = false` policy. All three are fixed; green restored
  by refreshing imports + `cargo vet regenerate exemptions` (now `just
  vet-regen-exemptions`). The gate (a **hard** `cargo vet --locked` job) runs on
  `pull_request` (skipped by the merge gate's ff-push), daily (weekly until 2026-10-04), on `main`-push
  touching dep files (the merge-path trigger, S5a), and in `release.yml`.
  **`--locked` is now enforced in every shipped build (S6, DONE 2026-07-05):** the nest-image `Dockerfile`'s
  native cargo builds + wasm-pack builds, `release.yml`'s root-workspace
  builds, and the app justfile FFI recipes (android/apple/windows/linux/
  mail-bridge) all pass `--locked`. **⚠ Follow-up (2026-07-07):
  the deferred `build-nest-image.yml` validation
  finally ran and FAILED** — a change added `--locked` to the nest Dockerfile
  but was only "locally verified against the in-sync root `Cargo.lock`" (the FULL
  workspace), never in the Dockerfile's own context, which STRIPS the
  apps/services/tools workspace members (their source is `.dockerignore`d). That
  strip is fundamentally incompatible with `--locked`: pruning app-only crates
  collapses cross-boundary duplicate versions (quick-xml / textwrap /
  unicode-width, pulled at different versions by kept runtime crates via c2pa/clap3
  vs stripped apps via clap2/ksni) to a single unqualified ref in a *kept*
  package's lock entry, so the committed full-workspace lock is not canonical for
  the stripped subset → `cargo build --locked` fails "cannot update the lock file".
  **Fix (same change): keep `--locked` (policy preserved) and stop stripping —
  the Dockerfile now COPYs the member trees (un-ignored in `.dockerignore`) so
  cargo resolves the full workspace; the members are build-graph leaves, resolved
  but never compiled, and never reach the runtime image.** Real-build GREEN
  CONFIRMED: `build-nest-image.yml` run 28851510054 succeeded
  2026-07-07 (34m, all steps incl. amd64 smoke-test + multi-arch manifest push),
  cutting a fresh `:latest` — so `--locked` in the shipped nest image is now
  validated by a real production build, not just locally. The app justfile FFI
  recipes + `release.yml` were unaffected (no member strip). The
  injection-resistant **mechanical pre-scan gate landed 2026-06-30 (S5b); like the rest of this
  workflow it went from CODE ONLY to actually executing once the 2026-07-17 self-hosted-runner
  repair landed (see the ⚠ block at the top of this section) — stale text corrected 2026-08-21:
  re-verified live via `gh run view` on several recent `main`-push runs, `dep-prescan` and
  `cargo-deny` both pass green consistently** (the workflow's overall `failure` conclusion on
  most of those runs is `cargo-audit`, which is designed to stay red while any accepted-but-
  unfixed vulnerability sits in the dispositioned set — not this gate's doing; `cargo-vet` drifted
  red too between 2026-09-02 and 2026-09-10, see [`dependency-verification-log.md`](dependency-verification-log.md) → Update (2026-09-10)
  above for the fix):
  a `dep-prescan` job
  (Trojan-Source/injection/build-script-network scan of every registry crate the committed
  pre-scan ledger has not seen — of the crates a push introduced until 2026-10-05 —
  fail-closed while any RED in the lock lacks a disposition, daily as well as on the
  dep-path triggers, + an advisory `::warning::` for any new crate lacking a Fauna audit;
  § Reviewing untrusted source → *The pre-scan ledger*) and a **`cargo-deny`** source/ban/license job (`deny.toml`:
  crates.io-only sources, permissive-license allowlist, multiple-versions=warn), both on
  the dep-path triggers as post-push DETECTION (not merge-time blockers); a `dep-tools-checks`
  job in `ci.yml` was meant to guard the gate's own tooling but `ci.yml` is still
  `workflow_dispatch:`-only, so it guards nothing on any automatic path. ⚠ The **boolean** `cargo vet --locked` gate
  still **drifts red whenever a dep is added/bumped without re-running vet** (the fleet does
  this) — `just vet-regen-exemptions` is the manual re-green, and `just
  dep-prescan-ledger-update` the pre-scan ledger's (the session landing a dependency runs
  both); the ledger grandfathers nothing — a RED stays RED until the dependency review sandbox rules it, or
  until the one tool-proven carry-over of an earlier version's clearing to the identical
  injection-class line applies (built 2026-11-11; § Reviewing untrusted source → *The
  pre-scan ledger*).
  (1142 locked packages, 1042 third-party as of 2026-07-07; 1410 and 1239 on 2026-10-22 — `dep-inventory` is the inventory.)
- **Control (c) — the re-vendor drift check — is BUILT and green (2026-07-16).**
  A dedicated dev-fleet drift checker + `supply-chain/vendored-forks/manifest.json` +
  `dep-vendor-drift`, gated by the `vendored-forks` job in `supply-chain.yml` and
  self-tested by its own test suite (13 tests) in `ci.yml`'s
  `dep-tools-checks`. It covers every live fork against its committed pristine
  `.crate` — `libs/ksni` @ ksni 0.2.2 (9 of 24 byte-identical; 15 pinned, plus 2 added files — `PATCH.md` and, since 2026-10-05, the committed code-generator output).
  Authoring it corrected a premise worth keeping: the divergence is **not** fully
  self-labelled — ksni has no markers at all
  — so the check pins bytes rather than trusting labels (§ *Vendored forks*).
- **The CI blind spot is CLOSED for declared forks (2026-07-16).** The same
  `vendored-forks` job now runs `check_declarations`: `[patch.crates-io]` path overrides ⊆
  policy entries, policy-entries-with-the-flag == manifest forks (a bijection), flag ==
  `false`. Had it existed on 2026-07-15, a fork landing without its
  `[policy.<crate>]` entry would have failed CI immediately instead of sitting outside
  cargo-vet and cargo-deny for a day. It sidesteps `--locked`'s limit by never asking
  whether a name shadows a published crate — only that the local declarations agree.
  **Still open (accepted, not deferred work):** a *fully undeclared* fork — no `[patch]`,
  no policy entry, no manifest row — remains undetectable offline for the reason
  `--locked` exists; plain `just vet` is the backstop. See § *Vendored forks*.
- **The exemption backlog drifts red continuously.** Re-greened 2026-07-16:
  23 crates were unvetted (the `fauna-tui` ratatui stack, the QR path, `imap-proto`,
  `serde_bare`, `rustix`, `linux-raw-sys`, `lru`) — 20 re-grandfathered as exemptions, and
  `strum`/`strum_macros`/`unicode-width` covered by real imported Google/Mozilla audits that
  a refreshed `imports.lock` pulled in. Gate: RED → GREEN (196 fully audited, 9 partially,
  975 exempted). This recurs on every dep-adding merge; `just vet-regen-exemptions` is the
  re-green and adds **backlog, not review**.
- **No trust tiering.** The credential a developer machine holds is a
  general-purpose one, not a scoped release credential: the machine that writes
  the code is the machine that can push it, and a machine that edits CI
  workflow files necessarily holds the permission to rewrite them. There is no
  separate release identity and no step-up between the two. *(User-ratified
  2026-06-28: leave it as-is for now — the credential is instrumental and
  recoverable, not the asset. Revisit when a release identity exists to move
  to.)* The exposure is also wider than any credential: a developer machine
  holds standing interactive access to the machine that builds, verifies, and
  promotes release images (re-verified open 2026-08-30), so there is no
  separation between the machine that writes the code and the machine that
  produces the artifact — a credential's scope bounds what a compromised
  developer machine could push; access to the builder bounds nothing.
- **No enforcement point.** The merge gate fast-forward-pushes `HEAD:main` with
  no human review, so nothing between a developer's commit and `main` is
  review-gated. Branch protection on this repository — squash-only merges, a
  required green `ci-pass`, enforced for administrators — is the target posture
  (user-ratified 2026-06-28).
- **Consumers verify nothing.** Watchtower polls ghcr and recreates the container
  with no image-signature check; the web SPA is TLS-only; no app verifies an update signature of its
  own, because none downloads an update (`installers/README.md` § Knowing a newer
  version is out).
- **Provenance ≠ source integrity.** cosign keyless on release binaries
  (`release.yml`), `attest-build-provenance` on web, `cargo vet`/`audit`/
  `govulncheck` (`supply-chain.yml`) attest *"built by our CI from our repo,"* not
  *"the source is trustworthy."*
- **The highest-value surface is the least-gated.** ios / android / macos are built
  on dev machines with local signing keys, no CI, no attestation; only app-store
  review (Apple/Google) gates them externally. Direct-download apps
  (linux/windows/macos) have only Fauna's own pipeline. **Exception in flight —
  the macOS `.dmg` (user-decided 2026-08-25):** it is built and attested by this
  repository's own `Release (macOS)` workflow on GitHub-hosted runners
  (`installers/macos.md` § Build Pipeline → *The `.dmg` release pipeline*).
- **Interim release-signing custody for the macOS download — GitHub Environment
  secrets, not a Tier-0 machine (USER-APPROVED 2026-08-25).** § Trust tiers puts
  the release-signing key on Tier 0, which has not been provisioned. Rather than
  wait, the Developer ID Application certificate (`.p12`), the App Store Connect
  notary API key live as
  secrets of the public repository's `release-macos` Environment, whose rules are
  **required reviewer = a maintainer, `v*` tags only**. That exposes them only to a
  run a human approved, on an ephemeral GitHub-hosted runner, and never to the dev
  fleet (Tier 2) or to a pull request — Tier-1 custody with a human approval
  standing in for the Tier-0 machine. Honest limits: GitHub holds the key material
  at rest; a compromised maintainer account plus an approved run can sign; the
  Developer ID certificate is revocable and every notarization is on Apple's record,
  which is the detection trail. The Tier-0 move stays the target; this bullet is the
  interim, chosen so the download ships now. A self-hosted "trusted" runner holding
  the same credentials was rejected: it weakens the provenance (the machine attests
  itself) without moving the key off the dev-fleet host. **All three halves of the
  `build`/`sign` privilege separation this design rests on are machine-enforced
  : no credential in the `build` job's
  scope, `sign` gated behind the Environment's required reviewer, and — closing
  a gap a security review found the same day the other two shipped — every
  job-level `permissions:` block in the shipped tree must equal a reviewed entry
  by exact value, `sign`'s among them, and no other job may carry one
  (`test_only_the_reviewed_jobs_carry_their_own_permissions_block`),
  so a job-level `GITHUB_TOKEN` grant (which replaces the workflow-level one
  for that job) can no longer walk around the secrets/environment checks unseen.**
  The token-scope baseline is enforced beside it : the shipped workflow set (the four injected workflows plus the two allowlist-kept nest-image workflows) is pinned to a reviewed list (`test_the_shipped_workflow_set_is_the_reviewed_one`), so the enumerator cannot silently narrow, and every one of them carries a workflow-level `permissions:` of exactly `contents: read` (`test_every_shipped_workflow_pins_its_workflow_level_permissions`) — elevated grants live only in the reviewed job-level blocks above. The job-level check also pins its own walk: the `(workflow, job, body)` triples `_all_jobs()` yields must equal a recomputation from the reviewed workflow list, so narrowing that call site to fewer workflows or to fewer jobs within one, or rewriting a job's body (stripping its `permissions:`) while keeping every key, reds `test_only_the_reviewed_jobs_carry_their_own_permissions_block`. No job leaves its token in the working tree either: every `actions/checkout` in both workflow trees sets `persist-credentials: false` unless a later step of its job runs a git call through the token, and `test_every_checkout_drops_the_job_token_unless_a_step_needs_it` pins that set, walking the injected public files and the private tree's own files as separate trees (the private `ci.yml` is checked though a public `ci.yml` exists; `_TOKEN_NEEDED` names each exception by the step that needs the token and exempts only the checkout nearest before that step, so any other checkout in the same job is still checked) — defence in depth beside the build egress boundary, never a substitute for it.

**Sequencing toward the target** (design doc § 3.5, re-ordered after the 2026-06-28
decisions): **(1) dependency verification first** — enforce `--locked` in shipped
builds; run vet/audit/deny on the real merge path; define + start vetting the
shipped closure (build-time-exec crates first); add `cargo-deny`. **Soft rollout
(USER-RATIFIED): the reading is done by Claude in interactive dev-machine sessions
(reading source executes nothing — safe on a credentialed machine), and CI's only
job is the boolean gate `cargo vet --locked` (already present), which tightens
automatically as the exemption backlog is burned down to real audits — no automated
signal/CI pipeline required.** ⚠ **Refined 2026-06-29** (§ *Reviewing untrusted source
without being subverted*): credentialed-machine reading holds for **high-reputation,
already-shipping** crates only; **low-reputation / new source — the ECS surface first —
requires the containment + verdict-integrity process** (an LLM reviewer is injectable
even though reading runs no code), and going-forward the review is a **CI gate**, not a
manual session. (Design ratified 2026-06-29; tracked internally.) **(2)** detection
+ transparency (rides on open-sourcing). **(3)** client blast-radius limits. **(4,
last)** Tier-0 + release signing + consumer verification (needs the user to
provision Tier-0). The token-narrowing and paid-plan levers are **declined for now**
per the decisions above.
