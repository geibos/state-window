//! Exercise the public interface with explicit timestamps rather than sleeps.
#[cfg(test)]
mod tests {
    use core::{iter::repeat_n, time::Duration};
    use state_window::{StateWindow, WindowError};
    use std::time::Instant;

    const MINUTE: Duration = Duration::from_secs(60);
    const STEP: Duration = Duration::from_millis(50);

    #[test]
    fn clips_both_ends_and_excludes_pause_from_the_denominator() {
        let start = Instant::now();
        let instant = |second| start + Duration::from_secs(second);
        let mut window = StateWindow::new(["work", "network"], MINUTE, STEP).unwrap();
        window.enter(start, "work").unwrap();
        window.enter(instant(65), "network").unwrap();
        window.pause(instant(75)).unwrap();
        window.enter(instant(85), "work").unwrap();
        let view = window.snapshot(instant(100)).unwrap();
        assert_eq!(view.observed(), Duration::from_secs(50));
        assert_eq!(view.duration("work"), Some(Duration::from_secs(40)));
        assert_eq!(view.duration("network"), Some(Duration::from_secs(10)));
        assert_eq!(view.duration("other"), None);
        assert_eq!(view.ratio("work"), Some(0.8));
        assert_eq!(view.uncertainty(), Duration::ZERO);
    }

    #[test]
    fn repeated_samples_and_equal_timestamps_do_not_create_time() {
        let start = Instant::now();
        let mut window = StateWindow::new([0, 1], MINUTE, STEP).unwrap();
        assert_eq!(window.snapshot(start).unwrap().ratio(0), None);
        window.enter(start, 0).unwrap();
        window.enter(start, 1).unwrap();
        for tick in 0..500 {
            let now = start + Duration::from_millis(tick);
            window.enter(now, 1).unwrap();
            let snapshot = window.snapshot(now).unwrap();
            assert_eq!(snapshot.observed(), now.duration_since(start));
        }
        let hour = start + Duration::from_secs(3600);
        let before = window.snapshot(hour).unwrap();
        window.pause(hour).unwrap();
        let end = window.snapshot(hour + MINUTE).unwrap();
        assert_eq!(before.duration(1), Some(MINUTE));
        assert_eq!(end.observed(), Duration::ZERO);
        assert_eq!(end.ratio(1), None);
    }

    #[test]
    fn zero_length_work_cannot_leave_phantom_time_in_a_paused_window() {
        let start = Instant::now();
        let millis = |tick| start + Duration::from_millis(tick);
        let width = Duration::from_millis(100);
        let step = Duration::from_millis(2);
        let mut window = StateWindow::new([false, true], width, step).unwrap();
        for tick in 0..=62 {
            window.enter(millis(tick), tick & 1 != 0).unwrap();
        }
        window.pause(millis(63)).unwrap();
        window.enter(millis(64), true).unwrap();
        let _ = window.snapshot(millis(64)).unwrap();
        window.pause(millis(64)).unwrap();
        let paused = window.snapshot(millis(163)).unwrap();
        assert_eq!(paused.observed(), Duration::ZERO);
        assert_eq!(paused.ratio(true), None);
        assert_eq!(paused.uncertainty(), Duration::ZERO);
    }

    #[test]
    fn rejects_invalid_configuration() {
        for (width, resolution) in [
            (Duration::ZERO, STEP),
            (MINUTE, Duration::ZERO),
            (STEP, MINUTE),
            (Duration::MAX, Duration::MAX),
        ] {
            let error = StateWindow::new([0], width, resolution).unwrap_err();
            assert_eq!(error, WindowError::InvalidResolution);
        }
        let empty = StateWindow::<u8, 0>::new([], MINUTE, STEP).unwrap_err();
        assert_eq!(empty, WindowError::InvalidStates);
        let duplicate = StateWindow::new([2, 2], MINUTE, STEP).unwrap_err();
        assert_eq!(duplicate, WindowError::InvalidStates);
    }

    #[test]
    fn rejected_events_neither_change_state_nor_advance_time() {
        let start = Instant::now();
        let mut window = StateWindow::new([1], MINUTE, STEP).unwrap();
        window.enter(start, 1).unwrap();
        let _ = window.snapshot(start + STEP).unwrap();
        let reversed = WindowError::TimeReversed;
        assert_eq!(window.pause(start), Err(reversed));
        assert_eq!(window.enter(start, 1), Err(reversed));
        assert_eq!(window.snapshot(start), Err(reversed));
        let unknown = window.enter(start + MINUTE, 2);
        assert_eq!(unknown, Err(WindowError::UnknownState));
        let view = window.snapshot(start + STEP).unwrap();
        assert_eq!(view.duration(1), Some(STEP));
    }

    fn burst(start: Instant) -> StateWindow<&'static str, 3> {
        let instant = |millis| start.checked_add(Duration::from_millis(millis)).unwrap();
        let mut window = StateWindow::new(["cpu", "disk", "net"], MINUTE, STEP).unwrap();
        window.enter(start, "cpu").unwrap();
        for millis in (40_000..60_000).step_by(4) {
            window.enter(instant(millis), "disk").unwrap();
            window
                .enter(instant(millis.saturating_add(1)), "net")
                .unwrap();
        }
        window.pause(instant(60_000)).unwrap();
        window
    }

    #[test]
    fn a_burst_does_not_evict_the_quiet_part_of_the_window() {
        let start = Instant::now();
        let mut window = burst(start);
        let full = window.snapshot(start + MINUTE).unwrap();
        assert_eq!(full.duration("cpu"), Some(Duration::from_secs(40)));
        assert_eq!(full.duration("disk"), Some(Duration::from_secs(5)));
        assert_eq!(full.uncertainty(), Duration::ZERO);
        let tail = window.snapshot(start + Duration::from_secs(110)).unwrap();
        let disk = tail.duration("disk").unwrap();
        assert!(disk.abs_diff(Duration::from_millis(2500)) <= STEP);
        let end = window.snapshot(start + Duration::from_secs(120)).unwrap();
        assert_eq!(end.observed(), Duration::ZERO);
    }

    fn reference(history: &[Option<usize>], now: usize) -> [Duration; 3] {
        let mut exact = [Duration::ZERO; 3];
        for &state in history[now.saturating_sub(117)..now].iter().flatten() {
            exact[state] = exact[state].saturating_add(Duration::from_millis(1));
        }
        exact
    }

    #[test]
    fn compressed_history_matches_an_exact_clock_within_the_reported_bound() {
        let start = Instant::now();
        let width = Duration::from_millis(117);
        let resolution = Duration::from_millis(13);
        let mut window = StateWindow::new([0, 1, 2], width, resolution).unwrap();
        let history = workload();
        for (tick, state) in history.iter().enumerate() {
            let instant = start + Duration::from_millis(u64::try_from(tick).unwrap());
            match state {
                Some(index) => window.enter(instant, *index).unwrap(),
                None => window.pause(instant).unwrap(),
            }
            let view = window.snapshot(instant).unwrap();
            assert!(view.observed() <= width && view.uncertainty() <= resolution);
            for (idx, expected) in reference(&history, tick).into_iter().enumerate() {
                let error = view.duration(idx).unwrap().abs_diff(expected);
                let bound = view.uncertainty();
                assert!(error <= bound, "tick {tick}, state {idx}: {error:?}");
            }
        }
    }

    fn workload() -> Vec<Option<usize>> {
        [Some(0), None, Some(1), Some(0), Some(2), None, Some(2)]
            .into_iter()
            .cycle()
            .take(900)
            .chain(repeat_n(Some(1), 300))
            .chain(repeat_n(None, 200))
            .collect()
    }
}
