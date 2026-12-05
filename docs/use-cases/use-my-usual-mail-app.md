---
id: use-my-usual-mail-app
title: Use my usual mail app with the new address
goal: read and send my mail at the new address from the mail program I already use
actor: user
users:
  small-business-owner: {frequency: once, need: required}
  provider-leaver:      {frequency: once, need: expected}
  invited-member:       {frequency: once, need: nice}
requires: [turn-mail-on]
features: [standard-mail-apps, turn-on-mail]
journey: tests/e2e-unified/tests/test_mail_enable_then_mua_round_trip.py
score_inputs: {frequency: 1, earliness: 2}
moments:
  - {page: navigation, act: settings-tab}
  - {page: navigation, act: "settings-nav-row[mail-settings]"}
  - {page: mail-settings, act: mail-settings-enabled-toggle}
  - {page: mail-add-credential, act: mail-add-credential-type-selector}
  - {page: mail-add-credential, act: mail-add-credential-name-input}
  - {page: mail-add-credential, see: [mail-add-credential-password-input], kind: content, attention: read}
  - {page: mail-add-credential, act: mail-add-credential-submit-button}
  - {page: mail-settings, see: [mail-settings-mua-imap-host, mail-settings-mua-imap-port, mail-settings-mua-smtp-host, mail-settings-mua-smtp-port, mail-settings-mua-username-format], kind: content, attention: read}
---

# Use my usual mail app with the new address

## What the person wants

They turn their mail on, take the password the app makes for their mail program, and read off the server names, ports and username their mail program asks for.

## Why it matters

Many owners of a small firm keep the mail program they know; if it cannot be pointed at the new address, the address is no use to them.

## Example

The owner turns on their mail, copies the generated password, and types it with the incoming and outgoing servers the app shows into the mail program on their laptop, which then fetches the firm's mail.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
