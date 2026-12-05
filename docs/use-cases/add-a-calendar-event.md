---
id: add-a-calendar-event
title: Add an event to the calendar
goal: put an appointment in my calendar
actor: user
users:
  nest-admin:           {frequency: weekly, need: expected}
  invited-member:       {frequency: weekly, need: expected}
  small-business-owner: {frequency: weekly, need: required}
requires: [claim-a-nest]
features: [calendar-and-events]
journey: tests/e2e-unified/tests/test_events_fresh_account.py
score_inputs: {frequency: 4, earliness: 2}
moments:
  - {page: navigation, act: events-tab}
  - {page: events, act: new-event-btn}
  - {page: events, act: event-summary}
  - {page: events, act: event-dtstart}
  - {page: events, act: event-dtend}
  - {page: events, act: create-event}
---

# Add an event to the calendar

## What the person wants

They add an event with a title, a start and an end to their calendar.

## Why it matters

A calendar is used every week and is one of the first things a person checks works.

## Example

A member adds the dentist appointment on Thursday from ten to eleven.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
