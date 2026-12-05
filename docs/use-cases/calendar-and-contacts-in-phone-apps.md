---
id: calendar-and-contacts-in-phone-apps
title: See my calendar and contacts in my phone's own apps
goal: see my calendar and my contacts in the calendar and contacts apps my phone already has
actor: user
users:
  provider-leaver:      {frequency: once, need: required}
  small-business-owner: {frequency: once, need: expected}
  invited-member:       {frequency: once, need: nice}
requires: [turn-mail-on]
features: [calendar-in-standard-apps, contacts-in-standard-apps]
journey: tests/e2e-unified/tests/test_use_case_calendar_contacts_journey.py
score_inputs: {frequency: 1, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[mail-settings]"}
  - {page: mail-settings, act: mail-settings-enabled-toggle}
  - {page: mail-add-credential, act: mail-add-credential-type-selector}
  - {page: mail-add-credential, act: mail-add-credential-name-input}
  - {page: mail-add-credential, see: [mail-add-credential-password-input], kind: content, attention: read}
  - {page: mail-add-credential, act: mail-add-credential-submit-button}
  - {page: mail-settings, see: [mail-settings-mua-caldav-host, mail-settings-mua-caldav-port, mail-settings-mua-username-format], kind: content, attention: read}
---

# See my calendar and contacts in my phone's own apps

## What the person wants

They take the password the app makes for their other apps and note the server, port and username it shows. They enter these in their phone's account settings, and then the phone's own calendar and contacts apps show their calendar and their contacts.

## Why it matters

A person leaving a large provider kept their calendar and contacts in the apps that came with their phone. If those apps cannot reach the new account, their appointments and the people they know stay behind.

## Example

A person turns on their mail in the app and copies the password it makes. On their phone they add an account with the server, port and username the app shows. The phone's calendar then shows the dentist's appointment they put in the app, and a contact they add on the phone shows up in the app too.

The path is tui's, because tui is the lead app. The calendar and contacts servers share one host, port and password, so the page shows the calendar server once and the phone's contacts account uses the same values.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
