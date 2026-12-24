"""The metrics whose daily summaries are kept for five years.

Dimensions are the attributes a summary keeps; points that differ only in others are added together.
A metric that is taken off the list keeps the summaries it has. One that is added gets them from the
raw days that are still there, at most 90, with `python3 basin/summarise.py --all`.
"""
from dataclasses import dataclass

TOTAL, BUCKETS, LEVEL = "total", "buckets", "level"
# "2xx" from http.response.status_code.
STATUS_CLASS = "http.response.status_class"


@dataclass(frozen=True)
class Listed:
    metric: str
    kind: str
    dimensions: tuple[str, ...] = ()
    # Only from this service, where others report the same metric.
    service: str | None = None
    # Also keep the sum of the day's busiest hour.
    busiest_hour: bool = False
    # Keep instances apart: for servers, whose names last. A forge's last until its next release.
    by_instance: bool = False
    # A level that is sent as a running total whose value is the level (an up-and-down counter).
    running_total: bool = False


_calls = ("actor", "action", "status")
_route = ("http.route", "http.request.method")


def _server(metric, kind, *dimensions):
    return Listed(metric, kind, dimensions, busiest_hour=kind == TOTAL, by_instance=True)


LISTED = (
    # Tartan
    Listed("tartan.ci.attempt.outcomes", TOTAL, ("outcome",)),
    Listed("tartan.ci.attempt.duration", BUCKETS, ("outcome",)),
    Listed("tartan.ci.queue.duration", BUCKETS),
    Listed("tartan.ci.slots.at_grant", BUCKETS),
    Listed("tartan.ci.slots.limit", LEVEL),
    Listed("tartan.operation.step.duration", BUCKETS, ("operation", "step", "outcome")),
    Listed("tartan.actor.call.duration", BUCKETS, _calls),
    Listed("tartan.actor.rpc.duration", BUCKETS, _calls),
    Listed("http.server.request.duration", BUCKETS, (*_route, STATUS_CLASS)),
    Listed("http.server.active_requests", LEVEL, _route, running_total=True),
    # The forge and the Rivet engine. The actor runtime (tartan-actors) runs inside the forge and
    # reports the same process again.
    Listed("process.cpu.time", TOTAL, busiest_hour=True),
    Listed("process.memory.usage", LEVEL),
    Listed("http.server.response.body.size", BUCKETS),
    Listed("rivet_process_cpu_seconds_total", TOTAL, service="tartan-engine", busiest_hour=True),
    Listed("rivet_process_resident_memory_bytes", LEVEL, service="tartan-engine"),
    Listed("rivet_host_disk_free_bytes", LEVEL),
    Listed("rivet_host_disk_total_bytes", LEVEL),
    Listed("rivet_depot_log_shard_disk_write_seconds", BUCKETS, ("phase",)),
    Listed("rivet_depot_object_store_request_duration_seconds", BUCKETS, ("op", "result")),
    # Rawkode Cloud's servers
    _server("k8s.node.cpu.time", TOTAL),
    _server("k8s.node.network.io", TOTAL, "interface", "direction"),
    _server("k8s.node.memory.working_set", LEVEL),
    _server("k8s.node.memory.available", LEVEL),
    _server("k8s.node.filesystem.usage", LEVEL),
    _server("k8s.node.filesystem.capacity", LEVEL),
)
