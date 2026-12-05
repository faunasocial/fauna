---
id: back-up-and-restore
title: Back up a folder and get a file back from the backup
goal: keep a copy of my files and get one back when I need it
actor: user
users:
  nest-admin:      {frequency: rarely, need: expected}
  invited-member:  {frequency: rarely, need: nice}
  provider-leaver: {frequency: rarely, need: required}
requires: [claim-a-nest]
features: [folders, snapshots]
journey: tests/e2e-unified/tests/test_use_case_backup_journey.py
score_inputs: {frequency: 2, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[folders]"}
  - {page: folders, act: folder-add-button}
  - {page: folders, act: wizard-name-input}
  - {page: folders, act: wizard-next-button}
  - {page: folders, act: wizard-next-button}
  - {page: folders, act: wizard-create-button}
  - {page: folders, act: "folder-row[<folder>]"}
  - {page: folders, act: folder-location-path-input}
  - {page: folders, act: folder-location-add-button}
  - {page: navigation, act: backups-tab}
  - {page: backups, act: backup-folder-selector}
  - {page: backups, act: snapshot-create-button}
  - {page: backups, act: "snapshot-item[<snapshot>]"}
  - {page: backups, act: "snapshot-file-download-button[<file>]"}
---

# Back up a folder and get a file back from the backup

## What the person wants

They back up a folder and later get a file back from that backup.

## Why it matters

A backup is only worth something when a file can be got back from it.

## Example

A member backs up their documents folder, and a month later downloads last week's version of a spreadsheet they overwrote.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
