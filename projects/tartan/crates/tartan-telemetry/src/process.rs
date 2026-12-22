//! What the process and its async runtime are doing: CPU, memory, threads, open files, and how
//! long work waits for a thread. Read from `/proc` when a metric export asks, so it costs nothing
//! between exports; elsewhere than Linux those instruments report nothing.

use std::time::{Duration, Instant};

use opentelemetry::KeyValue;
use opentelemetry::metrics::Meter;
use tokio::runtime::Handle;

/// How often the runtime's wake-up delay is sampled.
const DELAY_SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
/// Linux reports CPU time to user space in hundredths of a second on every architecture.
const TICKS_PER_SECOND: f64 = 100.0;

/// Reports this process and the current Tokio runtime until the runtime stops. Call it once,
/// from inside the runtime, after [`crate::init`].
pub fn observe_process() {
    let meter = opentelemetry::global::meter("tartan");
    observe_proc(&meter);
    observe_runtime(&meter, &Handle::current());
    tokio::spawn(sample_delay());
}

fn observe_proc(meter: &Meter) {
    meter
        .f64_observable_counter("process.cpu.time")
        .with_description("CPU time the process has used")
        .with_unit("s")
        .with_callback(|observer| {
            if let Some((user, system)) = read("/proc/self/stat").as_deref().and_then(cpu_seconds) {
                observer.observe(user, &[KeyValue::new("cpu.mode", "user")]);
                observer.observe(system, &[KeyValue::new("cpu.mode", "system")]);
            }
        })
        .build();
    meter
        .u64_observable_gauge("process.memory.usage")
        .with_description("Physical memory the process holds")
        .with_unit("By")
        .with_callback(|observer| observe_status(observer, "VmRSS:", 1024))
        .build();
    meter
        .u64_observable_gauge("process.thread.count")
        .with_description("Threads in the process")
        .with_callback(|observer| observe_status(observer, "Threads:", 1))
        .build();
    meter
        .u64_observable_gauge("process.unix.file_descriptor.count")
        .with_description("Files and sockets the process has open")
        .with_callback(|observer| {
            if let Ok(open) = std::fs::read_dir("/proc/self/fd") {
                observer.observe(open.count() as u64, &[]);
            }
        })
        .build();
    meter
        .f64_observable_counter("tartan.process.cpu.throttled")
        .with_description("Time the container was held back by its CPU limit")
        .with_unit("s")
        .with_callback(|observer| {
            if let Some(microseconds) = read("/sys/fs/cgroup/cpu.stat")
                .as_deref()
                .and_then(|stat| field(stat, "throttled_usec"))
            {
                observer.observe(microseconds as f64 / 1e6, &[]);
            }
        })
        .build();
    meter
        .f64_observable_counter("tartan.host.cpu.steal")
        .with_description("CPU time the hypervisor gave to other machines")
        .with_unit("s")
        .with_callback(|observer| {
            if let Some(steal) = read("/proc/stat").as_deref().and_then(steal_seconds) {
                observer.observe(steal, &[]);
            }
        })
        .build();
}

fn observe_runtime(meter: &Meter, handle: &Handle) {
    let runtime = handle.metrics();
    let workers = runtime.num_workers();
    meter
        .u64_observable_gauge("tartan.runtime.tasks")
        .with_description("Async tasks that have not finished")
        .with_callback({
            let runtime = runtime.clone();
            move |observer| observer.observe(runtime.num_alive_tasks() as u64, &[])
        })
        .build();
    meter
        .u64_observable_gauge("tartan.runtime.queue.depth")
        .with_description("Async tasks waiting in the runtime's shared queue")
        .with_callback({
            let runtime = runtime.clone();
            move |observer| observer.observe(runtime.global_queue_depth() as u64, &[])
        })
        .build();
    meter
        .u64_observable_gauge("tartan.runtime.workers")
        .with_description("Runtime worker threads")
        .with_callback(move |observer| observer.observe(workers as u64, &[]))
        .build();
    meter
        .f64_observable_counter("tartan.runtime.busy.time")
        .with_description("Time the runtime's workers spent running tasks, summed")
        .with_unit("s")
        .with_callback(move |observer| {
            let busy: Duration = (0..workers)
                .map(|worker| runtime.worker_total_busy_duration(worker))
                .sum();
            observer.observe(busy.as_secs_f64(), &[]);
        })
        .build();
}

/// Sleeps and records how late it woke: the delay every other task sees when workers are busy or
/// the machine is short of CPU.
async fn sample_delay() {
    loop {
        let due = Instant::now() + DELAY_SAMPLE_INTERVAL;
        tokio::time::sleep_until(due.into()).await;
        crate::metrics()
            .runtime_delay
            .record(due.elapsed().as_secs_f64(), &[]);
    }
}

fn observe_status(
    observer: &dyn opentelemetry::metrics::AsyncInstrument<u64>,
    name: &str,
    unit: u64,
) {
    if let Some(value) = read("/proc/self/status")
        .as_deref()
        .and_then(|status| field(status, name))
    {
        observer.observe(value * unit, &[]);
    }
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// The number after `name` on the line that starts with it.
fn field(text: &str, name: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next()? == name)
            .then(|| words.next()?.parse().ok())
            .flatten()
    })
}

/// User and system CPU seconds from `/proc/<pid>/stat`.
fn cpu_seconds(stat: &str) -> Option<(f64, f64)> {
    // The command's name is in brackets and may itself hold spaces and brackets.
    let (_, rest) = stat.rsplit_once(')')?;
    // After the name: state is field 3, user time 14 and system time 15.
    let mut words = rest.split_whitespace().skip(11);
    let mut seconds = || Some(words.next()?.parse::<u64>().ok()? as f64 / TICKS_PER_SECOND);
    Some((seconds()?, seconds()?))
}

/// Stolen CPU seconds from `/proc/stat`'s first line.
fn steal_seconds(stat: &str) -> Option<f64> {
    let mut words = stat.lines().next()?.split_whitespace();
    (words.next()? == "cpu")
        .then(|| words.nth(7)?.parse::<u64>().ok())
        .flatten()
        .map(|ticks| ticks as f64 / TICKS_PER_SECOND)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cpu_time_past_a_command_name_with_spaces_and_brackets() {
        let stat = "42 (tartan (web) x) S 1 42 42 0 -1 4194560 100 0 0 0 1234 567 0 0 20 0 9 0";
        assert_eq!(cpu_seconds(stat), Some((12.34, 5.67)));
        assert_eq!(cpu_seconds("42 (tartan"), None);
    }

    #[test]
    fn reads_named_fields_and_steal() {
        let status = "Name:\ttartan\nVmRSS:\t  2048 kB\nThreads:\t9\n";
        assert_eq!(field(status, "VmRSS:"), Some(2048));
        assert_eq!(field(status, "Threads:"), Some(9));
        assert_eq!(field(status, "VmSwap:"), None);
        let stat = "cpu  1 2 3 4 5 6 7 250 0 0\ncpu0 1 2 3 4 5 6 7 8 0 0\n";
        assert_eq!(steal_seconds(stat), Some(2.5));
    }
}
