---
id: sign-in-with-the-review-account
title: Sign in with the account prepared for the review
goal: get into the app with the account the review notes gave me
actor: new-user
users:
  store-reviewer: {frequency: once, need: required}
requires: [claim-a-nest]
features: [connect-and-sign-in, terms-and-content-guidelines]
journey: tests/e2e-unified/tests/test_store_reviewer_journey_local.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: identity_choice, act: import-identity-button}
  - {page: identity_import, act: paste-secret-field}
  - {page: identity_import, act: import-submit-button}
  - {page: handle_entry, act: handle-input}
  - {page: handle_entry, act: handle-check-button}
  - {page: handle_entry, see: [handle-message-area], kind: feedback, attention: read}
  - {page: handle_entry, act: handle-entry-continue-button, needs: [onboarding-terms-notice]}
---

# Sign in with the account prepared for the review

## What the person wants

On a fresh install, they sign in with the account the review notes hand them: they bring in its key, type its handle, are told the account is already there, and continue.

## Why it matters

A store reviewer never asks to join and never sets anything up; if the prepared account does not get them in within minutes, the review stops there and nothing ships. The terms notice they read before Continue is one of the things the review checks.

## Example

A reviewer at an app store opens the review notes, imports the prepared key, types the handle beside it, sees *Welcome back*, reads the line about the terms, and presses Continue onto a feed that already holds posts.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
