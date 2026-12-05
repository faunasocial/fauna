---
id: claim-a-nest
title: Claim a fresh nest as its first admin
goal: set up our own server so my family can use it
actor: admin
users:
  nest-admin:           {frequency: once, need: required}
  small-business-owner: {frequency: once, need: required}
requires: []
features: [claim-a-fresh-nest]
journey: tests/e2e-unified/tests/test_mail_enable_at_admin_claim.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: identity_choice, act: create-identity-button}
  - {page: identity_created, act: identity-continue-button}
  - {page: recovery_kit, act: recovery-kit-confirm-button}
  - {page: handle_entry, act: handle-input}
  - {page: handle_entry, act: handle-check-button}
  - {page: handle_entry, act: handle-entry-continue-button}
  - {page: claim_code, act: claim-code-input}
  - {page: claim_code, act: claim-code-submit-button}
  - {page: nat_mode_choice, act: nat-mode-confirm-button}
  - {page: trust_prompt, act: trust-box-skip-button}
---

# Claim a fresh nest as its first admin

## What the person wants

They have a fresh nest and want to become its first admin, so that the nest is theirs and others can join.

## Why it matters

Every account on a nest exists because someone claimed it first. A claim that fails means nobody can use the nest at all.

## Example

A parent who started a nest on a small home server enters the claim code it printed, picks how the nest is reached, and becomes its admin.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
