## Why

Tartan has no releases, so a repository that moves here from GitHub loses its versions, their notes and what people download. A monorepo needs them for each of its projects as well as for the whole. How versions are named, what notes say and who may withdraw one is product behaviour, so it belongs in an extension. The forge should only supply what an extension cannot do itself: list commits and create a tag.

## What Changes

- **Two operations in the `git` host import.** `commits` lists what one commit has and another lacks, for a directory if asked. `create-tag` asks the forge for a new annotated tag, and a `git.tagged` event answers. A manifest asks for the second as `tag` in `permissions.git`.
- **`host.installation`** says which repository and project an installation is on. An event carries no slot context, so an installation on a project could not name its own tags.
- **A Releases extension** (`releases.tartan.rawkode.academy`) for repositories and projects: drafts with notes and a next version read from the commits, publishing, withdrawing, files by address, and tags pushed by hand. As pages, actions and agent tools.

## Follow-ups

- Install it on every project of the Academy repository, after one project has used it.
- A pipeline that builds on a published release and attaches its files.
- Bring over GitHub's releases with the GitHub import.

## Impact

- `wit/tartan.wit` (additive), `tartan-extensions` (host functions, permission), `tartan-forge` (the update queue also carries tags, commit listing), `tartan` (`GitBranchUpdater`), the Rust SDK, one icon in `web`.
- New: `extensions/releases`.
