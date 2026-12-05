---
id: message-a-bluesky-user
title: Message a Bluesky user
goal: send a private message to someone on Bluesky
actor: user
users:
  atproto-enthusiast: {frequency: weekly, need: required}
requires: [sign-in-to-bluesky]
features: [atproto, conversations]
journey: tests/e2e-unified/tests/test_bridged_dm_legs.py
score_inputs: {frequency: 4, earliness: 2}
moments:
  - {page: navigation, act: conversations-tab}
  - {page: conversations, act: new-conversation-button}
  - {page: conversations, act: recipient-picker-input}
  - {page: conversations, act: dm-text-field}
  - {page: conversations, act: dm-send-button}
---

# Message a Bluesky user

## What the person wants

They write to someone on Bluesky by their handle, from the same place they write to anyone else, and the message reaches that person's Bluesky messages.

## Why it matters

Bluesky messages are part of the account a person brings along; having to go back to another app for them breaks the promise of one app for it.

## Example

Someone starts a new conversation, types a friend's Bluesky handle, writes a line and sends it; the friend reads it in their Bluesky chat.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
