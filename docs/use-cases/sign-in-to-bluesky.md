---
id: sign-in-to-bluesky
title: Sign in to my Bluesky account from Fauna
goal: connect my existing Bluesky account so I can use it from here
actor: user
users:
  atproto-enthusiast: {frequency: once, need: required}
requires: [claim-a-nest]
features: [atproto]
journey: tests/e2e-unified/tests/test_use_case_bluesky_sign_in.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[atproto]"}
  - {page: atproto, act: atproto-depth-linked}
  - {page: atproto, act: bridge-link-field-handle}
  - {page: atproto, act: bridge-action-button}
  - {page: atproto, see: [bridge-identity], kind: feedback, attention: glance}
---

# Sign in to my Bluesky account from Fauna

## What the person wants

They already have a Bluesky account elsewhere and want to use it from Fauna: they give its handle, sign in on Bluesky's own page in their browser, and come back to see the account connected.

## Why it matters

A person who came for their existing Bluesky feed and messages can do nothing else until this is done: the feed, the messages and the posts that reach Bluesky all go through this account.

## Example

Someone who has been on Bluesky for a year opens Settings, chooses to use their linked account, types their handle, signs in on the page that opens in their browser, and sees their handle on the card when they come back.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
