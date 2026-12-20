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

#[cfg(test)]
mod tests {
    use super::join_all;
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
}
