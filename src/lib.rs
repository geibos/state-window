#![cfg_attr(doc, doc = include_str!("../README.md"))]
#![cfg_attr(not(doc), doc = "Rolling time spent in mutually exclusive states.")]
#![forbid(unsafe_code)]

use core::{error::Error, fmt, time::Duration};
use std::time::Instant;

mod history;
use history::History;

/// Invalid configuration or a rejected operation. Rejected operations do not change the window.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[non_exhaustive]
pub enum WindowError {
    /// The set of states is empty or contains duplicates.
    InvalidStates,
    /// The resolution must be positive, fit in `u64` nanoseconds and not exceed the window.
    InvalidResolution,
    /// The supplied state was not registered at construction.
    UnknownState,
    /// A timestamp preceded the last successful operation, including a snapshot.
    TimeReversed,
}

impl fmt::Display for WindowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidStates => "expected at least one state and no duplicates",
            Self::InvalidResolution => {
                "expected a positive resolution within the window and u64 nanoseconds"
            }
            Self::UnknownState => "unregistered state",
            Self::TimeReversed => "timestamp precedes the last operation",
        })
    }
}

impl Error for WindowError {}

/// Result of a window operation.
pub type WindowResult<Output> = Result<Output, WindowError>;

/// Rolling durations for one subject in one of `N` mutually exclusive states.
///
/// Starts paused. Supply nondecreasing timestamps from one clock to all operations.
/// At equal timestamps the last transition wins. No background polling is required.
#[derive(Debug)]
pub struct StateWindow<State, const N: usize> {
    states: [State; N],
    history: History<N>,
    watermark: Option<Instant>,
    pending: Option<usize>,
}

impl<State: Copy + Eq, const N: usize> StateWindow<State, N> {
    /// Register the states and set the window width and maximum compaction interval.
    ///
    /// # Errors
    /// Returns [`WindowError::InvalidStates`] for empty or duplicate states, or
    /// [`WindowError::InvalidResolution`] unless `0 < resolution <= width` and the
    /// resolution fits in `u64` nanoseconds. History grows on demand.
    pub fn new(states: [State; N], width: Duration, resolution: Duration) -> WindowResult<Self> {
        if N == 0
            || states
                .iter()
                .enumerate()
                .any(|(idx, state)| states.iter().take(idx).any(|prior| prior == state))
        {
            return Err(WindowError::InvalidStates);
        }
        if resolution.is_zero()
            || resolution > width
            || u64::try_from(resolution.as_nanos()).is_err()
        {
            return Err(WindowError::InvalidResolution);
        }
        Ok(Self {
            states,
            history: History::new(width, resolution),
            watermark: None,
            pending: None,
        })
    }

    /// Start or resume accounting for `state` at `now`.
    ///
    /// # Errors
    /// Returns [`WindowError::UnknownState`] for an unregistered state or
    /// [`WindowError::TimeReversed`] if time moved backwards.
    pub fn enter(&mut self, now: Instant, state: State) -> WindowResult<()> {
        let index = self
            .states
            .iter()
            .position(|known| *known == state)
            .ok_or(WindowError::UnknownState)?;
        self.advance(now)?;
        self.pending = Some(index);
        Ok(())
    }

    /// Stop accounting. History still ages while paused. Resume with [`Self::enter`].
    ///
    /// # Errors
    /// Returns [`WindowError::TimeReversed`] if time moved backwards.
    pub fn pause(&mut self, now: Instant) -> WindowResult<()> {
        self.advance(now)?;
        self.pending = None;
        Ok(())
    }

    /// Read an independent snapshot through `now`, including the open interval.
    ///
    /// # Errors
    /// Returns [`WindowError::TimeReversed`] if time moved backwards.
    pub fn snapshot(&mut self, now: Instant) -> WindowResult<Snapshot<State, N>> {
        self.advance(now)?;
        let (elapsed, uncertainty) = self.history.snapshot(now);
        Ok(Snapshot {
            states: self.states,
            elapsed,
            uncertainty,
        })
    }

    fn advance(&mut self, now: Instant) -> WindowResult<()> {
        if let Some(previous) = self.watermark {
            if previous > now {
                return Err(WindowError::TimeReversed);
            }
            if previous == now {
                return Ok(());
            }
            // Commit a transition only after it has lasted for positive time.
            // A same-instant reversal must not compact the preceding interval.
            self.history.transition(previous, self.pending);
        }
        self.watermark = Some(now);
        self.history.expire(now);
        Ok(())
    }
}

/// An owned reading of one window, unaffected by subsequent transitions.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub struct Snapshot<State, const N: usize> {
    states: [State; N],
    elapsed: [Duration; N],
    uncertainty: Duration,
}

impl<State: Copy + Eq, const N: usize> Snapshot<State, N> {
    /// Total observed duration, excluding pauses and time before the first transition.
    #[must_use]
    pub fn observed(&self) -> Duration {
        self.elapsed.iter().sum()
    }

    /// Duration in a registered state (zero if unused), or `None` for an unknown state.
    #[must_use]
    pub fn duration(&self, state: State) -> Option<Duration> {
        self.iter()
            .find_map(|(known, span)| (known == state).then_some(span))
    }

    /// Share of observed time in `state`, or `None` for unknown states or zero observed time.
    #[must_use]
    pub fn ratio(&self, state: State) -> Option<f64> {
        let total = self.observed();
        let span = self.duration(state)?;
        (!total.is_zero()).then(|| span.div_duration_f64(total))
    }

    /// Upper bound on the absolute error of each duration, not of its ratio.
    /// Zero when no mixed interval was clipped. Never exceeds the chosen resolution.
    #[must_use]
    pub const fn uncertainty(&self) -> Duration {
        self.uncertainty
    }

    /// Visit every registered state and its duration in registration order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (State, Duration)> + '_ {
        self.states
            .iter()
            .copied()
            .zip(self.elapsed.iter().copied())
    }
}
