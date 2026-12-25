//! Supervise the two critical tasks from the first migration attempt through HTTP drain.

use anyhow::{Context, Result, anyhow, bail};
use std::time::Duration;
use tokio::task::{AbortHandle, JoinError, JoinHandle};
use tokio::time::{Instant, timeout, timeout_at};
use tokio_util::sync::CancellationToken;

/// Maximum time for each shutdown phase.
pub(super) const GRACE: Duration = Duration::from_secs(15);

/// Services started during setup must also be stopped on a later setup failure.
#[derive(Default)]
pub(super) struct Background {
    pub(super) shutdown: CancellationToken,
    tasks: Vec<JoinHandle<()>>,
    abort: Vec<AbortHandle>,
}

impl Background {
    pub(super) fn track(&mut self, handle: JoinHandle<()>) {
        self.tasks.push(handle);
    }

    pub(super) fn abort_on_stop(&mut self, handle: JoinHandle<()>) {
        self.abort.push(handle.abort_handle());
        self.track(handle);
    }

    pub(super) async fn finish(self) {
        self.shutdown.cancel();
        for handle in self.abort {
            handle.abort();
        }
        let deadline = Instant::now() + GRACE;
        for mut task in self.tasks {
            match timeout_at(deadline, &mut task).await {
                Ok(Err(error)) if !error.is_cancelled() => {
                    tracing::warn!(%error, "background task failed")
                }
                Err(_) => {
                    tracing::warn!("background task exceeded shutdown grace");
                    task.abort();
                    let _ = task.await;
                }
                _ => {}
            }
        }
    }
}

fn premature(exit: Result<Result<()>, JoinError>) -> Result<()> {
    exit.context("actor host task")??;
    bail!("actor host stopped before shutdown")
}

/// Keep actors available to admitted HTTP requests until their drain ends.
/// The actor handle is consumed by either an early exit or orderly shutdown.
pub(super) async fn serve<G: Future<Output = Result<()>>>(
    mut actors: JoinHandle<Result<()>>,
    start: impl Future<Output = Result<G>>,
    signal: impl Future<Output = ()>,
    drain: CancellationToken,
    shutdown: CancellationToken,
    grace: Duration,
) -> Result<()> {
    let _stop_on_exit = shutdown.clone().drop_guard();
    tokio::pin!(signal);
    let started = tokio::select! {
        biased;
        exit = &mut actors => return premature(exit),
        () = &mut signal => Ok(None),
        ready = start => ready.map(Some),
    };
    let result = match started {
        Err(error) => Err(error),
        Ok(None) => Ok(()),
        Ok(Some(gateway)) => {
            tokio::pin!(gateway);
            tokio::select! {
                biased;
                exit = &mut actors => {
                    drain.cancel();
                    if timeout(grace, &mut gateway).await.is_err() {
                        tracing::warn!("gateway drain timed out after actor host exit");
                    }
                    return premature(exit);
                },
                () = &mut signal => {
                    tracing::info!("shutdown signal received, draining the gateway");
                    drain.cancel();
                    timeout(grace, &mut gateway).await.context("gateway drain timed out").and_then(|r| r)
                },
                ended = &mut gateway => ended.and_then(|()| Err(anyhow!("gateway stopped before shutdown"))),
            }
        }
    };
    shutdown.cancel();
    let stopped = match timeout(grace, &mut actors).await {
        Ok(exit) => exit.context("actor host task").and_then(|r| r),
        Err(_) => {
            actors.abort();
            let _ = actors.await;
            Err(anyhow!("actor host did not stop within the shutdown grace"))
        }
    };
    result.and(stopped)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};
    use tokio::sync::oneshot;

    const LIMIT: Duration = Duration::from_secs(1);

    #[tokio::test]
    async fn host_error_interrupts_pending_migration() {
        let stop = CancellationToken::new();
        let actors = tokio::spawn(async { bail!("registration failed") });
        let start = pending::<Result<std::future::Pending<Result<()>>>>();
        let result = timeout(
            LIMIT,
            serve(
                actors,
                start,
                pending(),
                CancellationToken::new(),
                stop.clone(),
                GRACE,
            ),
        )
        .await
        .expect("prompt host failure");
        assert!(format!("{:#}", result.expect_err("host failed")).contains("registration failed"));
        assert!(stop.is_cancelled());
    }

    #[tokio::test]
    async fn unexpected_host_exit_and_panic_drain_the_live_gateway() {
        for panic in [false, true] {
            let (started, running) = oneshot::channel();
            let actors = tokio::spawn(async move {
                running.await.expect("gateway started");
                assert!(!panic, "host crashed");
                Ok(())
            });
            let drain = CancellationToken::new();
            let stop = CancellationToken::new();
            let gateway = async {
                started.send(()).expect("host running");
                drain.cancelled().await;
                assert!(!stop.is_cancelled());
                Ok(())
            };
            let result = timeout(
                LIMIT,
                serve(
                    actors,
                    ready(Ok(gateway)),
                    pending(),
                    drain.clone(),
                    stop.clone(),
                    GRACE,
                ),
            )
            .await
            .expect("prompt failure");
            let message = format!("{:#}", result.expect_err("host stopped"));
            assert!(
                message.contains(if panic {
                    "host crashed"
                } else {
                    "before shutdown"
                }),
                "{message}"
            );
            assert!(drain.is_cancelled() && stop.is_cancelled());
        }
    }

    #[tokio::test]
    async fn bind_and_http_failures_both_stop_and_join_the_actor() {
        for failed_start in [true, false] {
            let stop = CancellationToken::new();
            let observed = stop.clone();
            let (done, joined) = oneshot::channel();
            let actors = tokio::spawn(async move {
                observed.cancelled().await;
                done.send(()).expect("test waiting");
                Ok(())
            });
            let start = async {
                if failed_start {
                    bail!("bind failed")
                }
                Ok(ready(Err(anyhow!("serve failed"))))
            };
            let result = serve(
                actors,
                start,
                pending(),
                CancellationToken::new(),
                stop,
                LIMIT,
            )
            .await;
            assert_eq!(
                result.expect_err("gateway failed").to_string(),
                if failed_start {
                    "bind failed"
                } else {
                    "serve failed"
                }
            );
            joined.await.expect("actor joined");
        }
    }

    #[tokio::test]
    async fn graceful_signal_finishes_in_flight_requests_before_stopping_actors() {
        let drain = CancellationToken::new();
        let stop = CancellationToken::new();
        let observed = stop.clone();
        let (started, running) = oneshot::channel();
        let (finished, mut completed) = oneshot::channel();
        let actors = tokio::spawn(async move {
            observed.cancelled().await;
            completed
                .try_recv()
                .expect("request finished before actor shutdown");
            Ok(())
        });
        let gateway = async {
            started.send(()).expect("signal listening");
            drain.cancelled().await;
            tokio::task::yield_now().await;
            assert!(!stop.is_cancelled());
            finished.send(()).expect("host running");
            Ok(())
        };
        let signal = async { running.await.expect("gateway serving") };
        serve(
            actors,
            ready(Ok(gateway)),
            signal,
            drain.clone(),
            stop.clone(),
            LIMIT,
        )
        .await
        .expect("graceful shutdown");
        assert!(stop.is_cancelled());
    }

    #[tokio::test]
    async fn drain_timeout_still_joins_the_host() {
        let stop = CancellationToken::new();
        let observed = stop.clone();
        let actors = tokio::spawn(async move {
            observed.cancelled().await;
            Ok(())
        });
        let (started, running) = oneshot::channel();
        let gateway = async {
            started.send(()).expect("signal listening");
            pending().await
        };
        let signal = async { running.await.expect("gateway serving") };
        let error = timeout(
            LIMIT,
            serve(
                actors,
                ready(Ok(gateway)),
                signal,
                CancellationToken::new(),
                stop.clone(),
                Duration::from_millis(20),
            ),
        )
        .await
        .expect("bounded")
        .expect_err("drain timeout");
        assert!(error.to_string().contains("drain timed out"));
        assert!(stop.is_cancelled());
    }
}
