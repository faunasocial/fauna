---
id: update-the-nest
title: Keep the nest on new versions
goal: make sure our server takes each new release of the software
actor: admin
users:
  nest-admin: {frequency: rarely, need: required}
requires: [claim-a-nest]
features: [admin-nest]
journey: tests/e2e-unified/tests/test_admin_update_channel.py
score_inputs: {frequency: 2, earliness: 2}
moments:
  - {page: navigation, act: admin-tab}
  - {page: navigation, act: "admin-nav-row[admin-nest]"}
  - {page: admin-nest, act: admin-nest-update-channel-stable-radio}
  - {page: admin-nest, act: admin-nest-update-channel-save-button}
  - {page: admin-nest, see: [admin-nest-update-channel-status], kind: feedback, attention: read}
---

# Keep the nest on new versions

## What the person wants

As the admin, they choose which releases the nest follows, and read that it now takes each new one by itself, with the version it runs today.

## Why it matters

A nest updates itself from the release line its admin chose; one that follows none stays on the build it was installed with and never gets a fix. Choosing the line is the one act an admin makes, and the status line is how they know it took.

## Example

Someone whose nest was installed from a fixed build opens the nest page, sees that it follows no release line, picks Stable and saves; the page then says it follows Stable and picks up new releases within the hour.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
