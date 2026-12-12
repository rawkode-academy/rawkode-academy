//! Local CTAP2 client. The PRF result travels only through a private pipe.
use std::io::{IsTerminal as _, Write as _};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, bail};
use dern_core::encoding::{Bytes, b64, sha256, unb64};
use dern_core::passkey::PasskeyAssertionResponse;
use dern_core::recovery_prf::{Challenge, Factor, ORIGIN, Proof, RP_ID};
use zeroize::Zeroizing;

use crate::context::DernEngine;

pub(crate) struct Assertion<'a> {
    challenge: Challenge<'a>,
    pub(crate) signed: PasskeyAssertionResponse,
    key: Bytes,
    output: Zeroizing<Vec<u8>>,
}

impl<'a> Assertion<'a> {
    pub(crate) fn proof<'b>(self, signed: &'b PasskeyAssertionResponse) -> Proof<'b>
    where
        'a: 'b,
    {
        Proof {
            challenge: self.challenge,
            assertion: signed,
            output: self.output,
        }
    }
}

fn request(did: &str, create: bool) -> Result<Assertion<'_>> {
    if !std::io::stdin().is_terminal() {
        bail!("security key verification requires an interactive terminal");
    }
    let challenge = Challenge::new(did, RP_ID, ORIGIN);
    let proc = Command::new(option_env!("DERN_FIDO_PYTHON").unwrap_or("/usr/bin/python3"))
        .env_clear()
        .args([
            "-I",
            "-c",
            include_str!("security_key.py"),
            RP_ID,
            &b64(&challenge.nonce()),
            &b64(&challenge.input()),
            if create { "create" } else { "get" },
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .context("cannot start the bundled hardware key adapter")?;
    let data = Zeroizing::new(proc.stdout);
    if !proc.status.success() || data.len() <= 32 {
        bail!("no verified security key result (requires python-fido2 2.x)");
    }
    let [id, key, auth, sig, client]: [String; 5] = serde_json::from_slice(&data[32..])?;
    let client = unb64(&client)?;
    Ok(Assertion {
        challenge,
        signed: PasskeyAssertionResponse {
            credential_id: Bytes(unb64(&id)?),
            rp_id: RP_ID.into(),
            user_handle: Bytes::default(),
            authenticator_data: Bytes(unb64(&auth)?),
            client_data_hash: sha256(&client),
            client_data_json: String::from_utf8(client)?,
            signature: Bytes(unb64(&sig)?),
            authenticator_attachment: "cross-platform".into(),
        },
        key: Bytes(unb64(&key)?),
        output: Zeroizing::new(data[..32].to_vec()),
    })
}

pub(crate) fn register(did: &str, count: u8) -> Result<Vec<Factor>> {
    let mut factors = Vec::new();
    for i in 1..=count {
        eprint!(
            "Connect security key {i} of {count} alone and press Enter. Use independent keys for recovery. "
        );
        std::io::stderr().flush()?;
        if std::io::stdin().read_line(&mut String::new())? == 0 {
            bail!("registration cancelled");
        }
        let a = request(did, true)?;
        factors.push(a.challenge.finish(&a.key, &a.signed, a.output)?);
    }
    Ok(factors)
}

pub(crate) fn existing(did: &str) -> Result<Assertion<'_>> {
    request(did, false)
}

pub(crate) async fn authorise(engine: &DernEngine) -> Result<dern_core::keys::AccountKeys> {
    let a = existing(&engine.identity().did)?;
    let signed = a.signed.clone();
    Ok(engine.authorise_passkey(a.proof(&signed)).await?)
}
