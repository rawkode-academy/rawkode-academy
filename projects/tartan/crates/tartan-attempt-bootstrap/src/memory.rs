//! Runner-wide Linux memory observations. A missing counter is different
//! from zero, and diagnostics must never decide a build's outcome.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use serde::Serialize;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Memory {
    pub minimum_available_kib: Option<u64>,
    pub oom_kills: Option<u64>,
}

impl Memory {
    fn measured(
        start: Option<u64>,
        end: Option<u64>,
        minimum_available_kib: Option<u64>,
    ) -> Option<Self> {
        // /proc/vmstat is cumulative. A reset is not evidence of zero kills.
        let oom_kills = end
            .zip(start)
            .and_then(|(end, start)| end.checked_sub(start));
        (minimum_available_kib.is_some() || oom_kills.is_some()).then_some(Self {
            minimum_available_kib,
            oom_kills,
        })
    }
}

fn counter(source: &str, name: &str, unit: Option<&str>) -> Option<u64> {
    source.lines().find_map(|line| {
        let mut parts = line.split_ascii_whitespace();
        if parts.next()? != name {
            return None;
        }
        let count = parts.next()?.parse().ok()?;
        (parts.next() == unit).then_some(count)
    })
}

fn available() -> Option<u64> {
    counter(
        &std::fs::read_to_string("/proc/meminfo").ok()?,
        "MemAvailable:",
        Some("kB"),
    )
}

fn kills() -> Option<u64> {
    counter(
        &std::fs::read_to_string("/proc/vmstat").ok()?,
        "oom_kill",
        None,
    )
}

type Sampler = (mpsc::Sender<()>, thread::JoinHandle<Option<u64>>);

pub(crate) struct Monitor {
    initial_kills: Option<u64>,
    initial_available: Option<u64>,
    sampler: Option<Sampler>,
}

impl Monitor {
    pub(crate) fn start() -> Self {
        let initial_kills = kills();
        let initial_available = available();
        let (stop, receive) = mpsc::channel();
        let sampler = thread::Builder::new()
            .name("runner-memory".into())
            .spawn(move || {
                let mut low = None;
                while matches!(
                    receive.recv_timeout(Duration::from_secs(1)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    low = low.into_iter().chain(available()).min();
                }
                low
            })
            .ok()
            .map(|thread| (stop, thread));
        Self {
            initial_kills,
            initial_available,
            sampler,
        }
    }

    pub(crate) fn finish(self) -> Option<Memory> {
        let sampled = self.sampler.and_then(|(stop, worker)| {
            let _ = stop.send(());
            worker.join().ok().flatten()
        });
        let low = self
            .initial_available
            .into_iter()
            .chain(sampled)
            .chain(available())
            .min();
        Memory::measured(self.initial_kills, kills(), low)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_exact_linux_fields_and_units() {
        let info = "MemFree: 120 kB\nMemAvailable:   2048 kB\nSwapFree: 50 kB\n";
        assert_eq!(counter(info, "MemAvailable:", Some("kB")), Some(2048));
        assert_eq!(
            counter(
                "oom_kill_allocating_task 1\noom_kill 42\n",
                "oom_kill",
                None
            ),
            Some(42)
        );
        assert_eq!(
            counter("MemAvailable: 10 B", "MemAvailable:", Some("kB")),
            None
        );
        assert_eq!(counter("oom_kill -1", "oom_kill", None), None);
    }

    #[test]
    fn missing_or_reset_counters_do_not_assert_no_oom() {
        assert_eq!(Memory::measured(None, Some(10), None), None);
        assert_eq!(
            Memory::measured(Some(8), Some(7), Some(512)),
            Some(Memory {
                minimum_available_kib: Some(512),
                oom_kills: None,
            })
        );
        assert_eq!(
            Memory::measured(Some(5), Some(5), None)
                .expect("sample")
                .oom_kills,
            Some(0)
        );
        assert_eq!(
            Memory::measured(Some(5), Some(7), None)
                .expect("sample")
                .oom_kills,
            Some(2)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_short_attempt_also_samples_the_endpoints_when_proc_is_available() {
        let monitor = Monitor::start();
        let initial = monitor.initial_available;
        let result = monitor.finish();
        if let Some(start) = initial {
            let low = result
                .and_then(|m| m.minimum_available_kib)
                .expect("sample");
            assert!(low <= start);
        }
    }
}
