---
id: export-my-data
title: Export everything the account holds
goal: take a full copy of everything my account holds
actor: user
users:
  nest-admin:      {frequency: rarely, need: nice}
  invited-member:  {frequency: rarely, need: nice}
  provider-leaver: {frequency: rarely, need: required}
requires: [claim-a-nest]
features: [export-my-data]
journey: tests/e2e-unified/tests/test_export_my_data_journey.py
score_inputs: {frequency: 1, earliness: 1}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: account-settings-link}
  - {page: settings, act: settings-export-data-button}
---

# Export everything the account holds

## What the person wants

They export everything their account holds.

## Why it matters

The person always controls their data, and taking it with them is part of that. A store reviewer checks it too.

## Example

A member who is moving to another nest exports their account before they go.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
