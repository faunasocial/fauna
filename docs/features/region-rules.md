---
slug: region-rules
title: Your region's rules
section: family and personalization
goal: docs/goal/behavior/region-blocking.md § The content plane
guide: docs/guides/app-tour.md § Settings
---

## What a user gets

Where a region's authority publishes rules for what may be shown there, your own device applies them and tells you so. A post or message a rule blocks is replaced, exactly where it would have appeared — in your feed, in a post opened in full, in a conversation — by a notice saying it is not shown in your region, naming the authority, and giving the authority's reason in its own words. A rule that only collapses something leaves it one step away, shown when you choose. On an end-to-end encrypted conversation the notice also says that the item is hidden from you on this device and that nothing was removed, detected or reported — unless a guardian has asked to hear about hidden content and their own rules counted it. Settings shows which region your device is in and where that came from, every policy in force with the authority behind it and its version, and when it was last checked. The same notice stands in for a blocked post on the public web pages a nest serves, under the rules of the region its admin declares. A region's rules only ever add to your own filters. No region has published rules so far, so nothing is withheld today.

## Coverage contract

Stamped 2026-11-07 at ef4db96e39.

1. [app] A post in your feed that your region's rules block is replaced, on that card alone, by a notice saying it is not shown in your region, naming the authority and giving the authority's reason in its own words, and nothing of the post's body shows — `docs/goal/behavior/region-blocking.md` § The blocked render and the transparency surface
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface`
2. [app] A post a rule only collapses shows the notice and the reason with a reveal, and choosing it shows the post — `docs/goal/behavior/region-blocking.md` § The blocked render and the transparency surface
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface`
3. [app] A post opened in its full view that a rule blocks shows the notice, with the authority and its reason, in place of the body — `docs/goal/behavior/region-blocking.md` § Where it composes — the render seam
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_a_region_withheld_post_opened_in_full_shows_the_notice`
4. [app] A message in a conversation that a rule covers is replaced by the same notice with the reason in place of its text, and the other messages read as usual — `docs/goal/behavior/region-blocking.md` § Where it composes — the render seam
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface`
5. [app] On an end-to-end encrypted conversation the notice also says the item is hidden from you on this device and that nothing was removed, detected or reported — `docs/goal/behavior/region-blocking.md` § The policy document
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface`
6. [app] Settings shows your device's region and where that came from, each policy in force with its authority and version, and when it was last checked — `docs/goal/behavior/region-blocking.md` § The blocked render and the transparency surface
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface`
7. [app] When the app has not been able to check for updated rules for a while, Settings warns, and the rules it last saw stay in force — `docs/goal/behavior/region-blocking.md` § Fail posture
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_settings_warns_when_the_rules_could_not_be_checked_lately`
8. [nest] The nest's public web pages show the same notice, with the authority's reason, in place of a post that the rules of the region its admin declares block — `docs/goal/behavior/region-blocking.md` § The nest-as-publisher leg
   - `tests/e2e-unified/tests/api/test_region_rules_web_notice.py::test_the_public_web_pages_show_the_region_notice_in_place_of_what_the_situs_policy_blocks`
9. [app] The rules stay in force on your device across a restart, even when your nest no longer carries them — `docs/goal/behavior/region-blocking.md` § How an app obtains its region's policy
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface`
10. [app] Rules published in a format your app does not understand are listed in Settings as not applied, and block nothing — `docs/goal/behavior/region-blocking.md` § The policy document
   - `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface`

## Status

<!-- features-render:begin -->
| App | Status | Stamp |
|---|---|---|
| web | ✅ full | 0.1.7-dev+34330ae6 standalone |
| linux | ✅ full | 0.1.7-dev+34330ae6 standalone |
| windows |  no run recorded | |
| macos | ✅ full | 0.1.7-dev+34330ae6 standalone |
| ios | ✅ full | 0.1.7-dev+34330ae6 standalone |
| android |  no run recorded | |
| tui | ✅ full | 0.1.6-dev+ac488bd3 standalone |
| android-kids |  no run recorded | |
| ios-kids |  no run recorded | |

| Outcome | Surface | Witness | Newest outcome |
|---|---|---|---|
| 1 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 2 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 3 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_a_region_withheld_post_opened_in_full_shows_the_notice` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 4 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 5 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 6 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 7 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_settings_warns_when_the_rules_could_not_be_checked_lately` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 8 | nest | `tests/e2e-unified/tests/api/test_region_rules_web_notice.py::test_the_public_web_pages_show_the_region_notice_in_place_of_what_the_situs_policy_blocks` | nest (linux): passed |
| 9 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 10 | app | `tests/e2e-unified/tests/test_region_content_policy.py::test_region_policy_reaches_the_render_and_the_settings_surface` | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
<!-- features-render:end -->
