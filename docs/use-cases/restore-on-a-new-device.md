---
id: restore-on-a-new-device
title: Get the account back on a new device from the recovery kit
goal: get my account back on a new phone
actor: new-user
users:
  nest-admin:     {frequency: rarely, need: expected}
  invited-member: {frequency: rarely, need: required}
requires: [save-recovery-kit]
features: [recovery-kit]
journey: tests/e2e-unified/tests/test_recovery_kit_restore.py
score_inputs: {frequency: 1, earliness: 1}
moments:
  - {page: identity_choice, act: restore-from-recovery-kit-button}
  - {page: recovery_entry, act: recovery-entry-phrase-field}
  - {page: recovery_entry, act: recovery-entry-account-field}
  - {page: recovery_entry, act: recovery-entry-submit-button}
  - {page: handle_entry, act: handle-check-button}
  - {page: handle_entry, act: handle-entry-continue-button}
---

# Get the account back on a new device from the recovery kit

## What the person wants

On a new device, they get their account back from the recovery kit they kept.

## Why it matters

A lost or replaced phone must not mean a lost account; this is what the kit kept at sign-up is for.

## Example

A member whose phone broke types the recovery phrase on the new one and is back in their account.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
