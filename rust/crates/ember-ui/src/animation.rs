//! SwiftUI `Animation` / `Transition` and their Core Animation mapping.

use std::f64::consts::PI;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_foundation::NSString;
use objc2_quartz_core::{
    kCAFillModeBoth, kCAMediaTimingFunctionEaseIn, kCAMediaTimingFunctionEaseInEaseOut, kCAMediaTimingFunctionEaseOut,
    kCAMediaTimingFunctionLinear, CABasicAnimation, CAMediaTiming, CAMediaTimingFunction, CASpringAnimation,
};

use crate::geometry::{Edge, UnitPoint};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Curve {
    /// Cubic bezier timing (`easeIn` etc.), control points (x1, y1, x2, y2).
    Timing { c: [f64; 4], duration: f64 },
    /// `spring(response:dampingFraction:)`.
    Spring { response: f64, damping_fraction: f64 },
    /// `interpolatingSpring(stiffness:damping:)` (mass 1).
    Interpolating { stiffness: f64, damping: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Repeat {
    /// `None` = forever.
    pub count: Option<u32>,
    pub autoreverses: bool,
}

/// SwiftUI `Animation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animation {
    pub curve: Curve,
    pub delay: f64,
    pub speed: f64,
    pub repeat: Option<Repeat>,
}

pub const EASE_IN: [f64; 4] = [0.42, 0.0, 1.0, 1.0];
pub const EASE_OUT: [f64; 4] = [0.0, 0.0, 0.58, 1.0];
pub const EASE_IN_OUT: [f64; 4] = [0.42, 0.0, 0.58, 1.0];
pub const LINEAR: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

/// SwiftUI (macOS 14+) `Animation.default`.
impl Default for Animation {
    fn default() -> Animation {
        Animation::spring(0.55, 1.0)
    }
}

impl Animation {
    fn timing(c: [f64; 4], duration: f64) -> Animation {
        Animation { curve: Curve::Timing { c, duration }, delay: 0.0, speed: 1.0, repeat: None }
    }
    pub fn linear(duration: f64) -> Animation {
        Animation::timing(LINEAR, duration)
    }
    pub fn ease_in(duration: f64) -> Animation {
        Animation::timing(EASE_IN, duration)
    }
    pub fn ease_out(duration: f64) -> Animation {
        Animation::timing(EASE_OUT, duration)
    }
    pub fn ease_in_out(duration: f64) -> Animation {
        Animation::timing(EASE_IN_OUT, duration)
    }
    /// `Animation.timingCurve(c0x, c0y, c1x, c1y, duration:)`.
    pub fn timing_curve(x1: f64, y1: f64, x2: f64, y2: f64, duration: f64) -> Animation {
        Animation::timing([x1, y1, x2, y2], duration)
    }
    pub fn spring(response: f64, damping_fraction: f64) -> Animation {
        Animation { curve: Curve::Spring { response, damping_fraction }, delay: 0.0, speed: 1.0, repeat: None }
    }
    pub fn interpolating_spring(stiffness: f64, damping: f64) -> Animation {
        Animation { curve: Curve::Interpolating { stiffness, damping }, delay: 0.0, speed: 1.0, repeat: None }
    }
    pub fn repeat_forever(mut self, autoreverses: bool) -> Animation {
        self.repeat = Some(Repeat { count: None, autoreverses });
        self
    }
    pub fn repeat_count(mut self, count: u32, autoreverses: bool) -> Animation {
        self.repeat = Some(Repeat { count: Some(count), autoreverses });
        self
    }
    pub fn delay(mut self, d: f64) -> Animation {
        self.delay = d;
        self
    }
    pub fn speed(mut self, s: f64) -> Animation {
        self.speed = s;
        self
    }

    /// (stiffness, damping) for spring curves, mass 1 (research §6.1).
    pub fn spring_params(&self) -> Option<(f64, f64)> {
        match self.curve {
            Curve::Spring { response, damping_fraction } => {
                let r = response.max(1e-3);
                Some(((2.0 * PI / r).powi(2), 4.0 * PI * damping_fraction / r))
            }
            Curve::Interpolating { stiffness, damping } => Some((stiffness, damping)),
            Curve::Timing { .. } => None,
        }
    }

    /// Wall-clock duration of one pass (springs: settling duration).
    pub fn duration(&self) -> f64 {
        let d = match self.curve {
            Curve::Timing { duration, .. } => duration,
            _ => {
                let (k, c) = self.spring_params().unwrap();
                spring_settling_duration(k, c)
            }
        };
        d / self.speed.max(1e-6)
    }

    pub fn is_repeating(&self) -> bool {
        self.repeat.is_some()
    }

    /// Progress 0…1(+overshoot) at time `t` seconds after start (no delay/repeat handling).
    pub fn progress(&self, t: f64) -> f64 {
        let t = t * self.speed;
        match self.curve {
            Curve::Timing { c, duration } => {
                if duration <= 0.0 {
                    return 1.0;
                }
                bezier_value(c, (t / duration).clamp(0.0, 1.0))
            }
            _ => {
                let (k, c) = self.spring_params().unwrap();
                spring_value(k, c, 1.0, t)
            }
        }
    }

    /// Builds the CA animation for `key_path` between two values.
    pub(crate) fn ca_animation(&self, key_path: &str, from: Option<&AnyObject>, to: Option<&AnyObject>) -> Retained<CABasicAnimation> {
        let kp = NSString::from_str(key_path);
        let anim: Retained<CABasicAnimation> = match self.curve {
            Curve::Timing { c, duration } => {
                let a = CABasicAnimation::animationWithKeyPath(Some(&kp));
                a.setDuration(duration);
                a.setTimingFunction(Some(&timing_function(c)));
                a
            }
            _ => {
                let (k, d) = self.spring_params().unwrap();
                let s = CASpringAnimation::animationWithKeyPath(Some(&kp));
                s.setMass(1.0);
                s.setStiffness(k);
                s.setDamping(d);
                s.setDuration(s.settlingDuration());
                Retained::into_super(s)
            }
        };
        // SAFETY: values are CA-compatible objects (NSNumber/NSValue/CGColor/CGPath).
        unsafe {
            anim.setFromValue(from);
            anim.setToValue(to);
        }
        if self.speed != 1.0 {
            anim.setSpeed(self.speed as f32);
        }
        if let Some(r) = self.repeat {
            anim.setAutoreverses(r.autoreverses);
            anim.setRepeatCount(match r.count {
                None => f32::INFINITY,
                Some(n) => n as f32,
            });
        }
        if self.delay > 0.0 {
            anim.setBeginTime(crate::render::media_time() + self.delay);
            // SAFETY: static CA constant.
            anim.setFillMode(unsafe { kCAFillModeBoth });
        }
        anim
    }
}

pub(crate) fn timing_function(c: [f64; 4]) -> Retained<CAMediaTimingFunction> {
    // SAFETY: static CA constants.
    let named = unsafe {
        if c == EASE_IN_OUT {
            Some(kCAMediaTimingFunctionEaseInEaseOut)
        } else if c == EASE_IN {
            Some(kCAMediaTimingFunctionEaseIn)
        } else if c == EASE_OUT {
            Some(kCAMediaTimingFunctionEaseOut)
        } else if c == LINEAR {
            Some(kCAMediaTimingFunctionLinear)
        } else {
            None
        }
    };
    match named {
        Some(n) => CAMediaTimingFunction::functionWithName(n),
        None => CAMediaTimingFunction::functionWithControlPoints(c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32),
    }
}

/// Damped harmonic oscillator x(t) from 0 to `target`, mass 1, zero initial velocity
/// (the model behind both SwiftUI `Spring` and `CASpringAnimation`).
pub fn spring_value(k: f64, c: f64, target: f64, t: f64) -> f64 {
    let w0 = k.sqrt();
    let zeta = c / (2.0 * w0);
    let x0 = -target; // displacement from target
    let x = if zeta < 1.0 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let a = x0;
        let b = (zeta * w0 * x0) / wd;
        (-zeta * w0 * t).exp() * (a * (wd * t).cos() + b * (wd * t).sin())
    } else if (zeta - 1.0).abs() < 1e-9 {
        (x0 + (w0 * x0) * t) * (-w0 * t).exp()
    } else {
        let s = (zeta * zeta - 1.0).sqrt();
        let r1 = -w0 * (zeta - s);
        let r2 = -w0 * (zeta + s);
        let c2 = (r1 * x0) / (r1 - r2);
        let c1 = x0 - c2;
        c1 * (r1 * t).exp() + c2 * (r2 * t).exp()
    };
    target + x
}

/// Time until the oscillation stays within 0.1 % of the target (approximates CA's settlingDuration).
pub fn spring_settling_duration(k: f64, c: f64) -> f64 {
    let mut last_out = 0.0;
    let mut t = 0.0;
    while t < 10.0 {
        if (spring_value(k, c, 1.0, t) - 1.0).abs() > 0.001 {
            last_out = t;
        }
        t += 1.0 / 240.0;
    }
    last_out + 1.0 / 240.0
}

/// Cubic bezier timing value y(x) for control points c (Newton + bisection).
pub fn bezier_value(c: [f64; 4], x: f64) -> f64 {
    let [x1, y1, x2, y2] = c;
    let bx = |t: f64| 3.0 * (1.0 - t).powi(2) * t * x1 + 3.0 * (1.0 - t) * t * t * x2 + t.powi(3);
    let by = |t: f64| 3.0 * (1.0 - t).powi(2) * t * y1 + 3.0 * (1.0 - t) * t * t * y2 + t.powi(3);
    let (mut lo, mut hi) = (0.0, 1.0);
    let mut t = x;
    for _ in 0..60 {
        let v = bx(t);
        if (v - x).abs() < 1e-9 {
            break;
        }
        if v < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    by(t)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransitionEffect {
    Opacity,
    Scale { scale: f64, anchor: UnitPoint },
    Move(Edge),
    Offset { x: f64, y: f64 },
}

/// SwiftUI `AnyTransition`.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub insertion: Vec<TransitionEffect>,
    pub removal: Vec<TransitionEffect>,
    pub animation: Option<Animation>,
}

impl Transition {
    pub fn identity() -> Transition {
        Transition { insertion: vec![], removal: vec![], animation: None }
    }
    fn sym(e: TransitionEffect) -> Transition {
        Transition { insertion: vec![e], removal: vec![e], animation: None }
    }
    pub fn opacity() -> Transition {
        Transition::sym(TransitionEffect::Opacity)
    }
    pub fn scale(s: f64) -> Transition {
        Transition::sym(TransitionEffect::Scale { scale: s, anchor: UnitPoint::CENTER })
    }
    pub fn scale_anchor(s: f64, anchor: UnitPoint) -> Transition {
        Transition::sym(TransitionEffect::Scale { scale: s, anchor })
    }
    pub fn move_edge(edge: Edge) -> Transition {
        Transition::sym(TransitionEffect::Move(edge))
    }
    pub fn offset(x: f64, y: f64) -> Transition {
        Transition::sym(TransitionEffect::Offset { x, y })
    }
    pub fn asymmetric(insertion: Transition, removal: Transition) -> Transition {
        Transition { insertion: insertion.insertion, removal: removal.removal, animation: None }
    }
    pub fn combined(mut self, o: Transition) -> Transition {
        self.insertion.extend(o.insertion);
        self.removal.extend(o.removal);
        self
    }
    pub fn animation(mut self, a: Animation) -> Transition {
        self.animation = Some(a);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_params_match_research_table() {
        let (k, c) = Animation::spring(0.32, 0.7).spring_params().unwrap();
        assert!((k - 385.5).abs() < 0.1, "{k}");
        assert!((c - 27.49).abs() < 0.01, "{c}");
        let (k, c) = Animation::spring(0.4, 0.85).spring_params().unwrap();
        assert!((k - 246.7).abs() < 0.1 && (c - 26.70).abs() < 0.01);
    }

    #[test]
    fn bezier_endpoints() {
        assert!((bezier_value(EASE_IN_OUT, 0.5) - 0.5).abs() < 1e-6);
        assert_eq!(bezier_value(LINEAR, 0.3).to_bits(), bezier_value(LINEAR, 0.3).to_bits());
        assert!((bezier_value(LINEAR, 0.3) - 0.3).abs() < 1e-6);
    }

    #[test]
    fn spring_converges() {
        let (k, c) = Animation::spring(0.32, 0.7).spring_params().unwrap();
        assert!((spring_value(k, c, 1.0, 2.0) - 1.0).abs() < 1e-4);
        assert!(spring_value(k, c, 1.0, 0.0).abs() < 1e-9);
    }
}
