//! The window before a successor's mail burn — the unattended steps stand down.
//!
//! Authority: `docs/goal/behavior/mail-credentials.md` § Rotation and recovery
//! → *Succession* ("The window before the burn is held shut by the nest's own
//! word") + `docs/goal/behavior/succession-aftermath.md` § Re-key scope (the
//! MSEK row).
//!
//! What this pin guards: a successor's custody holds the predecessor's MSEK and
//! live credential rows while the nest holds no registration for the new actor.
//! Read as a lost mailbox, the connect-time steps would provision the mail plane
//! under the successor from the predecessor's material, and the predecessor's
//! seed holder — who holds every credential secret — would authenticate as the
//! successor until the burn.

use fauna_client_mail_settings::testing::{FakeMailStore, FakeNestClient};
use fauna_client_mail_settings::{
    CredentialKind, MailBurnOutcome, MailSettingsAction, MailSettingsMachine, SecretBytes,
    burn_mail_after_succession,
};
use fauna_core::identity::ActorId;

mod common;

const PREDECESSOR: ActorId = ActorId([0x77; 32]);

async fn enable_mail_with(machine: &MailSettingsMachine, name: &str, secret: u8) {
    machine
        .dispatch(MailSettingsAction::EnableMail {
            display_name: name.into(),
            kind: CredentialKind::OAuthBearer,
            secret: SecretBytes::from(vec![secret; 32]),
        })
        .await
        .unwrap();
}

async fn add_credential(machine: &MailSettingsMachine, name: &str, secret: u8) {
    machine
        .dispatch(MailSettingsAction::AddCredential {
            display_name: name.into(),
            kind: CredentialKind::OAuthBearer,
            secret: SecretBytes::from(vec![secret; 32]),
        })
        .await
        .unwrap();
}

/// A predecessor-era two-credential email mailbox, then the succession: the
/// same custody (the successor's device holds the predecessor's rows) beside
/// a nest that holds nothing for the successor actor and attests it a
/// successor — the reply's `succession_pending`.
async fn a_successor_before_its_burn() -> (MailSettingsMachine, FakeNestClient, FakeMailStore) {
    let (predecessor, _its_nest, mail) = common::build();
    enable_mail_with(&predecessor, "default", 0xAA).await;
    add_credential(&predecessor, "iPhone", 0xBB).await;
    let nest = FakeNestClient::new();
    nest.state().succession_new_actor = true;
    let successor = common::machine_over(&nest, &mail);
    (successor, nest, mail)
}

/// Nothing of the mail plane was provisioned on `nest`.
fn assert_nothing_provisioned(nest: &FakeNestClient, when: &str) {
    let s = nest.state();
    assert!(
        s.provision_submission_token.is_empty(),
        "{when}: a submission token was minted for a predecessor-era credential"
    );
    assert!(
        s.provision_wrapped_mls.is_empty(),
        "{when}: the predecessor's MSEK was wrapped under a credential its seed holder knows"
    );
    assert!(
        s.provision_recipient_pubkey.is_empty(),
        "{when}: a key derived from the predecessor's MSEK was registered for the successor"
    );
    assert!(
        s.provision_mls_snapshot.is_empty(),
        "{when}: a snapshot was sealed under the predecessor's MSEK"
    );
    assert!(
        s.set_actor_mail_enabled.is_empty(),
        "{when}: the per-actor mail flag was set"
    );
}

/// **The window before the burn does not leak** (`mail-credentials.md`
/// § Rotation and recovery → *Succession*, "degraded but not leaking"). A
/// successor's custody holds the predecessor's MSEK and live credential rows
/// naming a generation while the nest holds no registration for the new
/// actor — the lost-mailbox reading, word for word. Read as one, the
/// connect-time refresh re-minted the predecessor-era credentials'
/// submission tokens, re-wrapped the MSEK under each and registered
/// `derive(MSEK_old)` under the successor, all before the store-ready burn:
/// the predecessor's seed holder, who holds every credential secret, then
/// authenticated as the successor. The nest attests the successor, and every
/// unattended step stands down on that word; the burn's rotation is what
/// registers it.
#[tokio::test]
async fn a_successors_unattended_steps_provision_nothing_before_its_burn() {
    let (successor, nest, mail) = a_successor_before_its_burn().await;
    let stolen_msek = mail.current().msek.unwrap();
    let generations = |mail: &FakeMailStore| -> Vec<_> {
        mail.current()
            .credentials
            .iter()
            .map(|c| (c.credential_id.clone(), c.wrapped_under))
            .collect()
    };
    let before = generations(&mail);

    successor
        .refresh_epoch_schedule()
        .await
        .expect("the connect-time refresh stands down, it does not fail");
    assert_nothing_provisioned(&nest, "after the connect-time refresh");

    assert!(
        !successor.restore_lost_mailbox().await.unwrap(),
        "the mail page's hydrate door reads a successor, never a lost mailbox"
    );
    assert_nothing_provisioned(&nest, "after the hydrate's restore");

    assert!(
        !successor.restore_mailbox_at_claim(true).await.unwrap(),
        "the claim-time door restores nothing for a successor"
    );
    assert_nothing_provisioned(&nest, "after the claim-time restore");

    let far_future = fauna_client_mail_settings::token_refresh::now_secs() + 10 * 365 * 86_400;
    assert_eq!(
        successor
            .refresh_submission_tokens(far_future)
            .await
            .unwrap(),
        0,
        "no submission token is re-minted for a predecessor-era credential"
    );
    assert_nothing_provisioned(&nest, "after the submission-token refresh");
    assert_eq!(
        generations(&mail),
        before,
        "the custody's rows are left exactly as the burn expects them"
    );

    // The burn is what ends the window: a key the predecessor never saw, and
    // nothing wrapped under a credential its seed holder knows.
    let outcome = burn_mail_after_succession(&successor, &[PREDECESSOR])
        .await
        .unwrap();
    assert_eq!(outcome, MailBurnOutcome::Burned { credentials: 2 });
    let fresh_msek = mail.current().msek.unwrap();
    assert_ne!(fresh_msek, stolen_msek);
    let (_, stolen_pubkey) = fauna_mls::wrapped_blob::derive_recipient_hpke_keypair(&stolen_msek);
    let (_, fresh_pubkey) = fauna_mls::wrapped_blob::derive_recipient_hpke_keypair(&fresh_msek);
    {
        let s = nest.state();
        assert!(
            s.provision_recipient_pubkey
                .iter()
                .all(|r| r.1 != stolen_pubkey),
            "the predecessor's key was never registered under the successor"
        );
        assert_eq!(s.provision_recipient_pubkey.last().unwrap().1, fresh_pubkey);
        assert!(s.provision_wrapped_mls.is_empty());
        assert!(s.provision_submission_token.is_empty());
    }

    // Registered, the successor is an ordinary account again: its connects
    // re-seal under its own key.
    successor.refresh_epoch_schedule().await.unwrap();
    assert_eq!(
        nest.state().provision_recipient_pubkey.last().unwrap().1,
        fresh_pubkey
    );
}
