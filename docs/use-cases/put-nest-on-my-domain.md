---
id: put-nest-on-my-domain
title: Put the nest on my own domain
goal: have our server answer on the web address we own, with a valid certificate
actor: admin
users:
  nest-admin:           {frequency: once, need: required}
  small-business-owner: {frequency: once, need: required}
requires: [claim-a-nest]
features: [admin-dns-and-certificates, certificates-by-themselves]
journey: tests/e2e-unified/tests/test_use_case_admin_journeys.py
score_inputs: {frequency: 1, earliness: 3}
moments:
  - {page: navigation, act: admin-tab}
  - {page: navigation, act: "admin-nav-row[admin-dns]"}
  - {page: admin-dns, act: admin-dns-add-domain-button}
  - {page: admin-dns, act: admin-dns-add-domain-input}
  - {page: admin-dns, act: admin-dns-add-domain-submit-button}
  - {page: admin-dns, see: [admin-dns-domain-name], kind: feedback, attention: glance}
  - {page: admin-dns, see: [admin-dns-record-name, admin-dns-record-type, admin-dns-record-value], kind: content, attention: stay}
  - {page: admin-dns, see: [admin-dns-cert-status], kind: feedback, attention: glance}
---

# Put the nest on my own domain

## What the person wants

As the admin, they add the domain they own to the nest, read the records to enter at their domain's registrar, and see whether the certificate for it is in place.

## Why it matters

A nest on its owner's own domain is what the nest admin came for: their server answering on their own name, with mail addressed there. Until the records are entered nothing outside the nest can find it, so the page must show them in full.

## Example

Someone who runs a nest for their family adds `example.org`, copies the address and mail records into their registrar's control panel, and comes back later to see each record and the certificate read green.

## Status

*Generated from the feature cells and the journey's results; not generated yet.*
