# people checks

The read model tests seed a disposable Miniflare D1 with `fixtures.sql`.
They cover gateway identity resolution and the migration from the original
service's database. Run both the query and migration tests after changing
the schema.

After `cuenv sync -A` and a frozen workspace install at the repository root,
run `bun test` from the service directory. No live database is required.

In Tartan Builds, open `academy-service-checks / check` for the exact pull
request head and select `people`. Check for a completed test summary, the
read-model Worker dry run and a successful task exit. If Tartan only reports
the pipeline result, keep the task unverified until a fresh run confirms all
three. This check never applies remote migrations.
