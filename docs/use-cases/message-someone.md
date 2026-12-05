---
id: message-someone
title: Start a conversation with someone and send a message
goal: send a private message to one person
actor: user
users:
  store-reviewer:       {frequency: once, need: required}
  nest-admin:           {frequency: daily, need: expected}
  invited-member:       {frequency: daily, need: required}
  atproto-enthusiast:   {frequency: weekly, need: expected}
  small-business-owner: {frequency: daily, need: expected}
requires: [claim-a-nest]
features: [conversations]
journey: tests/e2e-unified/tests/test_use_case_user_journeys.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: navigation, act: conversations-tab}
  - {page: conversations, act: new-conversation-button}
  - {page: conversations, act: recipient-picker-input}
  - {page: conversations, act: dm-text-field}
  - {page: conversations, act: dm-send-button}
---

# Start a conversation with someone and send a message

## What the person wants

They start a conversation with one person and send them a message.

## Why it matters

Talking to one person privately is the most common reason to use the product at all.

## Example

A member picks a colleague from the recipient list and asks whether the meeting is still on.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
