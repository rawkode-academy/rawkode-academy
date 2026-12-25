# people-biographies checks

The read model and rich text tests apply the migrations to disposable
Miniflare D1 databases. They cover both missing and backfilled biographies.
Run both suites after changing the schema or the GraphQL representation.

After `cuenv sync -A` and a frozen workspace install at the repository root,
run `bun test` from the service directory. No live database is required.

In Tartan Builds, open `academy-service-checks / check` for the exact pull
request head and select `people-biographies`. Check for a completed test summary, the
read-model Worker dry run and a successful task exit. If Tartan only reports
the pipeline result, keep the task unverified until a fresh run confirms all
three. This check never applies remote migrations.
