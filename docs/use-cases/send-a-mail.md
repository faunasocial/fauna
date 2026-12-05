---
id: send-a-mail
title: Send a mail to someone outside the nest
goal: send a mail to a colleague who is not on our server
actor: user
users:
  nest-admin:           {frequency: weekly, need: expected}
  invited-member:       {frequency: weekly, need: required}
  atproto-enthusiast:   {frequency: weekly, need: required}
  small-business-owner: {frequency: daily, need: required}
requires: [turn-mail-on]
features: [email-in-conversations]
journey: tests/e2e-unified/tests/test_mail_client_send.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: navigation, act: conversations-tab}
  - {page: conversations, act: new-conversation-button}
  - {page: conversations, act: recipient-picker-input}
  - {page: conversations, act: topic-toggle-button}
  - {page: conversations, act: subject-input}
  - {page: conversations, act: dm-text-field}
  - {page: conversations, act: dm-send-button}
---

# Send a mail to someone outside the nest

## What the person wants

They write a mail with a subject to someone outside the nest and send it.

## Why it matters

Mail is how people reach everyone who is not on the nest. It works only after an admin has turned mail on.

## Example

A member writes to a supplier's address, gives the mail a subject, and sends it from the same place they send messages.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
