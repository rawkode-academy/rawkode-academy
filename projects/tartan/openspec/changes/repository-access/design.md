## Decisions

**Evaluated in the forge, not in an extension.** The forge checks every push and API call, so it has to know the answer without starting an extension. Extensions only name permissions and say what each opens.

**One wire format.** The gateway sends `rights`: the old levels (`read`, `participate`, `write`, `admin`) and dotted permissions. The extension's manifest turns those into what its code sees, so an extension that knows nothing of permissions keeps working.

**`*` is `write`, not `admin`.** Someone with every permission in a repository still can't create repositories or push to `main`.

**The change is judged on what would land.** The forge evaluates the commit a landing makes, imports included, and compares it with the applied `access`. An invalid configuration may land, because the last valid one stays in force.

**An owner's token doesn't push to `main` once `access` is set.** The forge asks before the commits arrive, so it can't tell yet whether a push changes `access`.

**CI trust sticks to the branch.** It lasts from the first push by somebody without `builds.trusted` until the branch is deleted, since later commits build on theirs.

**A mirrored branch counts as trusted CI.** The other host runs its own workflows with its own secrets.

## Rollout

1. Deploy the forge. Repositories without `access` keep working with the extension versions they have.
2. Raise the extension versions. `pulls.open` and the other permissions of an extension exist only from the version that declares them, so an `access` that names them needs that version.

A forge from before this change can run on the same data. It ignores `access` that is already applied and refuses a new configuration that sets it. It can't load the new extension versions, because it doesn't know `allow`: they answer with an error until `tartan.cue` names the earlier versions and drops `access`. Their data stays.

## Limits

- Making access tokens and connecting agents still needs the forge's `readers`.
- Listings can be up to 30 seconds behind.
- Permissions are for a whole repository, not for a project or a folder.
