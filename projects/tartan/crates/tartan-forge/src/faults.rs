//! Lets a test stop an actor at a named step, as a crash there would. Outside tests the steps
//! compile to nothing.

#[cfg(any(test, feature = "test-utils"))]
mod armed {
    use std::collections::BTreeMap;
    use std::sync::{Mutex, PoisonError};

    use rivetkit::prelude::*;

    static ARMED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

    /// Has the actor `id` stop, once, when it reaches `step`.
    pub fn arm(id: &str, step: &str) {
        ARMED
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.to_owned(), step.to_owned());
    }

    /// The actors that have not reached their step yet.
    pub fn armed() -> Vec<String> {
        let armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        armed.keys().cloned().collect()
    }

    /// Stops the actor `id` here if a test asked for it: what it was doing fails, and it forgets
    /// everything that is not in its database.
    pub(crate) fn reach<A: Actor>(ctx: &Ctx<A>, id: &str, step: &str) -> anyhow::Result<()> {
        let mut armed = ARMED.lock().unwrap_or_else(PoisonError::into_inner);
        if armed.get(id).is_none_or(|at| at != step) {
            return Ok(());
        }
        armed.remove(id);
        ctx.sleep()?;
        anyhow::bail!("stopped at {step} by a test")
    }
}

#[cfg(any(test, feature = "test-utils"))]
pub(crate) use armed::reach;
#[cfg(any(test, feature = "test-utils"))]
pub use armed::{arm, armed};

#[cfg(not(any(test, feature = "test-utils")))]
#[allow(clippy::unnecessary_wraps)]
pub(crate) const fn reach<C>(_ctx: &C, _id: &str, _step: &str) -> anyhow::Result<()> {
    Ok(())
}
