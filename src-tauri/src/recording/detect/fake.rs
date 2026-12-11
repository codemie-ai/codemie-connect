//! A detector the tests set: whether Teams holds the microphone, and how often it was asked.
use super::CallDetector;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct FakeDetector {
    held: Arc<AtomicBool>,
    asked: Arc<AtomicUsize>,
}

impl FakeDetector {
    pub fn hold(&self, held: bool) {
        self.held.store(held, Ordering::SeqCst);
    }

    pub fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl CallDetector for FakeDetector {
    fn teams_mic(&mut self) -> bool {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.held.load(Ordering::SeqCst)
    }
}
