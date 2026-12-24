## ADDED Requirements

### Requirement: Extensions know how a person is signed in
The context of a call SHALL say whether its caller signed in with a browser, with a command line or with a token. A call that an extension makes for that caller SHALL carry the same.

#### Scenario: Same person, two ways
- **WHEN** a person runs an action in the browser and then with their `tt` sign-in
- **THEN** the extension is told `browser` and then `cli`
