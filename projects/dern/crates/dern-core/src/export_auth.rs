//! Unified export authorisation and re-authentication policy.
//!
//! Sensitive exports (unencrypted CSV/JSON, FIDO CXF passkeys, and SSH private
//! keys) require explicit user risk acknowledgement and a recent local
//! re-authentication timestamp verified against the current clock.

use std::fmt;

use crate::{Error, Result};

/// Maximum age in seconds of a local re-authentication event accepted for a
/// sensitive export (`300` seconds = 5 minutes).
pub const MAX_EXPORT_REAUTH_AGE_SECS: u64 = 300;

/// Maximum tolerated clock skew in seconds when `reauthenticated_at` is
/// slightly ahead of the verifier's clock (`60` seconds).
pub const MAX_EXPORT_FUTURE_SKEW_SECS: u64 = 60;

/// Export payload formats governed by Dern's export authorisation policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
    /// Unencrypted RFC 4180 CSV export of vault items.
    PlaintextCsv,
    /// Unencrypted structured JSON export of vault items.
    PlaintextJson,
    /// FIDO Alliance Credential Exchange Format (CXF) passkey export.
    FidoCxf,
    /// Unencrypted OpenSSH or PEM private key export.
    SshPrivateKey,
    /// Passphrase-encrypted `.dern-backup` archive.
    EncryptedBackup,
}

impl ExportFormat {
    /// Canonical lowercase label for diagnostics and audit metadata.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::PlaintextCsv => "plaintext-csv",
            Self::PlaintextJson => "plaintext-json",
            Self::FidoCxf => "fido-cxf",
            Self::SshPrivateKey => "ssh-private-key",
            Self::EncryptedBackup => "encrypted-backup",
        }
    }

    /// Returns whether exporting in this format requires recent user
    /// re-authentication and explicit risk acknowledgement.
    ///
    /// Every unencrypted or credential-bearing export format returns `true`;
    /// only [`ExportFormat::EncryptedBackup`] returns `false`.
    #[must_use]
    pub const fn requires_reauth(&self) -> bool {
        !matches!(self, Self::EncryptedBackup)
    }
}

impl fmt::Display for ExportFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Proof of explicit user risk acknowledgement and fresh local
/// re-authentication scoped to a single [`ExportFormat`].
///
/// Fields are private so callers must construct this type through
/// [`ExportAuthorization::new`], which validates every policy invariant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportAuthorization {
    format: ExportFormat,
    acknowledged_risk: bool,
    reauthenticated_at: u64,
}

impl ExportAuthorization {
    /// Constructs and validates an [`ExportAuthorization`] token.
    ///
    /// Rejects construction unless `acknowledged_risk` is `true`,
    /// `reauthenticated_at > 0`, `reauthenticated_at` is not ahead of `now`
    /// beyond [`MAX_EXPORT_FUTURE_SKEW_SECS`], and `now - reauthenticated_at`
    /// does not exceed [`MAX_EXPORT_REAUTH_AGE_SECS`].
    pub fn new(
        format: ExportFormat,
        acknowledged_risk: bool,
        reauthenticated_at: u64,
        now: u64,
    ) -> Result<Self> {
        let candidate = Self {
            format,
            acknowledged_risk,
            reauthenticated_at,
        };
        verify_export_authorization(&candidate, format, now)?;
        Ok(candidate)
    }

    /// Export format this authorisation is scoped to.
    #[must_use]
    pub const fn format(&self) -> ExportFormat {
        self.format
    }

    /// Whether the user explicitly acknowledged the export risk.
    #[must_use]
    pub const fn acknowledged_risk(&self) -> bool {
        self.acknowledged_risk
    }

    /// Unix timestamp in seconds when the user re-authenticated.
    #[must_use]
    pub const fn reauthenticated_at(&self) -> u64 {
        self.reauthenticated_at
    }
}

/// Verifies that `auth` authorises an export in `expected_format` at Unix
/// timestamp `now`.
pub fn verify_export_authorization(
    auth: &ExportAuthorization,
    expected_format: ExportFormat,
    now: u64,
) -> Result<()> {
    if auth.format != expected_format {
        return Err(Error::NotAuthorized(format!(
            "export authorisation is scoped to {}, not {}",
            auth.format, expected_format
        )));
    }
    if !auth.acknowledged_risk {
        return Err(Error::NotAuthorized(format!(
            "{expected_format} export requires explicit risk acknowledgement"
        )));
    }
    if auth.reauthenticated_at == 0 {
        return Err(Error::NotAuthorized(format!(
            "{expected_format} export requires local re-authentication"
        )));
    }
    if let Some(future_skew) = auth.reauthenticated_at.checked_sub(now)
        && future_skew > MAX_EXPORT_FUTURE_SKEW_SECS
    {
        return Err(Error::NotAuthorized(format!(
            "{expected_format} export re-authentication timestamp is {future_skew}s in the future \
             (max skew {MAX_EXPORT_FUTURE_SKEW_SECS}s)"
        )));
    }
    let age = now.saturating_sub(auth.reauthenticated_at);
    if age > MAX_EXPORT_REAUTH_AGE_SECS {
        return Err(Error::NotAuthorized(format!(
            "{expected_format} export re-authentication expired ({age}s old; max {MAX_EXPORT_REAUTH_AGE_SECS}s)"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_reauth_matches_policy() {
        assert!(ExportFormat::PlaintextCsv.requires_reauth());
        assert!(ExportFormat::PlaintextJson.requires_reauth());
        assert!(ExportFormat::FidoCxf.requires_reauth());
        assert!(ExportFormat::SshPrivateKey.requires_reauth());
        assert!(!ExportFormat::EncryptedBackup.requires_reauth());
    }

    #[test]
    fn new_validates_ack_timestamp_skew_and_expiry() {
        let now = 1_700_000_000;

        // Valid exact, aged boundary, and future-skew boundary.
        let exact = ExportAuthorization::new(ExportFormat::FidoCxf, true, now, now).unwrap();
        assert_eq!(exact.format(), ExportFormat::FidoCxf);
        assert!(exact.acknowledged_risk());
        assert_eq!(exact.reauthenticated_at(), now);
        assert!(verify_export_authorization(&exact, ExportFormat::FidoCxf, now).is_ok());

        let max_age = ExportAuthorization::new(
            ExportFormat::PlaintextCsv,
            true,
            now - MAX_EXPORT_REAUTH_AGE_SECS,
            now,
        )
        .unwrap();
        assert!(verify_export_authorization(&max_age, ExportFormat::PlaintextCsv, now).is_ok());

        let max_skew = ExportAuthorization::new(
            ExportFormat::SshPrivateKey,
            true,
            now + MAX_EXPORT_FUTURE_SKEW_SECS,
            now,
        )
        .unwrap();
        assert!(verify_export_authorization(&max_skew, ExportFormat::SshPrivateKey, now).is_ok());

        // Missing acknowledgement.
        assert!(matches!(
            ExportAuthorization::new(ExportFormat::PlaintextJson, false, now, now),
            Err(Error::NotAuthorized(_))
        ));

        // Zero timestamp.
        assert!(matches!(
            ExportAuthorization::new(ExportFormat::PlaintextCsv, true, 0, 100),
            Err(Error::NotAuthorized(_))
        ));

        // Expired re-authentication.
        assert!(matches!(
            ExportAuthorization::new(
                ExportFormat::FidoCxf,
                true,
                now - MAX_EXPORT_REAUTH_AGE_SECS - 1,
                now,
            ),
            Err(Error::NotAuthorized(_))
        ));

        // Excessive future skew.
        assert!(matches!(
            ExportAuthorization::new(
                ExportFormat::FidoCxf,
                true,
                now + MAX_EXPORT_FUTURE_SKEW_SECS + 1,
                now,
            ),
            Err(Error::NotAuthorized(_))
        ));
    }

    #[test]
    fn verify_rejects_mismatched_format_and_elapsed_expiry() {
        let issued_at = 1_700_000_000;
        let auth = ExportAuthorization::new(ExportFormat::PlaintextCsv, true, issued_at, issued_at)
            .unwrap();

        assert!(matches!(
            verify_export_authorization(&auth, ExportFormat::PlaintextJson, issued_at),
            Err(Error::NotAuthorized(_))
        ));
        assert!(matches!(
            verify_export_authorization(&auth, ExportFormat::FidoCxf, issued_at),
            Err(Error::NotAuthorized(_))
        ));
        assert!(
            verify_export_authorization(
                &auth,
                ExportFormat::PlaintextCsv,
                issued_at + MAX_EXPORT_REAUTH_AGE_SECS
            )
            .is_ok()
        );
        assert!(matches!(
            verify_export_authorization(
                &auth,
                ExportFormat::PlaintextCsv,
                issued_at + MAX_EXPORT_REAUTH_AGE_SECS + 1
            ),
            Err(Error::NotAuthorized(_))
        ));
    }
}
