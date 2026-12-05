---
id: invite-someone
title: Approve a person's request to join the nest
goal: let a person who asked into our server
actor: admin
users:
  nest-admin:           {frequency: rarely, need: required}
  small-business-owner: {frequency: rarely, need: required}
  community-organiser:  {frequency: monthly, need: required}
requires: [claim-a-nest]
features: [admin-users]
journey: tests/e2e-unified/tests/test_use_case_admin_journeys.py
score_inputs: {frequency: 2, earliness: 2}
moments:
  - {page: navigation, act: admin-tab}
  - {page: navigation, act: "admin-nav-row[admin-users]"}
  - {page: admin-users, act: "invite-request-row-approve-button[<request>]"}
---

# Approve a person's request to join the nest

## What the person wants

As the admin, they approve a person's request to join the nest.

## Why it matters

A request nobody approves is a person who never gets in. Each admin brings several members this way.

## Example

The parent who runs the nest sees their cousin's request and approves it.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
