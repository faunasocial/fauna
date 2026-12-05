---
id: read-feed-and-post
title: Read the feed and publish a post
goal: see what people have shared and share something myself
actor: user
users:
  store-reviewer:     {frequency: once, need: required}
  nest-admin:         {frequency: daily, need: expected}
  invited-member:     {frequency: daily, need: expected}
  atproto-enthusiast: {frequency: daily, need: expected}
requires: [claim-a-nest]
features: [feed-read, feed-compose]
journey: tests/e2e-unified/tests/test_feed.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: feed, act: compose-text-field}
  - {page: feed, act: post-submit-button}
---

# Read the feed and publish a post

## What the person wants

They read what others have posted and publish a post of their own.

The reading alone is its own use case, *Read the feed* (`read-the-feed`), which holds the look at the posts; this page keeps the posting half, so its moments are the two acts of writing and sending a post. The id stays as it is, because the store reviewer's walk and its journey name it.

## Why it matters

Reading and posting is what most people come back for every day, and a store reviewer checks it on every review.

## Example

A member opens the app in the morning, scrolls through the new posts, and writes a short post about the weekend.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
