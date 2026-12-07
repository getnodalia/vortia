// SPDX-License-Identifier: GPL-3.0-or-later
//! One solve at a time on a thread of its own, asked again whenever what was asked changes.
//!
//! A page keeps its [`Job`] and calls [`Job::tick`] once a frame with the setup it shows: the
//! job starts a solve when the setup differs from the last one asked for and none is running, and
//! hands back the answer of a finished one. The window never waits.

use eframe::egui;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

/// What a finished solve comes back with: the setup it answers, and the answer or why not.
pub type Finished<S, T> = (S, Result<T, String>);

/// A solver run off the window's thread.
pub struct Job<S, T> {
    asked: Option<S>,
    running: Option<(S, Receiver<Result<T, String>>)>,
}

impl<S, T> Default for Job<S, T> {
    fn default() -> Self {
        Self {
            asked: None,
            running: None,
        }
    }
}

impl<S: Clone + PartialEq + Send + 'static, T: Send + 'static> Job<S, T> {
    /// Whether a solve is running.
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Takes in a finished solve and starts a new one when `setup` is not what was last asked
    /// for. Asks for another frame while one runs.
    pub fn tick(
        &mut self,
        ctx: &egui::Context,
        setup: &S,
        solve: fn(&S) -> Result<T, String>,
    ) -> Option<Finished<S, T>> {
        let mut done = None;
        if let Some((asked, rx)) = &self.running {
            match rx.try_recv() {
                Ok(reply) => {
                    done = Some((asked.clone(), reply));
                    self.running = None;
                }
                Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(30)),
                Err(TryRecvError::Disconnected) => {
                    done = Some((
                        asked.clone(),
                        Err("The solver stopped unexpectedly".to_owned()),
                    ));
                    self.running = None;
                }
            }
        }
        if self.running.is_none() && self.asked.as_ref() != Some(setup) {
            self.start(ctx, setup, solve);
        }
        done
    }

    fn start(&mut self, ctx: &egui::Context, setup: &S, solve: fn(&S) -> Result<T, String>) {
        self.asked = Some(setup.clone());
        let (tx, rx) = channel();
        let (ctx, work) = (ctx.clone(), setup.clone());
        std::thread::spawn(move || {
            let _ = tx.send(solve(&work));
            ctx.request_repaint();
        });
        self.running = Some((setup.clone(), rx));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn double(n: &u32) -> Result<u32, String> {
        if *n == 0 {
            Err("zero".to_owned())
        } else {
            Ok(n * 2)
        }
    }

    fn wait(job: &mut Job<u32, u32>, ctx: &egui::Context, setup: u32) -> Finished<u32, u32> {
        for _ in 0..500 {
            if let Some(done) = job.tick(ctx, &setup, double) {
                return done;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the solve never finished");
    }

    #[test]
    fn a_setup_is_solved_once_and_asked_again_only_when_it_changes() {
        let ctx = egui::Context::default();
        let mut job = Job::default();
        assert!(!job.busy());
        assert_eq!(wait(&mut job, &ctx, 4), (4, Ok(8)));
        // The same setup is not solved again.
        for _ in 0..5 {
            assert!(job.tick(&ctx, &4, double).is_none());
            assert!(!job.busy());
        }
        assert_eq!(wait(&mut job, &ctx, 5), (5, Ok(10)));
    }

    #[test]
    fn a_refusal_comes_back_with_the_setup_it_answers() {
        let ctx = egui::Context::default();
        let mut job = Job::default();
        assert_eq!(wait(&mut job, &ctx, 0), (0, Err("zero".to_owned())));
    }
}
