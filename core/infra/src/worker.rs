use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};

use crossbeam_channel::{Receiver, Sender, unbounded};

#[derive(Clone, Default)]
pub struct StopToken(Arc<AtomicBool>);

impl StopToken {
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

pub struct Worker<C> {
    commands: Sender<C>,
    token: StopToken,
    thread: JoinHandle<()>,
}

pub fn spawn_worker<C: Send + 'static>(
    name: &'static str,
    run: impl FnOnce(Receiver<C>, StopToken) + Send + 'static,
) -> Worker<C> {
    let (commands, receiver) = unbounded();
    let token = StopToken::default();
    let thread = thread::Builder::new()
        .name(name.into())
        .spawn({
            let token = token.clone();
            move || run(receiver, token)
        })
        .expect("spawn worker thread");
    Worker {
        commands,
        token,
        thread,
    }
}

impl<C> Worker<C> {
    /// `false` once the worker's thread has returned.
    pub fn send(&self, command: C) -> bool {
        self.commands.send(command).is_ok()
    }

    /// Sets the token and disconnects the command channel, so a worker blocked in `recv` wakes,
    /// then waits for the thread to return.
    pub fn stop(self) {
        self.token.0.store(true, Ordering::Release);
        drop(self.commands);
        let _ = self.thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_commands_until_stopped() {
        let (done, results) = unbounded();
        let worker = spawn_worker("test-worker", move |commands: Receiver<u32>, token| {
            while let Ok(command) = commands.recv() {
                done.send(command * 2).unwrap();
                if token.is_stopped() {
                    break;
                }
            }
            assert_eq!(thread::current().name(), Some("test-worker"));
        });
        assert!(worker.send(21));
        assert_eq!(results.recv(), Ok(42));
        worker.stop();
        assert!(
            results.recv().is_err(),
            "the thread returned and dropped its sender"
        );
    }

    #[test]
    fn send_fails_once_the_thread_returned() {
        let worker = spawn_worker("test-worker", |_: Receiver<()>, _| {});
        while worker.send(()) {
            thread::yield_now();
        }
        worker.stop();
    }
}
