//! Drain committed source logs off the Git, extension and CI write paths.

use std::time::{Duration, Instant};

use reqwest::StatusCode;
use serde_json::json;
use tartan_forge::{
    identity_handle,
    mcp_webhooks::{Check, Claim, Delivery, Finish, Progress},
};
use tartan_identity_api::Credential;
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

use super::callback::{Failure, Request, endpoint};
use super::{Source, Target, Webhooks, encode_cursor, format_iso8601_ms, lookup};
use crate::{ApiError, GatewayState, Tree, mcp_oauth};

const CONCURRENCY: usize = 8;
const IDLE_MS: u32 = 5_000;
const MAX_ATTEMPTS: u32 = 8;

#[cfg(all(test, feature = "dev-identity"))]
#[path = "integration.rs"]
mod integration;

/// Start delivery if the forge enabled webhooks. A stopped worker needs no in-memory recovery:
/// the next gateway can claim outstanding leases when they expire.
pub fn spawn_mcp_webhooks(
    state: GatewayState,
    shutdown: CancellationToken,
) -> Option<JoinHandle<()>> {
    state.access.mcp.as_ref()?.webhooks.as_ref()?;
    Some(tartan_telemetry::spawn_instrumented(async move {
        tokio::select! {
            () = shutdown.cancelled() => {},
            () = run(state) => {},
        }
    }))
}

async fn claim(state: &GatewayState) -> anyhow::Result<Option<Delivery>> {
    identity_handle(&state.client)?.send(Claim {}).await
}

async fn run(state: GatewayState) {
    let mut workers = JoinSet::new();
    loop {
        while let Some(result) = workers.try_join_next() {
            if result.is_err() {
                tracing::error!("MCP delivery worker stopped unexpectedly");
            }
        }
        if workers.len() >= CONCURRENCY {
            if let Some(Err(_)) = workers.join_next().await {
                tracing::error!("MCP delivery worker stopped unexpectedly");
            }
            continue;
        }
        match claim(&state).await {
            Ok(Some(delivery)) => {
                let state = state.clone();
                workers.spawn(async move { process(&state, delivery).await });
                continue;
            }
            Ok(None) => {}
            Err(_) => tracing::warn!("could not claim MCP deliveries"),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

async fn process(state: &GatewayState, delivery: Delivery) {
    // Bound the whole attempt, including actor calls, well inside the one-minute lease.
    let result = tokio::time::timeout(Duration::from_secs(40), deliver(state, &delivery)).await;
    let progress = match result {
        Ok(Ok(progress)) => progress,
        Ok(Err(ApiError::Unauthorized | ApiError::Forbidden(_) | ApiError::NotFound(_))) => {
            tracing::info!(subscription = %delivery.lease.id, "MCP subscription no longer authorized or active");
            None
        }
        _ => {
            // Actor or key availability is not a failed POST. Keep both cursor and retry budget.
            tracing::warn!(subscription = %delivery.lease.id, "could not read MCP subscription or source");
            Some(Progress {
                after: delivery.after,
                failures: delivery.failures,
                delay_ms: 15_000,
            })
        }
    };
    let finish = Finish {
        lease: delivery.lease,
        progress,
    };
    if save_progress(state, finish).await.is_err() {
        tracing::warn!("could not save MCP delivery progress, will resume after lease expiry");
    }
}

async fn save_progress(state: &GatewayState, finish: Finish) -> anyhow::Result<()> {
    identity_handle(&state.client)?.send(finish).await
}

async fn authorize(
    state: &GatewayState,
    delivery: &Delivery,
    target: &Target,
) -> Result<Source, ApiError> {
    let session = identity_handle(&state.client)?
        .send(Check(delivery.lease.clone()))
        .await?
        .ok_or(ApiError::Unauthorized)?;
    let write = matches!(
        session.credential,
        Credential::Session {
            mcp_write: true,
            ..
        }
    );
    let mut principal = state.access.principal(session);
    let path = &target.filter.repository;
    if !principal.rights.read
        || mcp_oauth::server(state)?
            .repo
            .as_ref()
            .is_some_and(|allowed| allowed != path)
        || lookup(&principal.account, &target.url, &target.filter).id != delivery.lease.id
    {
        return Err(ApiError::Unauthorized);
    }
    mcp_oauth::narrow(&mut principal, target.write && write, Some(path));
    // Never use a stale cached path for external delivery. A new repository at the same path
    // or a replacement extension installation must not inherit a subscription.
    let repo = Tree::default().repo(&state.client, path).await?;
    if repo.id != target.repo_id {
        return Err(ApiError::Unauthorized);
    }
    let source = Source::resolve(state, &principal, repo, &target.filter).await?;
    if source.id != delivery.source {
        return Err(ApiError::Unauthorized);
    }
    Ok(source)
}

async fn deliver(state: &GatewayState, delivery: &Delivery) -> Result<Option<Progress>, ApiError> {
    let hooks: &Webhooks = mcp_oauth::server(state)?
        .webhooks
        .as_ref()
        .ok_or(ApiError::Unauthorized)?;
    let target = hooks.open(&delivery.lease.id, &delivery.sealed)?;
    let source = authorize(state, delivery, &target).await?;
    let page = source.page(state, Some(delivery.after)).await?;
    for event in page.events {
        let Some(data) = target.filter.data(&event) else {
            continue;
        };
        let body = serde_json::to_vec(&json!({
            "eventId":event.id, "name":target.filter.name, "timestamp":format_iso8601_ms(event.at_ms),
            "data":data, "cursor":encode_cursor(&delivery.source, event.seq),
        })).expect("event JSON");
        // The read may have stalled or raced refresh, cancellation or a change of permission.
        authorize(state, delivery, &target).await?;
        let now = state.access.config.clock.now_ms();
        if now >= delivery.expires_at {
            return Ok(None);
        }
        let Ok(url) = endpoint(&target.url) else {
            return Ok(None);
        };
        let started = Instant::now();
        let post = hooks.transport.post(Request {
            url: &url,
            subscription: &delivery.lease.id,
            id: &event.id,
            now,
            keys: &target.keys,
            body,
            verification: false,
        });
        let remaining = Duration::from_millis((delivery.expires_at - now) as u64);
        let result = tokio::time::timeout(remaining, post)
            .await
            .map_err(|_| ApiError::Unauthorized)?
            .map(|(status, _)| status);
        let (outcome, progress) = disposition(result, event.seq, delivery.failures);
        tartan_telemetry::metrics().record_mcp_request("webhook", None, outcome, started.elapsed());
        if outcome != "accepted" {
            tracing::warn!(subscription = %delivery.lease.id, event_id = %event.id,
                attempt = delivery.failures + 1, ?result, outcome, "MCP webhook delivery");
        }
        // One POST per lease. Nothing later in this window can be acknowledged out of order.
        return Ok(progress);
    }
    Ok(Some(Progress {
        after: page.through,
        failures: 0,
        delay_ms: if page.through == delivery.after {
            IDLE_MS
        } else {
            0
        },
    }))
}

fn disposition(
    result: Result<StatusCode, Failure>,
    seq: u64,
    failures: u32,
) -> (&'static str, Option<Progress>) {
    let advance = Some(Progress {
        after: seq,
        failures: 0,
        delay_ms: 0,
    });
    match result {
        Ok(status) if status.is_success() => return ("accepted", advance),
        Ok(StatusCode::GONE) | Err(Failure::Unsafe) => return ("stopped", None),
        Ok(status) if status.is_server_error() || matches!(status.as_u16(), 408 | 425 | 429) => {}
        Err(Failure::Unreachable | Failure::Timeout) => {}
        _ => return ("rejected", advance),
    }
    if failures + 1 >= MAX_ATTEMPTS {
        return ("exhausted", advance);
    }
    (
        "retry",
        Some(Progress {
            // All earlier rows were examined and did not match. Re-read this immutable event.
            after: seq - 1,
            failures: failures + 1,
            delay_ms: 1_000 << failures,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_keeps_the_pending_event_and_stops_after_a_bounded_number_of_attempts() {
        for result in [
            Err(Failure::Timeout),
            Err(Failure::Unreachable),
            Ok(StatusCode::TOO_MANY_REQUESTS),
            Ok(StatusCode::SERVICE_UNAVAILABLE),
        ] {
            for failures in 0..MAX_ATTEMPTS - 1 {
                let (outcome, progress) = disposition(result, 23, failures);
                assert_eq!(outcome, "retry");
                let progress = progress.expect("cursor");
                assert_eq!(progress.after, 22);
                assert_eq!(progress.failures, failures + 1);
                assert_eq!(progress.delay_ms, 1_000 << failures);
            }
            let (outcome, progress) = disposition(result, 23, MAX_ATTEMPTS - 1);
            assert_eq!(outcome, "exhausted");
            assert_eq!(progress.expect("cursor").after, 23);
        }
        for result in [Err(Failure::Unsafe), Ok(StatusCode::GONE)] {
            assert!(disposition(result, 23, 0).1.is_none());
        }
        for result in [
            Err(Failure::TooLarge),
            Ok(StatusCode::PAYLOAD_TOO_LARGE),
            Ok(StatusCode::BAD_REQUEST),
            Ok(StatusCode::NO_CONTENT),
        ] {
            let progress = disposition(result, 23, 2).1.expect("advance");
            assert_eq!(
                (progress.after, progress.failures, progress.delay_ms),
                (23, 0, 0)
            );
        }
    }
}
