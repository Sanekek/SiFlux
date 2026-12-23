//! When the lines of a serial stream ended.
use std::time::Duration;

/// Lines that wait for a desktop that draws nothing, for example behind other windows.
const LIMIT: usize = 65_536;

/// A position in the stream just after a line, and its time in microseconds since the start.
pub type LineEnd = (u64, u64);

#[derive(Default)]
pub struct LineEnds {
    list: Vec<LineEnd>,
    /// When the last bytes arrived.
    last: u64,
}

impl LineEnds {
    pub fn add(&mut self, ends: impl IntoIterator<Item = LineEnd>) {
        self.list.extend(ends);
        // Dropping many at once keeps this cheap.
        if self.list.len() > LIMIT {
            self.list.drain(..self.list.len() - LIMIT / 2);
        }
    }

    /// Add the lines of a chunk that ends at `end` and arrived `now` after the start. The bytes
    /// after a line took time as well, but no more than since the chunk before.
    pub fn arrived(&mut self, chunk: &[u8], end: u64, baud: u32, now: Duration) {
        let now = now.as_micros() as u64;
        let waited = now.saturating_sub(self.last) as u128;
        let size = chunk.len() as u64;
        let newlines = (1..).zip(chunk).filter(|(_, byte)| **byte == b'\n');
        let ends = newlines.map(|(after, _): (u64, _)| {
            let rest = u128::from(size - after);
            // 8N1 uses ten bits per byte.
            let sent = rest * 10_000_000 / u128::from(baud.max(1));
            (end - rest as u64, now - sent.min(waited * rest / u128::from(size)) as u64)
        });
        self.add(ends);
        self.last = now;
    }

    /// The lines since the last call.
    pub fn take(&mut self) -> Vec<LineEnd> {
        std::mem::take(&mut self.list)
    }
}

#[test]
fn lines_of_a_chunk_ended_before_it_arrived() {
    let mut ends = LineEnds::default();
    // Ten bytes at 9600 baud take 10.4 ms.
    ends.arrived(b"a:1\na:2\nxx", 10, 9600, Duration::from_secs(1));
    assert_eq!(ends.take(), [(4, 993_750), (8, 997_917)]);
    // Chunks that follow each other closely keep their order, whatever the baud rate says.
    ends.arrived(b"a:3\na:4\n", 18, 300, Duration::from_millis(1002));
    assert_eq!(ends.take(), [(14, 1_001_000), (18, 1_002_000)]);
    ends.arrived(b"", 18, 0, Duration::from_millis(1003));
    assert!(ends.take().is_empty());
}

#[test]
fn a_desktop_that_does_not_ask_costs_little_memory() {
    let mut ends = LineEnds::default();
    for n in 0..200_000 {
        ends.add([(n, n)]);
    }
    let kept = ends.take();
    assert!(kept.len() <= LIMIT && kept.last() == Some(&(199_999, 199_999)));
}
