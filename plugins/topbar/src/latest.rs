//! topbar: a value that a drag changes faster than it can be written. One worker writes, always the newest value; what came in
//! between is skipped, and the last one is always written.
use std::sync::{Mutex, MutexGuard};

/// What waits to be written, and whether a worker runs.
pub(crate) struct Latest(Mutex<(Option<i32>, bool)>);

impl Latest {
    pub(crate) const fn new() -> Self {
        Self(Mutex::new((None, false)))
    }

    fn lock(&self) -> MutexGuard<'_, (Option<i32>, bool)> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The newest value; `None` ends the worker's turn (a value sent after that starts another one).
    fn next(&self) -> Option<i32> {
        let mut g = self.lock();
        let v = g.0.take();
        g.1 = v.is_some();
        v
    }

    /// Leaves `v` to the worker that runs, or starts one: `write` asks for values until there is none.
    pub(crate) fn send(&'static self, v: i32, write: impl FnOnce(&dyn Fn() -> Option<i32>) + Send + 'static) {
        {
            let mut g = self.lock();
            g.0 = Some(v);
            if std::mem::replace(&mut g.1, true) {
                return;
            }
        }
        let run = move || {
            let ended = std::cell::Cell::new(false);
            write(&|| {
                let v = if ended.get() { None } else { self.next() };
                ended.set(v.is_none());
                v
            });
            if !ended.get() {
                while self.next().is_some() {} // it could not write (no device): nothing may wait for it
            }
        };
        if std::thread::Builder::new().spawn(run).is_err() {
            self.lock().1 = false; // the next value tries again
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Latest;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    const LONG: Duration = Duration::from_secs(10);

    fn until_idle(l: &Latest) {
        let end = std::time::Instant::now() + LONG;
        while l.lock().1 {
            assert!(std::time::Instant::now() < end, "the worker ends");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_slow_writer_skips_to_the_newest_value_and_writes_the_last() {
        static L: Latest = Latest::new();
        let (wrote, seen) = channel();
        let (go, wait): (_, Receiver<()>) = channel();
        L.send(1, move |next| {
            while let Some(v) = next() {
                wrote.send(v).unwrap();
                wait.recv_timeout(LONG).unwrap();
            }
        });
        assert_eq!(seen.recv_timeout(LONG), Ok(1));
        (2..=9).for_each(|v| L.send(v, |_| panic!("one worker at a time")));
        go.send(()).unwrap();
        assert_eq!(seen.recv_timeout(LONG), Ok(9), "what came in between is skipped");
        go.send(()).unwrap();
        until_idle(&L);
        assert!(seen.try_recv().is_err());
    }

    #[test]
    fn a_writer_that_could_not_write_does_not_block_the_next() {
        static L: Latest = Latest::new();
        L.send(1, |_| {});
        until_idle(&L);
        let (wrote, seen) = channel();
        L.send(2, move |next| while let Some(v) = next() { wrote.send(v).unwrap(); });
        assert_eq!(seen.recv_timeout(LONG), Ok(2));
    }
}
