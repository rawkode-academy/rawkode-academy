## Purpose

Supply typed Panda recipes, generated CSS and Vue controls to Academy applications.

## ADDED Requirements

### Requirement: Build consumable styles

The package build SHALL generate the styled-system stylesheet and helpers from the configured sources with preflight disabled. The check script SHALL verify generated files before Vue type checking.

#### Scenario: Clean package build

- **WHEN** the source and dependency versions are unchanged and a full check succeeds
- **THEN** the generated stylesheet exists and Panda reports no missing or stale files

### Requirement: Block a pending action

An anchor Button SHALL lose its destination and advertise a disabled link while disabled or loading. A native Button SHALL use its disabled attribute. Both SHALL report busy while loading.

#### Scenario: Loading navigation

- **WHEN** a Button has an href and loading is true
- **THEN** the rendered anchor has no href and has link role, aria-disabled and aria-busy

### Requirement: Propagate tab selection

Tabs SHALL default to the first item's value when no default is given and emit both update:modelValue and valueChange with the selected value.

#### Scenario: Select the second tab

- **WHEN** Ark reports selection of the second supplied item
- **THEN** both events carry that item's value and its panel uses the corresponding named slot
