---
id: back-up-my-phones-photos
title: Back up my phone's photos
goal: have the photos I take on my phone kept in my account without doing anything each time
actor: user
users:
  provider-leaver: {frequency: once, need: required}
  parent:          {frequency: once, need: expected}
  invited-member:  {frequency: once, need: nice}
requires: [claim-a-nest]
features: [photo-backup]
journey: tests/e2e-unified/tests/test_use_case_photo_backup_journey.py
score_inputs: {frequency: 1, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[folders]"}
  - {page: folders, act: photo-backup-enable-toggle}
  - {page: navigation, act: media-tab}
  - {page: media, see: [media-item-name], kind: content, attention: read}
---

# Back up my phone's photos

## What the person wants

They turn on photo backup once, on their phone. From then on, the photos in their phone's library show up among their files in the app.

## Why it matters

A person leaving a large provider is most afraid of losing their phone's photos. That provider backed them up without being asked, and a move that leaves them only on the phone is a step back.

## Example

A person opens the app on their phone and turns on photo backup in Settings. A little later, the photos they took last week are among their files.

tui has no device photo library, and neither do the desktop apps or web; only iOS, android and macOS have the photo backup controls. So the path is the phone's, written from iOS: the journey leads on iOS and also runs on android. On macOS the same controls back up the computer's own Photos library, which an ordinary test may not touch, so macOS is walked only in its own opt-in test setup.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
