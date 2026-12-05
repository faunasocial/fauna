---
id: notice-a-new-message
title: Notice a new message and open it
goal: see that someone wrote to me and read what they wrote
actor: user
users:
  invited-member:       {frequency: daily, need: required}
  nest-admin:           {frequency: daily, need: expected}
  small-business-owner: {frequency: daily, need: expected}
  atproto-enthusiast:   {frequency: weekly, need: expected}
requires: [save-recovery-kit]
features: [conversations, find-a-conversation]
journey: tests/e2e-unified/tests/test_use_case_member_journeys.py
score_inputs: {frequency: 5, earliness: 2}
moments:
  - {page: navigation, act: conversations-tab}
  - {page: conversations, see: [dm-unread-indicator], kind: trigger, attention: glance}
  - {page: conversations, act: conversation-item}
  - {page: conversations, see: [dm-message-text], kind: content, attention: read}
---

# Notice a new message and open it

## What the person wants

Someone wrote to them; they notice it, open the conversation and read the message.

## Why it matters

A message nobody notices is a message that was never sent, as far as the sender can tell. Seeing what is new, and getting to it in one step, is what keeps people answering.

## Example

A member gets a message from a neighbour while the app is open on their computer. The new-message notice pops up; they go to Conversations, see the neighbour's conversation marked unread, open it and read the message.

The notice itself is the platform's notification, outside the app's own screens, so the path starts where the person goes from it: the Conversations tab, where the unread mark tells them which conversation is new.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
