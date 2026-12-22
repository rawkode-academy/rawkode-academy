## Why

A push to a repository with many projects called every installation in turn to hand it its settings, and every event was offered to every installation. With 76 projects a new field in Issues' settings took 19 minutes to apply. Extensions should be light: started when something needs them, given their settings, and told only of the events they registered for.

## What Changes

- The repository keeps the plan: every installation's version, settings and registered events. A push stores it for all projects in one transaction and starts no extension.
- An installation catches up with the plan on its next use: a call, an event or a timer.
- A source asks the repository which installations registered for an event and tells only those. They fetch it into an inbox of their own.
- **BREAKING**: an installation receives events from when it was installed. A pattern with `history: true` gets the earlier ones too.
- **BREAKING**: an installation on a project no longer receives the events of extensions installed on the repository or on other projects.
- New event `settings.changed`, for extensions that act on new settings without being called.
- `extension.subscribed` is gone, and a failed migration no longer holds up a configuration.
