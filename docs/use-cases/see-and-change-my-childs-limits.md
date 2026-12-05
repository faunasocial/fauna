---
id: see-and-change-my-childs-limits
title: See and change my child's daily screen time
goal: decide how long my child can use the app each day
actor: user
users:
  parent: {frequency: weekly, need: required}
requires: [create-a-supervised-account-for-my-child]
features: [family-safety]
journey: tests/e2e-unified/tests/test_use_case_family_journeys.py
score_inputs: {frequency: 4, earliness: 2}
moments:
  - {page: navigation, act: family-tab}
  - {page: family, act: "family-ward-item[<child>]"}
  - {page: family, act: family-policy-screen-daily-minutes-input}
  - {page: family, act: family-policy-save-button}
---

# See and change my child's daily screen time

## What the person wants

The parent picks their child, reads the limits set for them and changes the daily screen time, then saves it.

## Why it matters

Limits change as the child grows and as school weeks turn into holidays. A parent who cannot see and change them easily stops trusting the account.

## Example

At the start of the summer holiday the parent raises their child's daily time from one hour to an hour and a half.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
