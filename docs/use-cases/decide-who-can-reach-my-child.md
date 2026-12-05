---
id: decide-who-can-reach-my-child
title: Approve a person who may reach my child
goal: choose who is allowed to talk to my child
actor: user
users:
  parent: {frequency: monthly, need: required}
requires: [create-a-supervised-account-for-my-child]
features: [family-safety]
journey: tests/e2e-unified/tests/test_use_case_family_journeys.py
score_inputs: {frequency: 3, earliness: 2}
moments:
  - {page: navigation, act: family-tab}
  - {page: family, act: "family-ward-item[<child>]"}
  - {page: family, act: family-contact-add-input}
  - {page: family, act: family-contact-add-button}
---

# Approve a person who may reach my child

## What the person wants

The parent picks their child and approves a person the child may talk to, before that person has asked, so the two can reach each other at once.

## Why it matters

A supervised child is reached only by people the guardian let in. The parent came for exactly this choice; without it the child either reaches nobody or the parent has no say.

## Example

The child's grandmother has an account on the same nest. Over dinner the child asks to talk to her; the parent opens the family page, picks the child and approves the grandmother.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
