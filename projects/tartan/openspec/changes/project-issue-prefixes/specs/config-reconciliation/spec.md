## ADDED Requirements

### Requirement: A project can configure its issue prefix in CUE

A project's `package tartan` MAY set `extensions."issues.tartan.rawkode.academy".settings.prefix`.
When applying `main`, the forge SHALL check the project after unifying it
with the root's `projects` defaults. Both the Issues CUE schema and the check
of inline settings SHALL require a supplied prefix to match
`^[A-Z][A-Z0-9]{0,9}$`. Omission from the effective settings means no prefix.

#### Scenario: A project adds just the prefix

- **GIVEN** root defaults install a compatible Issues version with a `type` property and each installation has issue 1
- **WHEN** the API project's `tartan.cue` sets `settings: prefix: "API"` on that entry
- **THEN** API keeps its version and property and displays `API-1`
- **AND** projects without a prefix and the repository still display `#1`

#### Scenario: A prefix includes digits

- **WHEN** a project configures `K8S` and creates its tenth issue
- **THEN** Tartan supplies the separator and shows `K8S-10`

#### Scenario: An invalid value leaves the last valid configuration in force

- **GIVEN** the API project uses `API`
- **WHEN** a proposed prefix is `""`, `"api"`, `"1API"`, `"API-"`, `"A B"`, `"ABCDEFGHIJK"`, `null` or a number
- **THEN** the forge records `config.refused` for that project with the setting path and reason
- **AND** API keeps `API`, other valid projects apply and no issue changes

#### Scenario: A setting that cannot take effect

- **WHEN** a prefix is supplied on the repository's own Issues installation or for an Issues version that lacks prefix support
- **THEN** the forge refuses that scope's configuration and explains where to set the prefix or which package to upgrade

### Requirement: One project owns each prefix in a repository

The repository SHALL reserve a prefix for the project's stable cuenv name
when the configuration first applies successfully. Its owner MAY change or
remove the active prefix. Every prefix it has used SHALL remain an alias for
that project alone. Another repository MAY use the same prefix independently.
The forge SHALL refuse conflicting claims with `config.refused`, naming the
prefix and projects, and keep each refused project's previous configuration.

#### Scenario: Two repositories reuse a prefix

- **WHEN** project `site` in `acme/store` and project `docs` in `other/wiki` both claim `WEB`
- **THEN** both applications succeed and each project's first issue is `WEB-1`
- **AND** changing the prefix in `other/wiki` leaves the reservation and numbering in `acme/store` unchanged

#### Scenario: Two first claims arrive together

- **WHEN** `api` and `web` both request the unclaimed prefix `APP` on the same push
- **THEN** neither gets `APP`, regardless of evaluation order, and unrelated valid projects apply
- **AND** a later corrected push can assign `APP` to either one

#### Scenario: A project tries to take another project's prefix

- **GIVEN** `api` already owns `API`
- **WHEN** `web` requests `API`, even if `api` changes to `CORE` in the same push
- **THEN** the forge refuses the claim by `web` and `API` still belongs to `api`

#### Scenario: The directory changes and the project is later restored

- **GIVEN** project `api` owns `API` and has issue 12
- **WHEN** its directory moves, then it is removed and restored with the same name and configuration
- **THEN** its reservation survives, its issues are unavailable while it is absent, and `API-12` finds the original issue after restoration
