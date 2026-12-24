## 1. Try it before anything depends on it

- [ ] 1.1 Plakar against a test bucket at Scaleway in Amsterdam with object lock of one day: backup, prune, maintenance, check, restore, a delete that must fail, and a delete of an old version after its lock has ended, which must fail for the jobs' key too
- [ ] 1.2 Plakar reading a test bucket in R2 with a read-only key
- [ ] 1.3 Measure Tartan's bucket: size, number of objects, change in a day. From that the job's memory, its duration and the cost in a month
- [ ] 1.4 In a separate Tartan: do the engines start from a copy of the bucket that Plakar made, with the archives of the same hour?
- [ ] 1.5 Can a pod reach the Talos API through the servers' firewall?

## 2. Infrastructure

- [ ] 2.1 `infrastructure/backups`: the store's bucket with object lock, a bucket for the notes, and a key for each
- [ ] 2.2 Read-only keys for Tartan's and Warpgate's buckets
- [ ] 2.3 The Infisical folder, the copy of the key, and an identity that can read only that folder
- [ ] 2.4 David makes the key and applies it (steps 1 and 2)

## 3. Jobs

- [ ] 3.1 The image: Plakar, its S3 integration, Litestream and `talosctl` at fixed versions, with a test that backs up and restores
- [ ] 3.2 The namespace `backups`: no rights in the cluster, out only to the two storage providers and DNS
- [ ] 3.3 The Tartan job, which waits for the hour's three archives
- [x] 3.4 The check of recorded errors and the notes, with a test in which one file can't be read
- [ ] 3.5 The daily job that applies the retention and cleans up
- [ ] 3.6 The weekly restore
- [ ] 3.7 The scheduled check on Tartan, and a test that a missing note fails it
- [ ] 3.8 Publish the bundle, and David releases it (step 3)

## 4. Changeover

- [ ] 4.1 Start a separate Tartan from Plakar alone, and compare repositories, issues and pull requests with the real one
- [ ] 4.2 README: what is backed up, how to restore each source, and how to do it without the cluster
- [ ] 4.3 Stop a job for three hours and see the issue open, then close
- [ ] 4.4 The Warpgate job, once Warpgate is live, and a restore of its database

## 5. The cluster's database

- [ ] 5.1 Wait until applies in `projects/rawkode.cloud` are allowed again
- [ ] 5.2 Let the namespace `backups` ask Talos for snapshots, and nothing else (`kubernetesTalosAPIAccess` with `os:etcd:backup`). David applies it (step 4)
- [ ] 5.3 The cluster job
- [ ] 5.4 Start a test cluster on one machine from a snapshot out of Plakar

## 6. Finish

- [ ] 6.1 Run every scenario of the specification
- [ ] 6.2 A reminder every six months for the restore of a whole Tartan
- [ ] 6.3 Close issue 5
