# Use cases: target users, the use-case pages, the element score and the journeys

Owns: main-use-cases, target-users, use-case-moments, day-one-chain
Status: ratified — the process is the owner's direction of 2026-11-17 ("look at the main use cases and see which UI elements are involved in those, and score each UI element according to use case involvement"; "there need to be e2e tests for the common tasks a user would do"); the model of target users, pages, moments and the day-one chain is the owner's ruling of 2026-11-21; every weight, scale and threshold here is a best-guessed setting, tuned by editing this doc
Authority: what a target user is and the schema of the target-user file; what a use case is, the format of a use-case page and the rules a use case obeys; moments, the six kinds of shown element and how `needs` is derived; the score a ui.yaml element gets; what a score may and may not decide about placement; the journey of a use case, the frame record and the closing assertion; the day-one chain. The target users themselves are data → `tests/e2e-unified/target-users.yaml`, and each use case is its own page → `docs/use-cases/<id>.md` (neither restated here). Element IDs, per-page element scope, component structure and primary-nav membership → `tests/e2e-unified/ui.yaml` (a placement change is a ui.yaml change under its rule A). The navigation model and the layout a window size gets → [`../ui/README.md`](../ui/README.md) § Navigation model. What an element costs, where an explanation goes and the placement rules built on the score → [`../ui/README.md`](../ui/README.md). A feature page, its witnesses and its per-app cell → [`../architecture/feature-catalog.md`](../architecture/feature-catalog.md). How a journey drives the UI → [`../architecture/e2e-conventions.md`](../architecture/e2e-conventions.md) convention 8; the systematic walks beside the journeys → [`../architecture/e2e-systematic-ui-walks.md`](../architecture/e2e-systematic-ui-walks.md). The store reviewer's walk and its accounts → [`../architecture/installers/store-review.md`](../architecture/installers/store-review.md).

## Goal

What sits on a page's first view, what sits one step behind it and what a narrow window keeps are decided from what the people we expect do with the product, measured the same way on every page and re-measured when the product changes. Four things connect: a target user needs use cases; a use case is made of features and is walked by a journey; the journey records the UI elements it pressed and the ones it was shown. That one model is the source of the score of every UI element, of the end-to-end journeys that prove each task can be done through the UI, and of the test that a freshly installed app takes a new person to their first use of it. The apps offer the same placement on all 7 apps; nothing here is per app.

**This doc states the target. Most of it is not built: read § Implementation status today first, which also holds the transitional fields the pages carry until the score per target user and moments land.**

## Target users

**A target user is a kind of person we expect, never a role in the app.** One file, `tests/e2e-unified/target-users.yaml`, lists them. It sits beside ui.yaml because the score and the journeys read it.

| Field | Meaning |
|---|---|
| `id` | kebab-case, stable; the key of a use case's `users` map |
| `description` | two sentences: who this is and what they came for |
| `phase` | when we expect them: `launch`, `first-year`, `later` |
| `weight` | the placement weight, 0 or more: how much this person's needs shape first views (§ The score) |
| `gate` | `true` when this person's `required` use cases must pass before a release (§ The day-one chain) |
| `knows` | the product terms this person already knows; every other product term is new to them |

**Rules.**

1. **The store reviewer gates and does not shape.** The row `store-reviewer` has `gate: true` and `weight: 0`: a reviewer must be able to finish their walk or nothing ships, and no first view is designed for one.
2. **The invited member and the nest admin are target users.** Every account on a nest exists because an admin claimed it, and most accounts are made by someone who was invited and did not choose the product. A lean first view is for the invited member first.
3. **The rest of the list is the owner's.** Which further target users exist, and each one's phase, weight and gate, is the owner's answer and is data in the file; this doc names no other target user.
5. **`knows` holds entries of the product vocabulary only** (`tests/e2e-unified/product-terms.yaml`), and the score tool refuses a file that breaks the schema, lacks a target user rules 1 and 2 name, or breaks rule 1.
4. A placement weight is a judgement like a frequency (§ Rules a use case obeys, rule 6).

## The use-case pages

**A use case is something a person sets out to do and can tell they have finished** ("send a mail to someone outside the nest", "read what is new in the feed"), never a screen or a feature. **Each use case is one page, `docs/use-cases/<id>.md`**, in the shape of a feature page: front-matter for the data, prose for the text.

Front-matter:

| Field | Meaning |
|---|---|
| `id` | kebab-case, stable; the file name, and the name the journey and the score output use |
| `title` | the task, as a title |
| `goal` | the task in the person's own words, with no word of the app's in it: "send a mail to a colleague", never "open Compose" |
| `actor` | the role the person holds in the app while doing it: `new-user`, `user`, `admin`; a use case met by two actors is two use cases |
| `users` | a map from target-user id to `{frequency, need}`; a target user the map does not name does not do this use case |
| `requires` | the ids of the use cases that must have been done before this one is possible |
| `features` | the slugs of the feature pages the use case is made of |
| `journey` | the path of the test that walks it (§ The journeys) |
| `moments` | the ordered moments of the shortest path a person takes (§ Moments) |

`frequency` is `daily` (5), `weekly` (4), `monthly` (3), `rarely` (2, a few times a year) or `once` (1, once per account or per nest). `need` is `required` (3: this person gives up without it), `expected` (2) or `nice` (1).

```yaml
users:
  nest-admin:     {frequency: once,  need: required}
  invited-member: {frequency: daily, need: expected}
  store-reviewer: {frequency: once,  need: required}
```

Sections of the page: *What the person wants*, *Why it matters* (the rationale), *Example* (one concrete story), and a generated *Status* block. The status of a use case on an app is computed, never written: every feature it names has a full cell on that app, and its journey passed there.

### Rules a use case obeys

1. **No cap on the count.** A use case is written for whatever a target user sets out to do; the systematic walks still cover the surface no use case reaches.
2. **`main` is derived, never written.** A use case is main for a target user when its weight for them (§ The score) is 8 or more, or when it is on their day-one chain; it is main when it is main for any target user. A main use case without a journey fails the lint; a use case that is not main may be written before its journey and is reported as not walked.
3. **`requires` is load-bearing.** It names what makes the use case possible, across actors where it must: sending a mail requires that an admin turned mail on, which requires that someone claimed the nest. The graph has no cycle. It orders the day-one chain, and it tells every check which earlier act an entry control depends on.
4. **Reading is a use case.** Reading the feed, reading a mail, seeing today's events and seeing what is new are written as use cases of their own; a use case does not need a gesture to exist.
5. **The path is the one the product offers today, on tui (the lead app).** A moment that exists on tui only as a declared absence is written from web.
6. **A frequency, a need and a placement weight are judgements**, written once and reviewed like any other line. No usage telemetry exists or is planned as their source. So every result computed from them says how sure it is: it is recomputed with each judgement shifted one notch, and a result that flips is reported as fragile.
7. Adding, removing or re-weighting a use case is an edit of its page; it moves scores, and a moved score moves no element by itself (§ What a score decides).

## Moments

**Shown is used: what a person reads counts as much as what they press.** A confirmation's Yes and No mean nothing without its text, and reading the feed is most of what a person does there. So the path of a use case is a list of moments, in order, and a moment is one of two things:

- **an act**: a gesture on one element, with the elements that must be shown for the gesture to have meaning — `{page: dm, act: dm-send-button, needs: [recipient-name]}`;
- **a look**: one or more elements the person takes in without pressing anything, with its kind and how long it holds attention — `{page: feed, see: [post-card], kind: content, attention: stay}`.

`page` is a ui.yaml page or onboarding stage. The path starts from the app's landing page after sign-in (a `new-user` use case, and an admin claiming a nest, starts at the first onboarding stage) and includes the navigation acts; an act on a primary-nav tab or a shell rail row (`settings-nav-row[<page>]`, `admin-nav-row[<page>]`, `account-settings-link`) is written on the pseudo-page `navigation`. `attention` is `glance` (1), `read` (2) or `stay` (3).

### The six kinds of shown element

| Kind | What it is | Example | What it asks of a layout |
|---|---|---|---|
| Premise | What must be read for an act to have meaning | A confirmation's text; a field's label; who a message will go to; a price | In the same view as the act, at the moment of the act, before it in reading order |
| Trigger | What makes the person start the use case | An unread badge; a pending-invite count; "mail is off" | Visible where the person already is, without any act; it is never pressed |
| Selection | What is scanned to find the thing to act on | The rows of a conversation list; search results | Room: its worth grows with how many rows show |
| Feedback | What tells the person it worked, is working, or failed | The sent message appearing; a progress line; `error-message` | Visible after the act without navigating or scrolling |
| Content | The reading is the use case | Posts in the feed; a mail's body; today's events | The largest and best area, for the longest time |
| Explanation | Text that says what a thing is or why, the same on every visit | A sentence under a settings toggle | As little as possible |

In a moment, the elements of an act's `needs` are its premises, and a look names its kind: `trigger`, `selection`, `feedback` or `content`. An explanation is a property of the text itself, not of a moment: it says the same thing on every visit, so its worth falls with each exposure while the room it takes does not. Fixed text stating the consequence of an act that cannot be undone is a premise; an error is feedback; the reason a step is blocked is shown only when it applies. Which string and element is an explanation, what every shown element costs and where an explanation goes are owned by [`../ui/README.md`](../ui/README.md).

### `needs` is derived from the structure

**Most `needs` are never written.** ui.yaml groups elements into components, and the structure says what an act needs: an act inside a dialog, a sheet or a form needs every display element of that component; an input needs its label; a submit needs its form's `error-message` as its feedback. A page writes a `needs` only where the structure does not say it (the recipient shown in a header outside the compose form). A confirmation's text is therefore a premise of its buttons on every confirm surface with nobody listing it.

**The limit.** That an element was visible is observed. That it was needed is a judgement, derived from structure or written. A test cannot prove need; it proves that everything declared needed was there.

## The score

**A use case's weight for one target user is `frequency × need`** (1 to 15). A daily task the person gives up without weighs 15; a once-per-account task they give up without weighs 3; a rare task that is nice to have weighs 2.

**An element's score for one target user on a page is the sum, over that person's use cases with a moment naming the element on that page, of the use case's weight times the attention the element gets in it.** The attention is 1 where the element is pressed or needed and the look's `attention` where it is seen, the highest of them when several moments of one use case name the element; each use case counts once. An indexed element (`contact-row[<id>]`) is scored as its base id. A page's scope for a moment is its `elements`, `optional_elements`, `errors`, `platform_elements`, the elements of its `components` (their `children` included) and of its `sub_pages`, plus the `global` elements every authenticated page carries.

**An element's score is the sum of its scores per target user, each multiplied by that target user's share of the placement weights** (a weight divided by the sum of all weights), so the score keeps the scale of one use case's weight however many target users exist. The score for one target user alone is always available beside it. The store reviewer's share is 0.

**A page's score is the same sum over the use cases with a moment on it**, and a primary-nav destination's score is the sum over the use cases with a moment on its page or on a page reached through it, each counted once: a moment counts for the destination of the last tab act before it, and a use case that does not start in onboarding is on the landing page (the feed) until its first tab act.

**Bands.** Within a page, an element is `primary` at a score of 8 or more, `secondary` above 0 and under 8, and `unscored` at 0.

**Display elements are scored.** An element a person only reads scores from the moments that need it or see it, like any other; no class of element is left out of the score because of its type. An element no moment names is `unscored` whatever its type.

**Not scored — contract elements.** `page-heading`, `error-message`, `warning-message`, `info-message`, the back, close and cancel affordances (ids ending `-back`, `-back-button`, `-close-button`, `-cancel`, `-cancel-button`), empty states (ids ending `-empty`, `-empty-state`, `-empty-message`) and the primary-nav tabs' own existence are owed by other rules and are listed as `contract`, never as `unscored`. A moment may still need one, and the journey then checks that it was shown.

**The score is computed by a tool, never written by hand**, from the target users, the use-case pages and ui.yaml (a session reads the output, never ui.yaml). It refuses, naming each offender: a moment naming an element id that ui.yaml does not define, a page that does not exist or an element outside that page's scope; a `users` key that is no target user; a `requires` or `features` entry that names no page, or a cycle in `requires`; a `goal` holding a product term; a malformed field or a duplicate `id`; a main use case with no `journey`, or whose journey file does not exist or does not carry the use case's marker and its closing assertion; and a marker or closing assertion naming no use case.

## What a score decides

A score is evidence for a placement proposal; it is never a placement. Every move of an element between surfaces is a ui.yaml change, proposed per page and approved by the owner under ui.yaml's rule A.

1. **First view.** A `primary` element is on its page's first view at every layout class: visible without a scroll, a menu or a sub-page.
2. **One step behind.** A `secondary` element is reachable from the first view in one gesture (an overflow menu, a disclosure, a sub-page row) and may be on the first view where the layout has room.
3. **Unscored is a review list, not a verdict.** An `unscored` element is a candidate to move behind an overflow, to a sub-page or to Settings. It is never removed from the product on its score, and three kinds stay where their own rules put them whatever they score: an element the person needs when something is wrong (recovery, sign out everywhere else, block and report), an element another goal doc places by rule, and the one unblocking step of a blocked surface ([`../ui/README.md`](../ui/README.md) § Offer only what is possible).
4. **Destinations.** The compact layout's primary bar carries the highest-scoring destinations and the overflow hub lists the rest in score order; the expanded sidebar lists every destination in score order. Which destinations exist stays ui.yaml `navigation`'s.
5. **A compact window keeps `primary`.** When a layout class has room for less, `secondary` elements go behind the page's overflow before any `primary` element does.
6. **A proposal is per page and whole.** It states, for one page, each element's score and band, where it sits today and where it would sit, on all 7 apps; it is put to the owner as one ask per page (several small pages may share one ask), and the ui.yaml edit, the per-page goal doc and tui land after the answer, the other six apps in trickle-down.

## The journeys

**Every main use case is one journey test, and every journey of a use case says which.** The test walks the use case's moments through the app UI by gestures alone (convention 8), on tui first and then on every app like any other test, and ends by asserting the task's outcome where a person would see it.

1. **The marker.** The test carries `@pytest.mark.use_case("<id>")`; the page's `journey` names the file. The test ends with the closing assertion of point 3, naming the same id. Marker, assertion and page are checked both ways, so a main use case without a journey, a journey without its marker or assertion, and a marker without a use case all fail the UI lint.
2. **The frame record.** At every gesture the driver records the element it acted on and the ids of the elements visible at that moment. A read the test itself makes (the text of an element, whether it is visible, a wait for it) is recorded too.
3. **The moments are proved, not claimed.** A marked test ends by comparing the frame record with the page's moments (`assert_use_case_walked`): every act was performed, in order, with only setup gestures the test declares in between and the form factor's way to a primary tab the next act names (a desktop Settings or admin shell's exit, which swaps the main sidebar back — [`../ui/settings.md`](../ui/settings.md) § Navigation model — and a phone's More list, reached from inside an opened More item by that item's own back), the one path to that tab its navigation model offers; every element an act needs, written or derived, was visible at its act; every element of a look was visible at its place in the order; and a feedback look that follows an act became visible with no navigation in between. A path the UI no longer offers, a confirmation whose text is below the fold, and an error shown on a page the person has left each red the journey, and the score never rests on a path nobody can walk.
4. **An existing test is adopted before a new one is written.** A test that already walks the task by gestures gets the marker and the closing assertion; a new journey is written only for a use case no test walks, or whose test reaches the outcome through an API shortcut.
5. A journey arranges its world as any test does (convention 8, carve-out (b)); the use case's own moments are never arranged. What an arranged world hides is the day-one chain's to find.

## The day-one chain

**For each target user, one composed journey walks their `required` use cases from a real start: a fresh nest and a fresh install, with nothing arranged between the use cases.** A journey may arrange its world, so every journey can be green while the path a freshly onboarded person takes, from a new nest to a first sent mail, is walked by no test. The chain is that test.

1. **The chain is computed.** It is the target user's `required` use cases and everything they require, ordered by `requires`; nobody writes the list.
2. **A use case of another actor is walked as that actor, through the UI.** Where joining needs an admin's approval, or a first mail needs an admin's switch, the chain performs that use case as the admin by gestures and goes on; it never arranges the result.
3. **It composes the pages' moments** rather than keeping steps of its own, and ends each use case with that use case's closing assertion. The store reviewer's walk is the store reviewer's chain.
4. **Gestures from install to first value.** For each target user the chain gives one number: the gestures performed up to the end of the first use case in the chain that the person does more than `once`. It is the measure of a lean start, printed per target user, compared across releases and meant to go down.
5. **The gate.** A release needs the chain of every target user with `gate: true` green on the release candidate.

## Implementation status today

**Built are the use-case pages, their `users`, `requires`, `features` and `moments`, the lint over them, the frame record on tui and the widened closing assertion; the target-user file holds the owner's nine and the pages are tagged with them; nothing of the day-one chain is built, and the score's weight is still the one computed before 2026-11-21.** .

| Target state | Today |
|---|---|
| Target users, their file | Built (2026-11-22): the file holds nine target users, the owner's answer, six of them at launch. The score tool reads it, refuses a malformed one (§ Target users, rule 5) and refuses a `users` key the file does not hold; the fact index carries each one's phase, weight and gate, and the optimal layout's mix reads the weights. The Bluesky enthusiast's `gate` turned `true` on 2026-11-23, once its four Bluesky and mail use cases had journeys seen green on tui. Each `knows` list is a first judgement. Nothing reads `gate` yet: the day-one chain is not built. |
| One page per use case, `users`, `requires`, `features`, `goal` | Built: 46 pages in `docs/use-cases/`, each with every front-matter field (format below). The score tool refuses a `goal` holding any term of the product vocabulary (`tests/e2e-unified/product-terms.yaml`), whatever a target user knows, since a goal has no word of the app's in it; a tree without the vocabulary file is not checked for terms. |
| No cap; `main` derived | No cap: built. `main` is not derived: every page is treated as main, so every page must name a journey that exists. |
| Moments, the six kinds, derived `needs`, reading use cases | Built but for part of the derivation. Pages carry `moments`, acts and looks, checked by the score tool's refusals. The reading use cases of rule 4 have pages since 2026-11-22 — `read-the-feed`, `read-a-mail`, `see-todays-events`, `see-what-is-new`, beside `read-the-bluesky-feed` — each walked by an adopted test or, for the feed, a new journey, none yet seen green on tui; `read-the-feed` and `read-the-bluesky-feed` are looks alone, the closing assertion proving the looks of a use case with no act over the whole record, and `read-feed-and-post` keeps only the posting acts. `needs` is derived from three readings of ui.yaml: an act `<stem>-confirm[-button]` needs every display element `<stem>-*`; an act among a `-dialog`, `-sheet` or `-modal` component's elements needs that component's display elements; an input `<stem>-input`, `-field` or `-select` needs `<stem>-label` where it exists. A display element of kind feedback, content, selection, trigger or explanation is not derived as a need. Those three are firm needs, which must be visible at the act. A form's display elements (a `-form` or `-compose-bar` component's, its `optional_elements` included, for an act among its elements) and a submit's `error-message` (for a button among a form's elements, after the act and before any navigation) are derived as structural needs, which a walk checks only when they are present: ui.yaml says which elements a form holds, never when each is shown, and `error-message` shows only on a failure, so a structural need present but out of view reds the journey and one absent passes, and a frame that cannot say what is present does not check it. The target is still the unconditional need of § `needs` is derived; the condition stands until ui.yaml can say when each such element is shown. One reader serves the score and the journey's assertion. |
| The score per target user, display elements scored | Display elements are scored: the `display` class is gone, an element scores the weight times the attention of every use case with a moment naming or needing it, and an element nothing names is `unscored` whatever its type. Not built: the score per target user. It is one score from each page's transitional `score_inputs` (`frequency × earliness`), the `users` map not yet read, and no result reports its sensitivity. |
| The frame record and the widened closing assertion | Built, with frames on every app but Windows. Every driver records each gesture and each read (`get_text`, `get_texts`, `is_visible`, `wait_for`, `count`, `get_attr`) with what the read found. A gesture's frame is the set of ids visible just before it, read from the driver's `visible_ids`: tui, web, linux, android, macOS and iOS answer it from one registry read whose records carry the app's own in-view measurement (the rule each answers per element as `in-viewport`; on macOS and iOS the element's centre inside its nearest scroll view and the window), and the Windows driver answers that it cannot say, so its frames are unobserved. A frame also records the ids present, in view or not, from the same read (`frame_ids`: the registry lists an out-of-view element with its in-view measurement false; a driver that can say only what is visible records present as the visible set), and the ledger writes them as `out_of_view` beside `visible`, with the layout class the driver answered at the gesture (`layout_class`, `null` while no driver answers one), so a walk can tell a conditional element that is absent from one present but out of view. A journey's frames on web, linux, android, macOS and iOS are not yet seen in a ledger line. `assert_use_case_walked` checks the acts in order, every firm need at its act, every structural need where present, every look in its place and a feedback look before any navigation; an unobserved frame proves nothing, and a failure says so. Every e2e test's record is written to a ledger, one file per run, which the fact index will read. |
| The day-one chain, gestures to first value, the gate | Not built. The store-reviewer walk names its use case per step group and asserts the one it walks (read the feed and post), but keeps its own steps. |

### The transitional field on the pages

Each page in `docs/use-cases/` carries every front-matter field of § The use-case pages, plus one that goes when the score is computed per target user. **`score_inputs`** `{frequency, earliness}` holds the inputs of the score in use, beside `users`: `frequency` 5 daily to 1 once, `earliness` 3 met in the first session, 2 in the first week, 1 later. A use case's weight is `frequency × earliness` (1 to 15), and the attention, the bands, the contract list, the page score and the destination score are as in § The score. A store reviewer's use cases are those whose `users` name `store-reviewer`. The pages' `users` maps name the file's target users since 2026-11-22: each `required` follows the research's draft of what that person gives up without, and every frequency and every other need is a first judgement. One target user is named by no page yet, and most `required` use cases of the others have no page, the small business owner's, the person leaving a large provider's, the store reviewer's and the parent's excepted since 2026-11-22: each target user's missing pages are a task of their own.

The score script, its page reader and their test are built: three views (the destinations by score and the use cases' weights; one page's elements with band and the use cases behind each number; `--unscored`), and `--check` runs the refusals alone, which the UI lint runs first. Its refusals are those of § The score but the product-term one, plus a page that cannot be read, a page whose `id` is not its file name, and a malformed `score_inputs`. It runs in the UI lint and, since 2026-11-21, on the synchronous merge path as the cheap gate `use-case-pages-check` ([`build-parity-gates.md`](../architecture/build-parity-gates.md), its paragraph), so a landing that brings a refused page is refused. The script does not expand a component that a page lists among its optional elements, so that component's children are missing from the page's score.

The journey harness is built: every driver keeps the frame record, the `use_case` marker is registered, `assert_use_case_walked` compares the record with the page's moments, read through the same page reader (letting `settings-nav-back`, `admin-nav-back`, `more-back-button` and `more-tab` lead to a primary-tab act), and the script refuses a journey without its marker or closing assertion. A tier_1 test reds the assertion on a frame where a confirmation's text, derived as its button's need, is not visible. All forty-six use cases are named by a journey, each named by its page's `journey`, and every `required` use case of the atproto enthusiast has a page (the atproto enthusiast's last three of 2026-11-22 — reply to and like a Bluesky post, a post that reaches Bluesky, a Bluesky home under one's own domain — adopt the feed-interaction and hosted-identity tests and add a composer journey, not yet seen green on tui; the invited member's two of 2026-11-22 — a second device and a new message — have new journeys, seen green on tui 2026-11-23, the second-device one typing the code the first device's QR encodes, since no driver reads a QR off a screen; the small business owner's four mail pages of 2026-11-22 adopt existing mail tests, not yet seen green on tui; the nest admin's four of the same day — own domain, first mail and its reply, health, new versions — arrange the registrar, the certificate authority, the external correspondent and the release the updater takes, and are not yet seen green on tui either; the person leaving a large provider's three of the same day — a synced folder, calendar and contacts in the phone's apps, phone photo backup — have new journeys, the photo one on iOS and android, since tui, the desktop apps and web have no device photo library; the store reviewer's three of the same day — sign in with the prepared account, read the terms, find account deletion — adopt the reviewer's local walk for the first and walk the other two from the Settings tab, not yet seen green on tui; the parent's four of the same day are new journeys reaching the admin and Family pages by their tabs, three of them not yet seen green on tui, and the fourth, signing a child in on the kids app, walked on the iOS and android kids builds, since the kids build has no tui or web leg, on a nest of its own whose posture lets the parent's code redeem); join a nest and claim a nest are walked through Create, the path a new person takes, with the secret read off the screen. On macOS the feed journey is an expected failure, because the e2e action posts there by setting the compose state.

Placement: ui.yaml carries no placement field; the only primary-against-overflow data is `navigation.layouts`, written by hand. No placement has changed.
