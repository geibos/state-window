use core::time::Duration;
use std::{collections::VecDeque, time::Instant};

// Preserve short traces exactly, even with coarse resolution.
const EXACT: usize = 64;

type Reading<const N: usize> = ([Duration; N], Duration);

#[derive(Debug)]
struct Point<const N: usize> {
    instant: Instant,
    totals: [Duration; N],
}

#[derive(Debug)]
pub(super) struct History<const N: usize> {
    width: Duration,
    resolution: Duration,
    active: Option<usize>,
    points: VecDeque<Point<N>>,
}

impl<const N: usize> History<N> {
    pub(super) const fn new(width: Duration, resolution: Duration) -> Self {
        Self {
            width,
            resolution,
            active: None,
            points: VecDeque::new(),
        }
    }

    pub(super) fn expire(&mut self, now: Instant) {
        // Keep the predecessor: its state may span the left boundary.
        while self
            .points
            .get(1)
            .is_some_and(|second| now.duration_since(second.instant) >= self.width)
        {
            let _oldest = self.points.pop_front();
        }
    }

    pub(super) fn transition(&mut self, now: Instant, next: Option<usize>) {
        if next == self.active {
            return;
        }
        let point = self.current(now);
        self.active = next;
        // The new cumulative totals include the removed point. Only a cutoff
        // strictly inside this merged span can require interpolation.
        if self.points.len() >= EXACT
            && self
                .points
                .iter()
                .nth_back(1)
                .is_some_and(|before| now.duration_since(before.instant) <= self.resolution)
        {
            let _merged = self.points.pop_back();
        }
        self.points.push_back(point);
    }

    fn current(&self, now: Instant) -> Point<N> {
        let Some(last) = self.points.back() else {
            return Point {
                instant: now,
                totals: [Duration::ZERO; N],
            };
        };
        let mut totals = last.totals;
        if let Some(counter) = self.active.and_then(|index| totals.get_mut(index)) {
            *counter = counter.saturating_add(now.duration_since(last.instant));
        }
        Point {
            instant: now,
            totals,
        }
    }

    pub(super) fn snapshot(&self, now: Instant) -> Reading<N> {
        let Some(first) = self.points.front() else {
            return ([Duration::ZERO; N], Duration::ZERO);
        };
        let end = self.current(now);
        let age = now.duration_since(first.instant);
        if age <= self.width {
            return (difference(&end, first), Duration::ZERO);
        }
        let second = self.points.get(1).unwrap_or(&end);
        let keep = self
            .width
            .saturating_sub(now.duration_since(second.instant));
        let mut elapsed = difference(&end, second);
        let uncertainty = add_prefix(&mut elapsed, first, second, keep);
        (elapsed, uncertainty)
    }
}

fn difference<const N: usize>(later: &Point<N>, earlier: &Point<N>) -> [Duration; N] {
    let mut totals = later.totals;
    for (total, base) in totals.iter_mut().zip(&earlier.totals) {
        *total = total.saturating_sub(*base);
    }
    totals
}

fn add_prefix<const N: usize>(
    elapsed: &mut [Duration; N],
    first: &Point<N>,
    second: &Point<N>,
    keep: Duration,
) -> Duration {
    let span = second.instant.duration_since(first.instant);
    let mut uncertainty = Duration::ZERO;
    for (total, part) in elapsed.iter_mut().zip(difference(second, first)) {
        if part.is_zero() {
            continue;
        }
        let retained = if part == span {
            keep
        } else {
            uncertainty = span;
            proportional(part, keep, span)
        };
        *total = total.saturating_add(retained);
    }
    uncertainty
}

// Only compacted intervals mix states. Both factors fit in u64 nanoseconds.
// Round down so the shares can never sum to more than the retained interval.
fn proportional(part: Duration, keep: Duration, span: Duration) -> Duration {
    let nanos = part
        .as_nanos()
        .saturating_mul(keep.as_nanos())
        .checked_div(span.as_nanos())
        .unwrap_or_default();
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::{Duration, EXACT, History, Instant};

    #[test]
    fn retained_points_depend_on_window_size_not_transition_rate() {
        let mut history = History::<2>::new(Duration::from_millis(100), Duration::from_millis(5));
        let start = Instant::now();
        for tick in 0..100_000_u32 {
            let now = start + Duration::from_micros(u64::from(tick) * 7);
            history.expire(now);
            history.transition(now, Some(usize::from(tick & 1 != 0)));
            assert!(history.points.len() <= EXACT + 2 * 20 + 2);
        }
    }
}
