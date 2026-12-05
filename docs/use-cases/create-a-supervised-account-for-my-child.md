---
id: create-a-supervised-account-for-my-child
title: Make an account for my child that I supervise
goal: give my child their own account that I look after
actor: admin
users:
  parent: {frequency: once, need: required}
requires: [claim-a-nest]
features: [family-safety, admin-users]
journey: tests/e2e-unified/tests/test_use_case_family_journeys.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: navigation, act: admin-tab}
  - {page: navigation, act: "admin-nav-row[admin-users]"}
  - {page: admin-users, act: create-invite-code-btn}
  - {page: admin-users, act: admin-users-invite-guardian-select}
  - {page: admin-users, act: admin-users-invite-age-band-select}
  - {page: admin-users, act: create-invite-confirm-btn}
  - {page: admin-users, see: [invite-code-item], kind: feedback, attention: read}
---

# Make an account for my child that I supervise

## What the person wants

The parent runs the family's nest. They make an invite for their child that names their own account as the child's guardian and says how old the child is, so the account the child makes with it is supervised from the first moment.

## Why it matters

Supervision is set only when an account is admitted. A child who joins without it is an adult account the parent cannot look after later, so this is the step everything else for the parent hangs on.

## Example

The parent opens the people page of their nest, makes an invite, picks themselves as guardian and "Under 13" as the band, and hands the code to their nine-year-old.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
