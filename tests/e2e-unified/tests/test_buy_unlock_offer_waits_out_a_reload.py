"""tier_1: the sold post's Buy is pressed on the offer the app shows at that moment.

Pure in-process exercise of ``actions/feed.py::FeedActions.buy_unlock_offer``
against a scripted driver. No nest, no app, no cargo.

The buyer's offer (``gated-post-price`` beside ``gated-post-buy-button``) is not
part of the feed page: ``FeedManager::resolve_post_unlock_offer`` resolves it
lazily after the card paints, and every feed reload rebuilds the post with
``unlock_offer: None`` (``libs/fauna-feed/src/manager.rs``, the post summary's
builder), so the card paints without the offer until the next resolve. Right
after sign-in on a loaded box such a reload can land after the price read has
settled and before the click: 0.1.7's candidate reading met exactly that.
``test_a_bought_post_is_not_offered_again_while_the_approval_is_on_its_way``
read a settled ``$3`` on ``post-card[0]`` and the click on that card's Buy then
answered ``404 not found``.

What is pinned: the buy waits for the button the app offers the way a user waits
for it to come back, and presses it once; a press that finds the button gone
again (the bridge's ``LookupError``, which invokes nothing) waits again instead
of failing; a Buy that is never offered fails naming the card and presses
nothing. No timing is asserted (convention 14).
"""

import pytest

from actions.feed import FeedActions

pytestmark = [pytest.mark.tier_1]


class _ReloadingFeedDriver:
    """One post card whose offer a reload blanks until the resolve re-lands.

    ``shown`` scripts the button's presence on each read the action makes,
    count or click alike, one entry per read; once the script runs out the last
    entry holds. The element ID is a CLASS attribute, not a literal inside the
    methods: ``kind_reach`` keys its call graph on the bare method name, so a
    literal in a method named ``click`` would hand every real driver call this ID.
    """

    BUY = "gated-post-buy-button"

    def __init__(self, shown: list[bool]):
        self.shown = list(shown)
        self.reads = 0
        self.clicks: list[tuple[str, str | None]] = []

    def _present(self) -> bool:
        i = min(self.reads, len(self.shown) - 1)
        self.reads += 1
        return self.shown[i]

    def count(self, element_id: str, *, scope: str | None = None) -> int:
        assert element_id == self.BUY, element_id
        return 1 if self._present() else 0

    def click(self, element_id: str, index: int = 0, *, scope: str | None = None) -> None:
        assert element_id == self.BUY, element_id
        if not self._present():
            # The bridge's answer for an element that is not on screen: nothing
            # was pressed.
            raise LookupError("not found")
        self.clicks.append((element_id, scope))


def test_a_buy_blanked_by_a_reload_is_pressed_once_the_offer_is_back():
    # The reading's case: the price had settled, then a reload blanked the
    # offer before the press. The resolve re-lands it two reads later.
    driver = _ReloadingFeedDriver([False, False, True])
    FeedActions(driver).buy_unlock_offer(card=0)
    assert driver.clicks == [(_ReloadingFeedDriver.BUY, "post-card[0]")]


def test_a_reload_between_the_count_and_the_press_is_waited_out():
    # Present for the count, gone for the press, blank once more, then back.
    driver = _ReloadingFeedDriver([True, False, False, True])
    FeedActions(driver).buy_unlock_offer(card=0)
    assert driver.clicks == [(_ReloadingFeedDriver.BUY, "post-card[0]")]


def test_a_buy_shown_on_the_first_read_is_pressed_once():
    driver = _ReloadingFeedDriver([True])
    FeedActions(driver).buy_unlock_offer(card=2)
    assert driver.clicks == [(_ReloadingFeedDriver.BUY, "post-card[2]")]


def test_a_buy_never_offered_fails_naming_the_card_and_presses_nothing():
    driver = _ReloadingFeedDriver([False])
    with pytest.raises(TimeoutError, match=r"gated-post-buy-button.*post-card\[1\]"):
        FeedActions(driver).buy_unlock_offer(card=1, timeout=0.5)
    assert driver.clicks == []
