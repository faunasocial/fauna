---
id: share-a-folder
title: Share a folder with another person
goal: give someone else access to a folder of my files
actor: user
users:
  nest-admin:           {frequency: monthly, need: expected}
  invited-member:       {frequency: monthly, need: nice}
  small-business-owner: {frequency: weekly, need: required}
requires: [claim-a-nest]
features: [folders, share-a-folder]
journey: tests/e2e-unified/tests/test_folder_cross_nest_share_picker.py
score_inputs: {frequency: 3, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[folders]"}
  - {page: folders, act: folder-add-button}
  - {page: folders, act: wizard-name-input}
  - {page: folders, act: wizard-next-button}
  - {page: folders, act: wizard-next-button}
  - {page: folders, act: wizard-create-button}
  - {page: folders, act: "folder-row[<folder>]"}
  - {page: folders, act: folder-share-button}
  - {page: folders, act: recipient-picker-input}
  - {page: folders, act: folder-share-confirm}
---

# Share a folder with another person

## What the person wants

They make a folder and share it with another person.

## Why it matters

Sharing files with the people around you is a main reason to have a nest of your own.

## Example

A parent makes a folder for holiday photos and shares it with the rest of the family.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
