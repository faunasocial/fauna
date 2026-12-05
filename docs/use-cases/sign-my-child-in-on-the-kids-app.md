---
id: sign-my-child-in-on-the-kids-app
title: Sign my child in on the kids app with their invite
goal: get my child into their account on their own device
actor: new-user
users:
  parent: {frequency: once, need: required}
requires: [create-a-supervised-account-for-my-child]
features: [kids-app]
journey: tests/e2e-unified/tests/test_kids_app.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: identity_choice, act: create-identity-button}
  - {page: identity_created, act: identity-continue-button}
  - {page: recovery_kit, act: recovery-kit-confirm-button}
  - {page: handle_entry, act: handle-input}
  - {page: handle_entry, act: handle-check-button}
  - {page: handle_entry, act: handle-entry-continue-button}
  - {page: invite_request, act: invite-code-input}
  - {page: invite_request, act: invite-code-check-button}
  - {page: invite_request, see: [invite-code-supervised-notice], kind: feedback, attention: read}
  - {page: invite_request, act: invite-request-continue-button}
  - {page: trust_prompt, act: trust-box-skip-button}
---

# Sign my child in on the kids app with their invite

## What the person wants

On the child's own phone or tablet, the parent (or the child with them) opens the kids app, makes the child's identity, types the invite the parent made, reads that the account will be supervised by the parent, and joins.

## Why it matters

The supervised account exists only once the child has joined with the invite. If signing in on the kids app is hard, the account the parent prepared is never used.

## Example

The parent sits with their nine-year-old, opens the kids app on the child's tablet, types the code from the invite and sees their own name as the guardian before the child joins.

## Where it is walked

The kids app is a build of the iOS and android apps alone. tui and web, the apps a use case's path is written from, have no kids build, so these moments are the kids build's own sign-in, and its journey runs on the iOS and android kids builds.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
