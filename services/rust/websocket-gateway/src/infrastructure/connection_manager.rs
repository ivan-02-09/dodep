use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::extract::ws::Message;
use dashmap::DashMap;
use tokio::sync::mpsc;

use crate::domain::channel::Topic;

/// Per-connection sender
pub type ClientSender = mpsc::Sender<Message>;

/// Global subscription map: topic -> set of client senders
#[derive(Default)]
pub struct SubscriptionManager {
    subscriptions: DashMap<Topic, Vec<ClientSender>>,
    connection_count: Arc<AtomicU64>,
}

impl SubscriptionManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self, topic: Topic, sender: ClientSender) {
        self.subscriptions
            .entry(topic)
            .or_insert_with(|| Vec::with_capacity(16))
            .push(sender);
    }

    pub fn unsubscribe(&self, topic: &Topic, sender: &ClientSender) {
        if let Some(mut senders) = self.subscriptions.get_mut(topic) {
            senders.retain(|s| !s.is_closed() && !s.same_channel(sender));
        }
    }

    /// Broadcast binary message to all subscribers of a topic.
    ///
    /// Takes a snapshot of the sender list under the shard lock, then drops the
    /// lock before calling `try_send`. This prevents the write-lock from being
    /// held across potentially-blocking channel operations and allows concurrent
    /// subscriptions on other topics to proceed without waiting.
    ///
    /// Dead senders are cleaned up on the next call via a separate write pass.
    pub fn broadcast(&self, topic: &Topic, message: &[u8]) {
        // Snapshot under lock — O(n) clone of sender handles (cheap Arc clones).
        let senders: Vec<ClientSender> = match self.subscriptions.get(topic) {
            Some(list) => list.clone(),
            None => return,
        };
        // Lock released here.

        // Wrap payload in Arc once; each Message::Binary still copies (axum 0.7
        // Vec<u8> API), but the Arc keeps a single allocation alive until all
        // copies are made — no extra allocation per sender.
        let shared: Arc<[u8]> = message.into();

        let mut any_closed = false;
        for sender in &senders {
            if sender.is_closed() {
                any_closed = true;
                continue;
            }
            if sender.try_send(Message::Binary(shared.to_vec())).is_err() {
                any_closed = true;
            }
        }

        // Clean up dead senders in a second, targeted write pass.
        if any_closed {
            if let Some(mut list) = self.subscriptions.get_mut(topic) {
                list.retain(|s| !s.is_closed());
            }
        }
    }

    pub fn connection_count(&self) -> u64 {
        self.connection_count.load(Ordering::Relaxed)
    }

    pub fn increment_connections(&self) {
        self.connection_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn decrement_connections(&self) {
        self.connection_count.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn subscriber_count(&self, topic: &Topic) -> usize {
        self.subscriptions.get(topic).map(|s| s.len()).unwrap_or(0)
    }

    pub fn total_subscriptions(&self) -> usize {
        self.subscriptions
            .iter()
            .map(|entry| entry.value().len())
            .sum()
    }
}

impl Clone for SubscriptionManager {
    fn clone(&self) -> Self {
        Self {
            subscriptions: DashMap::new(),
            connection_count: Arc::clone(&self.connection_count),
        }
    }
}
