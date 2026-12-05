# Use cases

One page per use case: something a person sets out to do and can tell they have finished. The page format, the rules a use case obeys and how a use case scores the UI are in [`../goal/behavior/main-use-cases.md`](../goal/behavior/main-use-cases.md); this file only says how to work with the pages.

- **The file name is the id.** `send-a-mail.md` holds the use case `send-a-mail`; the front-matter's `id` must match it.
- **Front-matter is data, the rest is prose.** The tools read only the YAML between the two `---` lines; the sections below it (*What the person wants*, *Why it matters*, *Example*, *Status*) are for people.
- **`journey` is a path from the repository root** to the test that walks the use case. That test carries `@pytest.mark.use_case("<id>")` and ends with `assert_use_case_walked(<driver>, "<id>")`, which compares what the driver recorded (each gesture, the elements visible at it, the reads the test made) with the page's `moments`.
- **A `users` key is a target user's id** from `tests/e2e-unified/target-users.yaml`; a target user the map does not name does not do the use case.
- **A moment is an act or a look.** An act is `{page, act: <element>}`, with `needs: [<ids>]` only where ui.yaml's structure does not say what must be shown for it; a look is `{page, see: [<ids>], kind: trigger|selection|feedback|content, attention: glance|read|stay}`.
- **An indexed element is quoted** inside a moment: `{page: navigation, act: "settings-nav-row[folders]"}`.
- **`score_inputs` is transitional.** Today's score is its `frequency × earliness`; it goes once the score is computed from `users`.


