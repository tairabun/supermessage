use std::sync::Mutex;

use crossbeam_channel::{Receiver, Sender, unbounded};

use crate::lock;

pub struct Bus<E> {
    subscribers: Mutex<Vec<Sender<E>>>,
}

impl<E: Clone + Send + 'static> Bus<E> {
    pub fn new() -> Self {
        Self {
            subscribers: Mutex::new(Vec::new()),
        }
    }

    pub fn emit(&self, event: E) {
        lock(&self.subscribers).retain(|subscriber| subscriber.send(event.clone()).is_ok());
    }

    pub fn subscribe(&self) -> Receiver<E> {
        let (sender, receiver) = unbounded();
        lock(&self.subscribers).push(sender);
        receiver
    }
}

impl<E: Clone + Send + 'static> Default for Bus<E> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_subscriber_receives_events_in_emit_order() {
        let bus = Bus::new();
        let (a, b) = (bus.subscribe(), bus.subscribe());
        (1..=3).for_each(|n| bus.emit(n));
        assert_eq!(a.try_iter().collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(b.try_iter().collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn dropped_receivers_are_removed_on_emit() {
        let bus = Bus::new();
        let kept = bus.subscribe();
        drop(bus.subscribe());
        bus.emit(1);
        assert_eq!(lock(&bus.subscribers).len(), 1);
        assert_eq!(kept.recv(), Ok(1));
    }
}
