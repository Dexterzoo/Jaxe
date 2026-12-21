//! Damp sustained alternating blocking flips. Never introduce a second
//! frame cap or wait on top of a generator's own schedule.
use super::*;

#[derive(Default)]
struct Pace {
    interval: Duration,
    last: Option<Instant>,
    gaps: [Duration; 30],
    count: usize,
    target: Duration,
}

impl Pace {
    fn prepare(&mut self, interval: Duration, enabled: bool, now: Instant) {
        if !enabled
            || interval != self.interval
            || self.last.is_some_and(|last| {
                now.saturating_duration_since(last) > Duration::from_millis(250)
            })
        {
            *self = Self {
                interval,
                ..Self::default()
            };
        }
    }

    fn observe(&mut self, now: Instant) {
        let Some(last) = self.last.replace(now) else {
            return;
        };
        let gap = now.saturating_duration_since(last);
        if gap > Duration::from_millis(250) {
            self.count = 0;
            self.target = Duration::ZERO;
            return;
        }
        self.gaps[self.count] = gap;
        self.count += 1;
        if self.count != self.gaps.len() {
            return;
        }
        self.count = 0;
        let mut gaps = self.gaps;
        gaps.sort_unstable();
        let median = (gaps[14] + gaps[15]) / 2;
        let threshold = median / 8;
        let alternating = self
            .gaps
            .windows(2)
            .filter(|pair| {
                pair[0].abs_diff(median) > threshold
                    && pair[1].abs_diff(median) > threshold
                    && (pair[0] < median) != (pair[1] < median)
            })
            .count();
        // Leave normal jitter and already smooth capped runs alone. Only
        // close part of a short gap to avoid turning jitter into latency.
        self.target = if alternating >= 16 && median >= self.interval.mul_f32(0.95) {
            median.mul_f32(0.85)
        } else {
            Duration::ZERO
        };
    }

    fn extra(&self, now: Instant, wait: Duration, limit: Duration) -> Duration {
        let Some(last) = self.last else {
            return Duration::ZERO;
        };
        let hold = self
            .target
            .saturating_sub(now.saturating_duration_since(last) + wait)
            .min(Duration::from_millis(2));
        if wait + hold > limit {
            Duration::ZERO
        } else {
            hold
        }
    }
}

static PACE: Mutex<Option<Pace>> = Mutex::new(None);

pub(super) fn hold(wait: Duration, limit: Duration) -> Duration {
    static AUTO: OnceLock<bool> = OnceLock::new();
    if !*AUTO.get_or_init(|| std::env::var("JAXE_ADAPTIVE_PACING").as_deref() != Ok("0")) {
        return Duration::ZERO;
    }
    let interval = clock_interval();
    let allowed = interval > UNCAPPED
        && !even_pacing()
        && crate::dlssfg::generated_each() == 0
        && !crate::xefg::active()
        && !crate::fsrfg::proxy_requested()
        && !crate::framewarp::on()
        && jaxe_shader::emit::host_is_amd_vendor();
    let mut slot = PACE.lock().unwrap_or_else(|e| e.into_inner());
    if !allowed {
        *slot = None;
        return Duration::ZERO;
    }
    let state = slot.get_or_insert_with(Pace::default);
    let now = Instant::now();
    state.prepare(interval, true, now);
    state.extra(now, wait, limit)
}

pub(super) fn completed(now: Instant) {
    if let Some(state) = PACE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        state.observe(now);
    }
}

#[test]
fn holds_only_after_sustained_alternation_and_resets_on_stall_or_mode_change() {
    let ms = Duration::from_millis;
    for (a, b, expected) in [(16, 16, 0), (12, 12, 0), (8, 24, 2)] {
        let mut state = Pace::default();
        let mut now = Instant::now();
        state.prepare(ms(16), true, now);
        state.observe(now);
        for i in 0..30 {
            assert_eq!(state.extra(now, ms(8), ms(16)), ms(0));
            now += ms(if i % 2 == 0 { a } else { b });
            state.observe(now);
        }
        assert_eq!(state.extra(now, ms(8), ms(16)), ms(expected));
        assert_eq!(state.extra(now, ms(8), ms(9)), ms(0));
        assert_eq!(state.extra(now, ms(16), ms(20)), ms(0));
        state.prepare(ms(16), true, now + ms(251));
        assert_eq!(state.target, ms(0));
        state.observe(now);
        state.prepare(ms(33), true, now);
        assert!(state.last.is_none());
        state.observe(now);
        state.prepare(ms(33), false, now);
        assert!(state.last.is_none());
    }
}
