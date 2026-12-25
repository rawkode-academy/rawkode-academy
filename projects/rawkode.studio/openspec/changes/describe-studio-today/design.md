## Context

The descriptions were read from the source and its tests at main `3b8a5517`. They were not checked against production, and no show was run for them. Numbers such as leases and limits are the constants in the code.

## Decisions

### Describe today, including the gaps
A specification that describes the wanted product would hide what still needs building. Known gaps are requirements with a plain "does not".

### Write it as a change first
The descriptions arrive as additions in a change, so they can be reviewed in one place. After approval they are archived into `openspec/specs`, where later changes refer to them.

### Split by what a person does
The ten capabilities follow a show from sign-in to recording, not the source folders. A new feature should touch one or two of them.

## Risks

- **A description may be wrong.** The code wins until someone decides otherwise: correct the specification, or open a change for the code.
- **Limits will move.** Exact numbers are included where a producer would notice them, so changing one means changing the specification too.
