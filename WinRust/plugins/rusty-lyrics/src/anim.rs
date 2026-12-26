//! A number on its way to another one.
use std::time::{Duration, Instant};
use winrust_common::motion;

pub const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

pub struct Anim {
    from: f32,
    to: f32,
    start: Instant,
    time: Duration,
}

impl Anim {
    pub fn at(v: f32) -> Anim {
        Anim { from: v, to: v, start: Instant::now(), time: Duration::ZERO }
    }

    /// Goes on from wherever it is now, so it can turn back halfway.
    pub fn go(&mut self, to: f32, time: Duration) {
        if self.to != to {
            *self = Anim { from: self.now(), to, start: Instant::now(), time: if motion::enabled() { time } else { Duration::ZERO } };
        }
    }

    pub fn to(&self) -> f32 {
        self.to
    }

    pub fn moving(&self) -> bool {
        self.from != self.to && self.start.elapsed() < self.time
    }

    fn way(&self, bend: impl Fn(f32) -> f32) -> f32 {
        if self.moving() { self.from + (self.to - self.from) * bend(self.start.elapsed().div_duration_f32(self.time).min(1.0)) } else { self.to }
    }

    pub fn now(&self) -> f32 {
        self.way(|t| t)
    }

    /// The same, but it starts and ends gently.
    pub fn soft(&self) -> f32 {
        self.way(ease)
    }
}

/// Starts and ends gently: `t` and the result go from 0 to 1.
pub fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_all_the_way_and_can_turn_back_halfway() {
        let ago = |n| Anim { from: 2.0, to: 4.0, start: Instant::now() - ms(n), time: ms(1000) };
        assert!((2.9..3.2).contains(&ago(500).now()) && (2.9..3.2).contains(&ago(500).soft()));
        assert!(ago(200).soft() < ago(200).now() && ago(800).soft() > ago(800).now());
        assert_eq!((ago(1000).now(), ago(1000).soft(), ago(1000).moving()), (4.0, 4.0, false));
        let mut back = ago(500);
        back.go(2.0, ms(1000));
        assert!((2.9..3.2).contains(&back.from) && back.to() == 2.0);
    }
}
