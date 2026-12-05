---
id: see-todays-events
title: See today's events
goal: see what is on my calendar today
actor: user
users:
  nest-admin:           {frequency: weekly, need: nice}
  invited-member:       {frequency: weekly, need: nice}
  small-business-owner: {frequency: daily, need: expected}
  provider-leaver:      {frequency: weekly, need: expected}
requires: [claim-a-nest]
features: [calendar-and-events]
journey: tests/e2e-unified/tests/test_events.py
score_inputs: {frequency: 4, earliness: 2}
moments:
  - {page: navigation, act: events-tab}
  - {page: events, act: calendar-view-day}
  - {page: events, see: [calendar-event-block], kind: content, attention: stay}
---

# See today's events

## What the person wants

They open their calendar on today and see what is on it, each event in its place in the day.

## Why it matters

A calendar is looked at far more often than it is written to; the day's view is where a person checks what comes next.

## Example

At nine, the owner of a small firm opens today's calendar and sees the supplier call at ten and two meetings that overlap after lunch, side by side.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
