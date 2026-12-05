---
id: read-a-mail
title: Read a mail
goal: open a mail someone sent me and read it
actor: user
users:
  nest-admin:           {frequency: daily, need: expected}
  invited-member:       {frequency: weekly, need: required}
  atproto-enthusiast:   {frequency: weekly, need: expected}
  small-business-owner: {frequency: daily, need: required}
  provider-leaver:      {frequency: daily, need: required}
requires: [turn-mail-on]
features: [email-in-conversations]
journey: tests/e2e-unified/tests/test_mail_html_roundtrip.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: navigation, act: conversations-tab}
  - {page: conversations, see: [conversation-item], kind: selection, attention: glance}
  - {page: conversations, act: "conversation-item[<thread>]"}
  - {page: conversations, see: [dm-message-text], kind: content, attention: stay}
---

# Read a mail

## What the person wants

They find a mail in their list and read it as its sender wrote it: the quote, the numbered list, the bold words.

## Why it matters

A mail is read many more times than one is written, and a mail that loses its formatting, or cannot be found in the list, is a mailbox nobody keeps.

## Example

A shop owner opens a supplier's mail with the order quoted at the top and the delivery dates as a numbered list, and reads it through.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
