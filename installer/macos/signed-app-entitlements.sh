#!/bin/bash
# Write the entitlements the PROFILED, Developer-ID-signed Fauna.app is signed
# with: the app's own file plus the two keys its embedded provisioning profile
# authorizes — `com.apple.application-identifier` = the App ID and
# `com.apple.developer.team-identifier` = the team (installers/macos.md
# § Identifier domain → *Path A*, the 2026-10-30 entitlement change).
#
# Usage:
#   bash installer/macos/signed-app-entitlements.sh <base.entitlements> <out.entitlements>
#
# Only `sign-app-bundle.sh` calls it, and only when an app profile is given AND
# the identity is not ad-hoc: a process carrying these two keys with no profile
# authorizing them is killed at launch (measured 2026-08-28), so the ad-hoc
# `mac-app`/e2e signature never carries them. A separate script so the shape is
# pinned headlessly (`test_installer.py::TestDryRun`) without a Developer ID
# signature.
set -euo pipefail

BASE="${1:?usage: signed-app-entitlements.sh <base.entitlements> <out.entitlements>}"
OUT="${2:?usage: signed-app-entitlements.sh <base.entitlements> <out.entitlements>}"

# The values are the team and App ID the Apple identifier pins hold
# (`tests/e2e-unified/tests/test_apple_identifier_pins.py`).
TEAM_ID="7457N3M72H"
APP_ID="$TEAM_ID.social.fauna.fauna"

cp "$BASE" "$OUT"
/usr/libexec/PlistBuddy -c "Add :com.apple.application-identifier string $APP_ID" "$OUT"
/usr/libexec/PlistBuddy -c "Add :com.apple.developer.team-identifier string $TEAM_ID" "$OUT"
