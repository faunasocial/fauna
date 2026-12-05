---
id: send-first-mail-and-get-reply
title: Send a first mail from a new nest and get the reply
goal: send our first mail from the new server and read the answer when it comes back
actor: user
users:
  nest-admin: {frequency: once, need: required}
requires: [claim-a-nest, turn-mail-on]
features: [email-in-conversations]
journey: tests/e2e-unified/tests/test_mail_client_reply_roundtrip.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: navigation, act: conversations-tab}
  - {page: conversations, act: new-conversation-button}
  - {page: conversations, act: recipient-picker-input}
  - {page: conversations, act: topic-toggle-button}
  - {page: conversations, act: subject-input}
  - {page: conversations, act: dm-text-field}
  - {page: conversations, act: dm-send-button}
  - {page: navigation, act: conversations-tab}
  - {page: conversations, see: [conversation-item], kind: trigger, attention: glance}
  - {page: conversations, act: conversation-item}
  - {page: conversations, see: [dm-message-text], kind: content, attention: read}
---

# Send a first mail from a new nest and get the reply

## What the person wants

Right after setting up the nest and turning mail on, they send a mail to someone outside it and read that person's reply in the same app.

## Why it matters

A mail that goes out proves only half of it: the first reply arriving is how the nest admin knows the address they send from is real and that mail comes back to it. Until then they cannot hand the nest to anyone else.

## Example

Having just set up the nest, its admin writes to a friend at another mail provider, the friend replies, and the reply shows among the conversations; they open it and read it.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
