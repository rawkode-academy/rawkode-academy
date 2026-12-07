//! The state machine abstraction every Dern protocol is written against.
//!
//! A state machine is a pure value: it takes an event and returns its next
//! state plus the effects a driver must carry out. It never performs IO.
//! Drivers (the engine, the iroh pairing transport, the CLI) execute the
//! effects and feed results back as events. This keeps every protocol
//! testable without a network and lets a driver persist a machine between
//! steps.

use crate::Result;

/// A pure, event-driven state machine.
pub trait StateMachine: Sized {
    /// Inputs the machine reacts to.
    type Event;
    /// Work the machine asks its driver to do.
    type Effect;

    /// Name of the current state, for logs and errors.
    fn state_name(&self) -> &'static str;

    /// Consumes an event, returning the next state and the effects to run.
    fn handle(self, event: Self::Event) -> Result<(Self, Vec<Self::Effect>)>;

    /// Whether the machine has reached a final state.
    fn is_terminal(&self) -> bool;
}

/// Feeds a sequence of events to a machine, collecting every effect.
pub fn run<M: StateMachine>(
    mut machine: M,
    events: impl IntoIterator<Item = M::Event>,
) -> Result<(M, Vec<M::Effect>)> {
    let mut effects = Vec::new();
    for event in events {
        let (next, mut out) = machine.handle(event)?;
        effects.append(&mut out);
        machine = next;
    }
    Ok((machine, effects))
}
