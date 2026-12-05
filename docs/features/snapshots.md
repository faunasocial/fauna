---
slug: snapshots
title: Backups: snapshots
section: your data and devices
goal: docs/goal/ui/backups.md § Goal
guide: docs/guides/cloud-backup.md § Snapshots: the time machine on your nest
absences:
  web (outcome 6): "docs/goal/ui/backups.md § Whole-snapshot restore"
  ios (outcome 6): "docs/goal/ui/backups.md § Whole-snapshot restore"
  android (outcome 6): "docs/goal/ui/backups.md § Whole-snapshot restore"
---

## What a user gets

Every folder keeps snapshots on your nest. Browse a snapshot's files, download
a single file exactly as it was, check a snapshot's integrity, prune old ones with a
preview first, recover one you pruned, and see when a folder was last backed up.
Deleting a snapshot for good needs a typed confirmation.

## Coverage contract

Stamped 2026-11-07 at 6a0ded1015.

1. [app] A snapshot lists its files, and the newest one is what "last backed up" reports — `docs/goal/ui/backups.md` § Snapshot-list shape
   - `tests/e2e-unified/tests/test_backups.py::test_snapshot_detail_files_visible`
   - `tests/e2e-unified/tests/test_backups.py::test_last_backed_up_is_the_selected_set_s_newest_snapshot`
   - `tests/e2e-unified/tests/test_backups.py::test_backup_folder_selector_visible`
2. [app] A single file downloads from a snapshot byte for byte — `docs/goal/behavior/backup-restore.md` § 3. Restore: Single File
   - `tests/e2e-unified/tests/test_backups.py::test_snapshot_file_download_button_downloads_sealed_bytes`
   - `tests/e2e-unified/tests/test_backups_download.py::test_download_single_file_bytes_roundtrip`
   - `tests/e2e-unified/tests/test_use_case_backup_journey.py::test_a_person_backs_up_a_folder_and_gets_a_file_back`
3. [app] Prune previews before it deletes, a pruned snapshot can be recovered, and deleting for good needs a typed confirmation — `docs/goal/ui/backups.md` § Snapshot-list shape
   - `tests/e2e-unified/tests/test_backups.py::test_prune_previews_before_it_deletes`
   - `tests/e2e-unified/tests/test_backups.py::test_a_soft_deleted_snapshot_can_be_recovered_from_the_app`
   - `tests/e2e-unified/tests/test_backups.py::test_snapshot_immediate_delete`
   - `tests/e2e-unified/tests/test_backups.py::test_snapshot_delete_button_indexed`
4. [app] An integrity check reports its result without raising an error — `docs/goal/ui/backups.md` § Errors & edge cases
   - `tests/e2e-unified/tests/test_backups.py::test_completed_check_is_a_result_not_an_error`
5. [nest] Your nest lists, prunes within a hard floor, checks and serves snapshots, and never one person's to another — `docs/goal/behavior/backup-restore.md` § 7. Deletion Safety
   - `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_list_folder_scoped`
   - `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_prune_never_crosses_the_hard_floor`
   - `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_check_integrity_folder_scoped_ok`
   - `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_cross_user_snapshot_get_denied`
   - `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_snapshot_get_lists_the_seeded_file`
   - `tests/e2e-unified/tests/api/test_snapshot_create_idempotency.py::test_repeated_create_restore_cycles`
6. [app] Files backed up from a computer restore on it byte for byte — `docs/goal/behavior/backup-restore.md` § Restoring Files
   - `tests/e2e-unified/tests/test_backups.py::test_snapshot_restore_writes_the_whole_tree_byte_identically`
7. [app] You take a snapshot of a folder whenever you want one — `docs/goal/ui/backups.md` § Goal
   - `tests/e2e-unified/tests/test_backups.py::test_snapshot_detail_files_visible`
8. [app] Every snapshot row reads as a snapshot — when it was taken, how many files, how big — newest first — `docs/goal/ui/backups.md` § Snapshot-list shape
   - `tests/e2e-unified/tests/test_backups.py::test_every_snapshot_row_reads_as_a_snapshot_newest_first`
9. [app] A snapshot on its way out says so on its own row: when it will go, and how long you can still get it back — `docs/goal/ui/backups.md` § Snapshot-list shape
   - `tests/e2e-unified/tests/test_backups.py::test_a_snapshot_on_its_way_out_says_so_on_its_own_row`
10. [app] A prune that finds nothing to remove says so, and a folder with no retention set says that instead — `docs/goal/ui/backups.md` § Errors & edge cases
    - `tests/e2e-unified/tests/test_backups.py::test_a_prune_with_nothing_to_remove_says_which_kind_of_nothing`
11. [nest] A snapshot you delete is not gone at once: it waits two days, then stays recoverable for a month before its data can be released — `docs/goal/behavior/backup-restore.md` § 7. Deletion Safety
    - `tests/e2e-unified/tests/api/test_snapshot_deletion_safety.py::test_delete_waits_two_days_then_stays_recoverable_for_a_month`
12. [nest] A folder you changed and then left alone gets a snapshot by itself, with nothing asked of you — `docs/goal/behavior/backup-restore.md` § Automatic Snapshots
    - `tests/e2e-unified/tests/api/test_snapshot_auto_capture.py::test_a_changed_then_quiet_folder_snapshots_itself`
13. [nest] Two snapshots can be compared to see exactly what changed between them — `docs/goal/behavior/backup-restore.md` § Browsing Snapshots
    - `tests/e2e-unified/tests/api/test_snapshot_diff.py::test_diff_reports_added_removed_and_modified`
14. [app] You take a snapshot of your mail, calendar, contacts, posts or conversations from the Backups page, and it is offered for restore on the same page — `docs/goal/ui/backups.md` § Snapshot-list shape
    - `tests/e2e-unified/tests/test_backups.py::test_a_mail_snapshot_taken_from_its_kind_entry_is_offered_for_restore`
    - `tests/e2e-unified/tests/test_backups_conversation_snapshot.py::test_a_conversation_snapshot_taken_from_its_kind_entry_is_offered_for_restore`
15. [nest] A conversation with new messages gets a snapshot by itself, with nothing asked of you — `docs/goal/behavior/backup-restore.md` § 5. Message-kind snapshots
    - `tests/e2e-unified/tests/api/test_snapshot_auto_capture.py::test_a_conversation_with_new_messages_snapshots_itself`
16. [nest] Restoring a posts snapshot brings back the posts it holds and never removes a post you made since — `docs/goal/architecture/message-segment-store.md` § Implementation status today
   - `tests/e2e-unified/tests/api/test_dr_restore.py::test_a_posts_snapshot_restore_adds_its_posts_and_keeps_a_later_one`
17. [app] Delete is offered only on a snapshot that is neither waiting for deletion nor already deleted; and Restore is disabled, with its reason, until a snapshot exists, its kind is ticked and its id is typed again — `docs/goal/ui/backups.md` § Errors & edge cases
    - `tests/e2e-unified/tests/test_backups_offer_only_possible.py::test_restore_and_delete_say_why_until_their_snapshot_allows_them`

## Status

<!-- features-render:begin -->
| App | Status | Stamp |
|---|---|---|
| web | ✅ full | 0.1.5-dev+3b591c2e standalone |
| linux | ✅ full | 0.1.5-dev+3b591c2e standalone |
| windows | ⚠ partial | 0.1.5-dev+3b591c2e standalone |
| macos | ⚠ partial | 0.1.5-dev+3f9f2b95 standalone |
| ios | ✅ full | 0.1.5-dev+3b591c2e standalone |
| android |  no run recorded | |
| tui | ✅ full | 0.1.5-dev+3b591c2e standalone |
| android-kids |  no run recorded | |
| ios-kids |  no run recorded | |

| Outcome | Surface | Witness | Newest outcome |
|---|---|---|---|
| 1 | app | `tests/e2e-unified/tests/test_backups.py::test_snapshot_detail_files_visible` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 1 | app | `tests/e2e-unified/tests/test_backups.py::test_last_backed_up_is_the_selected_set_s_newest_snapshot` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 1 | app | `tests/e2e-unified/tests/test_backups.py::test_backup_folder_selector_visible` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 2 | app | `tests/e2e-unified/tests/test_backups.py::test_snapshot_file_download_button_downloads_sealed_bytes` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 2 | app | `tests/e2e-unified/tests/test_backups_download.py::test_download_single_file_bytes_roundtrip` | linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed |
| 2 | app | `tests/e2e-unified/tests/test_use_case_backup_journey.py::test_a_person_backs_up_a_folder_and_gets_a_file_back` | linux (linux): passed, tui (linux): passed, tui (macos): passed, tui (windows): passed |
| 3 | app | `tests/e2e-unified/tests/test_backups.py::test_prune_previews_before_it_deletes` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 3 | app | `tests/e2e-unified/tests/test_backups.py::test_a_soft_deleted_snapshot_can_be_recovered_from_the_app` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 3 | app | `tests/e2e-unified/tests/test_backups.py::test_snapshot_immediate_delete` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 3 | app | `tests/e2e-unified/tests/test_backups.py::test_snapshot_delete_button_indexed` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 4 | app | `tests/e2e-unified/tests/test_backups.py::test_completed_check_is_a_result_not_an_error` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 5 | nest | `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_list_folder_scoped` | nest (linux): passed |
| 5 | nest | `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_prune_never_crosses_the_hard_floor` | nest (linux): passed |
| 5 | nest | `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_check_integrity_folder_scoped_ok` | nest (linux): passed |
| 5 | nest | `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_cross_user_snapshot_get_denied` | nest (linux): passed |
| 5 | nest | `tests/e2e-unified/tests/api/test_snapshot_backups.py::test_snapshot_get_lists_the_seeded_file` | nest (linux): passed |
| 5 | nest | `tests/e2e-unified/tests/api/test_snapshot_create_idempotency.py::test_repeated_create_restore_cycles` | nest (linux): passed |
| 6 | app | `tests/e2e-unified/tests/test_backups.py::test_snapshot_restore_writes_the_whole_tree_byte_identically` | linux (linux): passed, windows (windows): passed, macos (macos): passed, tui (linux): passed, tui (macos): passed |
| 6 | app | absent by design on web, ios, android, android-kids, ios-kids | — |
| 7 | app | `tests/e2e-unified/tests/test_backups.py::test_snapshot_detail_files_visible` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 8 | app | `tests/e2e-unified/tests/test_backups.py::test_every_snapshot_row_reads_as_a_snapshot_newest_first` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 9 | app | `tests/e2e-unified/tests/test_backups.py::test_a_snapshot_on_its_way_out_says_so_on_its_own_row` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 10 | app | `tests/e2e-unified/tests/test_backups.py::test_a_prune_with_nothing_to_remove_says_which_kind_of_nothing` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 11 | nest | `tests/e2e-unified/tests/api/test_snapshot_deletion_safety.py::test_delete_waits_two_days_then_stays_recoverable_for_a_month` | nest (linux): passed |
| 12 | nest | `tests/e2e-unified/tests/api/test_snapshot_auto_capture.py::test_a_changed_then_quiet_folder_snapshots_itself` | nest (linux): passed |
| 13 | nest | `tests/e2e-unified/tests/api/test_snapshot_diff.py::test_diff_reports_added_removed_and_modified` | nest (linux): passed |
| 14 | app | `tests/e2e-unified/tests/test_backups.py::test_a_mail_snapshot_taken_from_its_kind_entry_is_offered_for_restore` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
| 14 | app | `tests/e2e-unified/tests/test_backups_conversation_snapshot.py::test_a_conversation_snapshot_taken_from_its_kind_entry_is_offered_for_restore` | web (linux): passed, linux (linux): passed, windows (windows): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed |
| 15 | nest | `tests/e2e-unified/tests/api/test_snapshot_auto_capture.py::test_a_conversation_with_new_messages_snapshots_itself` | nest (linux): passed |
| 16 | nest | `tests/e2e-unified/tests/api/test_dr_restore.py::test_a_posts_snapshot_restore_adds_its_posts_and_keeps_a_later_one` | nest (linux): passed |
| 17 | app | `tests/e2e-unified/tests/test_backups_offer_only_possible.py::test_restore_and_delete_say_why_until_their_snapshot_allows_them` — requires `blocked-reason-read` (test harness) (not built: windows) | web (linux): passed, linux (linux): passed, macos (macos): passed, ios (macos): passed, tui (linux): passed, tui (macos): passed |
<!-- features-render:end -->
