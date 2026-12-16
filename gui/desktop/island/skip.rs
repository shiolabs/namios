//! Sideways swipes over the island to skip (next song, next tab), with rubber-banding and a
//! release spring; a mouse wheel skips one notch at a time.

use std::time::{Duration, Instant};

use gpui::{Context, ScrollDelta, ScrollWheelEvent, TouchPhase, Window};

use crate::motion::{self, Sprung};

/// Logical px, reached or projected.
const FAR: f32 = 48.;
/// Some touchpads send no end phase.
const SWIPE_ENDED: Duration = Duration::from_millis(90);
const WHEEL_AGAIN: Duration = Duration::from_millis(450);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Swiped {
    Nothing,
    Moved,
    /// `true` = forward (fingers moving left).
    Skip(bool),
    Down,
}

/// `Some(true)` forward, `Some(false)` back, `None` no skip.
pub fn skips(at: f32, speed: f32) -> Option<bool> {
    if motion::goes(at, speed, -FAR) {
        Some(true)
    } else if motion::goes(at, speed, FAR) {
        Some(false)
    } else {
        None
    }
}

pub struct Skip {
    down: f32,
    track: Option<motion::Track>,
    fingers: (f32, f32),
    along: f32,
    from: f32,
    moved: Option<Instant>,
    said_down: bool,
    wheel: (f32, f32),
    wheeled: Option<Instant>,
    pub aside: Sprung,
    pub size: f32,
}

impl Skip {
    pub fn new(down: f32) -> Skip {
        Skip { down, track: None, fingers: (0., 0.), along: 0., from: 0., moved: None, said_down: false, wheel: (0., 0.), wheeled: None, aside: Sprung::default(), size: 100. }
    }

    pub fn held(&self) -> bool {
        self.track.as_ref().is_some_and(|t| t.dragging())
    }

    /// Returns whether it's still moving; always still when `moves` is false.
    pub fn step(&mut self, dt: f32, moves: bool) -> bool {
        if !moves {
            self.aside = Sprung::default();
            return false;
        }
        !self.held() && self.aside.step(motion::THROWN, dt)
    }

    fn scrolled(&mut self, e: &ScrollWheelEvent, window: &Window, moves: bool) -> Swiped {
        let scale = crate::look::scale();
        let d = e.delta.pixel_delta(window.line_height());
        let (dx, dy) = (f32::from(d.x) / scale, f32::from(d.y) / scale);
        if let ScrollDelta::Lines(_) = e.delta {
            return self.wheeled(dx, dy);
        }
        if matches!(e.touch_phase, TouchPhase::Ended) {
            return self.lifted();
        }
        let mut said = Swiped::Nothing;
        if self.moved.is_none_or(|at| at.elapsed() > SWIPE_ENDED) {
            said = self.lifted();
            self.fingers = (0., 0.);
            self.from = self.aside.now;
            self.track = Some(motion::Track::new(0., 0., 0.));
        }
        self.moved = Some(Instant::now());
        self.fingers.0 += dx;
        self.fingers.1 += dy;
        let Some(track) = &mut self.track else { return said };
        if let Some(at) = track.moved(self.fingers.0, self.fingers.1) {
            self.along = at;
            if moves {
                self.aside.hold(self.from + motion::rubber_band(at, self.size));
            }
            return if said == Swiped::Nothing { Swiped::Moved } else { said };
        }
        if track.way == Some(motion::Way::Across) && !self.said_down && self.fingers.1 * self.down.signum() >= self.down.abs() {
            self.said_down = true;
            return Swiped::Down;
        }
        said
    }

    fn lifted(&mut self) -> Swiped {
        self.moved = None;
        self.said_down = false;
        let Some(track) = self.track.take() else { return Swiped::Nothing };
        if !track.dragging() {
            return Swiped::Nothing;
        }
        let speed = track.speed();
        let held_back = motion::rubber_band_slope(self.along, self.size);
        self.aside.throw(self.aside.now, speed * held_back, 0.);
        match skips(self.along, speed) {
            Some(on) => Swiped::Skip(on),
            None => Swiped::Moved,
        }
    }

    fn wheeled(&mut self, dx: f32, dy: f32) -> Swiped {
        if self.wheeled.is_some_and(|at| at.elapsed() < WHEEL_AGAIN) {
            return Swiped::Nothing;
        }
        self.wheel.0 += dx;
        self.wheel.1 += dy;
        if self.wheel.1 * self.down.signum() >= self.down.abs() {
            self.wheel = (0., 0.);
            self.wheeled = Some(Instant::now());
            return Swiped::Down;
        } else if self.wheel.1 * self.down.signum() < 0. {
            self.wheel.1 = 0.;
        }
        if self.wheel.0.abs() >= 40. {
            let on = self.wheel.0 < 0.;
            self.wheel = (0., 0.);
            self.wheeled = Some(Instant::now());
            return Swiped::Skip(on);
        }
        Swiped::Nothing
    }
}

/// Also polls for the swipe's end, for touchpads that don't report lift.
pub fn scrolled<T: 'static>(this: &mut T, e: &ScrollWheelEvent, window: &Window, cx: &mut Context<T>, of: fn(&mut T) -> &mut Skip, then: fn(&mut T, Swiped, &mut Context<T>)) {
    let moves = motion::moves(cx);
    let skip = of(this);
    let watching = skip.track.is_some();
    let said = skip.scrolled(e, window, moves);
    if !watching && skip.track.is_some() {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SWIPE_ENDED).await;
                let Ok(going) = this.update(cx, |this, cx| {
                    let skip = of(this);
                    if skip.track.is_some() && skip.moved.is_some_and(|at| at.elapsed() >= SWIPE_ENDED) {
                        let said = skip.lifted();
                        then(this, said, cx);
                    }
                    of(this).track.is_some()
                }) else { return };
                if !going {
                    return;
                }
            }
        })
        .detach();
    }
    if said != Swiped::Nothing {
        then(this, said, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::skips;

    #[test]
    fn a_swipe_skips_where_its_going() {
        assert_eq!(skips(-20., 0.), None);
        assert_eq!(skips(-50., 0.), Some(true));
        assert_eq!(skips(-12., -600.), Some(true));
        assert_eq!(skips(14., 500.), Some(false));
        assert_eq!(skips(-70., 100.), None);
        assert_eq!(skips(-70., 600.), Some(false));
        assert_eq!(skips(0., 0.), None);
    }
}
