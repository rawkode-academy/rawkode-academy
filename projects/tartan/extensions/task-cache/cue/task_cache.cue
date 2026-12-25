// Package task_cache describes a repository's Bazel HTTP task cache.
package task_cache

#Extension: {
	id:       "task-cache.tartan.rawkode.academy"
	version:  "0.1.0"
	settings: #Settings
}

#Settings: {
	// Capacity shared by action results and blobs. The setting is required for uploads.
	max_bytes: int & >=1 & <=34359738368
	// Whole branch names only. No builds may upload until explicitly listed.
	push?: branches?: [...=~"^[^*:\\s]+$"]
}
