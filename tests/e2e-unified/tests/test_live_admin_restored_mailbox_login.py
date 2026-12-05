"""tier_1: a destructive live mail module logs in with a password it knows,
even when the re-claim RESTORED the mailbox.

The first claim of a box runs the serving enablement, which mints the admin's
mailbox with a GENERATED password (`onboarding.md` § 3b). A re-claim of the
factory-reset box by the same identity restores that mailbox from the account's
custody (`mail-credentials.md` § A nest that lost the mailbox), so the default
credential's password is not the box's mailbox password, and no surface resets
it. `helpers.live_admin.enable_mail` then finds a credential and returns without
minting, and an IMAP LOGIN of the bare address with the box's password was
refused — 0.1.7 red 21: `Authentication failed` on two cd-gate journeys.

Pinned here, headlessly with a fake mail-settings page:

  1. This call minted the default credential → the bare address is the login.
  2. The mailbox was already there → a PLAIN `E2E` credential carrying the
     password is added through the add-credential form, and its sub-addressed
     username is the login.
  3. An `E2E` row already there → it is reused, nothing is added.
  4. The app-less port-25 module tries the default login, then the E2E one.
"""

from __future__ import annotations

import pytest

from helpers import box_actions, live_admin

pytestmark = pytest.mark.tier_1

ADDRESS = "admin@box.example"


class _FakeMailSettings:
    def __init__(self, names: list[str]):
        self.names = list(names)
        self.added: list[tuple[str, str]] = []

    def open_by_click(self, timeout: float = 15.0) -> None:
        pass

    def credential_count(self) -> int:
        return len(self.names)

    def credential_name(self, index: int = 0) -> str:
        return self.names[index]

    def credential_username(self, index: int = 0) -> str:
        cid = self.names[index].lower()
        return ADDRESS if cid == "default" else live_admin.sub_addressed_login(ADDRESS, cid)

    def add_credential_plain(self, display_name: str, password: str) -> None:
        self.added.append((display_name, password))
        self.names.append(display_name)

    def wait_for_credential_count_at_least(self, n: int, timeout: float = 0.0) -> bool:
        return len(self.names) >= n

    def page_error_text(self, timeout: float = 0.0) -> str:
        return ""


class _FakeApp:
    def __init__(self, names: list[str]):
        self.mail_settings = _FakeMailSettings(names)

    def error_text(self) -> str:
        return ""


@pytest.fixture(autouse=True)
def _no_box_record(monkeypatch):
    monkeypatch.setattr(box_actions, "record", lambda *a, **k: None)


def test_a_minted_default_credential_logs_in_as_the_bare_address(monkeypatch):
    monkeypatch.setattr(live_admin, "enable_mail", lambda app, pw, box=None: True)
    app = _FakeApp(["Default"])
    assert live_admin.enable_mail_login(app, ADDRESS, "pw") == ADDRESS
    assert app.mail_settings.added == []


def test_a_restored_mailbox_gets_an_e2e_credential_with_the_known_password(monkeypatch):
    monkeypatch.setattr(live_admin, "enable_mail", lambda app, pw, box=None: False)
    app = _FakeApp(["Default"])
    login = live_admin.enable_mail_login(app, ADDRESS, "pw")
    assert app.mail_settings.added == [(live_admin.E2E_CREDENTIAL, "pw")]
    assert login == "admin+e2e@box.example"


def test_an_existing_e2e_credential_is_reused(monkeypatch):
    monkeypatch.setattr(live_admin, "enable_mail", lambda app, pw, box=None: False)
    app = _FakeApp(["Default", live_admin.E2E_CREDENTIAL])
    assert live_admin.enable_mail_login(app, ADDRESS, "pw") == "admin+e2e@box.example"
    assert app.mail_settings.added == []


def test_the_app_less_module_tries_the_default_login_then_the_e2e_one():
    assert live_admin.known_mail_logins(ADDRESS) == (
        ADDRESS, "admin+e2e@box.example")
