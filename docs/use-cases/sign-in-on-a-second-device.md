---
id: sign-in-on-a-second-device
title: Get the app on a second device and sign in there
goal: use my account on my phone as well as on my computer
actor: new-user
users:
  invited-member:       {frequency: once, need: required}
  nest-admin:           {frequency: once, need: expected}
  small-business-owner: {frequency: once, need: expected}
requires: [save-recovery-kit]
features: [identity-on-another-device]
journey: tests/e2e-unified/tests/test_use_case_member_journeys.py
score_inputs: {frequency: 1, earliness: 2}
moments:
  - {page: identity_choice, act: import-identity-button}
  - {page: identity_import, act: paste-secret-field}
  - {page: identity_import, act: import-submit-button}
  - {page: handle_entry, act: handle-check-button}
  - {page: handle_entry, see: [handle-message-area], kind: feedback, attention: read}
  - {page: handle_entry, act: handle-entry-continue-button}
---

# Get the app on a second device and sign in there

## What the person wants

They already use their account on one device and want it on another one too, signed in as the same person, while the first device keeps working.

## Why it matters

People read and answer messages on whichever device is in their hand. An account that lives on one device only is one they stop using the moment they are away from it.

## Example

A member who joined from a laptop installs the app on their phone, shows their code on the laptop, enters it on the phone, and is signed in on both.

The moments above are the new device's. The code it takes in is shown on the device the person already uses (Settings, Account, show the code); the journey shows it there by gestures too, but the walk it asserts is the new device's, since each device keeps its own record.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
