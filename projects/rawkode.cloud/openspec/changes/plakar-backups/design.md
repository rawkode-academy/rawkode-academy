## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. Where are backups stored? | Scaleway Object Storage in Amsterdam | The originals are in R2, so a second bucket there would share their account. The servers are at Scaleway in Paris. Losing either provider leaves Tartan's data at the other. A bucket in R2 is simpler to set up. |
| 2. Who holds the encryption key? | Infisical. `infrastructure/backups` makes it, and its state in R2 holds a second copy | Without the key no backup can be read, by anyone. It must outlive the cluster and Infisical. David decided on 24 December that it doesn't go into 1Password |
| 3. Does Plakar replace Warpgate's Litestream? | No. Plakar backs up Litestream's copy | Warpgate has no disk and starts from that copy, at most a second old. Plakar can't do that. It adds a second provider and a longer history. |
| 4. What happens to Tartan's hourly archives? | They stay, and Plakar collects them from the bucket | They are how a usable copy of a running engine is made, and the way back from them exists. Replacing them restarts the engines and gains nothing. |
| 5. How often, and for how long? | Every hour. Kept: hourly for 2 days, daily for 30, monthly for a year. Nothing can be deleted for 30 days | One rule for everything. Plakar stores only what changed. |
| 6. Who notices a failure? | A scheduled check on Tartan's build machines, which opens an issue | It runs outside the cluster and needs no key to the backups. If Tartan itself is down, people notice that first. |
| 7. May a pod read the cluster's own database? | Yes, only the backup's, and as the last step | Two servers can't outvote each other. If one is lost for good, the cluster comes back from this copy. The copy contains every Secret, so it leaves its pod only encrypted. |

## Today

Read from `main` on 24 December 2026. The live cluster wasn't looked at.

| State | Where it is | Backup today |
| --- | --- | --- |
| Tartan's engines: recent writes | Three local volumes | An archive every hour in Tartan's bucket, kept for a day |
| Tartan's engines: the rest, Git objects, CUE registry, extension packages | Tartan's R2 bucket | None. GitHub mirrors hold the code of some repositories |
| Warpgate's database (not live yet) | Its own R2 bucket, through Litestream | Any moment of the last 30 days, in that bucket |
| The cluster's database, etcd: every Kubernetes object, Secret and volume name | Both servers | None |
| Everything else on the cluster | Git, Infisical, or made again when lost | Not needed |

## What Plakar can do

Plakar 1.1.8 and its S3 integration 1.1.2 were built from source and tried on 24 December 2026, on one machine with a local S3 server in place of R2 and Scaleway.

| Need | Result |
| --- | --- |
| Encrypted store on S3 | Works. Encryption is on unless turned off. A wrong key is refused |
| Copy a bucket | Works. The second run read only the new object, with an empty cache too |
| Restore to a folder or to another bucket | Works, byte for byte |
| Store only what changed | A 60 MB archive that grew by 1 MB added 3.7 MB |
| A bucket that forbids deleting | Works. Plakar's own cleaning up doesn't fail, and the locked data stays |
| Notice damage | `plakar check` fails |
| Schedule | None. 1.1.8 has no scheduler command, although older documentation describes one. Kubernetes starts the jobs |
| **A backup whose own record is damaged** | **It disappears from Plakar's lists, and `plakar check` passes without it.** The weekly restore compares the number of backups in the store with the number that can be read |
| **Restoring something damaged** | **Can end as a success.** A restore counts only after `plakar check` |
| Cleaning up while something else runs | Refused. Its lock can stay for up to ten minutes, so the jobs wait for it |
| **A file that can't be read** | **The backup says "1 error" and still ends as a success** |
| SQLite, Litestream, Rivet | No integration found. They need a consistent copy first |
| Kubernetes volumes | The version found is a beta, and its preferred way needs volume snapshots, which `local-path` doesn't have. Not used |
| etcd | The version found (1.1.0-beta.4) can't sign in with a certificate, which Talos's etcd needs. Not used |

**The lock covers each piece from when it was written.** A new backup points at pieces that are already there, and those can be older than 30 days. So a rule on the bucket also forbids the jobs' key to delete old versions of an object. What it deletes is only hidden, and stays for another 31 days. Task 1.1 tries it before the first real backup.

**Not confirmed:** Plakar with the real R2 and Scaleway, Scaleway's object lock in Amsterdam, the size of Tartan's bucket and the time and memory a copy of it needs (a 60 MB copy took up to 500 MB), and whether Tartan starts from a copy of its whole bucket. Tasks 1.1 to 1.4 answer these before anything depends on them. Plakar's website couldn't be opened from here, so this rests on its source, the manual in it and search results.

## Decisions

### D1 One store, and nobody can empty it
All backups go to one Plakar store in a private bucket with object lock in compliance mode: for 30 days no one can delete or change what was written, with any key. That includes David, and the bucket can't be removed in that time. Plakar deduplicates across the whole store.

### D2 One job for each source
Three CronJobs in the namespace `backups` run every hour. One failing doesn't stop the others.

| Job | How it gets a consistent copy |
| --- | --- |
| Tartan | At 20 past, after the archives of that hour. It waits until all three are there, copies them first and then the rest of the bucket: what an archive refers to was written before it. The leftovers of the move from Fly are skipped |
| Warpgate | Litestream restores the newest copy to an empty folder, SQLite checks it, and Plakar takes the file. Warpgate isn't touched |
| Cluster | Talos writes a snapshot of etcd, and Plakar takes the file |

The jobs only have read access to Tartan's and Warpgate's buckets.

### D3 A job doesn't trust Plakar's exit code
After each backup the job reads the number of errors that Plakar recorded in it. Anything but zero fails the job. Only a clean backup writes a small unencrypted note to a bucket of its own: the source and the time, nothing else.

### D4 The alarm reads the notes
A scheduled pipeline on Tartan's build machines reads the notes every hour, with a key for those alone. It fails when the newest backup of a source is older than 3 hours or its newest restore older than 8 days. So a job that never ran is noticed too. The issue is opened and closed by the approved change [`pipeline-starts`](../../../../tartan/openspec/changes/pipeline-starts/proposal.md). Until that is built, the failed run is only visible on the Builds page.

### D5 A restore every week
A job restores the newest backup of each source into an empty folder, and then writes its own note:

- Tartan: the three archives unpack, and a sample of the bucket's objects matches the originals.
- Warpgate: SQLite finds no damage, and the accounts are there.
- Cluster: `etcdutl` accepts the snapshot.
- The store: `plakar check` over that week's backups.

That proves the files. Whether Tartan runs from them is tried by hand, once before the changeover and then every six months: a second copy of Tartan with its own bucket, started from Plakar alone.

### D6 Our own image
Plakar's ready-made integrations need an account at plakar.io. The image builds Plakar and the S3 integration from source at fixed versions, adds Litestream and `talosctl`, and turns off Plakar's daily check for updates. No account and no Plakar service is used.

### D7 The key
`infrastructure/backups` makes the key and writes it to a folder in Infisical that only the namespace `backups` can read, together with the buckets' keys. Plakar has no command to change a store's key, so a new key means a new store.

The key is in two places, at two companies: Infisical, and the project's state in Cloudflare R2. Neither is in the cluster, or at Scaleway beside the backups. If one is lost, the other still has it. If both are lost at the same time, nobody can read the backups again.

Nothing in the configuration makes a new key as long as its resource isn't changed. `cuenv i destroy` gets no credentials there. cuenv can't mark a resource as never to be replaced, so whoever applies must still read the plan. If the key was replaced anyway, the jobs can't open the store and fail, and the old key is in Infisical's version history and in the last 100 versions of the state.

## Rollout

Nothing is taken away before step 5, and the cluster's database comes last because it needs a server change.

1. **Try it.** The open points above, with test buckets.
2. **Store and keys.** David applies `infrastructure/backups`.
3. **Tartan and the alarm**, in the next platform bundle. Warpgate follows when it is live.
4. **Restore Tartan from Plakar alone**, beside the real one.
5. **Changeover.** The README names Plakar as the way to restore, and the archives in Tartan's bucket become its first step. They keep running.
6. **The cluster's database**, once applies in `projects/rawkode.cloud` are allowed again.

### Steps only David can do

| Step | What | Undo |
| --- | --- | --- |
| 1. Scaleway access | The API key that's already in 1Password. It must be David's own, with rights for projects, IAM and Object Storage | Nothing changes |
| 2. Apply the infrastructure | `cuenv i apply` in `infrastructure/backups`, after reading its plan. It must show new resources only | Apply the commit before. The bucket stays until its 30 days are over |
| 3. Release the bundle | `kubectl apply -f manifests/flux-sync.yaml` | Apply the digest before |
| 4. Let the backup read etcd | `cuenv -e production i apply` in `projects/rawkode.cloud`, after the note in the README is gone and the plan shows only this | Apply the commit before |

## Restoring

The README gets the exact commands. In short:

| Lost | Way back |
| --- | --- |
| One engine's disk | As today, from the archive in Tartan's bucket |
| Tartan's bucket, or the Cloudflare account | Restore the bucket from Plakar into a new one, point Tartan at it, and start the engines from the archives in it |
| Warpgate's bucket | Restore the database from Plakar and let Litestream start a new copy |
| One server for good, or the cluster | Restore the snapshot from Plakar and start Talos from it (`talosctl bootstrap --recover-from`). Volumes come back empty, so Tartan's engines follow |
| A deleted or damaged thing | Any earlier hour, day or month |

David's computer, Scaleway access and the key, from Infisical or from the state, are enough to read every backup. The cluster isn't needed.

## Limits

- **Up to about two hours of Tartan** are lost if its whole bucket is. If only disks are lost it is up to one hour, as today.
- **Git can be a few minutes ahead of Tartan's database** in a backup, because the two are copied one after the other. Step 4 of the rollout shows what that does to pushes in between.
- **Warpgate's changes of the last hour** are lost only if Cloudflare's copy is lost too.
- **Deleted data stays** for at least 30 days and up to a year. That includes something deleted from Tartan for a good reason.
- **If the Scaleway account is lost**, the servers and the backups are too. Tartan and Warpgate still have their data in R2, and the cluster is built again from Git.
- **The cluster holds the key** to its backups. Someone with full control of it can read them, but can't delete them for 30 days.
- **While applies are on hold**, the cluster's database has no backup.
