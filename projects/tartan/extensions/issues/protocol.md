# Issues (issues.tartan.rawkode.academy)

Each repository or project installation has its own numbered issues. Use the returned `key` for display (`WEB-1` or `#1`) and the integer `number` for writes, routes and pagination. The optional `project` field is a directory filter. It never selects an installation.

Pass exactly one of `number` and `key` to `issues_get`. The latter accepts `#1`, current keys and retired aliases such as `web-1` in the selected installation. Use `q` on `issues_list` to include matching titles too. Issue numbers run from 1 through 2147483647. Callers cannot set `number` or `key` when opening an issue.

In Markdown, `WEB-1` links within the repository and `other/wiki#WEB-1` selects a different repository. Only an eligible landed commit with a final line such as `Closes: WEB-1` can close an issue automatically. The repository must enable the destination in `settings.closeFromCommits`. A foreign path never triggers a close.

- `issues_properties` lists the repository's properties: each one's `name`, `kind` (`shorttext`, `longtext`, `number`, `date`, `boolean`, `select`, `multiselect`, `person`, `url` or `money`) and its constraints (`options`, `labels`, `min`, `max`, `maxLength`, `currency`, `default`). Read it before setting properties.
- `issues_list` lists a repository's issues, newest first (`state`: `open` by default, `closed` or `all`; `limit` ≤ 100; `project` for one project's, with its counts). It returns no bodies; `issues_get` returns one issue with its body and its `comments`, oldest first.
- `issues_create` opens an issue (`title` ≤ 200 characters, `body` ≤ 20000, Markdown; `project` optional; `properties` by name). Search the open issues first instead of filing a duplicate. A participant (who may participate but not write) cannot set `properties`.
- `issues_update` changes the title, body, `properties` or `state` in one write (Developer); null, an empty string or an empty list clears a property (and on `issues_create` leaves it unset), and `expectedVersion` refuses a stale write.
- `issues_close` and `issues_reopen` change an issue's state (Developer). Both are idempotent: `changed` is false when the issue already was in that state.
- `issues_comment` adds a comment to an issue, open or closed (`number`, `body` ≤ 20000, Markdown, not empty). Participants may comment.
- With `project`, `issues_get`, `issues_comment`, `issues_close` and `issues_reopen` find only that project's issues.

Property values: text as strings (`longtext` is Markdown), `date` as `YYYY-MM-DD`, `person` as a DID (`did:plc:ewvi7nxzyoun6zhxrhs64oiz` or `did:web:rawkode.dev`; resolve a handle with the forge's `POST /-/api/people/resolve`), `url` as an `http` or `https` URL, `money` as an integer of minor units in the property's currency (`1250` is GBP 12.50), `multiselect` as a list of distinct options. A value that does not fit its property is refused with `invalid`.

Over MCP `project` is taken as written: it is not checked against the project graph or a project's switch.

The author of an issue or a comment is the caller (for an agent, the user it acts for is recorded too). Issues itself opens, comments on and closes an issue for a scheduled pipeline that fails, when Cuenv Build is set to report those; its author is `{"kind": "ext", "name": "Cuenv Build"}`.
