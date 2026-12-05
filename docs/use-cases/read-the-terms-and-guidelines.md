---
id: read-the-terms-and-guidelines
title: Read the terms and content guidelines
goal: read the rules I agree to by using the app
actor: user
users:
  store-reviewer: {frequency: once, need: required}
  invited-member: {frequency: rarely, need: nice}
requires: [claim-a-nest]
features: [terms-and-content-guidelines]
journey: tests/e2e-unified/tests/test_use_case_store_reviewer_journeys.py
score_inputs: {frequency: 1, earliness: 1}
moments:
  - {page: navigation, act: settings-tab}
  - {page: settings, see: [settings-terms-link], kind: content, attention: read}
---

# Read the terms and content guidelines

## What the person wants

They find the terms and content guidelines from inside the app, whenever they want to read them again.

## Why it matters

Every store asks that the terms and the content guidelines be reachable from within the product, and a reviewer looks for them; a member who wonders what is allowed reads the same page. On tui the link sits on the Settings page beside the app's version and shows the address itself, since a terminal opens no browser; the sidebar shells keep the same link on their General page.

## Example

A reviewer checking the store's user-content policy opens Settings and finds the link to the terms and content guidelines beside the version number.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
