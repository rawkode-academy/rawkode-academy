//! Releasing secrets to whoever asked for them: the Android autofill
//! service, process-text and the credential provider, and the iOS
//! credential provider extension.
//!
//! Every release is bound to its target (S13). The client describes the
//! caller as the platform verified it ([`AutofillTarget`]); Rust decides
//! from the package and certificate digests whether the caller is a
//! trusted browser that may name a web page, built in or chosen by the
//! user on this device (`trusted_apps`), matches the item against the
//! target with the same rules the suggestion list used
//! ([`dern_session::autofill`]), and refuses a secret that does not fit
//! unless the user confirmed it ([`OverrideConfirmation`]). A release that
//! relied on a confirmation is recorded ([`AutofillOverride`]).

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use dern_session::autofill::{
    self as rules, AutofillTarget as Target, LoginUrls, OverrideConfirmation as Confirmation,
    Refusal, UrlBinding,
};
use dern_session::browsers::{ChosenBrowser, is_chosen_browser, is_trusted_autofill_browser};
use dern_session::fields::is_unrevealable;
use zeroize::Zeroizing;

use crate::items::{RichItemInput, UrlBindingEntry, parse_url_mode};
use crate::{DernClient, DernError, ItemDetail, ItemField, Result, TotpCode, totp_now};

/// Fields that can hold a login's user name, in order of preference.
const USERNAME_FIELDS: [&str; 3] = ["username", "email", "user"];

/// The most override records kept.
const MAX_OVERRIDE_RECORDS: usize = 100;

/// What a masked value looks like in a field list.
const MASK: &str = "••••••••";

/// How an iOS service identifier names the site.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServiceIdentifierKind {
    /// A domain name, such as `example.com`.
    Domain,
    /// A URL, such as `https://example.com/login`.
    Url,
}

/// An `ASCredentialServiceIdentifier` the system gave the iOS credential
/// provider extension, which it verified against the requesting app's
/// associated domains or the browser's page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServiceIdentifier {
    /// The identifier.
    pub identifier: String,
    /// Whether it is a domain or a URL.
    pub kind: ServiceIdentifierKind,
}

/// Who asked for a secret, as the platform reported and verified it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AutofillTarget {
    /// The web page's domain (Android `ViewNode.webDomain`, or the origin
    /// a credential request named). Used only when the caller is a trusted
    /// browser, built in or chosen by the user; any other app that names a
    /// page is treated as itself.
    pub web_domain: Option<String>,
    /// The web page's scheme, `https` or `http`.
    pub web_scheme: Option<String>,
    /// The calling app's package name.
    pub app_package: Option<String>,
    /// The SHA-256 digests of the calling app's signing certificates, as
    /// the platform reported them.
    pub app_cert_sha256s: Vec<String>,
    /// Android's `Build.TYPE` (`user`, `userdebug` or `eng`): test-key
    /// browser signatures count only on `userdebug`.
    pub android_build_type: Option<String>,
    /// On iOS, the service identifiers of the request. When any is given,
    /// the Android fields are ignored.
    pub service_identifiers: Vec<ServiceIdentifier>,
}

/// A confirmation the user gave before a secret that does not fit the
/// target is released.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum OverrideConfirmation {
    /// The user picked this item by hand for the app or site in front of
    /// them and confirmed filling it there.
    ManualFill,
    /// The user confirmed returning the value to the app that asked
    /// through process-text, which has no verified target.
    ProcessText,
    /// The user confirmed filling a payment card into a page served over
    /// plain `http`.
    InsecurePage,
}

impl From<OverrideConfirmation> for Confirmation {
    fn from(value: OverrideConfirmation) -> Self {
        match value {
            OverrideConfirmation::ManualFill => Self::ManualFill,
            OverrideConfirmation::ProcessText => Self::ProcessText,
            OverrideConfirmation::InsecurePage => Self::InsecurePage,
        }
    }
}

/// A payment card's details for filling.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct CardFill {
    /// The cardholder.
    pub holder: Option<String>,
    /// The card number.
    pub number: Option<String>,
    /// The expiry, as stored (such as `MM/YY`).
    pub expiry: Option<String>,
    /// The security code.
    pub cvc: Option<String>,
}

impl std::fmt::Debug for CardFill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CardFill").finish_non_exhaustive()
    }
}

/// An identity's details for filling: an address, a passport or a
/// driving licence.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct IdentityFill {
    /// First or given names.
    pub first_name: Option<String>,
    /// Last name or surname.
    pub last_name: Option<String>,
    /// The full name: first and last joined, else the item's `name` field.
    pub full_name: Option<String>,
    /// Email address.
    pub email: Option<String>,
    /// Phone number.
    pub phone: Option<String>,
    /// Street address.
    pub street: Option<String>,
    /// City.
    pub city: Option<String>,
    /// Region or state.
    pub region: Option<String>,
    /// Postal code.
    pub postal_code: Option<String>,
    /// Country.
    pub country: Option<String>,
    /// Date of birth.
    pub birth_date: Option<String>,
    /// Company.
    pub company: Option<String>,
    /// A passport's or licence's number.
    pub document_number: Option<String>,
    /// A passport's or licence's expiry.
    pub document_expiry: Option<String>,
}

impl std::fmt::Debug for IdentityFill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentityFill").finish_non_exhaustive()
    }
}

/// What may be filled from one item into the target that asked.
#[derive(Clone, PartialEq, Eq, uniffi::Record)]
pub struct FillCredential {
    /// The vault the item was read from.
    pub vault: String,
    /// The item's name.
    pub name: String,
    /// Its type, such as `#Login`.
    pub kind: String,
    /// A login's user name.
    pub username: Option<String>,
    /// A login's password.
    pub password: Option<String>,
    /// A login's current one-time code, when it has a TOTP secret. The
    /// secret itself never leaves Rust.
    pub totp: Option<TotpCode>,
    /// A payment card's details.
    pub card: Option<CardFill>,
    /// An identity's details.
    pub identity: Option<IdentityFill>,
    /// The confirmation this release relied on, which was recorded; `None`
    /// when the item fits the target.
    pub confirmation: Option<OverrideConfirmation>,
}

impl std::fmt::Debug for FillCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FillCredential")
            .field("vault", &self.vault)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("confirmation", &self.confirmation)
            .finish_non_exhaustive()
    }
}

/// A field of an item the user can pick to fill or return by hand,
/// without its value.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FillFieldChoice {
    /// Names the field for [`DernClient::autofill_fill_field`].
    pub id: String,
    /// The label to show.
    pub label: String,
    /// The value's first line, or a mask when it is secret.
    pub preview: String,
    /// Whether the value is secret: it is released only to a target the
    /// item fits, or after a confirmation.
    pub sensitive: bool,
}

/// A release that relied on the user's confirmation.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AutofillOverride {
    /// The vault the item was read from.
    pub vault: String,
    /// The item's name.
    pub item: String,
    /// The target as the user saw it: a page's origin, an app's package,
    /// or empty with no verified target.
    pub target: String,
    /// The confirmation.
    pub confirmation: OverrideConfirmation,
    /// When, in Unix seconds.
    pub at: u64,
}

/// The overrides this process recorded since the last lock, newest last,
/// each with the DID of the account whose item it released.
#[derive(Default)]
pub(crate) struct OverrideLog {
    entries: VecDeque<(String, AutofillOverride)>,
}

impl OverrideLog {
    fn push(&mut self, did: String, entry: AutofillOverride) {
        if self.entries.len() == MAX_OVERRIDE_RECORDS {
            self.entries.pop_front();
        }
        self.entries.push_back((did, entry));
    }

    /// The records of the account `did`.
    fn of_account(&self, did: &str) -> Vec<AutofillOverride> {
        self.entries
            .iter()
            .filter(|(owner, _)| owner == did)
            .map(|(_, entry)| entry.clone())
            .collect()
    }

    /// Forgets every record; every lock and wipe does this.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

impl AutofillTarget {
    /// The targets the request names: each iOS service identifier, or the
    /// page a trusted browser shows, or else the calling app. Empty when
    /// none is usable. `chosen` are the apps the user trusts as browsers.
    fn targets(&self, chosen: &[ChosenBrowser]) -> Vec<Target> {
        if !self.service_identifiers.is_empty() {
            return self
                .service_identifiers
                .iter()
                .filter_map(|service| match service.kind {
                    ServiceIdentifierKind::Domain => {
                        Target::from_request(Some(&service.identifier), Some("https"), None, &[])
                    }
                    ServiceIdentifierKind::Url => {
                        Target::from_request(Some(&service.identifier), None, None, &[])
                    }
                })
                .collect();
        }
        let package = self
            .app_package
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        let names_page = self
            .web_domain
            .as_deref()
            .is_some_and(|d| !d.trim().is_empty());
        let trusted_browser = package.is_some_and(|package| {
            is_trusted_autofill_browser(
                package,
                &self.app_cert_sha256s,
                self.android_build_type.as_deref(),
            ) || is_chosen_browser(chosen, package, &self.app_cert_sha256s)
        });
        let target = if names_page && trusted_browser {
            Target::from_request(
                self.web_domain.as_deref(),
                self.web_scheme.as_deref(),
                None,
                &[],
            )
        } else {
            // An app that names a page but is not a trusted browser is only
            // itself.
            Target::from_request(None, None, package, &self.app_cert_sha256s)
        };
        target.into_iter().collect()
    }
}

/// Runs `rule` for each target and passes when any passes; with no target
/// it runs once with none.
fn check_targets(
    targets: &[Target],
    rule: impl Fn(Option<&Target>) -> std::result::Result<(), Refusal>,
) -> std::result::Result<(), Refusal> {
    if targets.is_empty() {
        return rule(None);
    }
    let mut refusal = None;
    for target in targets {
        match rule(Some(target)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                refusal.get_or_insert(e);
            }
        }
    }
    Err(refusal.unwrap_or(Refusal::NoTarget))
}

/// Applies `rule` with the user's `confirmation`; returns the
/// confirmation when the release needed it, `None` when the item fits
/// without one.
fn check_release(
    targets: &[Target],
    confirmation: Option<OverrideConfirmation>,
    rule: impl Fn(Option<&Target>, Option<Confirmation>) -> std::result::Result<(), Refusal>,
) -> Result<Option<OverrideConfirmation>> {
    if check_targets(targets, |t| rule(t, None)).is_ok() {
        return Ok(None);
    }
    let Some(confirmation) = confirmation else {
        return Err(refused(
            check_targets(targets, |t| rule(t, None)).unwrap_err(),
        ));
    };
    check_targets(targets, |t| rule(t, Some(confirmation.into()))).map_err(refused)?;
    Ok(Some(confirmation))
}

/// What kind of secret an item holds, for the release rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Login,
    Card,
    Identity,
}

fn class_of(kind: &str) -> Class {
    match kind {
        "#CreditCard" => Class::Card,
        "#Identity" | "#Passport" | "#DrivingLicence" => Class::Identity,
        _ => Class::Login,
    }
}

/// The value of the field `key`, if it is not blank.
fn field<'a>(detail: &'a ItemDetail, key: &str) -> Option<&'a str> {
    detail
        .fields
        .iter()
        .find(|f| f.key == key)
        .map(|f| f.value.as_str())
        .filter(|v| !v.trim().is_empty())
}

fn owned(value: Option<&str>) -> Option<String> {
    value.map(str::to_owned)
}

/// Runs `check` on the item's addresses with the login rules.
fn with_item_urls<T>(detail: &ItemDetail, check: impl FnOnce(&LoginUrls<'_>) -> T) -> T {
    let bindings: Vec<UrlBinding<'_>> = detail
        .urls
        .iter()
        .map(|b| UrlBinding {
            url: &b.url,
            mode: parse_url_mode(&b.mode).ok(),
        })
        .collect();
    check(&LoginUrls {
        primary: field(detail, "url"),
        bindings: &bindings,
    })
}

/// The release rule for a whole item.
fn item_rule(
    detail: &ItemDetail,
    target: Option<&Target>,
    confirmation: Option<Confirmation>,
) -> std::result::Result<(), Refusal> {
    match class_of(&detail.kind) {
        Class::Card => rules::card_release_allowed(target, confirmation),
        Class::Identity => rules::identity_release_allowed(target, confirmation),
        Class::Login => with_item_urls(detail, |login| {
            rules::release_allowed(login, target, confirmation)
        }),
    }
}

/// The release rule for one secret field picked by hand: the login rules
/// on the item's addresses, whatever its type.
fn field_rule(
    detail: &ItemDetail,
    target: Option<&Target>,
    confirmation: Option<Confirmation>,
) -> std::result::Result<(), Refusal> {
    with_item_urls(detail, |login| {
        rules::release_allowed(login, target, confirmation)
    })
}

/// The item's TOTP secret: its `totp` field, else its first custom field
/// of kind `totp`.
fn totp_secret(detail: &ItemDetail) -> Option<Zeroizing<String>> {
    field(detail, "totp")
        .or_else(|| {
            detail
                .sections
                .iter()
                .flat_map(|s| &s.fields)
                .find(|f| f.kind == "totp" && !f.value.trim().is_empty())
                .map(|f| f.value.as_str())
        })
        .map(|s| Zeroizing::new(s.to_owned()))
}

fn current_code(detail: &ItemDetail) -> Result<Option<TotpCode>> {
    totp_secret(detail)
        .map(|secret| totp_now((*secret).clone()))
        .transpose()
}

fn login_fill(detail: &ItemDetail) -> Result<(Option<String>, Option<String>, Option<TotpCode>)> {
    let username = USERNAME_FIELDS
        .iter()
        .find_map(|key| field(detail, key))
        .map(str::to_owned);
    let password = owned(field(detail, "password"));
    // A malformed secret fills no code rather than failing the fill.
    let totp = current_code(detail).ok().flatten();
    if password.is_none() && totp.is_none() {
        return Err(DernError::new(format!(
            "{} has no password or one-time code to fill",
            detail.name
        )));
    }
    Ok((username, password, totp))
}

fn card_fill(detail: &ItemDetail) -> CardFill {
    CardFill {
        holder: owned(field(detail, "holder")),
        number: owned(field(detail, "number")),
        expiry: owned(field(detail, "expiry")),
        cvc: owned(field(detail, "cvc")),
    }
}

fn identity_fill(detail: &ItemDetail) -> IdentityFill {
    let first_name = owned(field(detail, "firstName").or_else(|| field(detail, "givenNames")));
    let last_name = owned(field(detail, "lastName").or_else(|| field(detail, "surname")));
    let joined: Vec<&str> = [first_name.as_deref(), last_name.as_deref()]
        .into_iter()
        .flatten()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let full_name = if joined.is_empty() {
        owned(field(detail, "name"))
    } else {
        Some(joined.join(" "))
    };
    IdentityFill {
        first_name,
        last_name,
        full_name,
        email: owned(field(detail, "email")),
        phone: owned(field(detail, "phone")),
        street: owned(field(detail, "street")),
        city: owned(field(detail, "city")),
        region: owned(field(detail, "region")),
        postal_code: owned(field(detail, "postalCode")),
        country: owned(field(detail, "country")),
        birth_date: owned(field(detail, "birthDate").or_else(|| field(detail, "dateOfBirth"))),
        company: owned(field(detail, "company")),
        document_number: owned(field(detail, "number")),
        document_expiry: owned(field(detail, "expires")),
    }
}

/// One field the user can pick, with its value.
struct PickableField {
    choice: FillFieldChoice,
    value: Zeroizing<String>,
    totp: bool,
}

fn preview(value: &str) -> String {
    let first = value.lines().next().unwrap_or_default().trim();
    if first.chars().count() > 60 {
        let mut short: String = first.chars().take(57).collect();
        short.push('…');
        short
    } else {
        first.to_owned()
    }
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn cannot_allow(refusal: rules::PinRefusal) -> DernError {
    DernError::new(refusal.to_string())
}

fn refused(refusal: Refusal) -> DernError {
    DernError::new(format!("not filled: {refusal}"))
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// What may be filled from the item `item` in `vault` into `target`:
    /// a login's user name, password and current one-time code, a card's
    /// details or an identity's. The release is bound to the target: a
    /// login must fit it by the rules the suggestions used, a card needs a
    /// verified target (and `InsecurePage` for an `http` page), an
    /// identity needs a verified target; anything else needs the user's
    /// `confirmation`, which is then recorded. A lock while it runs fails
    /// it with the locked error.
    pub async fn autofill_fill(
        &self,
        vault: String,
        item: String,
        target: AutofillTarget,
        confirmation: Option<OverrideConfirmation>,
    ) -> Result<FillCredential> {
        let started = self.lock_generation.start();
        let fill = self.fill_item(&vault, &item, &target, confirmation).await;
        self.release(started, fill).await
    }

    /// The fields of the item `item` in `vault` the user can pick to fill
    /// or return by hand, without their values: a secret shows only a
    /// mask. A passkey's private key is never listed.
    pub async fn autofill_fields(
        &self,
        vault: String,
        item: String,
    ) -> Result<Vec<FillFieldChoice>> {
        let started = self.lock_generation.start();
        let fields = async {
            let detail = self.item_detail(&vault, &item).await?;
            Ok(self
                .pickable_fields(&detail)
                .await
                .into_iter()
                .map(|f| f.choice)
                .collect())
        }
        .await;
        self.release(started, fields).await
    }

    /// The value of the field `field` (an id from
    /// [`DernClient::autofill_fields`]) of the item `item`, to fill into or
    /// return to `target` (`None` when the caller is unknown, as for
    /// process-text from an app Android does not name). A one-time code
    /// field gives its current code. A secret value is released only when
    /// the item's addresses fit the target, or after the user's
    /// `confirmation` (`ManualFill`, or `ProcessText` for process-text),
    /// which is then recorded.
    pub async fn autofill_fill_field(
        &self,
        vault: String,
        item: String,
        field: String,
        target: Option<AutofillTarget>,
        confirmation: Option<OverrideConfirmation>,
    ) -> Result<String> {
        let started = self.lock_generation.start();
        let value = self
            .fill_field(&vault, &item, &field, target.as_ref(), confirmation)
            .await;
        self.release(started, value).await
    }

    /// Copies the field `field` (an id from [`DernClient::autofill_fields`])
    /// of the item `item` in `vault` for `target`, with the release rule of
    /// [`DernClient::autofill_fill_field`] and the clipboard policy of
    /// [`DernClient::copy_item_field`]: a secret value is copied only when
    /// the item's addresses fit the target, or after the user's
    /// `confirmation`, which is then recorded, and is written sensitive and
    /// wiped after Rust's TTL and on lock. The value never reaches the app,
    /// which shows the returned status. A lock that lands while it runs
    /// fails it with the locked error and copies nothing. Needs a
    /// registered [`crate::ClipboardSink`].
    pub async fn autofill_copy_field(
        &self,
        vault: String,
        item: String,
        field: String,
        target: Option<AutofillTarget>,
        confirmation: Option<OverrideConfirmation>,
    ) -> Result<crate::ClipboardStatus> {
        let started = self.lock_generation.start();
        let generation = started.value();
        let released = self
            .release_field(&vault, &item, &field, target.as_ref(), confirmation)
            .await;
        let (value, sensitive) = self.release(started, released).await?;
        let kind = if sensitive {
            dern_session::clipboard::ClipboardKind::SecretField
        } else {
            dern_session::clipboard::ClipboardKind::PublicField
        };
        self.copy(kind, value, Some(generation)).await
    }

    /// The releases this process made on the user's confirmation for the
    /// active account since the last lock, newest last. They name items and
    /// targets, so they are read only while unlocked, never for another
    /// account, and dropped by every lock. Kept in memory; at most the last
    /// 100.
    pub async fn autofill_overrides(&self) -> Result<Vec<AutofillOverride>> {
        let did = {
            let guard = self.unlocked_guard().await;
            let unlocked = guard.as_ref().ok_or_else(crate::locked)?;
            unlocked.engine.identity().did.clone()
        };
        Ok(self
            .autofill_overrides
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .of_account(&did))
    }

    /// Always allows the app `target` to receive the login `item` in
    /// `vault`, after the user chose that for the app in front of them:
    /// adds an `androidapp://<package>?sha256=<cert>` binding to the login,
    /// so it then fits that app and no other that reuses the package name.
    /// The binding is part of the item: it syncs to the account's devices
    /// and to the vault's members, and removing it from the item's
    /// addresses takes the permission back. A login already pinned to the
    /// app is left as it is.
    ///
    /// Refused for a page, for an app whose certificate is unknown, for a
    /// card or an identity (they name no target), and for a browser, which
    /// would pass the login to any site: one on the trusted-browser table,
    /// one the user trusts as a browser, or one the platform reports with
    /// `opens_any_website`. The write is queued like any offline edit.
    pub async fn pin_app_binding(
        &self,
        vault: String,
        item: String,
        target: AutofillTarget,
        opens_any_website: bool,
    ) -> Result<()> {
        let chosen = self.chosen_browsers().await?;
        let targets = target.targets(&chosen);
        let [app] = targets.as_slice() else {
            return Err(cannot_allow(rules::PinRefusal::NotAnApp));
        };
        let trusted = target
            .app_package
            .as_deref()
            .is_some_and(|package| is_chosen_browser(&chosen, package, &target.app_cert_sha256s));
        let pin = rules::app_pin(app, opens_any_website || trusted).map_err(cannot_allow)?;
        let detail = self.item_detail(&vault, &item).await?;
        if class_of(&detail.kind) != Class::Login {
            return Err(DernError::new(format!("{} is not a login", detail.name)));
        }
        if with_item_urls(&detail, |login| rules::login_matches(app, login)) {
            return Ok(());
        }
        let mut urls = detail.urls.clone();
        urls.push(UrlBindingEntry {
            url: pin,
            mode: "exact".into(),
            label: Some(app.display()),
        });
        let input = RichItemInput {
            name: detail.name.clone(),
            kind: detail.kind.clone(),
            fields: detail
                .fields
                .iter()
                .filter(|f| !f.derived)
                .cloned()
                .collect(),
            notes: detail.notes.clone(),
            tags: detail.tags.clone(),
            favorite: detail.favorite,
            archived: detail.archived,
            urls,
            sections: detail.sections.clone(),
        };
        self.queue_offline_write(
            detail.vault.clone(),
            Some(detail.item_id.clone()),
            Some(detail.version),
            "save".into(),
            Some(input),
        )
        .await?;
        Ok(())
    }

    /// The current one-time code of the item `item` in `vault`, from its
    /// `totp` field or its first custom field of kind `totp`. The TOTP
    /// secret never leaves Rust. A lock while it runs fails it.
    pub async fn totp_code(&self, vault: String, item: String) -> Result<TotpCode> {
        let started = self.lock_generation.start();
        let code = async {
            let detail = self.item_detail(&vault, &item).await?;
            current_code(&detail)?
                .ok_or_else(|| DernError::new(format!("{} has no one-time code", detail.name)))
        }
        .await;
        self.release(started, code).await
    }

    /// Saves `password`, which the user typed into another app or page and
    /// chose to keep, into the existing login `item` in `vault`, so the
    /// save sheet never reads the item: its one-time code, notes, sections,
    /// tags and addresses are kept. A non-blank `username` replaces the
    /// login's user name (its `username`, `email` or `user` field, else a
    /// new `username`), and a non-blank `url` fills the `url` field only
    /// when the login has none. Only a `#Login` is updated. The write is
    /// queued like any offline edit.
    pub async fn autofill_update_login(
        &self,
        vault: String,
        item: String,
        username: Option<String>,
        password: String,
        url: Option<String>,
    ) -> Result<()> {
        let password = Zeroizing::new(password);
        if password.is_empty() {
            return Err(DernError::new("the password to save is empty"));
        }
        let detail = self.item_detail(&vault, &item).await?;
        if detail.kind != "#Login" {
            return Err(DernError::new(format!("{} is not a login", detail.name)));
        }
        let mut fields: Vec<ItemField> = detail
            .fields
            .iter()
            .filter(|f| !f.derived)
            .cloned()
            .collect();
        set_field(&mut fields, "password", &password);
        if let Some(username) = username.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            let key = USERNAME_FIELDS
                .iter()
                .find(|key| fields.iter().any(|f| f.key == **key))
                .copied()
                .unwrap_or(USERNAME_FIELDS[0]);
            set_field(&mut fields, key, username);
        }
        if let Some(url) = url.as_deref().map(str::trim).filter(|u| !u.is_empty())
            && field(&detail, "url").is_none()
        {
            set_field(&mut fields, "url", url);
        }
        let input = RichItemInput {
            name: detail.name.clone(),
            kind: detail.kind.clone(),
            fields,
            notes: detail.notes.clone(),
            tags: detail.tags.clone(),
            favorite: detail.favorite,
            archived: detail.archived,
            urls: detail.urls.clone(),
            sections: detail.sections.clone(),
        };
        self.queue_offline_write(
            detail.vault.clone(),
            Some(detail.item_id.clone()),
            Some(detail.version),
            "save".into(),
            Some(input),
        )
        .await?;
        Ok(())
    }
}

/// Sets the field `key` of `fields` to `value`, adding it when missing.
fn set_field(fields: &mut Vec<ItemField>, key: &str, value: &str) {
    if let Some(existing) = fields.iter_mut().find(|f| f.key == key) {
        value.clone_into(&mut existing.value);
    } else {
        fields.push(ItemField {
            key: key.to_owned(),
            value: value.to_owned(),
            derived: false,
        });
    }
}

impl DernClient {
    async fn fill_item(
        &self,
        vault: &str,
        item: &str,
        target: &AutofillTarget,
        confirmation: Option<OverrideConfirmation>,
    ) -> Result<FillCredential> {
        let generation = self.lock_generation();
        let engine = self.engine().await?;
        let detail = Self::item_detail_in(&engine, vault, item).await?;
        let targets = target.targets(&self.chosen_browsers().await?);
        let relied = check_release(&targets, confirmation, |t, c| item_rule(&detail, t, c))?;
        let mut fill = FillCredential {
            vault: detail.vault.clone(),
            name: detail.name.clone(),
            kind: detail.kind.clone(),
            username: None,
            password: None,
            totp: None,
            card: None,
            identity: None,
            confirmation: relied,
        };
        match class_of(&detail.kind) {
            Class::Card => fill.card = Some(card_fill(&detail)),
            Class::Identity => fill.identity = Some(identity_fill(&detail)),
            Class::Login => {
                let (username, password, totp) = login_fill(&detail)?;
                fill.username = username;
                fill.password = password;
                fill.totp = totp;
            }
        }
        if let Some(confirmation) = relied {
            self.record_override(
                &engine.identity().did,
                generation,
                &detail,
                &targets,
                confirmation,
            );
        }
        Ok(fill)
    }

    async fn fill_field(
        &self,
        vault: &str,
        item: &str,
        field: &str,
        target: Option<&AutofillTarget>,
        confirmation: Option<OverrideConfirmation>,
    ) -> Result<String> {
        let (value, _) = self
            .release_field(vault, item, field, target, confirmation)
            .await?;
        Ok((*value).clone())
    }

    /// The value of the field `field` of `item` once the release rule lets
    /// it go to `target`, and whether it is secret.
    async fn release_field(
        &self,
        vault: &str,
        item: &str,
        field: &str,
        target: Option<&AutofillTarget>,
        confirmation: Option<OverrideConfirmation>,
    ) -> Result<(Zeroizing<String>, bool)> {
        let generation = self.lock_generation();
        let engine = self.engine().await?;
        let detail = Self::item_detail_in(&engine, vault, item).await?;
        let picked = self
            .pickable_fields(&detail)
            .await
            .into_iter()
            .find(|f| f.choice.id == field)
            .ok_or_else(|| DernError::new(format!("{} has no field {field:?}", detail.name)))?;
        let chosen = self.chosen_browsers().await?;
        let targets = target.map_or_default(|t| t.targets(&chosen));
        let relied = if picked.choice.sensitive {
            check_release(&targets, confirmation, |t, c| field_rule(&detail, t, c))?
        } else {
            None
        };
        let value = if picked.totp {
            Zeroizing::new(totp_now((*picked.value).clone())?.code)
        } else {
            picked.value
        };
        if let Some(confirmation) = relied {
            self.record_override(
                &engine.identity().did,
                generation,
                &detail,
                &targets,
                confirmation,
            );
        }
        Ok((value, picked.choice.sensitive))
    }

    /// Records a release of `detail`, an item of the account `did`, unless
    /// a lock ran since `generation`: the check runs under the log's mutex,
    /// and a lock bumps the generation before it clears the log, so a fill
    /// a lock overtook leaves no record behind it.
    fn record_override(
        &self,
        did: &str,
        generation: u64,
        detail: &ItemDetail,
        targets: &[Target],
        confirmation: OverrideConfirmation,
    ) {
        let target = targets
            .iter()
            .map(Target::display)
            .collect::<Vec<_>>()
            .join(", ");
        let mut log = self
            .autofill_overrides
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !self.unlocked_since(generation) {
            return;
        }
        log.push(
            did.to_owned(),
            AutofillOverride {
                vault: detail.vault.clone(),
                item: detail.name.clone(),
                target,
                confirmation,
                at: now_unix(),
            },
        );
    }

    /// The fields of `detail` the user can pick, with their values.
    async fn pickable_fields(&self, detail: &ItemDetail) -> Vec<PickableField> {
        let mut out = Vec::new();
        for item_field in &detail.fields {
            if item_field.value.trim().is_empty() || is_unrevealable(&detail.kind, &item_field.key)
            {
                continue;
            }
            let totp = item_field.key == "totp";
            let sensitive = totp
                || self
                    .field_is_secret(
                        &detail.vault,
                        &detail.kind,
                        &item_field.key,
                        item_field.derived,
                    )
                    .await;
            out.push(PickableField {
                choice: FillFieldChoice {
                    id: format!("field:{}", item_field.key),
                    label: if totp {
                        "One-time code (TOTP)".to_owned()
                    } else {
                        item_field.key.clone()
                    },
                    preview: if sensitive {
                        MASK.to_owned()
                    } else {
                        preview(&item_field.value)
                    },
                    sensitive,
                },
                value: Zeroizing::new(item_field.value.clone()),
                totp,
            });
        }
        for (section_index, section) in detail.sections.iter().enumerate() {
            for (field_index, custom) in section.fields.iter().enumerate() {
                if custom.value.trim().is_empty() {
                    continue;
                }
                // Custom fields are an open part of the item: secret.
                out.push(PickableField {
                    choice: FillFieldChoice {
                        id: format!("section:{section_index}:{field_index}"),
                        label: format!("{} · {}", section.title, custom.label),
                        preview: MASK.to_owned(),
                        sensitive: true,
                    },
                    value: Zeroizing::new(custom.value.clone()),
                    totp: custom.kind == "totp",
                });
            }
        }
        let primary = field(detail, "url").map(str::trim);
        for (index, binding) in detail.urls.iter().enumerate() {
            let url = binding.url.trim();
            if url.is_empty() || Some(url) == primary {
                continue;
            }
            out.push(PickableField {
                choice: FillFieldChoice {
                    id: format!("url:{index}"),
                    label: binding
                        .label
                        .as_deref()
                        .filter(|l| !l.trim().is_empty())
                        .map_or_else(|| "URL".to_owned(), |l| format!("URL · {l}")),
                    preview: preview(url),
                    sensitive: false,
                },
                value: Zeroizing::new(url.to_owned()),
                totp: false,
            });
        }
        if let Some(notes) = detail.notes.as_deref().filter(|n| !n.trim().is_empty()) {
            // Notes often hold secrets.
            out.push(PickableField {
                choice: FillFieldChoice {
                    id: "notes".to_owned(),
                    label: "Notes".to_owned(),
                    preview: MASK.to_owned(),
                    sensitive: true,
                },
                value: Zeroizing::new(notes.to_owned()),
                totp: false,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME: &str = "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83";
    const OTHER: &str = "a78b62a5165b4494b2fead9e76a280d22d937fee6251aece599446b2ea319b04";

    fn request(domain: Option<&str>, package: &str, cert: &str) -> AutofillTarget {
        AutofillTarget {
            web_domain: domain.map(str::to_owned),
            web_scheme: Some("https".into()),
            app_package: Some(package.into()),
            app_cert_sha256s: vec![cert.into()],
            android_build_type: Some("user".into()),
            service_identifiers: vec![],
        }
    }

    #[test]
    fn only_a_trusted_browser_names_a_page() {
        let page = request(Some("github.com"), "com.android.chrome", CHROME).targets(&[]);
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].display(), "https://github.com");
        // Chrome's package with another certificate, or an app that names
        // a page, is only itself.
        for (package, cert) in [("com.android.chrome", OTHER), ("com.evil.app", CHROME)] {
            let targets = request(Some("github.com"), package, cert).targets(&[]);
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].display(), package);
        }
        // An app the user chose names a page, with the certificate it had.
        let chosen = [ChosenBrowser {
            package: "com.example.browser".into(),
            cert_sha256: OTHER.into(),
        }];
        for (cert, shown) in [
            (OTHER, "https://github.com"),
            (CHROME, "com.example.browser"),
        ] {
            let targets = request(Some("github.com"), "com.example.browser", cert).targets(&chosen);
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0].display(), shown);
        }
    }

    #[test]
    fn ios_service_identifiers_are_the_targets() {
        let target = AutofillTarget {
            web_domain: Some("ignored.example".into()),
            web_scheme: None,
            app_package: None,
            app_cert_sha256s: vec![],
            android_build_type: None,
            service_identifiers: vec![
                ServiceIdentifier {
                    identifier: "example.com".into(),
                    kind: ServiceIdentifierKind::Domain,
                },
                ServiceIdentifier {
                    identifier: "https://login.example.org/path".into(),
                    kind: ServiceIdentifierKind::Url,
                },
                ServiceIdentifier {
                    identifier: "not a url".into(),
                    kind: ServiceIdentifierKind::Url,
                },
            ],
        };
        let shown: Vec<String> = target.targets(&[]).iter().map(Target::display).collect();
        assert_eq!(shown, ["https://example.com", "https://login.example.org"]);
    }

    #[test]
    fn previews_keep_one_short_line() {
        assert_eq!(preview("alice\nsecond line"), "alice");
        let long = "x".repeat(80);
        assert_eq!(preview(&long).chars().count(), 58);
    }
}
