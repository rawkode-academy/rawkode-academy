## Purpose

Supply typed Panda recipes, generated CSS and Vue controls to Academy applications.

## ADDED Requirements

### Requirement: Build consumable styles

The package build SHALL run `panda build` over `./src/**/*.{ts,vue}` with preflight disabled and strict tokens. The check script SHALL run `panda build`, then `panda check`, then `vue-tsc --noEmit`.

#### Scenario: Clean package build

- **WHEN** the package check script runs
- **THEN** `panda build`, `panda check` and `vue-tsc --noEmit` run in that order and each must succeed for the script to succeed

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
