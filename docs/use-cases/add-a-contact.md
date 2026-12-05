---
id: add-a-contact
title: Add a person on the same nest as a contact
goal: save someone I know so I can find them again
actor: user
users:
  store-reviewer:       {frequency: once, need: expected}
  nest-admin:           {frequency: monthly, need: expected}
  invited-member:       {frequency: monthly, need: expected}
  small-business-owner: {frequency: monthly, need: expected}
requires: [claim-a-nest]
features: [contacts]
journey: tests/e2e-unified/tests/test_use_case_user_journeys.py
score_inputs: {frequency: 3, earliness: 3}
moments:
  - {page: navigation, act: contacts-tab}
  - {page: contacts, act: contact-actor-id-field}
  - {page: contacts, act: contact-actor-id-lookup}
  - {page: contacts, act: contacts-add-button}
---

# Add a person on the same nest as a contact

## What the person wants

They look up a person on the same nest and add them as a contact.

## Why it matters

Contacts are how people find each other again for messages, shares and events.

## Example

A new member looks up their sister's handle and adds her to their contacts.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
