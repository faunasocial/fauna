---
id: save-recovery-kit
title: Create an account and keep its recovery kit
goal: make an account and keep a way back in if I lose my phone
actor: new-user
users:
  nest-admin:     {frequency: once, need: required}
  invited-member: {frequency: once, need: required}
requires: []
features: [create-identity, recovery-kit-at-sign-up]
journey: tests/e2e-unified/tests/test_recovery_kit_create_journey.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: identity_choice, act: create-identity-button}
  - {page: identity_created, act: identity-continue-button}
  - {page: recovery_kit, act: recovery-kit-confirm-button}
  - {page: handle_entry, act: handle-input}
  - {page: handle_entry, act: handle-check-button}
  - {page: handle_entry, act: handle-entry-continue-button}
  - {page: trust_prompt, act: trust-box-skip-button}
---

# Create an account and keep its recovery kit

## What the person wants

They make an account and keep the recovery kit the app gives them, so that losing the device does not mean losing the account.

## Why it matters

The account's keys live only with the person. A kit not kept at sign-up is a kit that does not exist when it is needed.

## Example

A new member makes an account, writes the recovery phrase on paper, confirms they kept it, and goes on to choose a handle.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
