---
id: sign-out-other-devices
title: Sign out everywhere else
goal: make sure nobody else is using my account
actor: user
users:
  store-reviewer: {frequency: once, need: required}
  nest-admin:     {frequency: rarely, need: expected}
  invited-member: {frequency: rarely, need: expected}
requires: [claim-a-nest]
features: [sessions]
journey: tests/e2e-unified/tests/test_sessions_page.py
score_inputs: {frequency: 1, earliness: 1}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[sessions]"}
  - {page: sessions, act: sessions-revoke-others-button}
  - {page: sessions, act: sessions-revoke-others-confirm-button}
---

# Sign out everywhere else

## What the person wants

They sign out every other device their account is signed in on.

## Why it matters

When a device is lost or a person fears someone else is in their account, signing out everywhere else is the way out.

## Example

A member who left their tablet at a hotel signs out everywhere else from their phone.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
