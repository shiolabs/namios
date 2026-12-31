//! Privacy & Security's Fingerprints card and enroll sheet, via fprintd over D-Bus for the
//! calling user only (an empty username means the caller). Adding or removing asks for the
//! user's own password (polkit `enroll` is auth_self_keep).
//! Enrolling: Claim, EnrollStart, EnrollStatus signals until final, then EnrollStop and Release.

use std::time::Duration;

use futures::StreamExt;
use gpui::prelude::*;
use gpui::{AnimationExt, AnyElement, Animation, Context, Div, ElementId, FontWeight, PathBuilder, Window, canvas, div, point, pulsating_between, rgb};

use crate::look::{Stop, px, text};
use crate::ui::{color, pill};
use crate::Shell;

const FPRINT: &str = "net.reactivated.Fprint";
const MANAGER: &str = "net.reactivated.Fprint.Manager";
const DEVICE: &str = "net.reactivated.Fprint.Device";

/// fprintd's ids in its order.
pub const FINGERS: [(&str, &str); 10] = [
    ("left-thumb", "Left thumb"),
    ("left-index-finger", "Left index finger"),
    ("left-middle-finger", "Left middle finger"),
    ("left-ring-finger", "Left ring finger"),
    ("left-little-finger", "Left little finger"),
    ("right-thumb", "Right thumb"),
    ("right-index-finger", "Right index finger"),
    ("right-middle-finger", "Right middle finger"),
    ("right-ring-finger", "Right ring finger"),
    ("right-little-finger", "Right little finger"),
];

/// Ids not in FINGERS (newer ones, "any") are derived from the id.
pub fn finger_name(id: &str) -> String {
    if let Some((_, name)) = FINGERS.iter().find(|(f, _)| *f == id) {
        return name.to_string();
    }
    let words = id.replace('-', " ");
    let mut letters = words.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Unknown ones last, in their original order.
fn in_order(mut fingers: Vec<String>) -> Vec<String> {
    fingers.sort_by_key(|f| FINGERS.iter().position(|(id, _)| id == f).unwrap_or(FINGERS.len()));
    fingers.dedup();
    fingers
}

/// Right index, else the first one not yet enrolled.
pub fn first_free(added: &[String]) -> Option<&'static str> {
    let free = |f: &&str| !added.iter().any(|a| a == f);
    Some("right-index-finger").filter(free).or_else(|| FINGERS.iter().map(|(f, _)| *f).find(free))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Reader {
    #[default]
    Unknown,
    /// Not installed or not answering: the card is hidden.
    NoFprintd,
    NoReader,
    Here {
        name: String,
        fingers: Vec<String>,
        /// Touches needed; 0 if unknown.
        stages: u32,
        swipe: bool,
    },
}

fn error_name(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, ..) => name.to_string(),
        zbus::Error::FDO(e) => zbus::DBusError::name(&**e).to_string(),
        e => e.to_string(),
    }
}

pub fn said_error(name: &str) -> String {
    let last = name.rsplit('.').next().unwrap_or(name);
    match last {
        "AlreadyInUse" => "The fingerprint reader is in use. Try again in a moment.",
        "PermissionDenied" | "NotAuthorized" => "Your password is needed to change fingerprints.",
        "NoSuchDevice" => "The fingerprint reader was disconnected.",
        "FingerAlreadyEnrolled" => "This finger has already been added.",
        "PrintsNotDeleted" | "PrintsNotDeletedFromDevice" => "The fingerprint couldn't be removed from the reader.",
        "InvalidFingername" => "This finger can't be added.",
        "NoEnrolledPrints" => "This fingerprint has already been removed.",
        _ => "The fingerprint reader isn't responding. Try again.",
    }
    .to_string()
}

fn system(timeout: Option<Duration>) -> zbus::Result<zbus::blocking::Connection> {
    let b = zbus::blocking::connection::Builder::system()?;
    match timeout {
        Some(t) => b.method_timeout(t).build(),
        None => b.build(),
    }
}

fn device_path(conn: &zbus::blocking::Connection) -> Result<zbus::zvariant::OwnedObjectPath, Reader> {
    match conn.call_method(Some(FPRINT), "/net/reactivated/Fprint/Manager", Some(MANAGER), "GetDefaultDevice", &()) {
        Ok(reply) => reply.body().deserialize().map_err(|_| Reader::NoFprintd),
        Err(e) if error_name(&e).ends_with(".NoSuchDevice") => Err(Reader::NoReader),
        Err(_) => Err(Reader::NoFprintd),
    }
}

/// fprintd is D-Bus activated on demand.
pub fn read() -> Reader {
    let Ok(conn) = system(Some(Duration::from_secs(10))) else { return Reader::NoFprintd };
    let path = match device_path(&conn) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let Ok(device) = zbus::blocking::Proxy::new(&conn, FPRINT, path, DEVICE) else { return Reader::NoFprintd };
    let name: String = device.get_property("name").unwrap_or_default();
    let stages: i32 = device.get_property("num-enroll-stages").unwrap_or(0);
    let swipe = device.get_property::<String>("scan-type").is_ok_and(|t| t == "swipe");
    // "" means the caller. No fingers yet returns an error (NoEnrolledPrints).
    let fingers: Vec<String> = device.call("ListEnrolledFingers", &("",)).unwrap_or_default();
    Reader::Here { name, fingers: in_order(fingers), stages: stages.max(0) as u32, swipe }
}

/// Without DeleteEnrolledFinger, deletes all when this is the last finger (`all_are_this`).
pub fn remove(finger: &str, all_are_this: bool) -> Result<(), String> {
    let conn = system(Some(Duration::from_secs(300))).map_err(|_| said_error(""))?;
    let path = device_path(&conn).map_err(|_| said_error("NoSuchDevice"))?;
    let device = zbus::blocking::Proxy::new(&conn, FPRINT, path, DEVICE).map_err(|_| said_error(""))?;
    device.call::<_, _, ()>("Claim", &("",)).map_err(|e| said_error(&error_name(&e)))?;
    let removed = match device.call::<_, _, ()>("DeleteEnrolledFinger", &(finger,)) {
        Err(e) if all_are_this && error_name(&e).ends_with(".UnknownMethod") => device.call::<_, _, ()>("DeleteEnrolledFingers2", &()),
        r => r,
    };
    let _ = device.call::<_, _, ()>("Release", &());
    removed.map_err(|e| said_error(&error_name(&e)))
}


#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Passed,
    Retry(&'static str),
    Completed,
    Failed(&'static str),
}

pub fn heard(result: &str, done: bool, swipe: bool) -> Heard {
    match result {
        "enroll-completed" => Heard::Completed,
        "enroll-stage-passed" if !done => Heard::Passed,
        "enroll-retry-scan" if !done => Heard::Retry(if swipe { "Couldn't read that swipe. Try again." } else { "Couldn't read your finger. Try again." }),
        "enroll-swipe-too-short" if !done => Heard::Retry("Swipe a little longer."),
        "enroll-finger-not-centered" if !done => Heard::Retry("Center your finger on the reader."),
        "enroll-remove-and-retry" if !done => Heard::Retry("Lift your finger and try again."),
        "enroll-data-full" => Heard::Failed("The reader is full. Remove a fingerprint and try again."),
        "enroll-disconnected" => Heard::Failed("The fingerprint reader was disconnected."),
        "enroll-duplicate" => Heard::Failed("This fingerprint has already been added."),
        "enroll-failed" => Heard::Failed("The fingerprint couldn't be added. Try again."),
        _ if done => Heard::Failed("The fingerprint couldn't be added. Try again."),
        // Unknown result mid-enrollment: ignore it.
        _ => Heard::Retry(""),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Picking,
    /// The password prompt may show meanwhile.
    Starting,
    Scanning,
    Done,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Started,
    Status(String, bool),
    Failed(String),
}

pub struct Sheet {
    /// Events from an earlier run are ignored.
    pub run: u64,
    pub finger: String,
    pub step: Step,
    /// 0: unknown.
    pub stages: u32,
    pub passed: u32,
    pub swipe: bool,
    /// Each retry shakes the drawing once.
    pub hint: Option<&'static str>,
    pub retries: u32,
    /// Dropping this stops enrollment and releases the reader.
    stop: Option<futures::channel::oneshot::Sender<()>>,
}

impl Sheet {
    pub fn new(finger: &str, stages: u32, swipe: bool) -> Sheet {
        Sheet { run: 0, finger: finger.to_string(), step: Step::Picking, stages, passed: 0, swipe, hint: None, retries: 0, stop: None }
    }

    fn restart(&mut self) {
        self.run += 1;
        self.step = Step::Starting;
        self.passed = 0;
        self.hint = None;
        self.retries = 0;
    }

    pub fn hear(&mut self, event: Event) {
        if matches!(self.step, Step::Done | Step::Failed(_)) {
            return;
        }
        match event {
            Event::Started => self.step = Step::Scanning,
            Event::Failed(why) => {
                self.step = Step::Failed(why);
                self.stop = None;
            }
            Event::Status(result, done) => match heard(&result, done, self.swipe) {
                Heard::Passed => {
                    self.step = Step::Scanning;
                    self.passed += 1;
                    // The reader may need more stages than it reported.
                    if self.stages > 0 && self.passed >= self.stages {
                        self.stages = self.passed + 1;
                    }
                    self.hint = None;
                }
                Heard::Retry("") => {}
                Heard::Retry(said) => {
                    self.step = Step::Scanning;
                    self.hint = Some(said);
                    self.retries += 1;
                }
                Heard::Completed => {
                    self.step = Step::Done;
                    self.passed = self.stages.max(self.passed);
                    self.hint = None;
                    self.stop = None;
                }
                Heard::Failed(why) => {
                    self.step = Step::Failed(why.to_string());
                    self.retries += 1;
                    self.stop = None;
                }
            },
        }
    }

    /// With unknown stages it approaches 1 but never reaches it.
    pub fn part(&self) -> f32 {
        match self.step {
            Step::Done => 1.,
            _ if self.stages == 0 => 1. - 0.8f32.powi(self.passed as i32),
            _ => (self.passed as f32 / self.stages as f32).min(1.),
        }
    }

    pub fn asks(&self) -> String {
        let finger = finger_name(&self.finger).to_lowercase();
        match (&self.step, self.swipe, self.passed) {
            (Step::Starting, ..) => "Getting the reader ready…".into(),
            (Step::Scanning, false, 0) => format!("Place your {finger} on the reader."),
            (Step::Scanning, false, _) => "Lift your finger, then place it on the reader again.".into(),
            (Step::Scanning, true, 0) => format!("Swipe your {finger} across the reader."),
            (Step::Scanning, true, _) => "Swipe your finger again.".into(),
            (Step::Done, ..) => format!("You can now use your {finger} to unlock the screen."),
            (Step::Failed(why), ..) => why.clone(),
            (Step::Picking, ..) => "Choose a finger to add.".into(),
        }
    }
}

/// Faked in tests.
pub trait Device {
    fn claim(&mut self) -> Result<(), String>;
    fn enroll_start(&mut self, finger: &str) -> Result<(), String>;
    /// None once stopped or fprintd is gone.
    fn next(&mut self) -> Option<(String, bool)>;
    fn enroll_stop(&mut self);
    fn release(&mut self);
}

/// The reader is always released at the end.
pub fn enrol(device: &mut impl Device, finger: &str, tell: &mut impl FnMut(Event)) {
    if let Err(why) = device.claim() {
        tell(Event::Failed(why));
        return;
    }
    if let Err(why) = device.enroll_start(finger) {
        device.release();
        tell(Event::Failed(why));
        return;
    }
    tell(Event::Started);
    while let Some((result, done)) = device.next() {
        tell(Event::Status(result, done));
        if done {
            break;
        }
    }
    // fprintd needs EnrollStop whether enrollment completed or was stopped.
    device.enroll_stop();
    device.release();
}

/// A dedicated connection: the claim belongs to it.
struct Fprintd {
    conn: zbus::blocking::Connection,
    device: zbus::blocking::Proxy<'static>,
    statuses: zbus::proxy::SignalStream<'static>,
    stop: futures::channel::oneshot::Receiver<()>,
    stopped: bool,
}

impl Fprintd {
    fn open(stop: futures::channel::oneshot::Receiver<()>) -> Result<Fprintd, String> {
        // Long timeout: a password may be asked during start.
        let conn = system(Some(Duration::from_secs(300))).map_err(|_| said_error(""))?;
        let path = device_path(&conn).map_err(|r| if r == Reader::NoReader { said_error("NoSuchDevice") } else { said_error("") })?;
        let device = zbus::blocking::Proxy::new(&conn, FPRINT, path.clone(), DEVICE).map_err(|_| said_error(""))?;
        // Subscribe before starting so no status is missed.
        let statuses = futures::executor::block_on(async {
            let proxy = zbus::Proxy::new(conn.inner(), FPRINT, path, DEVICE).await?;
            proxy.receive_signal("EnrollStatus").await
        })
        .map_err(|_| said_error(""))?;
        Ok(Fprintd { conn, device, statuses, stop, stopped: false })
    }
}

impl Device for Fprintd {
    fn claim(&mut self) -> Result<(), String> {
        self.device.call::<_, _, ()>("Claim", &("",)).map_err(|e| said_error(&error_name(&e)))
    }

    fn enroll_start(&mut self, finger: &str) -> Result<(), String> {
        self.device.call::<_, _, ()>("EnrollStart", &(finger,)).map_err(|e| said_error(&error_name(&e)))
    }

    fn next(&mut self) -> Option<(String, bool)> {
        if self.stopped {
            return None;
        }
        let (statuses, stop) = (&mut self.statuses, &mut self.stop);
        let got = futures::executor::block_on(async {
            match futures::future::select(statuses.next(), stop).await {
                futures::future::Either::Left((Some(message), _)) => Some(message.body().deserialize::<(String, bool)>().ok()),
                _ => None,
            }
        });
        match got {
            Some(said) => Some(said.unwrap_or_else(|| ("enroll-unknown-error".into(), false))),
            None => {
                self.stopped = true;
                None
            }
        }
    }

    fn enroll_stop(&mut self) {
        let _ = self.device.call::<_, _, ()>("EnrollStop", &());
    }

    fn release(&mut self) {
        let _ = self.device.call::<_, _, ()>("Release", &());
        // Also ends the signal stream.
        let _ = self.conn.clone().close();
    }
}


#[derive(Default)]
pub struct Form {
    pub sheet: Option<Sheet>,
    /// Then `leaving` while it fades out.
    pub removing: Option<String>,
    pub leaving: Option<String>,
    pub fresh: Option<String>,
    pub said: Option<String>,
    runs: u64,
}

fn reader(g: &Shell) -> &Reader {
    &g.os.settings.live.privacy.fingerprints
}

fn reread(cx: &mut Context<Shell>) {
    cx.spawn(async move |this, cx| {
        let Some(now) = crate::bounded::apart(read).await else { return };
        let _ = this.update(cx, |g, cx| {
            if g.os.settings_part == super::preferences::Part::Privacy {
                g.os.settings.live.privacy.fingerprints = now;
                cx.notify();
            }
        });
    })
    .detach();
}

fn open_sheet(g: &mut Shell, cx: &mut Context<Shell>) {
    let Reader::Here { fingers, stages, swipe, .. } = reader(g).clone() else { return };
    let Some(first) = first_free(&fingers) else { return };
    g.os.fingerprints.said = None;
    g.os.fingerprints.sheet = Some(Sheet::new(first, stages, swipe));
    cx.notify();
}

/// Returns whether it was open.
pub fn close(g: &mut Shell) -> bool {
    let Some(sheet) = g.os.fingerprints.sheet.take() else { return false };
    if sheet.step == Step::Done {
        g.os.fingerprints.fresh = Some(sheet.finger.clone());
        if let Reader::Here { fingers, .. } = &mut g.os.settings.live.privacy.fingerprints
            && !fingers.contains(&sheet.finger)
        {
            fingers.push(sheet.finger.clone());
            *fingers = in_order(std::mem::take(fingers));
        }
    }
    true
}

fn start(g: &mut Shell, cx: &mut Context<Shell>) {
    g.os.fingerprints.runs += 1;
    let run = g.os.fingerprints.runs;
    let Some(sheet) = g.os.fingerprints.sheet.as_mut() else { return };
    sheet.restart();
    sheet.run = run;
    let finger = sheet.finger.clone();
    let (stop, stopped) = futures::channel::oneshot::channel();
    sheet.stop = Some(stop);
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<Event>();
    std::thread::spawn(move || {
        let mut tell = |e| {
            let _ = tx.unbounded_send(e);
        };
        match Fprintd::open(stopped) {
            Ok(mut device) => enrol(&mut device, &finger, &mut tell),
            Err(why) => tell(Event::Failed(why)),
        }
    });
    cx.spawn(async move |this, cx| {
        while let Some(event) = rx.next().await {
            let going = this.update(cx, |g, cx| {
                if let Some(sheet) = g.os.fingerprints.sheet.as_mut().filter(|s| s.run == run) {
                    sheet.hear(event);
                    cx.notify();
                }
            });
            if going.is_err() {
                return;
            }
        }
        let _ = this.update(cx, |_, cx| reread(cx));
    })
    .detach();
    cx.notify();
}

fn take_off(g: &mut Shell, finger: String, cx: &mut Context<Shell>) {
    let alone = matches!(reader(g), Reader::Here { fingers, .. } if fingers.len() == 1);
    g.os.fingerprints.removing = Some(finger.clone());
    g.os.fingerprints.said = None;
    cx.spawn(async move |this, cx| {
        let f = finger.clone();
        let done = crate::bounded::apart(move || remove(&f, alone)).await.unwrap_or_else(|| Err(said_error("")));
        let _ = this.update(cx, |g, cx| {
            g.os.fingerprints.removing = None;
            match done {
                Ok(()) => g.os.fingerprints.leaving = Some(finger.clone()),
                Err(why) => g.os.fingerprints.said = Some(why),
            }
            cx.notify();
        });
        cx.background_executor().timer(crate::motion::ms(LEAVE_MS + 40)).await;
        let _ = this.update(cx, |g, cx| {
            if g.os.fingerprints.leaving.take().as_deref() == Some(finger.as_str())
                && let Reader::Here { fingers, .. } = &mut g.os.settings.live.privacy.fingerprints
            {
                fingers.retain(|f| *f != finger);
            }
            cx.notify();
            reread(cx);
        });
    })
    .detach();
}

const LEAVE_MS: u64 = 220;

pub fn card(g: &mut Shell, cx: &mut Context<Shell>) -> Option<Div> {
    use super::preferences::{card, row};
    let fingers = match reader(g).clone() {
        Reader::Unknown | Reader::NoFprintd => return None,
        Reader::NoReader => {
            return Some(card("Fingerprints", vec![row("No fingerprint reader", "Connect a fingerprint reader to unlock the screen with your finger.", div().into_any_element(), true)]));
        }
        Reader::Here { fingers, .. } => fingers,
    };
    // Appears in the list as the sheet closes, not behind it.
    let adding = g.os.fingerprints.sheet.as_ref().map(|s| s.finger.clone());
    let fingers: Vec<String> = fingers.into_iter().filter(|f| Some(f) != adding.as_ref()).collect();
    let busy = g.os.fingerprints.removing.is_some() || g.os.fingerprints.sheet.is_some();
    let add = (fingers.len() < FINGERS.len()).then(|| {
        pill("fingerprint-add".into(), "Add Fingerprint…", false)
            .relative()
            .child(crate::look::placed("fingerprint-add"))
            .when(busy, |b| b.opacity(0.45))
            .stop(cx)
            .when(!busy, |b| b.on_click(cx.listener(|g, _, _, cx| open_sheet(g, cx))))
            .into_any_element()
    });
    let mut rows: Vec<AnyElement> = Vec::new();
    if fingers.is_empty() {
        rows.push(row("No fingerprints added", "Add one to use your finger instead of your password.",add.unwrap_or_else(|| div().into_any_element()), true).into_any_element());
    } else {
        let n = fingers.len();
        for (i, finger) in fingers.into_iter().enumerate() {
            let removing = g.os.fingerprints.removing.as_deref() == Some(finger.as_str());
            let control = if removing {
                div().text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).child("Removing…").into_any_element()
            } else {
                let f = finger.clone();
                pill(ElementId::Name(format!("fingerprint-remove-{finger}").into()), "Remove", false)
                    .relative()
                    .child(crate::look::placed("fingerprint-remove"))
                    .when(busy, |b| b.opacity(0.45))
                    .stop(cx)
                    .when(!busy, |b| b.on_click(cx.listener(move |g, _, _, cx| take_off(g, f.clone(), cx))))
                    .into_any_element()
            };
            let line = row(&finger_name(&finger), "", control, i + 1 == n && add.is_none())
                .child(div().absolute().left(px(crate::look::shape::MODULE_INSET)).top_0().bottom_0().flex().items_center().child(crate::icons::glyph("fingerprint", 16., color::accent())))
                .pl(px(crate::look::shape::MODULE_INSET + 26.));
            rows.push(row_motion(g, &finger, line));
        }
        if let Some(add) = add {
            rows.push(crate::look::group_row(true).child(add).into_any_element());
        }
    }
    let said = g.os.fingerprints.said.clone();
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(crate::look::group_heading("Fingerprints"))
            .child(crate::look::group().children(rows))
            .when_some(said, |d, said| d.child(div().px(px(crate::look::shape::MODULE_INSET)).text_size(px(text::META)).text_color(rgb(color::bad())).child(said)))
            .child(crate::look::footnote("Your fingerprint unlocks the screen and approves administrator requests, including sudo in Terminal. After the computer starts, log in with your password.")),
    )
}

fn row_motion(g: &Shell, finger: &str, line: Div) -> AnyElement {
    let id = |what: &str| ElementId::Name(format!("fingerprint-{what}-{finger}").into());
    if g.os.fingerprints.leaving.as_deref() == Some(finger) {
        let tall = crate::look::shape::GROUP_ROW;
        return line
            .overflow_hidden()
            .with_animation(id("leave"), Animation::new(crate::motion::ms(LEAVE_MS)).with_easing(crate::motion::ease_out()), move |el, t| el.opacity(1. - t).max_h(px(tall * (1. - t))).min_h(px(0.)))
            .into_any_element();
    }
    if g.os.fingerprints.fresh.as_deref() == Some(finger) {
        return crate::motion::slide_in_left(id("arrive"), line);
    }
    line.into_any_element()
}


/// `lit` runs 0 to RIDGES.len(), fractional while lighting.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    pub lit: f32,
    pub breath: f32,
    pub dim: f32,
    pub tick: f32,
    pub scale: f32,
}

/// (radius as a fraction of size, degrees below horizontal left, same right, gap angle if broken).
const RIDGES: [(f32, f32, f32, Option<f32>); 9] = [
    (0.07, 80., 80., None),
    (0.14, 60., 52., None),
    (0.21, 48., 55., Some(118.)),
    (0.28, 55., 40., None),
    (0.35, 38., 50., Some(52.)),
    (0.42, 46., 30., None),
    (0.49, 30., 42., Some(140.)),
    (0.56, 34., 22., None),
    (0.63, 18., 28., Some(70.)),
];

/// Degrees: 0 right, 90 top.
fn arc_points(c: (f32, f32), size: f32, radius: f32, from: f32, to: f32) -> Vec<(f32, f32)> {
    let (rx, ry) = (radius * size * 0.62, radius * size * 0.74);
    let steps = ((to - from).abs() / 6.).ceil().max(2.) as usize;
    (0..=steps)
        .map(|i| {
            let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
            (c.0 + rx * a.cos(), c.1 - ry * a.sin())
        })
        .collect()
}

/// One arc, or two around a gap, so each span can grow outward from the top.
fn ridge_spans(i: usize) -> Vec<(f32, f32)> {
    let (_, left, right, gap) = RIDGES[i];
    let (start, end) = (-right, 180. + left);
    match gap {
        Some(g) => vec![(start, g - 7.), (g + 7., end)],
        None => vec![(start, end)],
    }
}

fn stroke(window: &mut Window, points: &[(f32, f32)], width: f32, colour: gpui::Rgba) {
    let Some(first) = points.first() else { return };
    let mut b = PathBuilder::stroke(gpui::px(width));
    b.move_to(point(gpui::px(first.0), gpui::px(first.1)));
    for p in &points[1..] {
        b.line_to(point(gpui::px(p.0), gpui::px(p.1)));
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, colour);
    }
}

/// `part` of the way out from the top (90°) in each direction.
fn lit_span((from, to): (f32, f32), part: f32) -> Option<(f32, f32)> {
    if part <= 0. {
        return None;
    }
    let top = 90f32.clamp(from, to);
    let (a, b) = (top - (top - from) * part, top + (to - top) * part);
    (b - a > 0.5).then_some((a, b))
}

fn with_alpha(mut c: gpui::Rgba, a: f32) -> gpui::Rgba {
    c.a *= a;
    c
}

fn drawing(size: f32, look: Look) -> impl IntoElement {
    let unlit = crate::motion::mix(color::line(), color::faint(), 0.45);
    let unlit = ((unlit.r * 255.) as u32) << 16 | ((unlit.g * 255.) as u32) << 8 | (unlit.b * 255.) as u32;
    let (accent, disc, ground, on_accent) = (color::accent(), color::accent_fill(), color::panel(), color::on_accent());
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (x0, y0): (f32, f32) = (bounds.origin.x.into(), bounds.origin.y.into());
            let s = size * if look.scale > 0. { look.scale } else { 1. };
            let c = (x0 + size / 2., y0 + size / 2. + size * 0.05);
            let fade = 1. - 0.5 * look.dim;
            let width = (size / 40.).max(1.6);
            // Stacked discs, fainter outward, for a soft edge.
            if look.breath > 0. {
                for part in [0.5, 0.4, 0.3] {
                    let mut b = PathBuilder::fill();
                    let r = s * part;
                    b.move_to(point(gpui::px(c.0 + r), gpui::px(c.1)));
                    b.arc_to(point(gpui::px(r), gpui::px(r)), gpui::px(0.), false, true, point(gpui::px(c.0 - r), gpui::px(c.1)));
                    b.arc_to(point(gpui::px(r), gpui::px(r)), gpui::px(0.), false, true, point(gpui::px(c.0 + r), gpui::px(c.1)));
                    b.close();
                    if let Ok(path) = b.build() {
                        window.paint_path(path, with_alpha(rgb(accent), 0.025 * look.breath * fade));
                    }
                }
            }
            for i in 0..RIDGES.len() {
                let radius = RIDGES[i].0;
                let lit = (look.lit - i as f32).clamp(0., 1.);
                let next = look.lit.floor() as usize == i && lit < 1.;
                let base = if next { crate::motion::mix(unlit, accent, 0.35 * look.breath) } else { rgb(unlit) };
                for span in ridge_spans(i) {
                    stroke(window, &arc_points(c, s, radius, span.0, span.1), width, with_alpha(base, fade));
                    if let Some((a, b)) = lit_span(span, lit) {
                        stroke(window, &arc_points(c, s, radius, a, b), width, with_alpha(rgb(accent), fade));
                    }
                }
            }
            if look.tick > 0. {
                let grow = (look.tick / 0.5).min(1.);
                let eased = 1. - (1. - grow).powi(3);
                let r = s * 0.2 * eased;
                let mut b = PathBuilder::fill();
                b.move_to(point(gpui::px(c.0 + r), gpui::px(c.1)));
                b.arc_to(point(gpui::px(r), gpui::px(r)), gpui::px(0.), false, true, point(gpui::px(c.0 - r), gpui::px(c.1)));
                b.arc_to(point(gpui::px(r), gpui::px(r)), gpui::px(0.), false, true, point(gpui::px(c.0 + r), gpui::px(c.1)));
                b.close();
                if let Ok(path) = b.build() {
                    // Background disc first, so the accent disc stands clear of the ridges.
                    window.paint_path(path.clone(), rgb(ground));
                }
                let mut b = PathBuilder::fill();
                let r2 = r * 0.86;
                b.move_to(point(gpui::px(c.0 + r2), gpui::px(c.1)));
                b.arc_to(point(gpui::px(r2), gpui::px(r2)), gpui::px(0.), false, true, point(gpui::px(c.0 - r2), gpui::px(c.1)));
                b.arc_to(point(gpui::px(r2), gpui::px(r2)), gpui::px(0.), false, true, point(gpui::px(c.0 + r2), gpui::px(c.1)));
                b.close();
                if let Ok(path) = b.build() {
                    window.paint_path(path, rgb(disc));
                }
                let drawn = ((look.tick - 0.35) / 0.65).clamp(0., 1.);
                if drawn > 0. {
                    let k = s * 0.2;
                    let tick = [(c.0 - k * 0.42, c.1 + k * 0.02), (c.0 - k * 0.1, c.1 + k * 0.32), (c.0 + k * 0.45, c.1 - k * 0.3)];
                    let first = ((tick[1].0 - tick[0].0).powi(2) + (tick[1].1 - tick[0].1).powi(2)).sqrt();
                    let second = ((tick[2].0 - tick[1].0).powi(2) + (tick[2].1 - tick[1].1).powi(2)).sqrt();
                    let along = drawn * (first + second);
                    let mut points = vec![tick[0]];
                    if along <= first {
                        let t = along / first;
                        points.push((tick[0].0 + (tick[1].0 - tick[0].0) * t, tick[0].1 + (tick[1].1 - tick[0].1) * t));
                    } else {
                        let t = (along - first) / second;
                        points.push(tick[1]);
                        points.push((tick[1].0 + (tick[2].0 - tick[1].0) * t, tick[1].1 + (tick[2].1 - tick[1].1) * t));
                    }
                    stroke(window, &points, (size / 26.).max(2.), rgb(on_accent));
                }
            }
        },
    )
    .size(px(size))
}

fn art(sheet: &Sheet, moving: bool) -> AnyElement {
    const SIZE: f32 = 120.;
    let run = sheet.run as usize;
    let target = sheet.part() * RIDGES.len() as f32;
    let step = sheet.step.clone();
    let retries = sheet.retries as usize;
    let waiting = step == Step::Scanning && moving;
    let failed = matches!(step, Step::Failed(_));
    let done = step == Step::Done;
    let inner = move |lit: f32| -> AnyElement {
        let base = Look { lit, dim: if failed { 1. } else { 0. }, ..Default::default() };
        if done {
            if !moving {
                return div().child(drawing(SIZE, Look { tick: 1., ..base })).into_any_element();
            }
            return div()
                .with_animation(("fingerprint-done", run), Animation::new(crate::motion::ms(560)), move |el, t| {
                    let scale = 1. + 0.05 * (std::f32::consts::PI * t.min(1.)).sin() * (1. - t);
                    el.child(drawing(SIZE, Look { tick: t, scale, ..base }))
                })
                .into_any_element();
        }
        if waiting {
            return div()
                .with_animation(("fingerprint-breath", run), Animation::new(crate::motion::ms(1600)).repeat().with_easing(pulsating_between(0., 1.)), move |el, t| el.child(drawing(SIZE, Look { breath: t, ..base })))
                .into_any_element();
        }
        div().child(drawing(SIZE, base)).into_any_element()
    };
    let lit = div().size(px(SIZE)).with_spring(("fingerprint-lit", run), crate::motion::spring(crate::motion::SPRING).to(target), move |el, v| el.child(inner(v.clamp(0., RIDGES.len() as f32))));
    // New id per retry; the wrapper is always present so the spring keeps its place in the tree.
    let shakes = retries > 0 && moving;
    div()
        .relative()
        .child(lit)
        .with_animation(("fingerprint-shake", run * 1000 + retries), Animation::new(crate::motion::ms(270)), move |el, t| {
            if !shakes {
                return el;
            }
            let offset = crate::motion::shake(crate::motion::ms(270).mul_f32(t)).unwrap_or(0.);
            el.left(px(offset)).opacity(1. - 0.35 * (std::f32::consts::PI * t).sin())
        })
        .into_any_element()
}

fn dots(sheet: &Sheet) -> Option<Div> {
    (sheet.stages > 0 && sheet.stages <= 24).then(|| {
        div().flex().gap(px(6.)).children((0..sheet.stages).map(|i| {
            let on = i < sheet.passed;
            div().size(px(6.)).rounded_full().bg(rgb(if on { color::accent() } else { color::line() }))
        }))
    })
}

pub fn overlay(g: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    use crate::look::button;
    let sheet = g.os.fingerprints.sheet.as_ref()?;
    let moving = crate::motion::moves(cx);
    let title = match sheet.step {
        Step::Done => "Fingerprint Added",
        Step::Failed(_) => "Fingerprint Not Added",
        _ => "Add Fingerprint",
    };
    let buttons = div().flex().justify_end().gap(px(8.)).mt(px(8.));
    let cancel = |cx: &mut Context<Shell>| button("fingerprint-cancel", "Cancel", false, true).relative().child(crate::look::placed("fingerprint-cancel")).stop(cx).on_click(cx.listener(|g, _, _, cx| {
        close(g);
        cx.notify();
    }));
    let body = |t: String| div().text_size(px(text::BODY)).text_color(rgb(color::muted())).text_center().child(t);
    let mut card = div().items_center().child(div().w_full().text_size(px(text::HEADLINE)).font_family(crate::look::headings()).font_weight(FontWeight::SEMIBOLD).text_center().child(title));
    match &sheet.step {
        Step::Picking => {
            let added = match reader(g) {
                Reader::Here { fingers, .. } => fingers.clone(),
                _ => Vec::new(),
            };
            let free: Vec<(String, String)> = FINGERS.iter().filter(|(f, _)| !added.iter().any(|a| a == f)).map(|(f, n)| (f.to_string(), n.to_string())).collect();
            let pick = super::preferences::choice_popup("fingerprint-finger".into(), "Finger", free, &sheet.finger, |g, finger, cx| {
                if let Some(s) = g.os.fingerprints.sheet.as_mut() {
                    s.finger = finger;
                }
                cx.notify();
            }, cx);
            card = card
                .child(div().py(px(10.)).child(crate::icons::glyph("fingerprint", 56., color::accent())))
                .child(body(if sheet.swipe { "Choose a finger, then swipe it across the reader several times.".into() } else { "Choose a finger, then place it on the reader several times.".into() }))
                .child(div().flex().items_center().gap(px(10.)).py(px(6.)).child(div().text_size(px(text::BODY)).child("Finger")).child(pick))
                .child(buttons.w_full().child(cancel(cx)).child(button("fingerprint-continue", "Continue", true, true).relative().child(crate::look::placed("fingerprint-continue")).stop(cx).on_click(cx.listener(|g, _, _, cx| start(g, cx)))));
        }
        Step::Starting | Step::Scanning => {
            let hint = sheet.hint;
            card = card
                .child(div().py(px(6.)).child(art(sheet, moving)))
                .children(dots(sheet))
                .child(body(sheet.asks()).text_color(rgb(color::text())))
                .child(div().h(px(18.)).text_size(px(text::CALLOUT)).text_color(rgb(color::muted())).text_center().child(match (&sheet.step, hint) {
                    (Step::Starting, _) => "If you're asked, enter your password.".to_string(),
                    (_, Some(h)) => h.to_string(),
                    _ => String::new(),
                }))
                .child(buttons.w_full().child(cancel(cx)));
        }
        Step::Done => {
            card = card
                .child(div().py(px(6.)).child(art(sheet, moving)))
                .child(body(sheet.asks()))
                .child(buttons.w_full().child(button("fingerprint-done", "Done", true, true).relative().child(crate::look::placed("fingerprint-done")).stop(cx).on_click(cx.listener(|g, _, _, cx| {
                    close(g);
                    cx.notify();
                }))));
        }
        Step::Failed(_) => {
            card = card
                .child(div().py(px(6.)).child(art(sheet, moving)))
                .child(body(sheet.asks()).text_color(rgb(color::text())))
                .child(buttons.w_full().child(cancel(cx)).child(button("fingerprint-again", "Try Again", true, true).relative().child(crate::look::placed("fingerprint-again")).stop(cx).on_click(cx.listener(|g, _, _, cx| start(g, cx)))));
        }
    }
    Some(crate::pages::uninstall_nami::dialog("fingerprint-sheet", "Add Fingerprint", card.flex().flex_col().gap(px(8.)), cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingers_have_names_people_say() {
        assert_eq!(finger_name("right-index-finger"), "Right index finger");
        assert_eq!(finger_name("left-thumb"), "Left thumb");
        assert_eq!(finger_name("left-little-finger"), "Left little finger");
        assert_eq!(finger_name("any"), "Any");
        assert_eq!(finger_name("right-toe"), "Right toe");
        assert_eq!(finger_name(""), "");
    }

    #[test]
    fn fingers_come_in_fprintds_order_and_the_right_index_is_offered_first() {
        let list = in_order(vec!["right-thumb".into(), "left-index-finger".into(), "right-thumb".into(), "any".into()]);
        assert_eq!(list, ["left-index-finger", "right-thumb", "any"]);
        assert_eq!(first_free(&[]), Some("right-index-finger"));
        assert_eq!(first_free(&["right-index-finger".into()]), Some("left-thumb"));
        let all: Vec<String> = FINGERS.iter().map(|(f, _)| f.to_string()).collect();
        assert_eq!(first_free(&all), None);
    }

    #[test]
    fn what_fprintd_says_is_said_plainly() {
        assert_eq!(heard("enroll-stage-passed", false, false), Heard::Passed);
        assert_eq!(heard("enroll-completed", true, false), Heard::Completed);
        assert_eq!(heard("enroll-retry-scan", false, false), Heard::Retry("Couldn't read your finger. Try again."));
        assert_eq!(heard("enroll-retry-scan", false, true), Heard::Retry("Couldn't read that swipe. Try again."));
        assert_eq!(heard("enroll-swipe-too-short", false, true), Heard::Retry("Swipe a little longer."));
        assert_eq!(heard("enroll-finger-not-centered", false, false), Heard::Retry("Center your finger on the reader."));
        assert_eq!(heard("enroll-remove-and-retry", false, false), Heard::Retry("Lift your finger and try again."));
        assert_eq!(heard("enroll-failed", true, false), Heard::Failed("The fingerprint couldn't be added. Try again."));
        assert_eq!(heard("enroll-data-full", true, false), Heard::Failed("The reader is full. Remove a fingerprint and try again."));
        assert_eq!(heard("enroll-disconnected", true, false), Heard::Failed("The fingerprint reader was disconnected."));
        assert_eq!(heard("enroll-duplicate", true, false), Heard::Failed("This fingerprint has already been added."));
        assert_eq!(heard("enroll-unknown-error", true, false), Heard::Failed("The fingerprint couldn't be added. Try again."));
        assert_eq!(heard("enroll-something-new", false, false), Heard::Retry(""));
        for r in ["enroll-retry-scan", "enroll-swipe-too-short", "enroll-finger-not-centered", "enroll-remove-and-retry", "enroll-failed", "enroll-data-full", "enroll-disconnected", "enroll-duplicate"] {
            let said = match heard(r, r.ends_with("failed") || r.contains("full") || r.contains("disc") || r.contains("dup"), false) {
                Heard::Retry(s) | Heard::Failed(s) => s,
                h => panic!("{r}: {h:?}"),
            };
            assert!(said.ends_with('.') && !said.contains("rror") && !said.contains("fprint") && !said.contains("Touch ID"), "{said}");
        }
    }

    #[test]
    fn fprintds_errors_are_said_plainly() {
        assert_eq!(said_error("net.reactivated.Fprint.Error.AlreadyInUse"), "The fingerprint reader is in use. Try again in a moment.");
        assert_eq!(said_error("net.reactivated.Fprint.Error.PermissionDenied"), "Your password is needed to change fingerprints.");
        assert_eq!(said_error("net.reactivated.Fprint.Error.NoSuchDevice"), "The fingerprint reader was disconnected.");
        assert_eq!(said_error("org.freedesktop.DBus.Error.NoReply"), "The fingerprint reader isn't responding. Try again.");
    }

    #[derive(Default)]
    struct Fake {
        claim: Option<String>,
        start: Option<String>,
        said: std::collections::VecDeque<(String, bool)>,
        asked: Vec<String>,
    }

    impl Device for Fake {
        fn claim(&mut self) -> Result<(), String> {
            self.asked.push("Claim".into());
            self.claim.clone().map_or(Ok(()), Err)
        }
        fn enroll_start(&mut self, finger: &str) -> Result<(), String> {
            self.asked.push(format!("EnrollStart {finger}"));
            self.start.clone().map_or(Ok(()), Err)
        }
        fn next(&mut self) -> Option<(String, bool)> {
            self.said.pop_front()
        }
        fn enroll_stop(&mut self) {
            self.asked.push("EnrollStop".into());
        }
        fn release(&mut self) {
            self.asked.push("Release".into());
        }
    }

    fn says(list: &[(&str, bool)]) -> Fake {
        Fake { said: list.iter().map(|(r, d)| (r.to_string(), *d)).collect(), ..Default::default() }
    }

    fn sheet_after(fake: &mut Fake, stages: u32) -> Sheet {
        let mut sheet = Sheet::new("right-index-finger", stages, false);
        sheet.restart();
        enrol(fake, "right-index-finger", &mut |e| sheet.hear(e));
        sheet
    }

    #[test]
    fn adding_a_finger_fills_up_and_lets_the_reader_go() {
        let mut fake = says(&[("enroll-stage-passed", false), ("enroll-retry-scan", false), ("enroll-stage-passed", false), ("enroll-stage-passed", false), ("enroll-completed", true)]);
        let mut sheet = Sheet::new("right-index-finger", 4, false);
        sheet.restart();
        assert_eq!(sheet.asks(), "Getting the reader ready…");
        let mut seen = Vec::new();
        enrol(&mut fake, "right-index-finger", &mut |e| {
            sheet.hear(e);
            seen.push((sheet.step.clone(), sheet.passed, sheet.hint, sheet.asks()));
        });
        assert_eq!(fake.asked, ["Claim", "EnrollStart right-index-finger", "EnrollStop", "Release"]);
        assert_eq!(seen[0], (Step::Scanning, 0, None, "Place your right index finger on the reader.".into()));
        assert_eq!(seen[1].1, 1);
        assert_eq!(seen[1].3, "Lift your finger, then place it on the reader again.");
        assert_eq!(seen[2].2, Some("Couldn't read your finger. Try again."));
        assert_eq!(seen[3].2, None);
        assert_eq!(sheet.step, Step::Done);
        assert_eq!(sheet.part(), 1.);
        assert_eq!(sheet.retries, 1);
        assert_eq!(sheet.asks(), "You can now use your right index finger to unlock the screen.");
    }

    #[test]
    fn progress_is_the_touches_taken_of_those_needed() {
        let mut sheet = Sheet::new("left-thumb", 5, false);
        sheet.restart();
        sheet.hear(Event::Started);
        assert_eq!(sheet.part(), 0.);
        for _ in 0..2 {
            sheet.hear(Event::Status("enroll-stage-passed".into(), false));
        }
        assert!((sheet.part() - 0.4).abs() < 1e-6);
        for _ in 0..4 {
            sheet.hear(Event::Status("enroll-stage-passed".into(), false));
        }
        assert!(sheet.part() < 1.);
        let mut unknown = Sheet::new("left-thumb", 0, false);
        unknown.restart();
        for _ in 0..10 {
            unknown.hear(Event::Status("enroll-stage-passed".into(), false));
        }
        assert!(unknown.part() > 0.85 && unknown.part() < 1.);
    }

    #[test]
    fn a_reader_in_use_or_a_refused_password_stops_it_plainly() {
        let mut fake = Fake { claim: Some(said_error("x.AlreadyInUse")), ..Default::default() };
        let sheet = sheet_after(&mut fake, 5);
        assert_eq!(sheet.step, Step::Failed("The fingerprint reader is in use. Try again in a moment.".into()));
        assert_eq!(fake.asked, ["Claim"]);
        let mut fake = Fake { start: Some(said_error("x.PermissionDenied")), ..Default::default() };
        let sheet = sheet_after(&mut fake, 5);
        assert!(matches!(sheet.step, Step::Failed(_)));
        // Claimed, so released; never started, so not stopped.
        assert_eq!(fake.asked, ["Claim", "EnrollStart right-index-finger", "Release"]);
    }

    #[test]
    fn a_failure_from_the_reader_ends_it_and_the_reader_is_let_go() {
        let mut fake = says(&[("enroll-stage-passed", false), ("enroll-data-full", true), ("enroll-stage-passed", false)]);
        let sheet = sheet_after(&mut fake, 5);
        assert_eq!(sheet.step, Step::Failed("The reader is full. Remove a fingerprint and try again.".into()));
        assert_eq!(fake.asked, ["Claim", "EnrollStart right-index-finger", "EnrollStop", "Release"]);
        assert_eq!(fake.said.len(), 1);
    }

    #[test]
    fn cancelled_it_stops_and_lets_the_reader_go() {
        let mut fake = says(&[("enroll-stage-passed", false)]);
        let sheet = sheet_after(&mut fake, 5);
        assert_eq!(sheet.step, Step::Scanning);
        assert_eq!(fake.asked, ["Claim", "EnrollStart right-index-finger", "EnrollStop", "Release"]);
    }

    #[test]
    fn try_again_starts_from_no_touches_and_old_news_is_left_alone() {
        let mut sheet = Sheet::new("left-thumb", 3, false);
        sheet.restart();
        sheet.hear(Event::Started);
        sheet.hear(Event::Status("enroll-stage-passed".into(), false));
        sheet.hear(Event::Status("enroll-failed".into(), true));
        assert!(matches!(sheet.step, Step::Failed(_)));
        sheet.hear(Event::Status("enroll-stage-passed".into(), false));
        assert_eq!(sheet.passed, 1);
        let run = sheet.run;
        sheet.restart();
        assert_eq!((sheet.step.clone(), sheet.passed, sheet.hint, sheet.run), (Step::Starting, 0, None, run + 1));
    }

    #[test]
    fn swiped_readers_are_asked_for_a_swipe() {
        let mut sheet = Sheet::new("left-index-finger", 5, true);
        sheet.restart();
        sheet.hear(Event::Started);
        assert_eq!(sheet.asks(), "Swipe your left index finger across the reader.");
        sheet.hear(Event::Status("enroll-stage-passed".into(), false));
        assert_eq!(sheet.asks(), "Swipe your finger again.");
    }

    #[test]
    fn ridges_light_from_the_top_outward() {
        assert_eq!(lit_span((-20., 200.), 0.), None);
        assert_eq!(lit_span((-20., 200.), 1.), Some((-20., 200.)));
        let (a, b) = lit_span((-20., 200.), 0.5).unwrap();
        assert!((a - 35.).abs() < 1e-4 && (b - 145.).abs() < 1e-4);
        // A span not reaching the top lights from its end nearest the top.
        let (a, b) = lit_span((-20., 40.), 0.5).unwrap();
        assert!((a - 10.).abs() < 1e-4 && (b - 40.).abs() < 1e-4);
        assert!(ridge_spans(2).len() == 2 && ridge_spans(0).len() == 1);
    }
}
