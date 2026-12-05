---
id: receive-mail-at-the-firms-domain
title: Receive mail at the firm's address
goal: get the mail customers send to my address at our firm's own domain
actor: user
users:
  small-business-owner: {frequency: daily, need: required}
  invited-member:       {frequency: daily, need: expected}
requires: [turn-mail-on, put-nest-on-my-domain]
features: [email-in-conversations]
journey: tests/e2e-unified/tests/test_mail_client_receive.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: navigation, act: conversations-tab}
  - {page: conversations, see: [conversation-item], kind: trigger, attention: glance}
  - {page: conversations, act: "conversation-item[<thread>]"}
  - {page: conversations, see: [dm-message-text], kind: content, attention: stay}
---

# Receive mail at the firm's address

## What the person wants

A mail someone outside sends to their address at the firm's domain arrives, and they open it and read it.

## Why it matters

Getting mail at the firm's own address is what the owner of a small firm came for; a sent mail that never arrives is a lost customer.

## Example

A customer writes to the owner's address at the firm's domain; the mail shows up among the owner's conversations, and the owner opens it and reads it.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
