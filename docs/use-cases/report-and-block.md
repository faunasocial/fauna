---
id: report-and-block
title: Report someone and block them
goal: stop someone bothering me and tell the people in charge
actor: user
users:
  store-reviewer:      {frequency: once, need: required}
  invited-member:      {frequency: rarely, need: expected}
  community-organiser: {frequency: rarely, need: required}
requires: [claim-a-nest]
features: [report-abuse]
journey: tests/e2e-unified/tests/test_abuse_reporting.py
score_inputs: {frequency: 2, earliness: 1}
moments:
  - {page: feed, act: "feed-post-actions-button[<post>]"}
  - {page: feed, act: feed-post-report-button}
  - {page: feed, act: report-reason-select}
  - {page: feed, act: report-block-author-checkbox}
  - {page: feed, act: report-submit-button}
---

# Report someone and block them

## What the person wants

They report a post and block the person who wrote it.

## Why it matters

A person must be able to protect themselves when something is wrong, and every store asks for it.

## Example

A member reports an abusive post, picks the reason, ticks the box to block its author, and sends the report.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
