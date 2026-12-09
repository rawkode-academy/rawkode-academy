//! `dern audit`: Watchtower security health, breach detection, and hygiene audits.

use std::collections::BTreeSet;

use anyhow::Result;
use clap::{Args, ValueEnum};
use dern_core::engine::Engine;
use dern_core::ports::{Clock, Network, SystemClock, TrustStore};
use dern_core::vault::VaultRef;
use dern_store::KeyringContents;
use dern_watchtower::{
    OAuthSessionStatus, VaultAuditInput, WatchtowerConfig, WatchtowerEngine, WatchtowerInput,
    WatchtowerReport, WatchtowerSeverity,
};

use crate::context::{Ctx, print_json, resolve_vault, sanitize_terminal};

/// Minimum severity threshold that causes `dern audit --fail-on` to exit non-zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum FailOnSeverity {
    /// Fail on critical findings only.
    Critical,
    /// Fail on high or critical findings.
    High,
    /// Fail on medium, high, or critical findings.
    Medium,
    /// Fail on low, medium, high, or critical findings.
    Low,
}

impl FailOnSeverity {
    const fn to_watchtower(self) -> WatchtowerSeverity {
        match self {
            Self::Critical => WatchtowerSeverity::Critical,
            Self::High => WatchtowerSeverity::High,
            Self::Medium => WatchtowerSeverity::Medium,
            Self::Low => WatchtowerSeverity::Low,
        }
    }
}

/// Arguments for `dern audit`.
#[derive(Debug, Clone, Args)]
pub struct AuditArgs {
    /// Run 100% locally without querying HIBP breach ranges (default).
    #[arg(long, conflicts_with = "online_breach")]
    pub offline: bool,
    /// Opt in to privacy-preserving k-Anonymity HIBP password breach checks.
    #[arg(long = "online-breach")]
    pub online_breach: bool,
    /// Restrict audit to one vault name or reference.
    #[arg(long)]
    pub vault: Option<String>,
    /// Include archived items in Watchtower checks.
    #[arg(long)]
    pub include_archived: bool,
    /// Exit with non-zero status (1) if any active finding meets or exceeds this severity.
    #[arg(long = "fail-on", value_enum)]
    pub fail_on: Option<FailOnSeverity>,
}

/// Runs `dern audit`.
pub async fn run(ctx: &Ctx, args: &AuditArgs) -> Result<i32> {
    let (engine, contents) = ctx.engine().await?;
    let cfg = WatchtowerConfig {
        check_breaches: args.online_breach && !args.offline,
        include_archived: args.include_archived,
        ..WatchtowerConfig::default()
    };
    let wt = WatchtowerEngine::new(cfg)?;
    let report =
        run_audit_with_engine(&engine, Some(&contents), args, &wt, SystemClock.now()).await?;

    if ctx.is_json() {
        let val = serde_json::to_value(&report)?;
        print_json(&val)?;
    } else {
        print_human_report(&report);
    }

    Ok(exit_code_for_report(&report, args.fail_on))
}

/// Computes the CI exit code for `report` given an optional `--fail-on` threshold.
#[must_use]
pub fn exit_code_for_report(report: &WatchtowerReport, fail_on: Option<FailOnSeverity>) -> i32 {
    let Some(threshold) = fail_on else {
        return 0;
    };
    let min_sev = threshold.to_watchtower();
    i32::from(report.findings.iter().any(|f| f.severity >= min_sev))
}

/// Executes a Watchtower audit against `engine` using `watchtower`.
pub async fn run_audit_with_engine<N, T, C>(
    engine: &Engine<N, T, C>,
    contents: Option<&KeyringContents>,
    args: &AuditArgs,
    watchtower: &WatchtowerEngine,
    now_secs: u64,
) -> Result<WatchtowerReport>
where
    N: Network,
    T: TrustStore,
    C: Clock,
{
    let target_vaults: Vec<VaultRef> = if let Some(v) = &args.vault {
        vec![resolve_vault(engine, v).await?]
    } else {
        let mut set = BTreeSet::new();
        for v in engine.trust().known_vaults().await.unwrap_or_default() {
            set.insert(v);
        }
        for v in engine.list_vaults().await? {
            set.insert(v);
        }
        set.into_iter().collect()
    };

    let my_did = &engine.identity().did;
    let mut vault_inputs = Vec::new();
    for vref in target_vaults {
        let view = match engine.open_vault(&vref).await {
            Ok(v) => v,
            Err(e @ (dern_core::Error::Rollback(_) | dern_core::Error::RootKeyChanged { .. })) => {
                return Err(e.into());
            }
            Err(_) if args.vault.is_none() => continue,
            Err(e) => return Err(e.into()),
        };
        vault_inputs.push(VaultAuditInput::from_view(&view, my_did, engine.trust()).await?);
    }

    let oauth_sessions = if args.vault.is_none() {
        contents.map_or_else(Vec::new, collect_oauth_sessions)
    } else {
        Vec::new()
    };

    let dismissals = engine
        .sync_account_index()
        .await
        .map(|idx| idx.watchtower_dismissals)
        .unwrap_or_default();

    let input = WatchtowerInput {
        vaults: vault_inputs,
        oauth_sessions,
        dismissals,
        now: now_secs,
    };
    Ok(watchtower.audit(&input).await)
}

fn collect_oauth_sessions(contents: &KeyringContents) -> Vec<OAuthSessionStatus> {
    let mut sessions = Vec::new();
    for profile in contents.profiles().values() {
        if let Some(sess) = &profile.session
            && let Some(oauth) = &sess.oauth
        {
            sessions.push(OAuthSessionStatus {
                did: profile.did.clone(),
                handle: (!sess.identifier.is_empty()).then(|| sess.identifier.clone()),
                expires_at: oauth.expires_at,
                has_refresh_token: !oauth.refresh_token.is_empty(),
                refresh_expires_at: None,
                needs_reauthorization: false,
            });
        }
    }
    sessions
}

const fn severity_tag(sev: WatchtowerSeverity) -> &'static str {
    match sev {
        WatchtowerSeverity::Critical => "CRITICAL",
        WatchtowerSeverity::High => "HIGH",
        WatchtowerSeverity::Medium => "MEDIUM",
        WatchtowerSeverity::Low => "LOW",
        WatchtowerSeverity::Info => "INFO",
    }
}

fn print_human_report(report: &WatchtowerReport) {
    let s = &report.summary;
    println!(
        "Watchtower Score: {}/100  ({} item(s), {} password(s) audited, {} active finding(s), {} dismissed)",
        s.overall_score,
        s.total_items_audited,
        s.total_passwords_audited,
        report.findings.len(),
        s.dismissed_count,
    );
    if report.findings.is_empty() {
        println!("No active Watchtower issues found.");
    } else {
        println!();
        for f in &report.findings {
            let loc = match (f.vault_name.as_deref(), f.item_name.as_deref()) {
                (Some(v), Some(i)) => {
                    format!(" [{}/{}]", sanitize_terminal(v), sanitize_terminal(i))
                }
                (Some(v), None) => format!(" [{}]", sanitize_terminal(v)),
                _ => String::new(),
            };
            println!(
                "[{}]{} {}",
                severity_tag(f.severity),
                loc,
                sanitize_terminal(&f.title)
            );
            println!("  {}", sanitize_terminal(&f.detail));
            println!("  Action: {}", sanitize_terminal(&f.recommendation));
        }
    }
    for w in &report.warnings {
        eprintln!("warning: {}", sanitize_terminal(w));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use async_trait::async_trait;
    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
    use dern_core::item::ItemType;
    use dern_core::nsid;
    use dern_core::ports::memory::{MemoryClient, MemoryNetwork, MemoryTrust};
    use dern_core::ports::{SpacePolicy, SystemClock};
    use dern_core::vault::VaultRef;
    use dern_watchtower::hibp::{BreachChecker, BreachStatus};
    use dern_watchtower::{WatchtowerCategory, WatchtowerConfig, WatchtowerEngine};

    use super::{AuditArgs, FailOnSeverity, exit_code_for_report, run_audit_with_engine};

    struct MockHibp;

    #[async_trait]
    impl BreachChecker for MockHibp {
        async fn check_password(&self, password: &str) -> BreachStatus {
            if password == "pwned-password-123" {
                BreachStatus::Breached { count: 42 }
            } else {
                BreachStatus::Clean
            }
        }
    }

    async fn seed_audit_test_engine() -> Engine<MemoryClient, MemoryTrust, SystemClock> {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::init_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();
        let work = engine
            .create_vault("Work", SpacePolicy::Personal, None)
            .await
            .unwrap();

        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "Legacy".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice".into()),
                        ("password".into(), "password123".into()),
                        ("url".into(), "http://legacy.example.com".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();

        engine
            .put_item(
                &work,
                ItemInput {
                    name: "BreachedApp".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice@work".into()),
                        ("password".into(), "pwned-password-123".into()),
                        ("url".into(), "https://work.example.com".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        engine
    }

    #[tokio::test]
    async fn audit_detects_weak_reused_http_and_breached_passwords_with_ci_exit_codes() {
        let engine = seed_audit_test_engine().await;

        // Offline audit scoped to Personal finds weak password + insecure HTTP URL, never hits HIBP.
        let offline_cfg = WatchtowerConfig {
            check_breaches: false,
            ..WatchtowerConfig::default()
        };
        let offline_wt = WatchtowerEngine::new(offline_cfg).unwrap();
        let offline_args = AuditArgs {
            offline: true,
            online_breach: false,
            vault: Some("Personal".into()),
            include_archived: false,
            fail_on: Some(FailOnSeverity::High),
        };
        let offline_report =
            run_audit_with_engine(&engine, None, &offline_args, &offline_wt, 1_700_000_000)
                .await
                .unwrap();
        assert!(offline_report.summary.hibp_unavailable);
        assert!(
            offline_report
                .findings
                .iter()
                .any(|f| f.category == WatchtowerCategory::InsecureUrl)
        );
        assert_eq!(
            exit_code_for_report(&offline_report, Some(FailOnSeverity::High)),
            1
        );
        assert_eq!(
            exit_code_for_report(&offline_report, Some(FailOnSeverity::Critical)),
            0
        );

        // Online audit across all vaults detects Critical breach finding and zero secret leaks.
        let online_cfg = WatchtowerConfig {
            check_breaches: true,
            ..WatchtowerConfig::default()
        };
        let online_wt = WatchtowerEngine::with_checker(online_cfg, Arc::new(MockHibp));
        let online_args = AuditArgs {
            offline: false,
            online_breach: true,
            vault: None,
            include_archived: false,
            fail_on: Some(FailOnSeverity::Critical),
        };
        let online_report =
            run_audit_with_engine(&engine, None, &online_args, &online_wt, 1_700_000_000)
                .await
                .unwrap();
        assert!(
            online_report
                .findings
                .iter()
                .any(|f| f.category == WatchtowerCategory::BreachedPassword
                    && f.breach_count == Some(42))
        );
        assert_eq!(
            exit_code_for_report(&online_report, Some(FailOnSeverity::Critical)),
            1
        );
        let serialized = serde_json::to_string(&online_report).unwrap();
        assert!(!serialized.contains("pwned-password-123"));
        assert!(!serialized.contains("password123"));
    }
}
