---
id: read-the-feed
title: Read the feed
goal: see what the people around me have shared
actor: user
users:
  store-reviewer:     {frequency: once, need: required}
  nest-admin:         {frequency: daily, need: expected}
  invited-member:     {frequency: daily, need: expected}
  atproto-enthusiast: {frequency: daily, need: expected}
requires: [claim-a-nest]
features: [feed-read]
journey: tests/e2e-unified/tests/test_feed.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: feed, see: [feed-post-text, post-author], kind: content, attention: stay}
---

# Read the feed

## What the person wants

They open the app and read what other people have posted: who wrote each post and what it says.

## Why it matters

Reading is most of what a person does on the feed, far more often than they post, and a store reviewer looks at it on every review. Posting is its own use case, *Read the feed and publish a post*, which keeps only its acts: the reading that page's title names is this page's.

## Example

Over breakfast, a member opens the app and reads what their sister posted last night, her name above the post.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
