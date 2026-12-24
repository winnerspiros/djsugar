//! The thread that keeps the sound's devices. Opening a phone's output takes a tenth of a second or more, and
//! the device's streams cannot leave the thread that made them, so the outputs are made, opened, let go and
//! reopened on a thread of their own: the screen's thread only sends what it wants and reads what was last
//! said, and never waits on a device. What is asked meanwhile (a song loaded, a deck played) goes to the
//! engine as ever and is heard once the device is there.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::output::{AudioSetup, Health, Outputs};

type Job = Box<dyn FnOnce(&mut Outputs) + Send>;

/// What the outputs last said of themselves, for the screen to read without waiting.
#[derive(Default)]
struct Said {
    main_status: String,
    route_status: Vec<String>,
    input_status: Vec<String>,
    input_delays: Vec<Option<f64>>,
    realtime_denied: bool,
}

/// The screen's side of the keeper thread.
pub(crate) struct Keeper {
    jobs: Option<Sender<Job>>,
    said: Arc<Mutex<Said>>,
    /// A look for a lost device is already waiting on the thread, so asking often does not pile them up.
    recovering: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Keeper {
    pub(crate) fn start(engine: crate::engine::Engine, setup: AudioSetup, health: Arc<Health>) -> Self {
        let (jobs, rx) = mpsc::channel::<Job>();
        let said = Arc::new(Mutex::new(Said::default()));
        let thread = {
            let said = said.clone();
            std::thread::Builder::new()
                .name("sound-keeper".into())
                .spawn(move || {
                    let mut outputs = Outputs::new(engine, &setup, health);
                    tell(&outputs, &said);
                    run(&mut outputs, &rx, &said);
                })
                .expect("spawn the sound's keeper")
        };
        Self { jobs: Some(jobs), said, recovering: Arc::default(), thread: Some(thread) }
    }

    fn send(&self, job: impl FnOnce(&mut Outputs) + Send + 'static) {
        if let Some(j) = &self.jobs {
            let _ = j.send(Box::new(job));
        }
    }

    /// Asks the thread for something and waits for it: only for the settings' windows, never for a frame.
    fn ask<T: Send + 'static>(&self, f: impl FnOnce(&mut Outputs) -> T + Send + 'static) -> Option<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.send(move |o| {
            let _ = tx.send(f(o));
        });
        rx.recv().ok()
    }

    /// Lets the devices go or takes them again, on the keeper's thread; returns at once.
    pub(crate) fn rest(&self, on: bool) {
        self.send(move |o| {
            let began = Instant::now();
            o.rest(on);
            if !on {
                crate::note(&format!(
                    "the sound wakes on its own thread, device taken in {} ms",
                    began.elapsed().as_millis()
                ));
            }
        });
    }

    /// Looks for a lost device on the keeper's thread; what it finds comes back as alerts.
    pub(crate) fn recover(&self, alerts: &crate::Alerts) {
        if self.recovering.swap(true, Ordering::AcqRel) {
            return;
        }
        let (alerts, recovering) = (alerts.clone(), self.recovering.clone());
        self.send(move |o| {
            if let Some(a) = o.recover() {
                crate::alert(&alerts, a);
            }
            recovering.store(false, Ordering::Release);
        });
    }

    pub(crate) fn configure(&self, setup: &AudioSetup) {
        let setup = setup.clone();
        self.send(move |o| o.configure(&setup));
    }

    pub(crate) fn configure_inputs(&self, setup: &AudioSetup) {
        let setup = setup.clone();
        self.send(move |o| o.configure_inputs(&setup));
    }

    pub(crate) fn watch_input(&self, device: Option<&str>) {
        let device = device.map(str::to_owned);
        self.send(move |o| o.watch_input(device.as_deref()));
    }

    pub(crate) fn input_levels(&self) -> Vec<(String, Vec<f32>)> {
        self.ask(|o| o.input_levels()).unwrap_or_default()
    }

    fn with<T>(&self, f: impl FnOnce(&Said) -> T) -> T {
        let said = self.said.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&said)
    }

    pub(crate) fn main_status(&self) -> String {
        self.with(|s| s.main_status.clone())
    }

    pub(crate) fn route_status(&self) -> Vec<String> {
        self.with(|s| s.route_status.clone())
    }

    pub(crate) fn input_status(&self) -> Vec<String> {
        self.ask(|o| o.input_status()).unwrap_or_else(|| self.with(|s| s.input_status.clone()))
    }

    pub(crate) fn input_delays(&self) -> Vec<Option<f64>> {
        self.with(|s| s.input_delays.clone())
    }

    pub(crate) fn realtime_denied(&self) -> bool {
        self.with(|s| s.realtime_denied)
    }
}

impl Drop for Keeper {
    /// Stops the devices before returning, as dropping the outputs here did.
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn run(outputs: &mut Outputs, rx: &Receiver<Job>, said: &Mutex<Said>) {
    while let Ok(job) = rx.recv() {
        job(outputs);
        tell(outputs, said);
    }
}

fn tell(o: &Outputs, said: &Mutex<Said>) {
    let mut s = said.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    s.main_status.clone_from(&o.main_status);
    s.route_status.clone_from(&o.route_status);
    s.input_status = o.input_status();
    s.input_delays = o.input_delays();
    s.realtime_denied = o.realtime_denied();
}
