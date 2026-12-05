"""Approved public wording, read from the public-texts inventory.

The inventory (``docs/public-texts/inventory.toml``, owner
``docs/goal/architecture/public-texts.md``) records every public text with the
claims it makes, each claim quoting the approved wording. A test that checks a
string the product shows reads it here, so the pin on the plists and the check
on a real device's prompt compare against one source.
"""

from __future__ import annotations

import re
import tomllib
from pathlib import Path

INVENTORY = Path(__file__).resolve().parents[3] / "docs/public-texts/inventory.toml"

#: The inventory entry that holds the Apple permission strings.
APPLE_PERMISSION_STRINGS = "apple-permission-strings"


def _entry(text_id: str) -> dict:
    with INVENTORY.open("rb") as f:
        inventory = tomllib.load(f)
    found = [t for t in inventory["text"] if t["id"] == text_id]
    assert len(found) == 1, f"the inventory holds {len(found)} entries named {text_id!r}, not one"
    return found[0]


def local_network_usage_string() -> str:
    """The approved ``NSLocalNetworkUsageDescription``: the explanation iOS and
    macOS show in the Local Network prompt (the claim quotes it between
    ``— '`` and ``' —``)."""
    for claim in _entry(APPLE_PERMISSION_STRINGS)["claims"]:
        if "NSLocalNetworkUsageDescription" in claim:
            found = re.search(r"— '(.+?)' —", claim)
            assert found, f"the inventory claim no longer quotes the string: {claim}"
            return found.group(1)
    raise AssertionError(f"{APPLE_PERMISSION_STRINGS} names no NSLocalNetworkUsageDescription")
