---
id: find-account-deletion
title: Find where to delete the account
goal: find out how I would close my account for good
actor: user
users:
  store-reviewer: {frequency: once, need: required}
  invited-member: {frequency: rarely, need: expected}
requires: [claim-a-nest]
features: [account]
journey: tests/e2e-unified/tests/test_use_case_store_reviewer_journeys.py
score_inputs: {frequency: 1, earliness: 1}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: account-settings-link}
  - {page: settings, see: [settings-delete-confirm-text, settings-delete-account-button], kind: content, attention: read}
---

# Find where to delete the account

## What the person wants

They find, inside the app, where their account can be deleted and what deleting it will do, without deleting anything yet.

## Why it matters

The stores require that an account made in the app can be deleted from inside it, and a reviewer checks that the way is there. The use case ends at the deletion section, read: the button stays disabled until the confirmation is typed, and nobody walking this use case types it.

## Example

A reviewer opens Settings, then Account, and reads the deletion section: what goes, the reminder to export first, and the button that waits for the word to be typed.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
