## Open decisions

Each has a suggested answer, and the rest of this change is written as if it were accepted.

| Question | Suggested | Why |
| --- | --- | --- |
| 1. How does a task read an input? | As a variable, `TARTAN_INPUT_TRACK` for `track` | cuenv needs no change, and a task takes only the ones it names. |
| 2. What does a run that a push or a schedule started get? | The declared defaults | The Play release runs for both. Today its GitHub job repeats every default in a script. |
| 3. Who hears of a failing schedule? | One issue per pipeline, only where `tartan.cue` asks for it | It is what the monitors do today, without each needing the right to write issues. |
| 4. Where do secrets live? | In Infisical only | A run already signs in there. Tartan then has nothing to leak or rotate. |
| 5. Who may start a run that can use production secrets? | Whoever has `builds.run`, unless the environment asks for an approval | It is so today. A store release gets an environment of its own with `approval: true`. |

## The jobs this is for

Read from the workflows on GitHub on 24 December 2026. All of them run on Linux.

| Job | Starts | Needs from this change | Needs besides |
| --- | --- | --- | --- |
| Dern and Sough Google Play release | Push, by hand | Inputs | Hosts for Google, its own build number |
| YouTube sync, YouTube analytics and video updates monitors | Hourly or daily | The issue | Nothing. They must move before issues are turned off on GitHub |
| Website speed check | Daily | The issue | `PAGESPEED_API_KEY`, which isn't set anywhere today, so it fails every day |
| Telemetry retention, Rawkode Chat | Daily | The issue, if wanted | Its secrets from Infisical |
| Dern and Sough advisories | Daily | The issue, if wanted | Nothing |
| Dern on Android devices | Daily | The issue, if wanted | More than an hour, which no build here gets, and a machine that can run emulators |
| cuenv advisories and fuzzing, Apsides nightly | Daily | The issue, if wanted | Builds of those repositories on Tartan. Apsides needs Docker |
| YouTube apply | By hand | Nothing | An environment, so that two runs take turns and none is cut off |
| Release of the Today app (`rawkode`) | By hand | Inputs | Its signing keys from GitHub to Infisical |

## Decisions

### D1 Inputs are declared where GitHub's are
cuenv's schema already has `when: manual: {<name>: {description, required, default, type, options}}`. Tartan reads the same block from the default branch, so a pipeline moves without being rewritten.

```cue
playRelease: {
	environment: "play"
	when: manual: {
		track: {
			description: "Google Play track"
			type:        "choice"
			options: ["internal", "production"]
			default: "internal"
		}
	}
}
```

The types are `string` (the default), `boolean` and `choice`. GitHub's `environment` type is refused: on Tartan the pipeline names its environment, and a person can't pick another one.

### D2 The forge checks the values
A value reaches a shell on a machine with production secrets. The forge checks it against the declaration and refuses unknown names, a missing required one, a choice that isn't an option, more than 1,024 characters and control characters. It does so when it creates the run, so the page and the tool can't differ.

### D3 Inputs arrive as variables
The runner sets `TARTAN_INPUT_` and the name in capitals, with `-` as `_`. A task asks for it by name, as for every variable of the run:

```cue
env: TARTAN_INPUT_TRACK: cuenvPassthrough: true
```

A value is never put into a command line or a script by Tartan. An input without a value sets no variable.

### D4 Inputs are public within the run
They show on the run's page and in the tools to whoever may see builds, and to the person who approves the run. They are no place for a secret, and the form says so.

### D5 The person's choice survives a push
Today a push to main replaces every queued run of the same pipeline on main. A person who chose the production track would get the push's run with the defaults instead. A run that a person started is therefore replaced only when somebody cancels it. Runs in one environment still take turns.

### D6 Issues writes the issue, Cuenv Build only reports
A schedule has no person behind it, and an extension can call Issues' tools only for a person. So Cuenv Build records an event, and Issues, which already owns its data, acts on it. The core needs no change, and nobody gets a token that writes issues.

### D7 The issue carries no output
Issues are visible to everyone who can read the repository, and builds only to members. The issue names the pipeline, the time and the run, and links to it.

### D8 It is off until asked for
In a monorepo Cuenv Build is installed on the repository and on every project, and both see the same run. The setting is given to one of them:

```cue
extensions: "cuenv-build.tartan.rawkode.academy": settings: scheduleIssues: true
```

### D9 No run number
Google Play needs a number that only grows, and today's jobs use GitHub's run number. Dern's release script already asks Play for the highest number it has seen, so it can take the next one, and Sough's can do the same. It then never falls below the numbers that GitHub's runs used. That is a change to the two scripts, not to Tartan.

## How a run gets its secrets

This part exists. It is written down here because the jobs above depend on it.

1. The pipeline names an `environment`, and `tartan.cue` says which branches and hosts it has and whether it needs an approval.
2. The forge lets the run start and signs a token that says which repository, branch and environment it is for.
3. cuenv signs in to Infisical with that token and resolves the secrets the tasks name. It removes them from the output.

Three steps outside this change come first: the `infrastructure/bootstrap` apply, which makes Infisical trust Tartan's token; the cuenv release with `identityId`; and moving the secrets that jobs still take from GitHub or 1Password to Infisical.

## Rollout

1. The forge and the runner. Without a declared input nothing changes, except that a push no longer replaces a person's queued run.
2. Cuenv Build with inputs.
3. Issues, then Cuenv Build's `scheduleIssues`. The setting on one monitor first, beside its GitHub job, for a week.

Going back to an older Cuenv Build hides the form. A pipeline whose inputs all have defaults still starts.

## Limits

- A build may take an hour at most. Dern's Android device tests ran for five hours on GitHub on 23 December and failed, so they need a smaller job first.
- Two scheduled runs of a pipeline can overlap when one takes longer than its interval, unless it names an environment. No job above does.
- If Tartan is down, no schedule runs and no issue tells of it. Watching Tartan itself stays outside Tartan.
- The HTTP dispatch takes no inputs, because it names its own commit and can't use an environment.
