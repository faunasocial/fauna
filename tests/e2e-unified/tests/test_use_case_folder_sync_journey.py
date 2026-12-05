"""The `keep-a-folder-in-sync` main use case, walked by gestures alone
(`docs/goal/behavior/main-use-cases.md` § The journeys; the steps are
on their pages, `docs/use-cases/<id>.md`).

A person makes a folder, ties it to a folder on their computer, keeps working
in that folder, and finds their file among their files in the app. The journey
starts where a user is after signing in, on the feed, and goes:

1. Settings → Folders by its tab and rail row, the folder wizard (name, next,
   next, create), the new folder's row, and the row's binding form — a local
   directory bound through `folder-location-path-input` and
   `folder-location-add-button` (`ui/folders.md` § Layout & flow).
2. The person saves a file with known bytes into the bound directory. That is
   not an app gesture, it is the person's file system; the real sync agent
   uploads it, and the test waits on the agent's own `file uploaded` log line
   (`helpers/folder_content.await_agent_upload`), an observation, never a
   write.
3. Media by its tab, where the file's name is listed (`fauna.media.list`, the
   nest's own listing). Media pulls the list only when navigation enters the
   page, so the test re-enters until the row is there; those re-entries come
   after the use case's last act and are the reading of the outcome.

The outcome where a person sees it: the file they saved in the folder on their
computer is listed by name among their files in the app.

tier_3: a real nest, a real app and a real sync agent, nothing stubbed. tui is
the lead app; linux, windows and macOS bind a local folder too and join through
the background tester. iOS and android bind no local folder through this form
(the `folder-location-*` ids are scoped to the four desktop-class apps and tui
in ui.yaml), and web has no local file system to bind.
"""

from __future__ import annotations

import secrets

import pytest

from actions.media import MediaActions
from helpers import budgets
from helpers.folder_content import atomic_write, await_agent_upload
from helpers.nav_tab_click import click_nav_tab
from helpers.use_case_walk import assert_use_case_walked
from helpers.waiting import wait_until

pytestmark = [
    pytest.mark.tier_3,
    pytest.mark.tui,
    pytest.mark.linux,
    pytest.mark.windows,
    pytest.mark.macos,
    # The bound folder's file must reach the nest through the real agent: the
    # Media listing is the nest's.
    pytest.mark.real_sync_agent,
    pytest.mark.isolated_sync_agent,
]


def _listed(media: MediaActions, filename: str, *, reenter: bool) -> bool:
    if reenter:
        media.reenter()
    media.wait_for_loaded()
    return filename in media.item_names()


@pytest.mark.use_case("keep-a-folder-in-sync")
# Documented-long (convention 9): one app, one real sync agent, a bind, an
# upload and the listing's re-entries.
@pytest.mark.timeout(900)
def test_a_person_keeps_a_folder_on_their_computer_in_sync(logged_in_app, tmp_path):
    app = logged_in_app
    b = app.backups
    media = MediaActions(app.driver)
    name = f"documents-{secrets.token_hex(4)}"
    filename = f"letter-{secrets.token_hex(3)}.txt"
    location = tmp_path / "my-documents"
    location.mkdir()

    # The use case starts on the feed (its page, docs/use-cases/).
    app.feed.navigate()

    # ── 1. A folder of my own, tied to a folder on this computer. ──
    b.navigate_folders(by_click=True)
    b.create_folder_via_wizard(name)
    b.bind_location_here(name, str(location))

    # ── 2. I save a file in it, as I always do; the agent uploads it. ──
    atomic_write(location / filename, f"dear all {secrets.token_hex(16)}\n".encode())
    await_agent_upload(app, filename, seat="owner")

    # ── 3. The file is among my files in the app. ──
    click_nav_tab(app.driver, "media-tab")
    first = [True]

    def _arrived() -> bool:
        reenter = not first[0]
        first[0] = False
        return _listed(media, filename, reenter=reenter)

    wait_until(
        _arrived,
        budgets.MAIL_AGENT_WRITEBACK_S,
        diagnose=lambda: (
            f"the file {filename!r} saved in the folder tied to {name!r} was "
            f"uploaded by the agent but is not listed in Media: "
            f"{media.item_names()!r}; error={app.error_text()!r}"
        ),
    )
    assert_use_case_walked(app.driver, "keep-a-folder-in-sync")
