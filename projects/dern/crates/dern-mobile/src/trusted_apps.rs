//! Apps the user trusts to name the website they show (S13), beside the
//! browsers `dern-session` has built in.
//!
//! A trusted app can name any site, and so be offered any login: far more
//! than [`DernClient::pin_app_binding`], which allows one app one login.
//! So adding one takes a re-authentication, and an app is known by its
//! package name **and** the one certificate it was signed with when the
//! user chose it. The list is sealed in the keyring and stays on this
//! device: a certificate seen here says nothing about another phone, and
//! nothing that arrives by sync can widen what this one releases. It
//! counts for autofill only, never for passkeys.

use dern_session::browsers::{ChosenBrowser, choose_browser, is_chosen_browser};
use dern_session::reauth::ReauthScope;
use dern_store::{Keyring, StoredTrustedApp};

use crate::{DernClient, DernError, ReauthTicket, Result, locked};

/// An app the user trusts to name the website it shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TrustedApp {
    /// The app's Android package name.
    pub package_name: String,
    /// The SHA-256 digest of its signing certificate when the user chose
    /// it, as 64 lower-case hex digits. An installed app with another
    /// certificate is not trusted.
    pub cert_sha256: String,
}

fn chosen(stored: &[StoredTrustedApp]) -> Vec<ChosenBrowser> {
    stored
        .iter()
        .map(|app| ChosenBrowser {
            package: app.package.clone(),
            cert_sha256: app.cert_sha256.clone(),
        })
        .collect()
}

fn stored(chosen: Vec<ChosenBrowser>) -> Vec<StoredTrustedApp> {
    chosen
        .into_iter()
        .map(|app| StoredTrustedApp {
            package: app.package,
            cert_sha256: app.cert_sha256,
        })
        .collect()
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// The apps the user trusts to name the website they show, in the
    /// order they were chosen. The built-in browsers are not listed. Needs
    /// the app unlocked.
    pub async fn trusted_apps(&self) -> Result<Vec<TrustedApp>> {
        Ok(self
            .chosen_browsers()
            .await?
            .into_iter()
            .map(|app| TrustedApp {
                package_name: app.package,
                cert_sha256: app.cert_sha256,
            })
            .collect())
    }

    /// Whether the user trusts the installed app `package_name`, whose signing
    /// certificates have the digests `cert_sha256s`, to name the website
    /// it shows. A hint for what a sheet offers: a release decides again.
    /// Needs the app unlocked.
    pub async fn is_trusted_app(
        &self,
        package_name: String,
        cert_sha256s: Vec<String>,
    ) -> Result<bool> {
        Ok(is_chosen_browser(
            &self.chosen_browsers().await?,
            &package_name,
            &cert_sha256s,
        ))
    }

    /// Trusts the installed app `package_name`, whose signing certificates have
    /// the digests `cert_sha256s`, to name the website it shows, on this
    /// device, until [`DernClient::untrust_app`]. Autofill then offers and
    /// fills any login saved for a site the app names. Needs `reauth`, a
    /// [`crate::ReauthScope::TrustApp`] ticket. Trusting an app again
    /// replaces its certificate.
    ///
    /// Refused for an app without exactly one certificate Dern can see,
    /// and for a built-in browser's package name, whatever its
    /// certificate. A refusal leaves the ticket unspent.
    pub async fn trust_app(
        &self,
        package_name: String,
        cert_sha256s: Vec<String>,
        reauth: ReauthTicket,
    ) -> Result<()> {
        let generation = self.lock_generation();
        let refused = |e: dern_session::browsers::ChooseRefusal| {
            DernError::new(format!("{package_name} cannot be trusted: {e}"))
        };
        choose_browser(&self.chosen_browsers().await?, &package_name, &cert_sha256s)
            .map_err(refused)?;
        self.redeem_reauth(&reauth, ReauthScope::TrustApp).await?;
        self.update_trusted_apps(generation, {
            let package_name = package_name.clone();
            move |apps| {
                choose_browser(&apps, &package_name, &cert_sha256s)
                    .map_err(|e| DernError::new(format!("{package_name} cannot be trusted: {e}")))
            }
        })
        .await
    }

    /// Stops trusting the app `package_name` to name the website it shows, from
    /// the next fill on. Does nothing for an app that is not trusted.
    /// Needs the app unlocked.
    pub async fn untrust_app(&self, package_name: String) -> Result<()> {
        let generation = self.lock_generation();
        self.update_trusted_apps(generation, move |apps| {
            Ok(apps
                .into_iter()
                .filter(|app| app.package != package_name)
                .collect())
        })
        .await
    }
}

impl DernClient {
    /// The apps the user trusts, for the release rules.
    pub(crate) async fn chosen_browsers(&self) -> Result<Vec<ChosenBrowser>> {
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        Ok(chosen(&unlocked.contents.trusted_apps))
    }

    /// Applies `change` to the sealed list, and to the open one unless a
    /// lock ran since `generation`.
    async fn update_trusted_apps(
        &self,
        generation: u64,
        change: impl FnOnce(Vec<ChosenBrowser>) -> Result<Vec<ChosenBrowser>> + Send + 'static,
    ) -> Result<()> {
        if self.unlocked_guard().await.is_none() {
            return Err(locked());
        }
        let protection = self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .clone()
            .ok_or_else(locked)?;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let path = self.keyring_path();
        let protector = protection.protector()?;
        let apps = tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector).update(|contents| {
                Ok(change(chosen(&contents.trusted_apps)).map(|apps| {
                    contents.trusted_apps = stored(apps);
                    contents.trusted_apps.clone()
                }))
            })
        })
        .await
        .map_err(|e| DernError::new(format!("keyring update task failed: {e}")))???;
        let mut guard = self.unlocked.lock().await;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let unlocked = guard.as_mut().ok_or_else(locked)?;
        unlocked.contents.trusted_apps = apps;
        Ok(())
    }
}
