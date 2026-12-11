//! A Teams window the tests script: each answer is a function of the time (seconds on a
//! [`FakeClock`]), each call costs a set time on that clock, and every call is recorded.
use super::{CallWindow, TeamsUi, Tile};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A monotonic clock the tests move by hand (and the fake moves by each call's cost).
#[derive(Clone)]
pub struct FakeClock {
    start: Instant,
    now: Arc<Mutex<Instant>>,
}

impl FakeClock {
    pub fn new() -> FakeClock {
        let start = Instant::now();
        FakeClock {
            start,
            now: Arc::new(Mutex::new(start)),
        }
    }

    pub fn start(&self) -> Instant {
        self.start
    }

    pub fn now(&self) -> Instant {
        *self.now.lock().unwrap()
    }

    pub fn secs(&self) -> f64 {
        self.now().duration_since(self.start).as_secs_f64()
    }

    pub fn advance(&self, by: Duration) {
        *self.now.lock().unwrap() += by;
    }

    /// Moves the clock to `at` unless it is already past it.
    pub fn at_least(&self, at: Instant) {
        let mut now = self.now.lock().unwrap();
        *now = (*now).max(at);
    }
}

type Answer<T> = Box<dyn FnMut(f64) -> T + Send>;

/// Each call made, by name (`locate`, `muted`, `speaking`, `people`, `timer_s`, `sharing`), and
/// when (seconds).
pub type Calls = Arc<Mutex<Vec<(&'static str, f64)>>>;

pub struct FakeUi {
    clock: FakeClock,
    pub calls: Calls,
    /// What a call costs, by name.
    pub cost: Box<dyn Fn(&str) -> Duration + Send>,
    pub locate: Answer<Option<CallWindow>>,
    pub muted: Answer<Option<bool>>,
    pub speaking: Answer<Option<Vec<Tile>>>,
    pub people: Answer<Option<Vec<String>>>,
    pub timer_s: Answer<Option<u32>>,
    pub sharing: Answer<bool>,
}

impl FakeUi {
    /// A call window that is always there, unmuted, with no tiles or people, no share; 1 ms a call.
    pub fn new(clock: &FakeClock) -> FakeUi {
        FakeUi {
            clock: clock.clone(),
            calls: Calls::default(),
            cost: Box::new(|_| Duration::from_millis(1)),
            locate: Box::new(|_| {
                Some(CallWindow {
                    title: Some("Weekly sync".into()),
                })
            }),
            muted: Box::new(|_| Some(false)),
            speaking: Box::new(|_| Some(Vec::new())),
            people: Box::new(|_| Some(Vec::new())),
            timer_s: Box::new(|_| None),
            sharing: Box::new(|_| false),
        }
    }

    fn call(&mut self, name: &'static str) -> f64 {
        let t = self.clock.secs();
        self.calls.lock().unwrap().push((name, t));
        self.clock.advance((self.cost)(name));
        t
    }
}

/// How many calls named `name` were made, and when.
pub fn times(calls: &Calls, name: &str) -> Vec<f64> {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter(|(n, _)| *n == name)
        .map(|(_, t)| *t)
        .collect()
}

impl TeamsUi for FakeUi {
    fn locate(&mut self) -> Option<CallWindow> {
        let t = self.call("locate");
        (self.locate)(t)
    }
    fn muted(&mut self) -> Option<bool> {
        let t = self.call("muted");
        (self.muted)(t)
    }
    fn speaking(&mut self) -> Option<Vec<Tile>> {
        let t = self.call("speaking");
        (self.speaking)(t)
    }
    fn people(&mut self) -> Option<Vec<String>> {
        let t = self.call("people");
        (self.people)(t)
    }
    fn timer_s(&mut self) -> Option<u32> {
        let t = self.call("timer_s");
        (self.timer_s)(t)
    }
    fn sharing(&mut self) -> bool {
        let t = self.call("sharing");
        (self.sharing)(t)
    }
}
