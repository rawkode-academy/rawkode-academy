//! Error and result types for `dern-import`.

/// Result alias for import and backup operations.
pub type Result<T, E = ImportError> = std::result::Result<T, E>;

/// Errors produced while parsing, validating, importing, or backing up vaults.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    /// Input syntax or structure was malformed.
    #[error("malformed {what}: {detail}")]
    Malformed {
        /// What was being parsed.
        what: &'static str,
        /// Why parsing failed.
        detail: String,
    },
    /// Security boundary rejected the input (zip-slip, zip bomb, symlink, unsafe KDF).
    #[error("security policy rejected {what}: {detail}")]
    Security {
        /// Which security rule triggered.
        what: &'static str,
        /// Details about the violation.
        detail: String,
    },
    /// Decryption or authentication failed (wrong password, keyfile, or tampered bytes).
    #[error("decryption failed for {0}")]
    Decrypt(&'static str),
    /// The input uses an unsupported format, cipher, or encrypted export variant.
    #[error("unsupported {0}")]
    Unsupported(String),
    /// A dangerous plaintext export was requested without explicit re-authentication.
    #[error("re-authentication confirmation required before {0}")]
    ReauthRequired(&'static str),
    /// The destination vaults' CUE types would reject these items. Nothing was
    /// written; each warning names the vault and item.
    #[error(
        "{} item(s) would be rejected by the destination vault's CUE types, so nothing was written: {}",
        .0.len(),
        describe_rejections(.0)
    )]
    SchemaRejected(Vec<crate::model::ImportWarning>),
    /// The import stopped part-way. The items written so far stay, and running
    /// it again into the same vault writes the rest.
    #[error(
        "the import stopped after writing {written} item(s), which are saved. \
         Import the same file into the same vault again to carry on"
    )]
    Interrupted {
        /// Items written before it stopped.
        written: usize,
        /// What stopped it.
        source: dern_core::Error,
    },
    /// Error from `dern-core`.
    #[error(transparent)]
    Core(#[from] dern_core::Error),
    /// Underlying I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl ImportError {
    /// Constructs a [`Self::Malformed`] error.
    pub fn malformed(what: &'static str, detail: impl std::fmt::Display) -> Self {
        Self::Malformed {
            what,
            detail: detail.to_string(),
        }
    }

    /// Constructs a [`Self::Security`] error.
    pub fn security(what: &'static str, detail: impl std::fmt::Display) -> Self {
        Self::Security {
            what,
            detail: detail.to_string(),
        }
    }
}

fn describe_rejections(rejected: &[crate::model::ImportWarning]) -> String {
    rejected
        .iter()
        .map(|w| {
            format!(
                "{}/{}",
                w.vault_name.as_deref().unwrap_or("?"),
                w.item_name.as_deref().unwrap_or("?")
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}
