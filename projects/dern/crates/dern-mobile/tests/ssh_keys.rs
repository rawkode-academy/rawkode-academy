//! The SSH key check the item view runs: Rust reads the key and says
//! whether it is a usable keypair, so the app can warn about the keys the
//! Flutter generator made and offer to replace them.

use std::collections::BTreeMap;

use dern_core::engine::RichItemInput;
use dern_core::generate::{SshKeyOptions, generate_ssh_ed25519, generate_ssh_mldsa44_ed25519};
use dern_core::item::ItemType;
use dern_mobile::{DernClient, SshKeyCheck};

mod common;

use common::{enrolled_with, home_of, key};

fn ssh_key(name: &str, private_key: &str, public_key: &str) -> RichItemInput {
    RichItemInput {
        fields: BTreeMap::from([
            ("privateKey".into(), private_key.into()),
            ("publicKey".into(), public_key.into()),
        ]),
        ..RichItemInput::new(name, ItemType::parse("#SshKey").unwrap())
    }
}

#[tokio::test]
async fn only_a_key_that_signs_for_its_public_key_is_a_keypair() {
    let options = SshKeyOptions::default();
    let good = generate_ssh_mldsa44_ed25519(&options).unwrap();
    let other = generate_ssh_mldsa44_ed25519(&options).unwrap();
    let ed25519 = generate_ssh_ed25519(&options).unwrap();
    // What the Flutter generator stored: an OpenSSH armour around bytes
    // that never were a keypair.
    let never = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
    let dir = tempfile::tempdir().unwrap();
    let vault = enrolled_with(
        dir.path(),
        vec![
            ssh_key("Post-quantum", &good.private_key_pem, &good.public_key),
            ssh_key("Classic", &ed25519.private_key_pem, &ed25519.public_key),
            ssh_key("From Flutter", never, &good.public_key),
            ssh_key("Mismatched", &other.private_key_pem, &good.public_key),
            ssh_key(
                "Legacy RSA",
                "-----BEGIN RSA PRIVATE KEY-----\nAAAA\n",
                "ssh-rsa AAAA",
            ),
        ],
    )
    .await;
    let client = DernClient::new(home_of(&dir));
    let check = |item: &str| client.check_ssh_key(vault.clone(), item.to_owned());

    // Locked: nothing is read.
    assert!(check("Post-quantum").await.is_err());

    client.unlock(key()).await.unwrap();
    assert_eq!(check("Post-quantum").await.unwrap(), SshKeyCheck::Keypair);
    assert_eq!(check("Classic").await.unwrap(), SshKeyCheck::Keypair);
    assert_eq!(
        check("From Flutter").await.unwrap(),
        SshKeyCheck::NotAKeypair
    );
    assert_eq!(check("Mismatched").await.unwrap(), SshKeyCheck::NotAKeypair);
    // What the check cannot judge is never flagged.
    assert_eq!(check("Legacy RSA").await.unwrap(), SshKeyCheck::NotChecked);
    assert_eq!(check("Bank").await.unwrap(), SshKeyCheck::NotChecked);
}
