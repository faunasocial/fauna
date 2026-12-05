---
id: bring-the-old-mailbox
title: Bring the old mailbox along
goal: move the mail I already have at my old provider into my new mailbox
actor: user
users:
  small-business-owner: {frequency: once, need: required}
  provider-leaver:      {frequency: once, need: required}
  invited-member:       {frequency: once, need: nice}
requires: [turn-mail-on]
features: [mailbox-import]
journey: tests/e2e-unified/tests/test_mail_import.py
score_inputs: {frequency: 1, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[mail-import]"}
  - {page: mail-import, act: mail-import-source-picker}
  - {page: mail-import, act: mail-import-source-host}
  - {page: mail-import, act: mail-import-source-port}
  - {page: mail-import, act: mail-import-source-tls-mode}
  - {page: mail-import, act: mail-import-source-username}
  - {page: mail-import, act: mail-import-source-password}
  - {page: mail-import, act: mail-import-connect-button}
  - {page: mail-import, see: [mail-import-scope-mailbox-item], kind: selection, attention: read}
  - {page: mail-import, act: wizard-next-button}
  - {page: mail-import, act: mail-import-start-button, needs: [mail-import-confirm-summary]}
  - {page: mail-import, see: [mail-import-done-summary], kind: feedback, attention: read}
---

# Bring the old mailbox along

## What the person wants

They sign in to their old mail provider from the app, choose which of its mailboxes to bring, see how much is coming, start the move and see it finish.

## Why it matters

Years of mail are what keeps a person or a firm at their old provider; a new address with an empty mailbox is a fresh start nobody asked for, and a move that loses mail is worse.

## Example

The owner of a small firm signs in to the old provider's server with the firm's account, keeps every mailbox ticked, reads that a few thousand messages are coming, starts the move, and finds the old mail in the new mailbox when it says it is done.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
