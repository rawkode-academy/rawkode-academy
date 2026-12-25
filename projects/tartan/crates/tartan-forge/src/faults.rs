//! Lets a test stop an actor at a named step, as a crash there would. Outside tests the steps
//! compile to nothing.

#[cfg(any(test, feature = "test-utils"))]
mod armed {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::{Mutex, PoisonError};

    use rivetkit::prelude::*;

    static ARMED: Mutex<BTreeMap<String, VecDeque<String>>> = Mutex::new(BTreeMap::new());

    /// Has the actor `id` stop, once, when it reaches `step`.
    pub fn arm(id: &str, step: &str) {
        arm_sequence(id, &[step]);
    }

    /// Inject these failures in order, ignoring other checkpoints in between.
    pub fn arm_sequence(id: &str, steps: &[&str]) {
        let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        if steps.is_empty() {
            armed.remove(id);
        } else {
            armed.insert(
                id.to_owned(),
                steps.iter().map(|s| (*s).to_owned()).collect(),
            );
        }
    }

    /// Fail an operation without stopping its actor.
    pub(crate) fn fail(id: &str, step: &str) -> anyhow::Result<()> {
        let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(queue) = armed.get_mut(id)
            && queue.front().is_some_and(|at| at == step)
        {
            queue.pop_front();
            if queue.is_empty() {
                armed.remove(id);
            }
            anyhow::bail!("injected failure at {step}");
        }
        Ok(())
    }

    /// The actors that have not reached their step yet.
    pub fn armed() -> Vec<String> {
        let armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        armed.keys().cloned().collect()
    }

    /// Stops the actor `id` here if a test asked for it: what it was doing fails, and it forgets
    /// everything that is not in its database.
    pub(crate) fn reach<A: Actor>(ctx: &Ctx<A>, id: &str, step: &str) -> anyhow::Result<()> {
        if let Err(error) = fail(id, step) {
            ctx.sleep()?;
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "test-utils"))]
pub use armed::{arm, arm_sequence, armed};
#[cfg(any(test, feature = "test-utils"))]
pub(crate) use armed::{fail, reach};

#[cfg(not(any(test, feature = "test-utils")))]
#[allow(clippy::unnecessary_wraps)]
pub(crate) const fn reach<C>(_ctx: &C, _id: &str, _step: &str) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(not(any(test, feature = "test-utils")))]
#[allow(clippy::unnecessary_wraps)]
pub(crate) const fn fail(_id: &str, _step: &str) -> anyhow::Result<()> {
    Ok(())
}
