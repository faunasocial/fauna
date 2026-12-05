---
id: turn-mail-on
title: Turn mail on for the nest
goal: let the people on our server send and get mail
actor: admin
users:
  nest-admin:           {frequency: once, need: required}
  small-business-owner: {frequency: once, need: required}
requires: [claim-a-nest]
features: [turn-on-mail]
journey: tests/e2e-unified/tests/test_use_case_admin_journeys.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: navigation, act: admin-tab}
  - {page: navigation, act: "admin-nav-row[admin-mail]"}
  - {page: admin-mail, act: admin-mail-enabled-toggle}
---

# Turn mail on for the nest

## What the person wants

As the admin, they switch mail on for the nest.

## Why it matters

Nobody on the nest can send a mail until an admin has done this, so every first mail depends on it.

## Example

A small business owner who runs the nest turns mail on before telling their staff to use it.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
