## Decisions

### D1 The environment decides
The rule sits in the Environments extension, in `tartan.cue`, and is read from the default branch. The forge already asks that extension before a deploy starts, and keeps the hosts it answers with. The tag comes back in the same answer and is kept with the run in the same way. So a branch can't give itself a tag, and a change to the rules doesn't touch a run that has started.

A rule names one pipeline of one project. Other pipelines that use `production` move nothing.

### D2 One image carries the tag
Flux reads one thing, the cluster's settings, and those name every other image by its digest. So only the settings need the tag. Moving it is one write. Nobody can see half a release.

### D3 What "complete" means
The settings image lists the images it uses in the annotation `academy.rawkode.tartan.images`, as `forge@sha256:…`, separated by commas. The forge moves the tag only when this repository holds all of them outside the quarantine.

A list of names in `tartan.cue` would be simpler, but it can't work: the runner's image is reused when nothing in it changed, so it doesn't carry the new commit.

Without the annotation, the tag doesn't move. A release job that forgets it fails safely.

### D4 A newer commit doesn't stop a release
Today a run promotes its images only while its commit is still the newest that the pipeline ran for. A release takes more than ten minutes. If another push lands meanwhile, the run passes and publishes nothing. The next run compares itself with it, may find nothing to do, and the release never appears.

A run that carries a tag promotes whether or not it is the newest. That is safe because an environment lets one run of a pipeline in at a time.

### D5 Repeats and overlaps

| What happens | Result |
| --- | --- |
| The same run is repeated | The same images, and the tag stays or moves to them |
| Two releases at once | The second waits until the first has ended |
| Moving the tag fails, and is tried again after a newer release has passed | The late one is dropped. The tag never goes back by accident |
| The run finds nothing to do | The tag stays |
| The run fails or is cancelled | The tag stays |

### D6 Way back
**Run again** on the earlier release's run. It checks out that commit, passes the same rules, and the tag moves to its settings.

It needn't build anything. The release job first asks whether the registry already has settings for its commit. If so, it copies them into its quarantine, unchanged, and ends. This is part of the release job, not of Tartan.

So the job trusts settings that carry its commit. That is why nobody but a run may push any tag of that image, not only the release tag. A practice release must publish its settings under another name, or a real release would hand on what was only rehearsed.

It needs `builds.run`, as every rollback in an environment does. The next push to main that changes Tartan releases main again, so the bad change should be reverted too.

### D7 Why the job can't do it itself
A job's login pushes only to its own quarantine, and that must stay so: a branch's job has the same login. A stored key that can push tags would work without this change. It would also let whoever has it replace a release, and Tartan avoids stored secrets wherever it can.
