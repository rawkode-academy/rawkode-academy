## ADDED Requirements

### Requirement: A repository names its release tags

The Environments extension SHALL accept, for each environment, `tags`: a tag's name with the `project`, the `pipeline` and the `image` it follows. The image SHALL be named relative to the repository's path. The rules SHALL be read from the default branch. A tag that is a commit's full hash SHALL be refused, and so SHALL two rules for the same tag of the same image.

#### Scenario: A branch names itself a tag

- **WHEN** a branch adds a rule for its own pipeline and its run passes
- **THEN** no release tag moves

#### Scenario: Another pipeline uses the environment

- **WHEN** a pipeline that no rule names passes in `production`
- **THEN** its images get their commit as a tag, as today, and no release tag moves

### Requirement: Only a passed run on the default branch moves a release tag

The forge SHALL move a release tag only for an attempt that the environment let start with that tag, that ran a commit of this repository's default branch, and that passed. The tag that an attempt carries SHALL be fixed when it starts. Once a run has moved a release tag, every push to a tag of that image that doesn't come from a passed run SHALL be refused, also from an owner.

#### Scenario: A release passes

- **WHEN** a run of the named pipeline passes on `main` in the environment
- **THEN** the tag points at the image that run pushed

#### Scenario: A run fails

- **WHEN** a run of the named pipeline fails, is cancelled or finds nothing to do
- **THEN** the tag stays where it was

#### Scenario: Somebody pushes to the tag

- **WHEN** a person with write access pushes an image to a release tag that a run has moved
- **THEN** the registry answers 403 `DENIED`, and the tag stays where it was

#### Scenario: Somebody pushes settings for a commit

- **WHEN** an owner pushes an image to another tag of that image, such as a commit's hash
- **THEN** the registry answers 403 `DENIED`, so a later release of that commit can't pick it up

#### Scenario: The environment also allows other branches

- **WHEN** a run on another branch passes in an environment that has a release tag
- **THEN** the tag stays where it was

### Requirement: The release is complete before its tag moves

The forge SHALL promote every image of the attempt before it moves the tag. It SHALL then move the tag only if the image carries the annotation `academy.rawkode.tartan.images` and the repository holds each image listed there, by digest and outside the CI quarantine. Moving the tag SHALL append `registry.tag.updated` with the run and the digest it pointed at before. When the tag can't move, the run SHALL say why.

#### Scenario: An image is missing

- **WHEN** the settings list an image that the repository doesn't hold
- **THEN** the tag stays where it was, and the run names the missing image

#### Scenario: An image is reused

- **WHEN** the settings list an image that an earlier release published
- **THEN** it counts as there, and the tag moves

#### Scenario: The annotation is missing

- **WHEN** the image doesn't carry the annotation
- **THEN** the tag stays where it was, and the run says so

### Requirement: A newer commit doesn't stop a release

An attempt that carries a release tag SHALL promote its images and move the tag even when a newer commit has reached the default branch since it started.

#### Scenario: Main moves on during a release

- **WHEN** another push reaches `main` while a release runs, and the release passes
- **THEN** its images are promoted and the tag moves to it
- **AND** the newer commit's run starts after it has ended

### Requirement: Repeating a run is harmless, and a late retry never goes back

Moving a tag to the digest it already points at SHALL change nothing. When a move is still being retried and a later attempt with the same tag passes, the forge SHALL drop the earlier move.

#### Scenario: The same release runs twice

- **WHEN** a release's run is repeated and pushes the same images
- **THEN** the tag points at the same digest as before

#### Scenario: A retry comes late

- **WHEN** moving the tag for one release fails, a later release passes, and the first is due to be tried again
- **THEN** the tag stays at the later release

### Requirement: Running an earlier release again goes back to it

A new attempt of an earlier run SHALL follow the same rules as a new release, and SHALL move the tag back when it passes.

#### Scenario: Going back

- **WHEN** somebody with `builds.run` repeats an earlier release's run and it passes
- **THEN** the tag points at that release's image

#### Scenario: Going back during a release

- **WHEN** an earlier release is repeated while another release runs
- **THEN** it waits until that one has ended, and then the tag moves back
