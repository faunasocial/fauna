---
id: make-my-nest-my-bluesky-home
title: Make my nest my Bluesky home under my own domain
goal: have my Bluesky account live on my own server, with my own domain as its name
actor: user
users:
  atproto-enthusiast: {frequency: once, need: required}
requires: [claim-a-nest]
features: [atproto]
journey: tests/e2e-unified/tests/test_atproto_settings.py
score_inputs: {frequency: 1, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[atproto]"}
  - {page: atproto, act: atproto-depth-hosted-visible}
  - {page: atproto, act: atproto-depth-confirm}
  - {page: atproto, see: [atproto-hosted-handle], kind: feedback, attention: read}
---

# Make my nest my Bluesky home under my own domain

## What the person wants

They want their Bluesky identity to be at home on their own nest: their name on Bluesky is under their nest's domain, and their posts are published from there, not from someone else's server.

## Why it matters

Where an account lives decides who can take it away; a person who cares about that came to Fauna to hold their Bluesky account themselves, under a name they own.

## Example

Someone whose nest answers at their family's domain opens Settings, chooses to host their identity here, reads what that will do and confirms; the page then shows their new handle under that domain.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
