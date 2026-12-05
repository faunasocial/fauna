---
id: reply-to-and-like-a-bluesky-post
title: Reply to and like a Bluesky post
goal: like a post of someone I follow on Bluesky and answer it
actor: user
users:
  atproto-enthusiast: {frequency: daily, need: required}
requires: [sign-in-to-bluesky]
features: [atproto, feed-interactions]
journey: tests/e2e-unified/tests/test_bluesky_feed_interactions.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: feed, act: feed-like-button}
  - {page: feed, act: feed-reply-button}
  - {page: feed, act: feed-reply-text-field}
  - {page: feed, act: feed-reply-submit-button}
---

# Reply to and like a Bluesky post

## What the person wants

They like a post from someone they follow on Bluesky and write a reply under it, from their feed, and both reach Bluesky as theirs: the author sees the like and the reply in their own Bluesky app.

## Why it matters

Answering and liking is how a person takes part on Bluesky rather than only reading it; if what they do here never reaches Bluesky, the people they follow cannot see them there.

## Example

Someone reads a friend's Bluesky post in their feed, likes it, then replies "see you there"; the friend sees the like and the reply under the post in their Bluesky app.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
