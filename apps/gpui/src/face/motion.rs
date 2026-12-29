//! A face over time: the blink and the head turn of `styles/skippers.css`,
//! at the rhythm `rhythm` of `appearance/skipperAvatar.ts` gives each face.
//!
//! API:
//! - `Life`: what a face does. Awake, it blinks and turns. Asleep, it is at
//!   rest. On the board it holds a turn, or its eyes are shut.
//! - `Rhythm::of(hash)` and `Rhythm::at(seconds)`: the stance of a face at a
//!   time on the app's clock, and the time to its next change.
//! - `Spec` and `picture(spec, size)`: the element that draws a face.
//!
//! How it moves. A face has few stances: each move goes in two steps, as the
//! reference's `steps()` timing does. `picture` draws the stance of the
//! moment from a cached picture, one for each stance, made on a background
//! thread. The stances that come next are made ahead of their time.
//!
//! How it costs nothing at rest. A face that is painted and awake tells the
//! one timer of this module when its stance changes next. The timer sleeps to
//! the earliest of those times and then tells the view of that face to draw
//! again. A face that is asleep, clipped away or in a view that is not drawn
//! sets no time, so with no face awake on screen there is no timer.
//! With `App::reduce_motion` set, each face is at rest.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

use gpui::{
    App, Bounds, Corners, EntityId, Image, ImageFormat, IntoElement, Pixels, RenderImage, Styled,
    Task, Window, canvas, px,
};

use super::{
    FACE_SIDE, Finish, Stance, VIEW_MARGIN, VIEW_SIDE, admiral_svg_in, face_hash, skipper_svg_in,
};

/// What a face does.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Life {
    /// It blinks and turns.
    #[default]
    Awake,
    /// It is at rest: a Skipper with no session, a done one, a finished row.
    Asleep,
    /// On the board, waiting: it holds a turn to a side (-1 left, 1 right) and blinks.
    Holding(i8),
    /// On the board, done: its eyes are shut.
    Shut,
}

impl Life {
    /// A Skipper's face in a row: at rest with no session and with a done one.
    pub fn of_session(state: Option<skiff_core::session::SessionState>) -> Life {
        match state {
            None | Some(skiff_core::session::SessionState::Done) => Life::Asleep,
            Some(_) => Life::Awake,
        }
    }

    /// The stance at `now`, and the seconds to its next change. `still`:
    /// reduced motion, so no loop runs and a held stance stays.
    pub fn stance(self, rhythm: &Rhythm, now: f64, still: bool) -> (Stance, Option<f64>) {
        match self {
            Life::Asleep => (Stance::default(), None),
            Life::Shut => (
                Stance {
                    shut: true,
                    ..Stance::default()
                },
                None,
            ),
            Life::Holding(side) => {
                let held = Stance {
                    side: side.signum(),
                    ..Stance::default()
                };
                if still {
                    return (held, None);
                }
                let (shut, next) = rhythm.blink_at(now);
                (Stance { shut, ..held }, Some(next))
            }
            Life::Awake if still => (Stance::default(), None),
            Life::Awake => {
                let (stance, next) = rhythm.at(now);
                (stance, Some(next))
            }
        }
    }
}

/// Where the front of a face is in a turn.
#[derive(Clone, Copy, PartialEq)]
enum To {
    Rest,
    /// The side the cycle starts with.
    First,
    Other,
    Up,
}

/// The turn cycle: where a stance starts, as a part of the cycle. The three
/// turns start at 30%, 63% and 95%. Each goes in over 0.6% in two steps, holds
/// 2.9%, and goes back over 0.6% in two steps. A step shows the value of its
/// start, so the first step in and the first step back change nothing.
const TURNS: [(f64, To, bool); 13] = [
    (0.0, To::Rest, false),
    (0.303, To::First, true),
    (0.306, To::First, false),
    (0.338, To::First, true),
    (0.341, To::Rest, false),
    (0.633, To::Other, true),
    (0.636, To::Other, false),
    (0.668, To::Other, true),
    (0.671, To::Rest, false),
    (0.953, To::Up, true),
    (0.956, To::Up, false),
    (0.988, To::Up, true),
    (0.991, To::Rest, false),
];

/// `sk-blink`: the eyes shut for the last 2.6% of the cycle.
const BLINK: [(f64, bool); 2] = [(0.0, false), (0.974, true)];
/// `sk-blink2`: they shut two times.
const BLINK2: [(f64, bool); 4] = [(0.0, false), (0.936, true), (0.954, false), (0.974, true)];

/// The rhythm of one face: a blink every 4 to 7 s, a double blink for one
/// face in five, and a cycle of three head turns every 30 to 54 s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rhythm {
    /// The seconds of one blink cycle.
    pub blink: f64,
    /// Where on the clock the blink cycle starts.
    pub blink_offset: f64,
    /// The eyes shut two times.
    pub double: bool,
    /// The seconds of one turn cycle.
    pub turn: f64,
    /// Where on the clock the turn cycle starts.
    pub turn_offset: f64,
    /// The side of the first turn: -1 left, 1 right.
    pub dir: i8,
}

impl Rhythm {
    /// The rhythm of the face with the hash `h` (`face_hash`).
    pub fn of(h: u32) -> Rhythm {
        let turn = 3 * (10 + ((h >> 21) % 9));
        Rhythm {
            blink: 4.0 + f64::from((h >> 16) % 31) / 10.0,
            blink_offset: f64::from((h >> 4) % 70) / 10.0,
            double: (h >> 25) % 5 == 0,
            turn: f64::from(turn),
            turn_offset: f64::from((h >> 9) % turn),
            dir: if (h >> 29) & 1 == 1 { 1 } else { -1 },
        }
    }

    /// The eyes are shut at `now`, and the seconds to their next change.
    pub fn blink_at(&self, now: f64) -> (bool, f64) {
        let part = (now + self.blink_offset).rem_euclid(self.blink) / self.blink;
        let steps: &[(f64, bool)] = if self.double { &BLINK2 } else { &BLINK };
        let i = steps.iter().rposition(|s| s.0 <= part).unwrap_or(0);
        let end = steps.get(i + 1).map_or(1.0, |s| s.0);
        (steps[i].1, (end - part) * self.blink)
    }

    /// The stance at `now` seconds on the app's clock, and the seconds to its next change.
    pub fn at(&self, now: f64) -> (Stance, f64) {
        let (shut, blink_next) = self.blink_at(now);
        let part = (now + self.turn_offset).rem_euclid(self.turn) / self.turn;
        let i = TURNS.iter().rposition(|s| s.0 <= part).unwrap_or(0);
        // The rest at the end of a cycle goes on into the next one.
        let end = TURNS.get(i + 1).map_or(1.0 + TURNS[1].0, |s| s.0);
        let (_, to, half) = TURNS[i];
        let stance = Stance {
            side: match to {
                To::First => self.dir,
                To::Other => -self.dir,
                To::Rest | To::Up => 0,
            },
            up: to == To::Up,
            half,
            lean: to != To::Rest,
            shut,
        };
        (stance, blink_next.min((end - part) * self.turn))
    }
}

/// The seconds since the app's clock started. Each rhythm counts from it, so
/// a face drawn again goes on where it was.
pub fn clock() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// One face to draw.
pub struct Spec {
    /// `None`: the Admiral. Else the scope the face is generated from.
    pub scope: Option<String>,
    pub seed: Option<u32>,
    /// The body color, "#rrggbb".
    pub color: String,
    pub finish: Finish,
    /// The face size its pictures are made for, in px.
    pub drawn: f32,
    pub life: Life,
}

impl Spec {
    fn name(&self) -> &str {
        self.scope.as_deref().unwrap_or("Admiral")
    }

    /// The rhythm's hash. The reference draws one Admiral, so its seed changes nothing.
    fn hash(&self) -> u32 {
        face_hash(self.name(), self.seed.filter(|_| self.scope.is_some()))
    }

    fn key(&self) -> String {
        format!(
            "{}\0{:?}\0{}\0{}\0{}",
            self.name(),
            self.seed,
            self.color,
            self.drawn,
            self.finish.as_str()
        )
    }

    fn svg(&self, stance: Stance) -> String {
        match &self.scope {
            None => admiral_svg_in(self.seed, &self.color, self.finish, stance),
            Some(scope) => skipper_svg_in(scope, self.seed, &self.color, self.finish, stance),
        }
    }
}

/// The picture of a face `size` px wide, for a `relative` box of that size.
/// The picture has a margin for fur and shadows, so it is twice the face's
/// size around it.
pub fn picture(spec: Spec, size: f32) -> impl IntoElement {
    let margin = size * VIEW_MARGIN / FACE_SIDE;
    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| paint(&spec, bounds, window, cx),
    )
    .absolute()
    .left(px(-margin))
    .top(px(-margin))
    .size(px(size * VIEW_SIDE / FACE_SIDE))
}

fn paint(spec: &Spec, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    // A face that is clipped away is not drawn and sets no time.
    if !bounds.intersects(&window.content_mask().bounds) {
        return;
    }
    let rhythm = Rhythm::of(spec.hash());
    let still = cx.reduce_motion();
    let now = clock();
    let (stance, next) = spec.life.stance(&rhythm, now, still);
    let key = spec.key();
    let view = window.current_view();

    let (image, make, old) = STORE.with(|s| s.borrow_mut().frame(&key, stance, view));
    for image in old {
        cx.drop_image(image, Some(window));
    }
    if make {
        render(spec, &key, stance, cx);
    }
    if let Some(image) = image {
        let _ = window.paint_image(bounds, bounds, Corners::default(), image, 0, false);
    }
    let Some(next) = next else { return };
    // The stances that come next, ready before their time: a step of a turn
    // is shorter than a picture can take to make.
    let mut at = now;
    let mut step = Some(next);
    for _ in 0..AHEAD {
        let Some(secs) = step else { break };
        at += secs + EDGE;
        let (after, then) = spec.life.stance(&rhythm, at, still);
        if STORE.with(|s| s.borrow_mut().claim(&key, after)) {
            render(spec, &key, after, cx);
        }
        step = then;
    }
    wake(view, Instant::now() + Duration::from_secs_f64(next + EDGE), cx);
}

/// The stance changes a face looks ahead to make its pictures.
const AHEAD: usize = 4;

/// The wake comes this long after a change, so the clock is past it.
const EDGE: f64 = 0.002;

/// The most faces with pictures in memory, as the reference's `FACE_CACHE_SIZE`.
const FACES: usize = 64;

enum Slot {
    /// A background thread makes it.
    Pending,
    Ready(Arc<RenderImage>),
    Failed,
}

#[derive(Default)]
struct Entry {
    frames: HashMap<Stance, Slot>,
    /// The picture painted last: shown while the one of the moment is made.
    last: Option<Arc<RenderImage>>,
    /// The view to draw again when a picture is ready.
    waits: Option<EntityId>,
    used: u64,
}

#[derive(Default)]
struct Store {
    faces: HashMap<String, Entry>,
    tick: u64,
}

impl Store {
    /// The picture to paint for `stance`, whether to make its own, and the
    /// pictures of a face that left the cache.
    fn frame(
        &mut self,
        key: &str,
        stance: Stance,
        view: EntityId,
    ) -> (Option<Arc<RenderImage>>, bool, Vec<Arc<RenderImage>>) {
        self.tick += 1;
        let mut old = Vec::new();
        if !self.faces.contains_key(key) && self.faces.len() >= FACES {
            let oldest = self.faces.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone());
            if let Some(entry) = oldest.and_then(|k| self.faces.remove(&k)) {
                old.extend(entry.frames.into_values().filter_map(|slot| match slot {
                    Slot::Ready(image) => Some(image),
                    _ => None,
                }));
            }
        }
        let entry = self.faces.entry(key.to_owned()).or_default();
        entry.used = self.tick;
        let mut make = false;
        match entry.frames.get(&stance) {
            Some(Slot::Ready(image)) => entry.last = Some(image.clone()),
            Some(Slot::Failed) => {}
            Some(Slot::Pending) => entry.waits = Some(view),
            None => {
                entry.frames.insert(stance, Slot::Pending);
                entry.waits = Some(view);
                make = true;
            }
        }
        (entry.last.clone(), make, old)
    }

    /// Marks `stance` as being made. `false`: it is there or on its way.
    fn claim(&mut self, key: &str, stance: Stance) -> bool {
        let Some(entry) = self.faces.get_mut(key) else {
            return false;
        };
        if entry.frames.contains_key(&stance) {
            return false;
        }
        entry.frames.insert(stance, Slot::Pending);
        true
    }
}

thread_local! {
    static STORE: RefCell<Store> = RefCell::default();
    static WAKE: RefCell<Wake> = RefCell::default();
}

/// Makes the picture of `stance` on a background thread, then draws the view that waits for it.
fn render(spec: &Spec, key: &str, stance: Stance, cx: &mut App) {
    let bytes = crate::side::for_gpui(&spec.svg(stance), spec.drawn).into_bytes();
    let renderer = cx.svg_renderer();
    let made = cx.background_executor().spawn(async move {
        Image::from_bytes(ImageFormat::Svg, bytes)
            .to_image_data(renderer)
            .ok()
    });
    let key = key.to_owned();
    cx.spawn(async move |cx| {
        let image = made.await;
        let _ = cx.update(|cx| {
            let waits = STORE.with(|s| {
                let mut s = s.borrow_mut();
                // A face that left the cache meanwhile keeps no picture.
                let entry = s.faces.get_mut(&key)?;
                entry
                    .frames
                    .insert(stance, image.map_or(Slot::Failed, Slot::Ready));
                entry.waits.take()
            });
            if let Some(view) = waits {
                cx.notify(view);
            }
        });
    })
    .detach();
}

/// The one timer: for each view with a face awake, when to draw it again.
#[derive(Default)]
struct Wake {
    due: HashMap<EntityId, Instant>,
    /// When the timer ends.
    at: Option<Instant>,
    timer: Option<Task<()>>,
}

impl Wake {
    fn arm(&mut self, when: Instant, cx: &mut App) {
        let sleep = cx
            .background_executor()
            .timer(when.saturating_duration_since(Instant::now()));
        self.at = Some(when);
        self.timer = Some(cx.spawn(async move |cx| {
            sleep.await;
            let _ = cx.update(fire);
        }));
    }
}

/// Draws `view` again at `when`.
fn wake(view: EntityId, when: Instant, cx: &mut App) {
    WAKE.with(|w| {
        let mut w = w.borrow_mut();
        let due = w.due.entry(view).or_insert(when);
        *due = (*due).min(when);
        if w.at.is_none_or(|at| when < at) {
            w.arm(when, cx);
        }
    });
}

/// The timer ended: draws each view whose time came, and sleeps to the next time.
fn fire(cx: &mut App) {
    let now = Instant::now();
    let ready = WAKE.with(|w| {
        let mut w = w.borrow_mut();
        // This runs in the timer's own task, so the task ends by itself.
        if let Some(timer) = w.timer.take() {
            timer.detach();
        }
        w.at = None;
        let ready: Vec<EntityId> = w
            .due
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(view, _)| *view)
            .collect();
        for view in &ready {
            w.due.remove(view);
        }
        if let Some(next) = w.due.values().min().copied() {
            w.arm(next, cx);
        }
        ready
    });
    for view in ready {
        cx.notify(view);
    }
}

/// The views that wait for a wake: 0 when no face is awake on screen.
#[cfg(test)]
fn waiting() -> usize {
    WAKE.with(|w| w.borrow().due.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every stance of one cycle, sampled each millisecond: (start in ms, stance).
    fn frames(r: &Rhythm, from: f64, secs: f64) -> Vec<(i64, Stance)> {
        let mut out: Vec<(i64, Stance)> = Vec::new();
        for ms in 0..(secs * 1000.0) as i64 {
            let (stance, _) = r.at(from + ms as f64 / 1000.0);
            if out.last().is_none_or(|l| l.1 != stance) {
                out.push((ms, stance));
            }
        }
        out
    }

    #[test]
    fn rhythm_is_the_reference_one() {
        // "Admiral": the values `rhythm(hash("Admiral"))` of skipperAvatar.ts gives.
        let h = crate::face::hash("Admiral");
        let r = Rhythm::of(h);
        assert_eq!(r.blink, 4.0 + f64::from((h >> 16) % 31) / 10.0);
        assert!((4.0..=7.0).contains(&r.blink));
        assert!((30.0..=54.0).contains(&r.turn) && r.turn % 3.0 == 0.0);
        assert!(r.turn_offset < r.turn && r.blink_offset < 7.0);
    }

    #[test]
    fn a_blink_shuts_the_eyes_for_the_end_of_its_cycle() {
        let r = Rhythm { blink: 5.0, blink_offset: 0.0, double: false, turn: 42.0, turn_offset: 0.0, dir: 1 };
        // Open for 97.4% of 5 s, then shut for 130 ms.
        assert_eq!(r.blink_at(0.0).0, false);
        assert!((r.blink_at(0.0).1 - 4.87).abs() < 1e-9);
        assert_eq!(r.blink_at(4.869).0, false);
        assert_eq!(r.blink_at(4.871).0, true);
        assert!((r.blink_at(4.871).1 - 0.129).abs() < 1e-9);
        assert_eq!(r.blink_at(5.001).0, false);
        let twice = Rhythm { double: true, ..r };
        let shut: Vec<bool> = [4.67, 4.69, 4.76, 4.78, 4.88, 5.01].iter().map(|t| twice.blink_at(*t).0).collect();
        assert_eq!(shut, [false, true, true, false, true, false]);
    }

    #[test]
    fn a_cycle_holds_three_turns_in_two_steps_each() {
        // No blink in the window: the blink cycle is longer than the turn cycle here.
        let r = Rhythm { blink: 1000.0, blink_offset: 0.0, double: false, turn: 30.0, turn_offset: 0.0, dir: -1 };
        let seen = frames(&r, 0.0, 30.0);
        let turn = |side, up, half| Stance { side, up, half, lean: true, shut: false };
        let rest = Stance::default();
        // 30 s: 0.3% is 90 ms, a hold is 960 ms.
        let want = [
            (0, rest),
            (9090, turn(-1, false, true)),
            (9180, turn(-1, false, false)),
            (10140, turn(-1, false, true)),
            (10230, rest),
            (18990, turn(1, false, true)),
            (19080, turn(1, false, false)),
            (20040, turn(1, false, true)),
            (20130, rest),
            (28590, turn(0, true, true)),
            (28680, turn(0, true, false)),
            (29640, turn(0, true, true)),
            (29730, rest),
        ];
        assert_eq!(seen.len(), want.len());
        for ((at, stance), (want_at, want_stance)) in seen.iter().zip(want) {
            assert_eq!(*stance, want_stance);
            assert!((at - want_at).abs() <= 1, "{at} for {want_at}");
        }
        // The time to the next change is the time of the next frame.
        let (_, next) = r.at(9.0);
        assert!((next - 0.09).abs() < 1e-9);
        // The rest at the end goes on to the first turn of the next cycle.
        let (_, next) = r.at(29.9);
        assert!((next - 9.19).abs() < 1e-9);
    }

    #[test]
    fn a_face_at_rest_sets_no_time() {
        let r = Rhythm::of(7);
        for life in [Life::Asleep, Life::Shut] {
            assert_eq!(life.stance(&r, 3.0, false).1, None);
        }
        // Reduced motion: no loop. A held turn stays, and shut eyes stay shut.
        assert_eq!(Life::Awake.stance(&r, 3.0, true), (Stance::default(), None));
        let held = Life::Holding(-1).stance(&r, 3.0, true);
        assert_eq!(held, (Stance { side: -1, ..Stance::default() }, None));
        assert!(Life::Shut.stance(&r, 3.0, true).0.shut);
        // A waiting face holds its turn with no lean, and blinks.
        let (stance, next) = Life::Holding(1).stance(&r, 3.0, false);
        assert_eq!((stance.side, stance.lean, stance.half), (1, false, false));
        assert!(next.is_some());
        assert_eq!(waiting(), 0);
    }
}
