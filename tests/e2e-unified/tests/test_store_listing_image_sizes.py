"""The App Store screenshots in the tree fit what the App Store leg sends them as.

`installer/store-texts/app-store/images/<display type>/` is read by the App Store
leg's public arm (`docs/goal/architecture/installers/store-review.md` § The store
legs, *The App Store's public arm*, item 3): each directory a display type, its
images sent in file-name order. App Store Connect refuses an image whose pixel
size is not one its class takes, so a wrong size fails the release's leg, late;
this pin fails it at once. The images are written by
`just e2e-store-listing-screenshots --app ios`
(`tests/store_listing/test_store_listing_screenshots.py`).
"""
from __future__ import annotations

import re

import pytest

from helpers import store_listing

pytestmark = pytest.mark.tier_1

_NAME = re.compile(r"^(\d\d)-([a-z-]+)\.png$")


def _sets() -> dict[str, list]:
    root = store_listing.APP_STORE_IMAGES
    assert root.is_dir(), f"{root} is missing: the App Store screenshots are not in the tree"
    return {
        d.name: sorted(p for p in d.iterdir() if not p.name.startswith("."))
        for d in sorted(root.iterdir()) if d.is_dir()
    }


def test_every_directory_is_a_display_class_and_both_families_are_there():
    sets = _sets()
    assert set(sets) <= set(store_listing.BY_DISPLAY_TYPE), (
        f"directories that are no display class of helpers/store_listing.py: "
        f"{sorted(set(sets) - set(store_listing.BY_DISPLAY_TYPE))}"
    )
    assert set(sets) == set(store_listing.BY_DISPLAY_TYPE), (
        f"missing display classes: {sorted(set(store_listing.BY_DISPLAY_TYPE) - set(sets))}"
        " — the leg needs an iPhone and an iPad set"
    )
    for display, files in sets.items():
        assert 1 <= len(files) <= store_listing.MAX_PER_SET, (display, len(files))


def test_every_image_is_named_by_its_subject_and_sized_for_its_class():
    for display, files in _sets().items():
        cls = store_listing.BY_DISPLAY_TYPE[display]
        for f in files:
            m = _NAME.match(f.name)
            assert m, f"{display}/{f.name} is not named <NN>-<subject>.png"
            assert f.name == store_listing.shot_name(m.group(2)) + ".png", (
                f"{display}/{f.name}: the number is not the subject's place in "
                f"the listing's order {store_listing.SUBJECTS}"
            )
            size = store_listing.png_size(f)
            assert size in cls.accepted_px, (
                f"{display}/{f.name} is {size[0]}x{size[1]} px; the class takes {cls.accepted_px}"
            )


def test_the_two_classes_hold_the_same_subjects():
    """One product on both devices: the iPhone and the iPad sets show the same
    subjects, so neither set's order drifts from the other's."""
    names = {d: [f.name for f in files] for d, files in _sets().items()}
    assert len({tuple(v) for v in names.values()}) == 1, names
