//! A channel between the producer of a value and its consumer.
//!
//! A task that produces a value often does so on a background thread, and
//! the UI thread learns about it through a channel rather than through a
//! shared cell. The channel in this module is unbounded: a send never
//! blocks and never waits, which is what a UI thread needs when it hands a
//! message to another task.
//!
//! The sender may be cloned and moved to any thread. The receiver belongs to
//! one task: it awaits [Receiver::recv], and the waker of that await
//! requests the next frame, so a value that arrives from a background thread
//! reaches the UI thread through the ordinary redraw path.
//!
//! ```
//! use meneau_ui::channel;
//!
//! let (sender, mut receiver) = channel::unbounded::<u32>();
//! sender.send(7).expect("the receiver is alive");
//! assert_eq!(receiver.try_recv().expect("the value arrived"), 7);
//! ```

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

/// Creates an unbounded channel.
///
/// The sender may be cloned and moved to any thread. The receiver delivers
/// the values in the order they were sent, and returns [None] once every
/// sender is gone and the queue is empty.
pub fn unbounded<T>() -> (Sender<T>, Receiver<T>) {
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            items: VecDeque::new(),
            receiver_alive: true,
            receiver_waker: None,
        }),
        senders: AtomicUsize::new(1),
    });
    (
        Sender {
            shared: Arc::clone(&shared),
            closed: AtomicBool::new(false),
        },
        Receiver { shared },
    )
}

/// The state that the senders and the receiver share.
struct Shared<T> {
    inner: Mutex<Inner<T>>,
    senders: AtomicUsize,
}

/// The queue and the receiver state of one channel.
struct Inner<T> {
    items: VecDeque<T>,
    receiver_alive: bool,
    receiver_waker: Option<Waker>,
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, Inner<T>> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Registers another sender.
    ///
    /// Returns `false` when the channel is closed for good, in which case no
    /// sender is counted: a closed channel is never revived by a clone. The
    /// count is read and raised under the lock, so a clone cannot slip past
    /// the last sender that goes away.
    fn add_sender(&self) -> bool {
        let _inner = self.lock();
        if self.senders.load(Ordering::Acquire) == 0 {
            return false;
        }
        self.senders.fetch_add(1, Ordering::AcqRel);
        true
    }

    /// Records that one sender is gone and wakes a waiting receiver.
    ///
    /// The count of the senders never rises again once it reached zero, so a
    /// closed channel stays closed.
    fn sender_gone(&self) {
        let waker = {
            let mut inner = self.lock();
            let previous = self.senders.fetch_sub(1, Ordering::AcqRel);
            if previous == 1 {
                inner.receiver_waker.take()
            } else {
                None
            }
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// Returns whether every sender is gone.
    fn closed(&self) -> bool {
        self.senders.load(Ordering::Acquire) == 0
    }
}

/// The sending half of a channel.
///
/// A sender is cheap to clone and may be moved to any thread. Sending to a
/// channel whose receiver is gone fails and returns the value, so the
/// producer can decide what to do with it.
///
/// Closing a sender is final. The clone of a closed sender is closed as well
/// and does not count as a sender, so a channel that already ended is never
/// revived by a clone.
pub struct Sender<T> {
    shared: Arc<Shared<T>>,
    closed: AtomicBool,
}

impl<T> Sender<T> {
    /// Sends a value to the receiver.
    ///
    /// Returns the value in an error when the channel is closed.
    pub fn send(&self, value: T) -> Result<(), SendError<T>> {
        if self.closed.load(Ordering::Acquire) {
            return Err(SendError { value });
        }
        let waker = {
            let mut inner = self.shared.lock();
            if !inner.receiver_alive {
                return Err(SendError { value });
            }
            inner.items.push_back(value);
            inner.receiver_waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        Ok(())
    }

    /// Returns whether the channel no longer accepts values.
    ///
    /// The sender is closed, the receiver is gone, or it closed the channel.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire) || !self.shared.lock().receiver_alive
    }

    /// Closes this sender.
    ///
    /// The channel ends once every sender is closed or dropped. A closed
    /// sender no longer sends, and a clone of a closed sender is closed as
    /// well: cloning a closed sender never revives the channel.
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.shared.sender_gone();
        }
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        // A closed sender stays closed. Its clone is closed too and is not
        // counted as a sender, so the channel that already ended is not
        // revived and the closed clone cannot send.
        let closed = self.closed.load(Ordering::Acquire) || !self.shared.add_sender();
        Self {
            shared: Arc::clone(&self.shared),
            closed: AtomicBool::new(closed),
        }
    }
}

impl<T> Drop for Sender<T> {
    fn drop(&mut self) {
        if !self.closed.swap(true, Ordering::AcqRel) {
            self.shared.sender_gone();
        }
    }
}

impl<T> fmt::Debug for Sender<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sender")
            .field("closed", &self.closed.load(Ordering::Acquire))
            .finish()
    }
}

/// The receiving half of a channel.
///
/// The receiver belongs to one task. It awaits [Receiver::recv] for the
/// next value and returns [None] when every sender is gone and the queue
/// is empty.
pub struct Receiver<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Receiver<T> {
    /// Waits for the next value.
    ///
    /// The future returns [None] when every sender is gone and the queue
    /// is empty.
    pub fn recv(&mut self) -> Recv<'_, T> {
        Recv { receiver: self }
    }

    /// Takes a value without waiting.
    ///
    /// Returns [TryRecvError::Empty] when the channel holds no value but
    /// more may arrive, and [TryRecvError::Closed] when the channel is
    /// closed and empty.
    pub fn try_recv(&mut self) -> Result<T, TryRecvError> {
        let mut inner = self.shared.lock();
        if let Some(value) = inner.items.pop_front() {
            return Ok(value);
        }
        if self.shared.closed() || !inner.receiver_alive {
            return Err(TryRecvError::Closed);
        }
        Err(TryRecvError::Empty)
    }

    /// Closes the channel.
    ///
    /// The receiver keeps the values that are already queued and returns
    /// [None] afterwards. Senders fail once the channel is closed.
    pub fn close(&mut self) {
        let mut inner = self.shared.lock();
        inner.receiver_alive = false;
    }

    /// Returns the number of values waiting in the channel.
    pub fn len(&self) -> usize {
        self.shared.lock().items.len()
    }

    /// Returns whether no value is waiting.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns whether the channel will deliver no further value.
    pub fn is_closed(&self) -> bool {
        let inner = self.shared.lock();
        self.shared.closed() || !inner.receiver_alive
    }

    /// Polls the channel for a value.
    fn poll_recv(&mut self, context: &mut Context<'_>) -> Poll<Option<T>> {
        let mut inner = self.shared.lock();
        if let Some(value) = inner.items.pop_front() {
            return Poll::Ready(Some(value));
        }
        if self.shared.closed() || !inner.receiver_alive {
            return Poll::Ready(None);
        }
        inner.receiver_waker = Some(context.waker().clone());
        Poll::Pending
    }
}

impl<T> Drop for Receiver<T> {
    fn drop(&mut self) {
        let mut inner = self.shared.lock();
        inner.receiver_alive = false;
    }
}

impl<T> fmt::Debug for Receiver<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Receiver")
            .field("len", &self.len())
            .finish()
    }
}

/// The future that waits for the next value of a channel.
///
/// It comes from [Receiver::recv].
pub struct Recv<'a, T> {
    receiver: &'a mut Receiver<T>,
}

impl<T> Future for Recv<'_, T> {
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<T>> {
        self.get_mut().receiver.poll_recv(context)
    }
}

/// The error a send returns when the channel is closed.
///
/// The value is kept, so the producer can send it somewhere else.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("the channel is closed")]
pub struct SendError<T> {
    value: T,
}

impl<T> SendError<T> {
    /// Returns the value that could not be sent.
    pub fn into_inner(self) -> T {
        self.value
    }

    /// Returns a reference to the value that could not be sent.
    pub fn value(&self) -> &T {
        &self.value
    }
}

/// The reason a non-blocking receive found no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TryRecvError {
    /// The channel holds no value, but more may arrive.
    #[error("the channel is empty")]
    Empty,
    /// The channel is closed and holds no value.
    #[error("the channel is closed")]
    Closed,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;

    use super::*;

    struct CountingWake {
        wakes: AtomicUsize,
    }

    impl CountingWake {
        fn new() -> Self {
            Self {
                wakes: AtomicUsize::new(0),
            }
        }
    }

    impl Wake for CountingWake {
        fn wake(self: Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::Relaxed);
        }

        fn wake_by_ref(self: &Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn poll_recv<T>(receiver: &mut Receiver<T>) -> Poll<Option<T>> {
        let waker = Waker::from(Arc::new(CountingWake::new()));
        let mut context = Context::from_waker(&waker);
        let mut future = receiver.recv();
        Future::poll(Pin::new(&mut future), &mut context)
    }

    #[test]
    fn a_value_arrives_in_the_order_it_was_sent() {
        let (sender, mut receiver) = unbounded::<u32>();
        sender.send(1).expect("the receiver is alive");
        sender.send(2).expect("the receiver is alive");
        assert_eq!(receiver.try_recv(), Ok(1));
        assert_eq!(receiver.try_recv(), Ok(2));
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    fn a_receiver_waits_until_a_value_arrives() {
        let (sender, mut receiver) = unbounded::<u32>();
        assert!(poll_recv(&mut receiver).is_pending());
        sender.send(5).expect("the receiver is alive");
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(Some(5)));
    }

    #[test]
    fn a_send_wakes_the_waiting_receiver() {
        let (sender, mut receiver) = unbounded::<u32>();
        let counting = Arc::new(CountingWake::new());
        let waker = Waker::from(Arc::clone(&counting));
        let mut context = Context::from_waker(&waker);
        let mut future = receiver.recv();
        assert!(Future::poll(Pin::new(&mut future), &mut context).is_pending());
        sender.send(1).expect("the receiver is alive");
        assert_eq!(counting.wakes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_receiver_ends_when_every_sender_is_gone() {
        let (sender, mut receiver) = unbounded::<u32>();
        sender.send(1).expect("the receiver is alive");
        drop(sender);
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(Some(1)));
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(None));
    }

    #[test]
    fn a_closed_sender_ends_the_channel_when_the_last_one_goes() {
        let (sender, mut receiver) = unbounded::<u32>();
        let other = sender.clone();
        sender.close();
        drop(other);
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(None));
    }

    #[test]
    fn a_clone_of_a_closed_sender_does_not_revive_the_channel() {
        let (sender, mut receiver) = unbounded::<u32>();
        sender.close();
        let revived = sender.clone();
        assert!(revived.is_closed());
        assert!(revived.send(1).is_err());
        // The receiver still ends, and it stays ended.
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(None));
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(None));
        assert!(receiver.is_closed());
    }

    #[test]
    fn a_clone_of_a_closed_sender_is_not_counted_as_a_sender() {
        let (sender, mut receiver) = unbounded::<u32>();
        let other = sender.clone();
        sender.close();
        let revived = sender.clone();
        assert!(revived.send(1).is_err());
        // The other sender is still open and keeps the channel open.
        assert!(other.send(2).is_ok());
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(Some(2)));
        drop(other);
        assert_eq!(poll_recv(&mut receiver), Poll::Ready(None));
    }

    #[test]
    fn a_closed_sender_reports_that_it_is_closed() {
        let (sender, _receiver) = unbounded::<u32>();
        assert!(!sender.is_closed());
        sender.close();
        assert!(sender.is_closed());
        assert!(sender.send(1).is_err());
    }

    #[test]
    fn a_send_to_a_closed_receiver_returns_the_value() {
        let (sender, mut receiver) = unbounded::<u32>();
        receiver.close();
        let error = sender.send(9).expect_err("the receiver is closed");
        assert_eq!(error.value(), &9);
        assert_eq!(error.into_inner(), 9);
        assert!(sender.is_closed());
    }

    #[test]
    fn a_dropped_receiver_closes_the_channel() {
        let (sender, receiver) = unbounded::<u32>();
        drop(receiver);
        assert!(sender.is_closed());
        assert!(sender.send(1).is_err());
    }

    #[test]
    fn the_channel_and_its_future_can_cross_a_thread() {
        fn assert_send<T: Send>(_: &T) {}
        fn assert_send_sync<T: Send + Sync>(_: &T) {}
        let (sender, mut receiver) = unbounded::<u32>();
        assert_send_sync(&sender);
        let future = receiver.recv();
        assert_send(&future);
        drop(sender);
    }

    #[test]
    fn a_closed_receiver_drains_the_queue_before_it_ends() {
        let (sender, mut receiver) = unbounded::<u32>();
        sender.send(1).expect("the receiver is alive");
        receiver.close();
        assert_eq!(receiver.try_recv(), Ok(1));
        assert_eq!(receiver.try_recv(), Err(TryRecvError::Closed));
    }
}
