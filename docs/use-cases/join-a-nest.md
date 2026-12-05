---
id: join-a-nest
title: Ask to join a nest and get in once the admin approves
goal: get into the place where my family or team already talks
actor: new-user
users:
  invited-member: {frequency: once, need: required}
requires: [claim-a-nest]
features: [join-a-nest]
journey: tests/e2e-unified/tests/test_pending_invite_journey.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: identity_choice, act: create-identity-button}
  - {page: identity_created, act: identity-continue-button}
  - {page: recovery_kit, act: recovery-kit-confirm-button}
  - {page: handle_entry, act: handle-input}
  - {page: handle_entry, act: handle-check-button}
  - {page: handle_entry, act: handle-entry-continue-button}
  - {page: invite_request, act: invite-request-submit-button}
  - {page: trust_prompt, act: trust-box-skip-button}
---

# Ask to join a nest and get in once the admin approves

## What the person wants

Someone told them about a nest and they want an account on it. They make an identity, ask to join, and wait until the person running the nest lets them in.

## Why it matters

Most accounts are made by someone who was invited and did not choose the product. If asking to join fails or is confusing, the nest stays empty however well the rest works.

## Example

A cousin installs the app after a family message, types the handle they want, sends the request, and is in a few minutes later once the parent who runs the nest approves it.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
