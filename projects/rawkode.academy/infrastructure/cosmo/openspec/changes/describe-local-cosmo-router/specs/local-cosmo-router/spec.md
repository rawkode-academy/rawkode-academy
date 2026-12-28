## Purpose

Describe the local container launch recipe for inspecting a Cosmo execution configuration.

## ADDED Requirements

### Requirement: Validate prerequisites

The launcher SHALL stop for an unavailable container command, an unavailable explicitly selected YAML file or a specified environment file that does not exist.

#### Scenario: Missing environment file

- **WHEN** the selected runtime exists but the environment file path is absent
- **THEN** the recipe exits nonzero and names the missing file before invoking the runtime

### Requirement: Expose the effective port mapping

The current shell recipe SHALL use the exported host PORT and the configured internal port when constructing the runtime command.

#### Scenario: Positional and shell values differ

- **WHEN** the recipe receives positional port 3100 and exported port 3200 with the default container port
- **THEN** the runtime arguments map 3200 to 3002 and mount the router YAML read-only
- **AND** with no PORT in the environment the recipe exits with an unbound variable error when it reaches the port message
