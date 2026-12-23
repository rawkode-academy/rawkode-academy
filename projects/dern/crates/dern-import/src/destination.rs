//! Where the vaults of an import go: into a new vault or an existing one.

use std::collections::{BTreeMap, BTreeSet};

use dern_core::vault::VaultRef;
use dern_core::view::VaultView;

use crate::apply::last_import;
use crate::error::{ImportError, Result};
use crate::model::{ImportBatch, ImportedVault};
use crate::normalize::sanitize_vault_name;

/// Where the items of one source vault go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportDestination {
    /// A new vault with this name, or the source vault's if `None`. If a
    /// vault has that name the new one gets a suffix. It is always new, even
    /// if this import ran before: see [`previous_destination`].
    NewVault(Option<String>),
    /// This existing vault, which must be one [`can_receive_import`] allows.
    Existing(VaultRef),
}

/// Whether an import may be offered `view` as its destination: it belongs to
/// `did`, nobody else can read it, and no revocation or expiry is waiting to
/// be resolved. A shared vault has to be approved explicitly instead (see
/// [`crate::ApplyOptions::allow_shared`]).
#[must_use]
pub fn can_receive_import(view: &VaultView, did: &str) -> bool {
    view.vault.authority() == did
        && view.log.members().len() == 1
        && view.revocation_alerts.is_empty()
        && view.expired_grants.is_empty()
}

/// Renames the vaults of `batch` to the destinations in `choices`, keyed by
/// source vault name, joining those that go to the same one. `views` are the
/// vaults the account `did` can read.
///
/// Returns the existing destinations for
/// [`crate::ApplyOptions::destinations`].
///
/// # Errors
///
/// If `choices` does not cover exactly the vaults of `batch`, or an existing
/// destination may not be used.
pub fn route_import(
    batch: &mut ImportBatch,
    views: &[VaultView],
    did: &str,
    choices: &BTreeMap<String, ImportDestination>,
) -> Result<BTreeMap<String, VaultRef>> {
    let refuse = |detail: String| ImportError::security("vault destination", detail);
    let sources: BTreeSet<&str> = batch.vaults.iter().map(|v| v.name.as_str()).collect();
    if sources.len() != batch.vaults.len()
        || !sources
            .iter()
            .copied()
            .eq(choices.keys().map(String::as_str))
    {
        return Err(refuse(
            "choose one destination for each vault in the import".into(),
        ));
    }

    let mut destinations: BTreeMap<String, VaultRef> = BTreeMap::new();
    let mut taken = BTreeSet::new();
    for choice in choices.values() {
        let ImportDestination::Existing(vref) = choice else {
            continue;
        };
        let view = views
            .iter()
            .find(|v| v.vault == *vref && can_receive_import(v, did))
            .ok_or_else(|| {
                refuse("that vault is shared, unavailable or needs attention first".into())
            })?;
        taken.insert(view.name.to_ascii_lowercase());
        let same_name = destinations
            .iter()
            .any(|(name, other)| name.eq_ignore_ascii_case(&view.name) && other != vref);
        if same_name {
            return Err(refuse(format!(
                "two destinations share the name {:?}; rename one first",
                view.name
            )));
        }
        destinations.insert(view.name.clone(), vref.clone());
    }

    let mut routed: Vec<ImportedVault> = Vec::new();
    for mut vault in std::mem::take(&mut batch.vaults) {
        let name = match &choices[&vault.name] {
            ImportDestination::Existing(vref) => destinations
                .iter()
                .find(|(_, v)| *v == vref)
                .map_or_default(|(name, _)| name.clone()),
            ImportDestination::NewVault(name) => {
                let base = sanitize_vault_name(name.as_ref().unwrap_or(&vault.name));
                let name = first_free_name(&base, views, &taken);
                taken.insert(name.to_ascii_lowercase());
                name
            }
        };
        vault.name.clone_from(&name);
        for item in &mut vault.items {
            item.vault_name.clone_from(&name);
        }
        match routed.iter_mut().find(|v| v.name == name) {
            Some(joined) => joined.items.append(&mut vault.items),
            None => routed.push(vault),
        }
    }
    batch.vaults = routed;
    Ok(destinations)
}

/// The vault the latest earlier import of `source` went into, if the account
/// can still import into it. Choosing it again updates those items.
#[must_use]
pub fn previous_destination<'a>(
    source: &ImportedVault,
    views: &'a [VaultView],
    did: &str,
) -> Option<&'a VaultView> {
    views
        .iter()
        .filter(|v| can_receive_import(v, did))
        .filter_map(|v| Some((last_import(v, source)?, v)))
        .max_by_key(|(time, _)| *time)
        .map(|(_, v)| v)
}

/// The first of `Name`, `Name (imported)`, `Name (imported 2)`... that no
/// vault in `views` has.
#[must_use]
pub fn free_vault_name(name: &str, views: &[VaultView]) -> String {
    first_free_name(name, views, &BTreeSet::new())
}

fn first_free_name(base: &str, views: &[VaultView], taken: &BTreeSet<String>) -> String {
    let mut n = 0usize;
    loop {
        let name = match n {
            0 => base.to_owned(),
            1 => format!("{base} (imported)"),
            n => format!("{base} (imported {n})"),
        };
        n += 1;
        let free = !taken.contains(&name.to_ascii_lowercase())
            && !views.iter().any(|v| v.name.eq_ignore_ascii_case(&name));
        if free {
            return name;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use dern_core::engine::Engine;
    use dern_core::membership::Role;
    use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
    use dern_core::ports::{SpacePolicy, SystemClock};
    use dern_core::vault::VaultRef;
    use dern_core::view::VaultView;

    use super::{ImportDestination, can_receive_import, previous_destination, route_import};
    use crate::model::ImportBatch;
    use crate::onepux::import_1password_csv;
    use crate::{ApplyOptions, ApplyReport, apply_import};

    type TestEngine = Engine<MemoryClient, MemoryTrust, SystemClock>;
    const DID: &str = "did:plc:alice";

    async fn engine() -> TestEngine {
        let net = MemoryNetwork::new();
        Engine::test_account(
            net.client(DID, "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "workstation",
        )
        .await
        .unwrap()
        .0
    }

    async fn views(engine: &TestEngine) -> Vec<VaultView> {
        let mut views = Vec::new();
        for vref in engine.list_vaults().await.unwrap() {
            views.push(engine.open_vault(&vref).await.unwrap());
        }
        views
    }

    fn batch() -> ImportBatch {
        import_1password_csv(
            "Title,Url,Username,Password,Vault,Type\n\
             GitHub,https://github.com,alice,gh-pw,Personal,Login\n\
             Jira,https://jira.example,alice,jira-pw,Work,Login\n",
        )
        .unwrap()
    }

    fn choices(
        personal: ImportDestination,
        work: ImportDestination,
    ) -> BTreeMap<String, ImportDestination> {
        BTreeMap::from([("Personal".to_owned(), personal), ("Work".to_owned(), work)])
    }

    async fn import(
        engine: &TestEngine,
        choices: &BTreeMap<String, ImportDestination>,
    ) -> ApplyReport {
        let mut batch = batch();
        let destinations = route_import(&mut batch, &views(engine).await, DID, choices).unwrap();
        let options = ApplyOptions {
            destinations,
            ..ApplyOptions::default()
        };
        apply_import(engine, &batch, &options).await.unwrap()
    }

    async fn vault_named(engine: &TestEngine, name: &str) -> VaultRef {
        let views = views(engine).await;
        views.iter().find(|v| v.name == name).unwrap().vault.clone()
    }

    #[tokio::test]
    async fn a_new_vault_is_always_new_and_a_rerun_is_offered_the_last_one() {
        let engine = engine().await;
        let new = choices(
            ImportDestination::NewVault(None),
            ImportDestination::NewVault(None),
        );
        let report = import(&engine, &new).await;
        let names: Vec<_> = report
            .created_vaults
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(names, ["Personal (imported)", "Work"]);
        let personal = vault_named(&engine, "Personal").await;
        let view = engine.open_vault(&personal).await.unwrap();
        assert!(view.item("GitHub").is_err());

        // A rerun into the vaults it is offered adds nothing.
        let mut previous = BTreeMap::new();
        for source in &batch().vaults {
            let views = views(&engine).await;
            let vault = previous_destination(source, &views, DID).unwrap();
            assert_ne!(vault.name, "Personal");
            previous.insert(
                source.name.clone(),
                ImportDestination::Existing(vault.vault.clone()),
            );
        }
        let again = import(&engine, &previous).await;
        assert_eq!((again.written_items, again.unchanged_items), (0, 2));

        // Asked for a new vault again, it makes one, under a chosen name.
        let more = choices(
            ImportDestination::NewVault(Some("Second".into())),
            ImportDestination::NewVault(None),
        );
        let report = import(&engine, &more).await;
        let names: Vec<_> = report
            .created_vaults
            .iter()
            .map(|(n, _)| n.as_str())
            .collect();
        assert_eq!(names, ["Second", "Work (imported)"]);
        assert_eq!(report.written_items, 2);
    }

    #[tokio::test]
    async fn several_vaults_can_go_into_one_existing_vault() {
        let engine = engine().await;
        let home = engine
            .create_vault("Home", SpacePolicy::Personal, None)
            .await
            .unwrap();
        let into = || ImportDestination::Existing(home.clone());
        let report = import(&engine, &choices(into(), into())).await;
        assert_eq!(report.created_vaults.len(), 0);
        let view = engine.open_vault(&home).await.unwrap();
        assert!(view.item("GitHub").is_ok() && view.item("Jira").is_ok());
    }

    #[tokio::test]
    async fn shared_vaults_and_incomplete_choices_are_refused() {
        let net = MemoryNetwork::new();
        let account = |did: &'static str| {
            Engine::test_account(
                net.client(did, "x.test"),
                MemoryTrust::default(),
                SystemClock,
                "workstation",
            )
        };
        let engine = account(DID).await.unwrap().0;
        let bob = account("did:plc:bob").await.unwrap().0;
        let team = engine
            .create_vault("Team", SpacePolicy::Members, None)
            .await
            .unwrap();
        let readers = |did: &str| BTreeSet::from([did.to_owned()]);
        engine
            .share_identity_with(&readers("did:plc:bob"))
            .await
            .unwrap();
        bob.share_identity_with(&readers(DID)).await.unwrap();
        let anchor = engine.trust_anchor().await.unwrap();
        bob.confirm_account(&anchor).await.unwrap();
        let anchor = bob.trust_anchor().await.unwrap();
        engine.confirm_account(&anchor).await.unwrap();
        engine
            .share(&team, "did:plc:bob", Role::Writer, None)
            .await
            .unwrap();
        let views = views(&engine).await;
        let shared = views.iter().find(|v| v.vault == team).unwrap();
        assert!(!can_receive_import(shared, DID));
        let into_team = choices(
            ImportDestination::Existing(team),
            ImportDestination::NewVault(None),
        );
        assert!(route_import(&mut batch(), &views, DID, &into_team).is_err());

        let partial = BTreeMap::from([("Work".to_owned(), ImportDestination::NewVault(None))]);
        assert!(route_import(&mut batch(), &views, DID, &partial).is_err());
    }
}
