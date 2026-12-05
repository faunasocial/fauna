---
id: read-the-bluesky-feed
title: Read my Bluesky feed
goal: read the posts of the people I follow on Bluesky
actor: user
users:
  atproto-enthusiast: {frequency: daily, need: required}
requires: [sign-in-to-bluesky]
features: [atproto, feed-read]
journey: tests/e2e-unified/tests/test_bluesky_feed_ingest.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: feed, see: [feed-post-text, protocol-badge], kind: content, attention: stay}
---

# Read my Bluesky feed

## What the person wants

They open the app and read what the people they follow on Bluesky have posted, among the rest of their feed, each post marked as coming from Bluesky.

## Why it matters

Reading the feed is what a person with a Bluesky account does every day; if the posts of the people they follow are not there, the app is no home for that account.

## Example

In the morning, someone scrolls the feed and reads a friend's Bluesky post with its picture, the Bluesky mark beside it.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
