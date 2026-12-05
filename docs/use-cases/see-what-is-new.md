---
id: see-what-is-new
title: See what is new
goal: find out what has happened since I last looked
actor: user
users:
  nest-admin:         {frequency: daily, need: expected}
  invited-member:     {frequency: daily, need: expected}
  atproto-enthusiast: {frequency: daily, need: expected}
requires: [claim-a-nest]
features: [notifications]
journey: tests/e2e-unified/tests/test_notifications_localized_body.py
score_inputs: {frequency: 5, earliness: 3}
moments:
  - {page: navigation, act: notifications-tab}
  - {page: notifications, see: [notification-count-badge], kind: trigger, attention: glance}
  - {page: notifications, see: [notification-item], kind: content, attention: read}
---

# See what is new

## What the person wants

They open their notifications and read what has happened: who liked a post, who replied, how many of them they have not seen yet.

## Why it matters

Coming back to the app starts with what changed while the person was away; if that is not there in their own language, they have to hunt for it page by page.

## Example

After a day away, a member opens their notifications, sees three unread, and reads that a friend liked their post.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
