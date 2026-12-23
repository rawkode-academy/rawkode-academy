## Why

Only the forge's owners can change anything, and they can do so everywhere. Other people should be able to push branches and open pull requests in one repository without touching its default branch, and the repository should say who they are.

## What Changes

A repository's `tartan.cue` names people, groups and roles, and gives them permissions:

```cue
access: {
	roles: contributor: permissions: ["branches.push", "pulls.open", "builds.read"]
	groups: friends: {members: ["alice"], roles: ["contributor"]}
	users: alice: identity: "corp:sub:248289761001"
}
```

- **Roles are the repository's own.** Tartan offers a list of permissions and no built-in role.
- **`main` stays closed.** Only the forge's owners push to it. Everybody else lands pull requests.
- **Changes to `access` are guarded.** The pull request shows who gets or loses what, and landing it needs `access.change`, which no token or agent has.
- **CI doesn't trust new people.** Without `builds.trusted`, runs get no deployment login and no secrets, and publish no images.
- **Extensions declare permissions** in their manifest, such as `pulls.land`. One that declares none has `<extension>.write`.
- **BREAKING**: a private repository no longer shows to the forge's `readers` and `participants`, only to owners and the people its `access` names.

## Capabilities

### New Capabilities
- `repository-access`: permissions per repository from its configuration.

### Modified Capabilities
- None.

## Impact

- Config: `access` in `tartan-config`, stored with the applied configuration.
- Gateway: rights worked out per repository for the API, Git, images and MCP.
- Forge: pushes, landing, CI trust tiers.
- Extensions: `access` and `allow` in manifests. Pull requests 0.5.2, Issues 0.12.0, Releases 0.2.0, Mirrors 0.2.0, Cuenv Build 0.6.0, Kanban 0.4.5.
- UI: an `accessChanges` node, the invite line in Settings.
