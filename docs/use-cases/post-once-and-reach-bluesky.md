---
id: post-once-and-reach-bluesky
title: Post once and have it appear on Bluesky
goal: write a post once and have the people who follow me on Bluesky see it
actor: user
users:
  atproto-enthusiast: {frequency: weekly, need: required}
requires: [sign-in-to-bluesky]
features: [atproto, feed-compose]
journey: tests/e2e-unified/tests/test_use_case_post_to_bluesky.py
score_inputs: {frequency: 4, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[atproto]"}
  - {page: atproto, act: "bridge-setting[write_through]"}
  - {page: navigation, act: feed-tab}
  - {page: feed, act: compose-text-field}
  - {page: feed, act: post-submit-button}
---

# Post once and have it appear on Bluesky

## What the person wants

They write a post in the app and it also appears on their Bluesky account, so the people who follow them there read it without the person posting it twice.

## Why it matters

A person whose readers are on Bluesky would otherwise post everything twice or leave one audience out; posting once is the promise of one app for that account.

## Example

Someone turns on cross-posting to Bluesky in Settings, writes "new photos from the weekend are up" in the feed, and their Bluesky followers see the post in their timelines.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
