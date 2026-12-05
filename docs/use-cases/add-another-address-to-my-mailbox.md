---
id: add-another-address-to-my-mailbox
title: Add another address that arrives in my mailbox
goal: have mail sent to a second address, such as one for the shop, arrive with my own mail
actor: user
users:
  small-business-owner: {frequency: rarely, need: required}
  provider-leaver:      {frequency: rarely, need: expected}
  invited-member:       {frequency: rarely, need: nice}
requires: [turn-mail-on]
features: [mail-aliases]
journey: tests/e2e-unified/tests/test_mail_aliases.py
score_inputs: {frequency: 2, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[mail-aliases]"}
  - {page: mail-aliases, act: mail-aliases-add-button}
  - {page: mail-aliases, act: mail-aliases-add-sheet-pattern-input}
  - {page: mail-aliases, act: mail-aliases-add-sheet-label-input}
  - {page: mail-aliases, act: mail-aliases-add-sheet-submit-button}
  - {page: mail-aliases, see: [mail-aliases-list-item-pattern], kind: feedback, attention: glance}
---

# Add another address that arrives in my mailbox

## What the person wants

Besides their own address, they add a second address at the firm's domain, give it a name they will recognise, and see it listed; mail sent to it then arrives in their mailbox.

## Why it matters

A small firm hands out more than one person's address: a shop address, an orders address. If those cannot be had, the firm keeps a second provider for them.

## Example

The owner of a small firm adds a shop address, names it "Shop", and from then on finds the shop's mail beside their own.

The colleague's own address comes with joining (`invite-someone`) and turning their mail on. An admin cannot add an address to a colleague's mailbox: a member's addresses are the member's own, so a colleague adds a shared address to their own mailbox this same way.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
