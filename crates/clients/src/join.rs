//! Runs futures at the same time on the task that awaits them, without a spawner: each is polled
//! in turn whenever the task wakes, until every one is ready.

use std::future::poll_fn;
use std::task::Poll;

use firecraft_ports::BoxFuture;

/// Awaits every future of `futures` together and returns their outputs in the same order.
pub(crate) async fn join_all<T>(futures: Vec<BoxFuture<'_, T>>) -> Vec<T> {
    let mut pending: Vec<Option<BoxFuture<'_, T>>> = futures.into_iter().map(Some).collect();
    let mut outputs: Vec<Option<T>> = pending.iter().map(|_| None).collect();
    poll_fn(|context| {
        let mut waiting = false;
        for (slot, output) in pending.iter_mut().zip(outputs.iter_mut()) {
            if let Some(future) = slot {
                match future.as_mut().poll(context) {
                    Poll::Ready(value) => {
                        *output = Some(value);
                        *slot = None;
                    }
                    Poll::Pending => waiting = true,
                }
            }
        }
        if waiting {
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
    outputs.into_iter().flatten().collect()
}

/// Awaits `work` until `limit` completes: its output, or `None` when the limit came first. `work`
/// is polled first, so an answer that is ready when the limit is reached still counts.
pub(crate) async fn within<T>(
    mut work: BoxFuture<'_, T>,
    mut limit: BoxFuture<'_, ()>,
) -> Option<T> {
    poll_fn(|context| {
        if let Poll::Ready(value) = work.as_mut().poll(context) {
            return Poll::Ready(Some(value));
        }
        match limit.as_mut().poll(context) {
            Poll::Ready(()) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::{join_all, within};
    use std::future::poll_fn;
    use std::task::Poll;

    use firecraft_ports::BoxFuture;
    use firecraft_ports::fakes::block_on;
    use firecraft_testkit::covers;

    /// A future that is pending `turns` times, waking itself each time, then gives `value`.
    fn after(turns: u32, value: u32) -> BoxFuture<'static, u32> {
        let mut left = turns;
        Box::pin(poll_fn(move |context| {
            if left == 0 {
                Poll::Ready(value)
            } else {
                left = left.saturating_sub(1);
                context.waker().wake_by_ref();
                Poll::Pending
            }
        }))
    }

    #[test]
    fn the_futures_run_together_and_keep_their_order() {
        covers!("CON-002");
        let joined = block_on(join_all(vec![after(3, 1), after(0, 2), after(1, 3)])).unwrap();
        assert_eq!(joined, vec![1, 2, 3]);
        assert_eq!(
            block_on(join_all::<u32>(Vec::new())).unwrap(),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn work_counts_until_its_limit_completes() {
        covers!("CON-117");
        assert_eq!(
            block_on(within(after(2, 7), after(5, 0).then_unit())).unwrap(),
            Some(7)
        );
        assert_eq!(
            block_on(within(after(5, 7), after(2, 0).then_unit())).unwrap(),
            None
        );
        // Ready together: the answer counts.
        assert_eq!(
            block_on(within(after(0, 7), after(0, 0).then_unit())).unwrap(),
            Some(7)
        );
    }

    trait ThenUnit {
        fn then_unit(self) -> BoxFuture<'static, ()>;
    }

    impl ThenUnit for BoxFuture<'static, u32> {
        fn then_unit(self) -> BoxFuture<'static, ()> {
            Box::pin(async move {
                self.await;
            })
        }
    }
}
