// The mail-import wizard's snapshot-driven Source drafts, kept out of the
// component so a Deno test can pin them (`MailImportSection.svelte` is the only
// caller; tui's twin is `settings::apply_mail_import_snapshot`). The wizard's
// controls (Pause / Resume / Restart / Cancel, Dismiss, Forget) paint from the
// shared snapshot answers, not from anything here
// (`mail-possibility-contract.test.ts`).

export interface RememberedSourceSnapshot {
  source_remembered: boolean;
  host: string;
  port: number;
  username: string;
}

export interface SourceDrafts {
  host: string;
  port: string;
  username: string;
  /** True when the drafts were just emptied by a landed Forget: the typed
   *  password goes with them. */
  clearPassword: boolean;
  /** The new `draftsSeeded` flag. */
  seeded: boolean;
}

/** What the Source drafts become after a snapshot (`mailbox-migration.md`
 *  § Credential handling → *The remembered source*): filled from the
 *  remembered source once per visit and only while the username draft is
 *  empty — never over what the user typed — and emptied when the user's Forget
 *  lands. `null` means leave the drafts alone. */
export function nextSourceDrafts(
  snap: RememberedSourceSnapshot,
  usernameEmpty: boolean,
  seeded: boolean,
  wasRemembered: boolean,
): SourceDrafts | null {
  if (snap.source_remembered && !seeded && usernameEmpty) {
    return {
      host: snap.host,
      port: String(snap.port),
      username: snap.username,
      clearPassword: false,
      seeded: true,
    };
  }
  if (wasRemembered && !snap.source_remembered) {
    return { host: '', port: '', username: '', clearPassword: true, seeded };
  }
  return null;
}
