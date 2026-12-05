---
id: see-the-nest-is-healthy
title: See that the nest is healthy
goal: check that our server is running and that its mail goes out and comes in
actor: admin
users:
  nest-admin:           {frequency: weekly, need: required}
  small-business-owner: {frequency: monthly, need: expected}
requires: [claim-a-nest, turn-mail-on]
features: [admin-dashboard, admin-mail-health]
journey: tests/e2e-unified/tests/test_use_case_admin_journeys.py
score_inputs: {frequency: 4, earliness: 2}
moments:
  - {page: navigation, act: admin-tab}
  - {page: admin-dashboard, see: [admin-stat-card-label, admin-stat-card-value], kind: content, attention: read}
  - {page: navigation, act: "admin-nav-row[admin-mail]"}
  - {page: admin-mail, see: [admin-mail-health-status, admin-mail-health-check], kind: content, attention: read}
---

# See that the nest is healthy

## What the person wants

As the admin, they look over the nest's state at a glance, then read whether its mail is being delivered and received and which check, if any, needs them.

## Why it matters

The nest admin keeps the nest running from the app, with no shell on the box. A problem they cannot see is one they cannot fix, and mail that quietly stops is the one their users notice first.

## Example

Once a week the person running a nest opens the admin area, sees its cards read as expected, and reads the mail health line saying mail is delivering, with every check passing.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
