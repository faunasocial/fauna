"""`MailSettingsActions.rotate_keys` clicks the confirm only once it is live.

The rotate form's opener is local, but its confirm re-wraps the MSEK through a
nest write, so every app's offline gate greys the confirm while the transport
is not connected (`account-data-plane.md` § The offline-mutation contract,
class 3) — and a click on a greyed control is refused, never queued
(convention 11). A relaunched tui on a Windows host met exactly that: the
opener answered, the confirm read a moment later was disabled, and the
journey went red on a refused click instead of waiting as a user would. The
add-credential submit, the same write, already waits.

The decision is pure logic over a driver's answers, so a fake driver pins both
branches in-process: a confirm greyed for its first reads is clicked once it
comes back, and one that never comes back fails naming its painted reason
(convention 6), not as a refused click.
"""
import pytest

from actions.mail_settings import MailSettingsActions
from drivers.http_bridge import HttpBridgeDriver

pytestmark = pytest.mark.tier_1

OPENER = "mail-settings-rotate-keys-button"
CONFIRM = "mail-rotate-keys-confirm-button"


class _FakeDriver:
    """A driver whose confirm reads disabled for its first ``greyed_reads``
    enabled-reads (forever when ``None``), painting ``reason`` meanwhile, and
    whose ``click`` refuses a disabled control the way every agent does."""

    wait_until_enabled = HttpBridgeDriver.wait_until_enabled

    def __init__(self, greyed_reads: int | None, reason: str = "Needs a nest connection"):
        self._greyed_reads = greyed_reads
        self._reads = 0
        self._reason = reason
        self.clicks: list[str] = []

    def wait_for(self, element_id, timeout=10.0, **_kw):
        return None

    def _confirm_live(self) -> bool:
        return self._greyed_reads is not None and self._reads > self._greyed_reads

    def is_enabled(self, element_id, **_kw):
        if element_id != CONFIRM:
            return True
        self._reads += 1
        return self._confirm_live()

    def blocked_reason(self, element_id, index=0, **_kw):
        return None if element_id != CONFIRM or self._confirm_live() else self._reason

    def diagnose(self, element_id, **_kw):
        return f"[{element_id}: reads={self._reads}]"

    def click(self, element_id, index=0, **_kw):
        if element_id == CONFIRM and not self._confirm_live():
            raise RuntimeError(f"Bridge error (409): element is disabled: {element_id}[{index}]")
        self.clicks.append(element_id)


def test_a_confirm_greyed_for_a_moment_is_clicked_once_it_comes_back():
    driver = _FakeDriver(greyed_reads=2)
    MailSettingsActions(driver).rotate_keys()
    assert driver.clicks == [OPENER, CONFIRM]


def test_a_confirm_that_never_comes_back_names_its_painted_reason(monkeypatch):
    import helpers.connection

    monkeypatch.setattr(helpers.connection, "ONLINE_BUDGET_S", 0.3)
    driver = _FakeDriver(greyed_reads=None)
    with pytest.raises(TimeoutError) as exc:
        MailSettingsActions(driver).rotate_keys()
    assert "still DISABLED" in str(exc.value)
    assert "its painted reason: 'Needs a nest connection'" in str(exc.value)
    assert driver.clicks == [OPENER], "a greyed confirm is never clicked"
