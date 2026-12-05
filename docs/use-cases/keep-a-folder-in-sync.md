---
id: keep-a-folder-in-sync
title: Keep a folder on my computer in sync
goal: keep a folder on my computer and have the files I put in it kept in my account too
actor: user
users:
  provider-leaver:      {frequency: once, need: required}
  small-business-owner: {frequency: once, need: expected}
  invited-member:       {frequency: once, need: nice}
requires: [claim-a-nest]
features: [folders, local-folder-sync]
journey: tests/e2e-unified/tests/test_use_case_folder_sync_journey.py
score_inputs: {frequency: 1, earliness: 2}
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
  - {page: navigation, act: media-tab}
  - {page: media, see: [media-item-name], kind: content, attention: read}
---

# Keep a folder on my computer in sync

## What the person wants

They make a folder in the app, tie it to a folder on their computer, keep putting files in that folder the way they always have, and find each file among their files in the app.

## Why it matters

A person leaving a large provider had their files kept for them by that provider's desktop program. The move is only worth it if the folder they already work in is kept the same way, with nothing to upload by hand.

## Example

A person makes a folder called "Documents" and ties it to the documents folder on their laptop. They save a letter there from their word processor, and a moment later the letter is among their files in the app.

The path is tui's, because tui is the lead app; it ties a folder by its typed path. linux, windows and macOS tie one too, and also offer a folder picker beside the path. The phone apps and web cannot tie a folder on the device (the binding controls are scoped to the desktop apps and tui), so the journey does not run there.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
