## Purpose

Resume daily Kubele guesses and weekly CNIcon rounds under the signed-in player's account.

## ADDED Requirements

### Requirement: Restore a valid daily game

Kubele SHALL prefer server guesses when supplied and reject saved guesses exceeding six, repeating a guess or continuing after a win.

#### Scenario: Conflicting device state

- **WHEN** the same account has a finished server result and a different local list
- **THEN** the restored session uses the server guesses

### Requirement: Clamp weekly timing and reset streaks

CNIcon SHALL clamp remaining time to the 15-second round and award no points for a wrong or missing answer. A miss SHALL reset the multiplier.

#### Scenario: Interrupted streak

- **WHEN** two immediate correct answers are followed by a miss and another immediate correct answer
- **THEN** the four answers earn 1000, 1100, 0 and 1000 points respectively
