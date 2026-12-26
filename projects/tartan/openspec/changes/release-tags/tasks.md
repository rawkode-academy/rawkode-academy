## 1. Environments extension

- [x] 1.1 The setting `tags`, its schema, and the tag in the answer of `ci.start`
- [x] 1.2 Version 0.3.0

## 2. Forge

- [x] 2.1 Keep the tag with the attempt when it starts
- [x] 2.2 Promote an attempt that carries a tag also when a newer commit has arrived
- [x] 2.3 Move the tag after the images: check the annotation and the images it lists, one write, one event, the reason on the run when it can't
- [x] 2.4 Drop an earlier move when a later attempt passes
- [x] 2.5 The registry refuses other pushes to an image that has a release tag

## 3. Tests

- [x] 3.1 `release_tags` against the real engine: every scenario in the specification

## 4. Release job (tartan/monorepo, separate)

- [ ] 4.1 Annotate the settings with the images they use
- [ ] 4.2 Reuse the settings that a commit already has, and keep a practice release's settings under another name

## 5. Docs and checks

- [x] 5.1 Environments, Native CI and Images in docs/
- [ ] 5.2 Run scripts/e2e.sh
