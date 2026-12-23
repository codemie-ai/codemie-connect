//! Whose turn it is to open a window of the system for files and folders. Plugins open such windows
//! for themselves, with titles of their own, and Connect opens some about its own questions. The user
//! must not take one for the other, so they are never open side by side.
use super::codemie::Fail;
use super::Services;
use std::future::Future;
use tokio::sync::{Semaphore, SemaphorePermit};

/// So many windows of the system plugins can have open.
const PLACES: u32 = 64;

/// One of Connect's takes all places, and one of a plugin's own a single one.
pub(super) struct SystemWindows(Semaphore);

impl Default for SystemWindows {
    fn default() -> SystemWindows {
        SystemWindows(Semaphore::new(PLACES as usize))
    }
}

fn busy() -> Fail {
    Fail::new(
        "busy",
        "Another window of your computer waits for you to choose a file or folder",
    )
}

impl SystemWindows {
    /// The answer of a window of Connect's. While one is open, a plugin's too, there is no other.
    pub(super) async fn asking<T>(&self, window: impl Future<Output = T>) -> Result<T, Fail> {
        let _only = self.0.try_acquire_many(PLACES).map_err(|_| busy())?;
        Ok(window.await)
    }

    /// Fails while a window of the system is open, and a plugin's own can be titled like a part of
    /// Connect's question.
    pub(super) fn none_open(&self) -> Result<(), Fail> {
        match self.0.available_permits() < PLACES as usize {
            true => Err(busy()),
            false => Ok(()),
        }
    }
}

impl Services {
    /// The turn of a window of the system that a plugin opens for itself. None while Connect asks
    /// something: the user would take it for a part of that question.
    pub(super) fn window(&self) -> Result<SemaphorePermit<'_>, Fail> {
        // Taken first: a question that comes just now sees it, or is seen.
        let turn = self.windows.0.try_acquire().map_err(|_| busy())?;
        self.codemie.may_ask()?;
        Ok(turn)
    }
}
