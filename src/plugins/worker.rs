//! A plugin's own thread: its JavaScript, and the few things that script can
//! reach. It never waits for the window and the window never waits for it.
//! Whatever a plugin may only do with permission is checked here.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use egui::{Rect, Vec2, pos2, vec2};
use rquickjs::prelude::{Func, MutFn};
use rquickjs::{CatchResultExt, Context, Ctx, Exception, Function, Object, Runtime, Value};
use serde_json::json;

use super::canvas::{Baseline, Brush, Command, Frame, Hit, Mix, Picture, Text, color, subpaths};
use super::manifest::{Kind, Manifest};
use crate::vis::{AudioTap, WideAnalyser};

const PRELUDE: &str = include_str!("prelude.js");
const MEMORY: usize = 96 << 20;
const STACK: usize = 1 << 20;
/// How long a plugin may run before it hands back control.
const LOAD_TIME: Duration = Duration::from_secs(4);
const CALL_TIME: Duration = Duration::from_secs(1);
/// localStorage, all of it.
const STORAGE: usize = 5 << 20;
const SAVE_AFTER: Duration = Duration::from_secs(1);
const MAX_BODY: usize = 4 << 20;
const MAX_PICTURE_BODY: usize = 12 << 20;
const MAX_REQUESTS: usize = 16;
const MAX_REDIRECTS: usize = 5;
const PICTURE_SIDE: u32 = 1024;
const MAX_PICTURES: usize = 48;
const MAX_EXPORT_SIDE: f64 = 2400.0;
/// How long after a click a plugin may put something on the clipboard or in
/// the Downloads folder.
const CLICK_COUNTS_FOR: Duration = Duration::from_secs(5);

pub enum Message {
    Event(&'static str, serde_json::Value),
    Frame(View),
    Setting(String, serde_json::Value),
    /// The answer to a request the script made, by its number.
    Answer(u32, Result<Answer, String>),
    Stop,
}

pub enum Answer {
    Value(serde_json::Value),
    Response(serde_json::Value, String),
    Picture(egui::ColorImage, serde_json::Value),
}

/// What the script is told about the frame it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub size: Vec2,
    pub mode: &'static str,
    pub pointer: Option<egui::Pos2>,
    pub hovered: Option<String>,
    pub reduced_motion: bool,
    pub dark: bool,
    pub accent: String,
    pub text: String,
}

/// What a plugin asks of the app, done on the UI's thread.
pub enum Request {
    Seek(u32),
    Play,
    Pause,
    Next,
    Previous,
    Toast(String),
    Fullscreen(bool),
    OpenSettings,
    Export {
        id: u32,
        frame: Box<Frame>,
        name: String,
        copy: bool,
    },
    /// An exported image, ready for the clipboard.
    Copy(egui::ColorImage),
}

#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub ms: f64,
    pub playing: bool,
    pub at: Instant,
}

impl Default for Position {
    fn default() -> Self {
        Self {
            ms: 0.0,
            playing: false,
            at: Instant::now(),
        }
    }
}

impl Position {
    pub fn now(&self) -> f64 {
        if self.playing {
            self.ms + self.at.elapsed().as_secs_f64() * 1000.0
        } else {
            self.ms
        }
    }
}

/// The playing item's cover.
#[derive(Clone, Debug, PartialEq)]
pub struct Cover {
    /// What plugins call it.
    pub name: String,
    pub url: String,
}

impl Cover {
    /// A cover inside a local file is named after its song: its address says
    /// where on the computer the file is, which is nobody's business.
    pub fn new(uri: &str, url: &str) -> Self {
        let name = if url.starts_with("https://") {
            url.to_owned()
        } else {
            format!("cover:{uri}")
        };
        let url = url.to_owned();
        Self { name, url }
    }
}

/// What both threads see.
#[derive(Default)]
pub struct Shared {
    pub frame: Mutex<Option<Arc<Frame>>>,
    /// A frame was asked for and has not come yet.
    pub drawing: AtomicBool,
    /// Something changed that the last frame does not show.
    pub stale: AtomicBool,
    pub position: Mutex<Position>,
    pub settings: Mutex<BTreeMap<String, serde_json::Value>>,
    pub requests: Mutex<Vec<Request>>,
    pub wants_lyrics: AtomicBool,
    pub cover: Mutex<Option<Cover>>,
    pub clicked: Mutex<Option<Instant>>,
    /// Why the plugin stopped, if it did.
    pub failed: Mutex<Option<String>>,
    pub stop: AtomicBool,
}

pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a plugin's thread is started with.
pub struct Start {
    pub manifest: Arc<Manifest>,
    pub folder: PathBuf,
    /// Its settings and storage.
    pub file: PathBuf,
    pub shared: Arc<Shared>,
    pub ctx: egui::Context,
    pub tap: Arc<AudioTap>,
    pub http: crate::http::Http,
    pub art: crate::images::ArtLoader,
    pub runtime: tokio::runtime::Handle,
    pub sender: Sender<Message>,
    pub locale: String,
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Saved {
    settings: BTreeMap<String, serde_json::Value>,
    storage: BTreeMap<String, String>,
}

struct Host {
    start: Start,
    began: Instant,
    recording: Option<Frame>,
    exporting: Option<Frame>,
    pictures: HashMap<u32, Picture>,
    /// Filtered copies, by the picture and the filter they came from.
    filtered: HashMap<(u32, [u32; 3]), u32>,
    next_picture: u32,
    measured: HashMap<(String, [u32; 2], u16), [f32; 3]>,
    storage: BTreeMap<String, String>,
    stored: usize,
    dirty: Option<Instant>,
    requests: HashMap<u32, tokio::task::AbortHandle>,
    analyser: WideAnalyser,
}

/// When the running script has to be done.
type Deadline = Rc<Cell<Option<Instant>>>;

pub fn run(start: Start, messages: &Receiver<Message>) {
    let shared = Arc::clone(&start.shared);
    let ctx = start.ctx.clone();
    let id = start.manifest.id.clone();
    log::info!("plugin {id}: starting");
    if let Err(error) = serve(start, messages) {
        log::warn!("plugin {id}: stopped: {error}");
        *lock(&shared.failed) = Some(error);
        *lock(&shared.frame) = None;
    }
    shared.drawing.store(false, Ordering::Release);
    ctx.request_repaint();
}

fn serve(start: Start, messages: &Receiver<Message>) -> Result<(), String> {
    let sources = start.manifest.sources(&start.folder)?;
    let saved = match std::fs::read(&start.file) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            log::warn!(
                "plugin {}: its saved file is unreadable: {error}",
                start.manifest.id
            );
            Saved::default()
        }),
        Err(_) => Saved::default(),
    };
    {
        let mut settings = lock(&start.shared.settings);
        for setting in &start.manifest.settings {
            if matches!(setting.kind, Kind::Button) {
                continue;
            }
            let value = saved
                .settings
                .get(&setting.key)
                .filter(|value| setting.accepts(value))
                .cloned()
                .unwrap_or_else(|| setting.default());
            settings.insert(setting.key.clone(), value);
        }
    }

    let shared = Arc::clone(&start.shared);
    let egui = start.ctx.clone();
    let deadline: Deadline = Rc::default();
    let runtime = Runtime::new().map_err(|error| error.to_string())?;
    runtime.set_memory_limit(MEMORY);
    runtime.set_max_stack_size(STACK);
    let (until, stopping) = (Rc::clone(&deadline), Arc::clone(&shared));
    runtime.set_interrupt_handler(Some(Box::new(move || {
        stopping.stop.load(Ordering::Relaxed)
            || until.get().is_some_and(|until| Instant::now() > until)
    })));
    let id = start.manifest.id.clone();
    runtime.set_host_promise_rejection_tracker(Some(Box::new(move |_, _, reason, handled| {
        if !handled {
            let text = reason
                .as_exception()
                .and_then(Exception::message)
                .unwrap_or_else(|| format!("{reason:?}"));
            log::debug!("plugin {id}: a promise was rejected: {text}");
        }
    })));
    let context = Context::full(&runtime).map_err(|error| error.to_string())?;
    let stored = saved.storage.iter().map(|(k, v)| k.len() + v.len()).sum();
    let host = Rc::new(RefCell::new(Host {
        start,
        began: Instant::now(),
        recording: None,
        exporting: None,
        pictures: HashMap::new(),
        filtered: HashMap::new(),
        next_picture: 1,
        measured: HashMap::new(),
        storage: saved.storage,
        stored,
        dirty: None,
        requests: HashMap::new(),
        analyser: WideAnalyser::default(),
    }));

    let engine = Engine {
        _runtime: runtime,
        context,
        deadline,
        shared: Arc::clone(&shared),
    };
    // Dropped before the runtime: what the script handed back.
    let calls = engine.enter(LOAD_TIME, |ctx| {
        install(&ctx, &host)?;
        let calls: Object = ctx.eval(PRELUDE)?;
        ctx.globals().set("__calls", calls)
    });
    calls?;
    // Taken off the global object, where a script could change them.
    let calls = engine.context.with(|ctx| {
        let calls: Object = ctx.globals().get("__calls").map_err(|e| e.to_string())?;
        ctx.globals().remove("__calls").map_err(|e| e.to_string())?;
        Ok::<_, String>(rquickjs::Persistent::save(&ctx, calls))
    })?;
    let result = turns(&engine, &host, &calls, &sources, messages);
    host.borrow_mut().save_if_due(true);
    for (_, request) in host.borrow_mut().requests.drain() {
        request.abort();
    }
    engine.context.with(|ctx| drop(calls.restore(&ctx)));
    if shared.stop.load(Ordering::Relaxed) {
        return Ok(());
    }
    egui.request_repaint();
    result
}

type Calls = rquickjs::Persistent<Object<'static>>;

/// One of the functions the prelude handed back.
fn function<'js>(ctx: &Ctx<'js>, calls: &Calls, name: &str) -> rquickjs::Result<Function<'js>> {
    calls.clone().restore(ctx)?.get(name)
}

fn turns(
    engine: &Engine,
    host: &Rc<RefCell<Host>>,
    calls: &Calls,
    sources: &[(String, String)],
    messages: &Receiver<Message>,
) -> Result<(), String> {
    let shared = Arc::clone(&engine.shared);
    for (name, text) in sources {
        engine
            .enter(LOAD_TIME, |ctx| {
                let mut options = rquickjs::context::EvalOptions::default();
                options.strict = false;
                options.filename = Some(name.clone());
                ctx.eval_with_options::<(), _>(text.as_str(), options)
            })
            .map_err(|error| format!("{name}: {error}"))?;
    }
    loop {
        // Milliseconds to the next timer, or less than none.
        let next: f64 = engine.enter(CALL_TIME, |ctx| function(&ctx, calls, "timers")?.call(()))?;
        let save = host.borrow_mut().save_if_due(false);
        let timer = (next >= 0.0).then(|| Duration::from_secs_f64((next / 1000.0).min(3600.0)));
        let wait = [timer, save].into_iter().flatten().min();
        let message = match wait {
            Some(wait) => match messages.recv_timeout(wait) {
                Ok(message) => message,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            },
            None => match messages.recv() {
                Ok(message) => message,
                Err(_) => return Ok(()),
            },
        };
        match message {
            Message::Stop => return Ok(()),
            Message::Event(name, value) => {
                engine.enter(CALL_TIME, |ctx| {
                    function(&ctx, calls, "event")?.call::<_, ()>((name, value.to_string()))
                })?;
            }
            Message::Setting(key, value) => {
                host.borrow_mut().touch();
                let value = json!({ "key": key, "value": value });
                engine.enter(CALL_TIME, |ctx| {
                    function(&ctx, calls, "event")?.call::<_, ()>(("setting", value.to_string()))
                })?;
            }
            Message::Answer(id, answer) => {
                let (ok, value, body) = host.borrow_mut().answered(id, answer);
                engine.enter(CALL_TIME, |ctx| {
                    function(&ctx, calls, "settle")?.call::<_, ()>((id, ok, value, body))
                })?;
            }
            Message::Frame(view) => {
                shared.stale.store(false, Ordering::Release);
                host.borrow_mut().recording = Some(Frame::new(view.size));
                let told = json!({
                    "width": view.size.x,
                    "height": view.size.y,
                    "mode": view.mode,
                    "pointer": view.pointer.map(|p| json!({ "x": p.x, "y": p.y })),
                    "hovered": view.hovered,
                    "reducedMotion": view.reduced_motion,
                    "dark": view.dark,
                    "accent": view.accent,
                    "text": view.text,
                });
                let animate = engine.enter(CALL_TIME, |ctx| {
                    function(&ctx, calls, "frame")?.call::<_, bool>((told.to_string(),))
                })?;
                if let Some(mut done) = host.borrow_mut().recording.take() {
                    done.animate = animate;
                    *lock(&shared.frame) = Some(Arc::new(done));
                }
                shared.drawing.store(false, Ordering::Release);
                // A moving view is already due a repaint, at its own pace.
                if !animate {
                    host.borrow().start.ctx.request_repaint();
                }
            }
        }
    }
}

struct Engine {
    context: Context,
    /// Outlives the context.
    _runtime: Runtime,
    deadline: Deadline,
    shared: Arc<Shared>,
}

impl Engine {
    /// Runs `work` and every promise it made ready, within `time`.
    fn enter<T>(
        &self,
        time: Duration,
        work: impl for<'js> FnOnce(Ctx<'js>) -> rquickjs::Result<T>,
    ) -> Result<T, String> {
        let until = Instant::now() + time;
        self.deadline.set(Some(until));
        let result = self.context.with(|ctx| {
            work(ctx.clone())
                .catch(&ctx)
                .map_err(|error| error.to_string())
        });
        // A job that throws ends the round, not the jobs after it.
        while !self.shared.stop.load(Ordering::Relaxed)
            && Instant::now() < until
            && self.context.with(|ctx| ctx.drain_jobs().is_err())
        {
            log::debug!("a plugin's promise job failed");
        }
        self.deadline.set(None);
        if Instant::now() >= until {
            return Err(format!(
                "it ran for over {} s without a break",
                time.as_secs()
            ));
        }
        result
    }
}

impl Host {
    fn picture(&mut self, pixels: egui::ColorImage) -> u32 {
        if self.pictures.len() >= MAX_PICTURES {
            // The oldest goes; a plugin still drawing it draws nothing there.
            if let Some(oldest) = self.pictures.keys().min().copied() {
                self.pictures.remove(&oldest);
                self.filtered
                    .retain(|(from, _), id| *from != oldest && *id != oldest);
            }
        }
        let id = self.next_picture;
        self.next_picture = self.next_picture.wrapping_add(1).max(1);
        self.pictures.insert(
            id,
            Picture {
                id,
                pixels: Arc::new(pixels),
            },
        );
        id
    }

    /// The copy of picture `id` with a filter over it, made once.
    fn filter(&mut self, id: u32, drawn: f32, [blur, saturate, bright]: [f32; 3]) -> u32 {
        if blur <= 0.0 && saturate == 1.0 && bright == 1.0 {
            return id;
        }
        let Some(picture) = self.pictures.get(&id).cloned() else {
            return id;
        };
        // How far the blur reaches as a share of the picture, in steps, so a
        // window being resized does not blur the same cover again each frame.
        let share = (blur / drawn.max(1.0) * 400.0).round() / 400.0;
        let key = (id, [share, saturate, bright].map(f32::to_bits));
        if let Some(made) = self.filtered.get(&key) {
            return *made;
        }
        if self.filtered.len() >= 12 {
            for (_, id) in self.filtered.drain() {
                self.pictures.remove(&id);
            }
        }
        let made = filter(&picture.pixels, share, saturate, bright);
        let made = self.picture(made);
        self.filtered.insert(key, made);
        made
    }

    fn target(&mut self) -> Option<&mut Frame> {
        self.exporting.as_mut().or(self.recording.as_mut())
    }

    fn touch(&mut self) {
        self.dirty.get_or_insert_with(Instant::now);
    }

    /// Saves what changed a while ago, or at once with `now`, and says how
    /// long there is until the rest is due.
    fn save_if_due(&mut self, now: bool) -> Option<Duration> {
        let waited = self.dirty?.elapsed();
        if waited < SAVE_AFTER && !now {
            return Some(SAVE_AFTER - waited);
        }
        self.dirty = None;
        let saved = Saved {
            settings: lock(&self.start.shared.settings).clone(),
            storage: self.storage.clone(),
        };
        let written = serde_json::to_vec(&saved)
            .map_err(std::io::Error::from)
            .and_then(|bytes| fastframe_file::write(&self.start.file, bytes));
        if let Err(error) = written {
            log::warn!("plugin {}: unable to save: {error}", self.start.manifest.id);
        }
        None
    }

    fn answered(
        &mut self,
        id: u32,
        answer: Result<Answer, String>,
    ) -> (bool, String, Option<String>) {
        self.requests.remove(&id);
        match answer {
            Ok(Answer::Value(value)) => (true, value.to_string(), None),
            Ok(Answer::Response(head, body)) => (true, head.to_string(), Some(body)),
            Ok(Answer::Picture(pixels, colors)) => {
                let [width, height] = pixels.resolution();
                let id = self.picture(pixels);
                let value = json!({ "id": id, "width": width, "height": height, "colors": colors });
                (true, value.to_string(), None)
            }
            Err(error) => (false, error, None),
        }
    }

    fn ask(&self, request: Request) {
        let mut requests = lock(&self.start.shared.requests);
        if requests.len() < 64 {
            requests.push(request);
            self.start.ctx.request_repaint();
        }
    }

    fn just_clicked(&self) -> bool {
        lock(&self.start.shared.clicked).is_some_and(|at| at.elapsed() < CLICK_COUNTS_FOR)
    }

    /// Starts `work` for request `id` and sends its answer back here.
    fn dispatch(
        &mut self,
        id: u32,
        work: impl Future<Output = Result<Answer, String>> + Send + 'static,
    ) -> Result<(), String> {
        if self.requests.len() >= MAX_REQUESTS {
            return Err(format!("more than {MAX_REQUESTS} requests at once"));
        }
        let sender = self.start.sender.clone();
        let task = self.start.runtime.spawn(async move {
            let answer = work.await;
            let _ = sender.send(Message::Answer(id, answer));
        });
        self.requests.insert(id, task.abort_handle());
        Ok(())
    }
}

/// One request, following redirects only to where the plugin may go anyway.
async fn send(
    client: reqwest::Client,
    allowed: super::manifest::Permissions,
    mut url: reqwest::Url,
    mut method: reqwest::Method,
    headers: reqwest::header::HeaderMap,
    mut body: String,
    limit: usize,
) -> Result<
    (
        reqwest::StatusCode,
        reqwest::Url,
        reqwest::header::HeaderMap,
        Vec<u8>,
    ),
    String,
> {
    for _ in 0..=MAX_REDIRECTS {
        if !allowed.allows(&url) {
            return Err(format!(
                "{} is not on the plugin's network list",
                url.host_str().unwrap_or("that address")
            ));
        }
        let mut request = client
            .request(method.clone(), url.clone())
            .headers(headers.clone());
        if !body.is_empty() {
            request = request.body(body.clone());
        }
        let mut response = request
            .send()
            .await
            .map_err(|error| error.without_url().to_string())?;
        let status = response.status();
        if status.is_redirection()
            && let Some(next) = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
        {
            url = url.join(next).map_err(|error| error.to_string())?;
            if status.as_u16() == 303 || (status.as_u16() < 303 && method == reqwest::Method::POST)
            {
                method = reqwest::Method::GET;
                body.clear();
            }
            continue;
        }
        let headers = response.headers().clone();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| error.without_url().to_string())?
        {
            if bytes.len() + chunk.len() > limit {
                return Err("the answer is too large".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok((status, url, headers, bytes));
    }
    Err("too many redirects".into())
}

fn decode(bytes: &[u8]) -> Result<Answer, String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(256 << 20);
    reader.limits(limits);
    let mut picture = reader.decode().map_err(|error| error.to_string())?;
    if picture.width().max(picture.height()) > PICTURE_SIDE {
        picture = picture.thumbnail(PICTURE_SIDE, PICTURE_SIDE);
    }
    let picture = picture.to_rgba8();
    let size = [picture.width() as usize, picture.height() as usize];
    let pixels = egui::ColorImage::from_rgba_unmultiplied(size, picture.as_raw());
    let colors = colors(&pixels);
    Ok(Answer::Picture(pixels, colors))
}

/// The colour a picture is remembered by, and its colour on average.
fn colors(image: &egui::ColorImage) -> serde_json::Value {
    let step = (image.pixels().len() / 4096).max(1);
    // Twelve hues, each with its weight and its sum of colours.
    let mut hues = [(0.0f32, [0.0f32; 3]); 12];
    let mut all = [0.0f32; 3];
    let mut count = 0.0;
    for pixel in image.pixels().iter().step_by(step) {
        let rgb = [pixel.r(), pixel.g(), pixel.b()].map(|value| f32::from(value) / 255.0);
        let hsva = egui::epaint::Hsva::from_rgb(rgb);
        // Strong and bright counts; greys and near-blacks have no hue.
        let weight = hsva.s * hsva.s * hsva.v;
        let slot = &mut hues[((hsva.h * 12.0) as usize).min(11)];
        slot.0 += weight;
        for i in 0..3 {
            slot.1[i] += rgb[i] * weight;
            all[i] += rgb[i];
        }
        count += 1.0;
    }
    let hex = |rgb: [f32; 3]| {
        let [r, g, b] = rgb.map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8);
        format!("#{r:02x}{g:02x}{b:02x}")
    };
    let average = all.map(|value| value / f32::max(count, 1.0));
    let (weight, sum) = hues
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or_default();
    let vibrant = if weight > count * 0.005 {
        sum.map(|value| value / weight)
    } else {
        average
    };
    json!({ "vibrant": hex(vibrant), "average": hex(average) })
}

/// A blur's reach is `share` of the picture's width. What is blurred that far
/// has no detail left, so it is made from a small copy.
fn filter(image: &egui::ColorImage, share: f32, saturate: f32, bright: f32) -> egui::ColorImage {
    let bytes = image
        .pixels()
        .iter()
        .flat_map(egui::Color32::to_array)
        .collect();
    let size = image.resolution().map(|side| side as u32);
    let Some(mut picture) = image::RgbaImage::from_raw(size[0], size[1], bytes) else {
        return image.clone();
    };
    if share > 0.0 {
        let side = (3.0 / share).clamp(48.0, 256.0) as u32;
        if size[0].max(size[1]) > side {
            picture = image::DynamicImage::ImageRgba8(picture)
                .thumbnail(side, side)
                .to_rgba8();
        }
        let sigma = share * picture.width() as f32;
        picture = image::imageops::fast_blur(&picture, sigma.max(0.1));
    }
    let size = [picture.width() as usize, picture.height() as usize];
    let pixels = picture
        .pixels()
        .map(|pixel| {
            let [r, g, b, a] = pixel.0.map(f32::from);
            let grey = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let [r, g, b] = [r, g, b].map(|value| {
                ((grey + (value - grey) * saturate) * bright)
                    .clamp(0.0, a)
                    .round() as u8
            });
            egui::Color32::from_rgba_premultiplied(r, g, b, a as u8)
        })
        .collect();
    egui::ColorImage::new(size, pixels)
}

fn brush(paint: &Value<'_>) -> rquickjs::Result<Brush> {
    if let Some(text) = paint.as_string() {
        return Ok(Brush::Solid(color(&text.to_string()?)));
    }
    let Some(object) = paint.as_object() else {
        return Ok(Brush::Solid([0.0; 4]));
    };
    let circle: Vec<f64> = object.get("circle")?;
    let offsets: Vec<f64> = object.get("offsets")?;
    let colors: Vec<String> = object.get("colors")?;
    let mut stops: Vec<_> = offsets
        .iter()
        .zip(&colors)
        .take(64)
        .map(|(offset, text)| (*offset as f32, color(text)))
        .filter(|(offset, _)| offset.is_finite())
        .collect();
    stops.sort_by(|a, b| a.0.total_cmp(&b.0));
    let [x0, y0, r0, x1, y1, r1] = floats(&circle);
    let (from, to) = (pos2(x0, y0), pos2(x1, y1));
    Ok(if object.get("radial")? {
        Brush::Radial {
            inner: (from, r0),
            outer: (to, r1),
            stops,
        }
    } else {
        Brush::Linear { from, to, stops }
    })
}

/// The first `N` numbers, 0 for one that is missing or not a number.
fn floats<const N: usize>(values: &[f64]) -> [f32; N] {
    std::array::from_fn(|i| {
        values
            .get(i)
            .map(|value| *value as f32)
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
    })
}

fn mix(values: &[f64]) -> Mix {
    let [alpha, lighter, clip] = floats(values);
    Mix {
        alpha,
        lighter: lighter != 0.0,
        clip: clip as usize,
    }
}

fn refuse<T>(ctx: &Ctx<'_>, message: &str) -> rquickjs::Result<T> {
    Err(Exception::throw_message(ctx, message))
}

/// Puts `__host` on the global object, for the prelude to take away.
fn install(ctx: &Ctx<'_>, host: &Rc<RefCell<Host>>) -> rquickjs::Result<()> {
    let object = Object::new(ctx.clone())?;
    let manifest = Arc::clone(&host.borrow().start.manifest);
    let shared = Arc::clone(&host.borrow().start.shared);
    let id = manifest.id.clone();
    object.set("locale", host.borrow().start.locale.as_str())?;

    object.set(
        "log",
        Func::from(move |level: u32, text: String| {
            let level = match level {
                0 => log::Level::Debug,
                1 => log::Level::Info,
                2 => log::Level::Warn,
                _ => log::Level::Error,
            };
            let text: String = text.chars().take(4000).collect();
            log::log!(level, "plugin {id}: {text}");
        }),
    )?;
    let began = host.borrow().began;
    object.set(
        "now",
        Func::from(move || began.elapsed().as_secs_f64() * 1000.0),
    )?;

    // What is playing.
    let position = Arc::clone(&shared);
    object.set(
        "position",
        Func::from(move || lock(&position.position).now()),
    )?;
    let playing = Arc::clone(&shared);
    object.set(
        "playing",
        Func::from(move || lock(&playing.position).playing),
    )?;
    let h = Rc::clone(host);
    object.set(
        "control",
        Func::from(move |ctx: Ctx<'_>, what: String, value: f64| {
            let host = h.borrow();
            if !host.start.manifest.permissions.playback {
                return refuse(&ctx, "the plugin has no playback permission");
            }
            host.ask(match what.as_str() {
                "seek" => {
                    let mut position = lock(&host.start.shared.position);
                    position.ms = value;
                    position.at = Instant::now();
                    Request::Seek(value as u32)
                }
                "play" => Request::Play,
                "pause" => Request::Pause,
                "next" => Request::Next,
                _ => Request::Previous,
            });
            Ok(())
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "wantLyrics",
        Func::from(move |ctx: Ctx<'_>| {
            let host = h.borrow();
            if !host.start.manifest.permissions.lyrics {
                return refuse(&ctx, "the plugin has no lyrics permission");
            }
            host.start
                .shared
                .wants_lyrics
                .store(true, Ordering::Release);
            host.start.ctx.request_repaint();
            Ok(())
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "spectrum",
        Func::from(MutFn::from(move |ctx: Ctx<'_>| {
            let host = &mut *h.borrow_mut();
            if !host.start.manifest.permissions.audio {
                return refuse(&ctx, "the plugin has no audio permission");
            }
            let samples = host.start.tap.window(crate::vis::WIDE_SAMPLES, 0);
            // Silence to the last bit is no sound to be seen: another device
            // is playing, or none is.
            if samples.iter().all(|sample| *sample == 0.0) {
                return Ok(None);
            }
            Ok(Some(host.analyser.step(&samples, Instant::now()).to_vec()))
        })),
    )?;

    // Network.
    let h = Rc::clone(host);
    object.set(
        "fetch",
        Func::from(
            move |ctx: Ctx<'_>,
                  id: u32,
                  url: String,
                  method: String,
                  headers: String,
                  body: String| {
                let result = start_fetch(&h, id, &url, &method, &headers, body);
                result.or_else(|error| refuse(&ctx, &error))
            },
        ),
    )?;
    let h = Rc::clone(host);
    object.set(
        "loadImage",
        Func::from(move |ctx: Ctx<'_>, id: u32, url: String| {
            let result = start_picture(&h, id, &url);
            result.or_else(|error| refuse(&ctx, &error))
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "abort",
        Func::from(move |id: u32| {
            if let Some(request) = h.borrow_mut().requests.remove(&id) {
                request.abort();
            }
        }),
    )?;

    // Storage and settings.
    let h = Rc::clone(host);
    object.set(
        "storageGet",
        Func::from(move |key: String| h.borrow().storage.get(&key).cloned()),
    )?;
    let h = Rc::clone(host);
    object.set(
        "storageKeys",
        Func::from(move || h.borrow().storage.keys().cloned().collect::<Vec<_>>()),
    )?;
    let h = Rc::clone(host);
    object.set(
        "storageRemove",
        Func::from(move |key: String| {
            let host = &mut *h.borrow_mut();
            if let Some(value) = host.storage.remove(&key) {
                host.stored -= key.len() + value.len();
                host.touch();
            }
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "storageSet",
        Func::from(move |ctx: Ctx<'_>, key: String, value: String| {
            let host = &mut *h.borrow_mut();
            let held = host
                .storage
                .get(&key)
                .map_or(0, |old| key.len() + old.len());
            let size = host.stored - held + key.len() + value.len();
            if size > STORAGE {
                return refuse(&ctx, "the plugin's storage is full");
            }
            host.stored = size;
            host.storage.insert(key, value);
            host.touch();
            Ok(())
        }),
    )?;
    let settings = Arc::clone(&shared);
    object.set(
        "settingGet",
        Func::from(move |key: String| lock(&settings.settings).get(&key).map(ToString::to_string)),
    )?;
    let h = Rc::clone(host);
    object.set(
        "settingSet",
        Func::from(move |ctx: Ctx<'_>, key: String, value: String| {
            let host = &mut *h.borrow_mut();
            let value = serde_json::from_str(&value).unwrap_or_default();
            let known = host.start.manifest.settings.iter();
            if !known.clone().any(|s| s.key == key && s.accepts(&value)) {
                return refuse(&ctx, "no setting of the plugin's can hold that");
            }
            lock(&host.start.shared.settings).insert(key.clone(), value.clone());
            // Told to the script as a change made in Settings would be.
            let _ = host.start.sender.send(Message::Setting(key, value));
            host.start.ctx.request_repaint();
            Ok(())
        }),
    )?;

    // The window.
    let h = Rc::clone(host);
    object.set(
        "invalidate",
        Func::from(move || {
            let host = h.borrow();
            if !host.start.shared.stale.swap(true, Ordering::AcqRel) {
                host.start.ctx.request_repaint();
            }
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "toast",
        Func::from(move |text: String| {
            h.borrow()
                .ask(Request::Toast(text.chars().take(200).collect()));
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "fullscreen",
        Func::from(move |on: bool| {
            let host = h.borrow();
            if !on || host.just_clicked() {
                host.ask(Request::Fullscreen(on));
            }
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "openSettings",
        Func::from(move || h.borrow().ask(Request::OpenSettings)),
    )?;
    let h = Rc::clone(host);
    object.set(
        "beginExport",
        Func::from(move |ctx: Ctx<'_>, width: f64, height: f64| {
            let host = &mut *h.borrow_mut();
            if !host.just_clicked() {
                return refuse(&ctx, "an image can only be exported after a click");
            }
            if !(1.0..=MAX_EXPORT_SIDE).contains(&width)
                || !(1.0..=MAX_EXPORT_SIDE).contains(&height)
            {
                return refuse(&ctx, "the image is too large");
            }
            host.exporting = Some(Frame::new(vec2(
                width.floor() as f32,
                height.floor() as f32,
            )));
            Ok(())
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "endExport",
        Func::from(move |id: u32, name: String, copy: bool| {
            let host = &mut *h.borrow_mut();
            if let Some(frame) = host.exporting.take() {
                let frame = Box::new(frame);
                host.ask(Request::Export {
                    id,
                    frame,
                    name,
                    copy,
                });
            }
        }),
    )?;
    install_canvas(&object, host)?;
    ctx.globals().set("__host", object)
}

fn install_canvas(object: &Object<'_>, host: &Rc<RefCell<Host>>) -> rquickjs::Result<()> {
    let h = Rc::clone(host);
    object.set(
        "fill",
        Func::from(
            move |points: Vec<f64>, starts: Vec<f64>, paint: Value<'_>, options: Vec<f64>| {
                let brush = brush(&paint)?;
                if let Some(frame) = h.borrow_mut().target() {
                    let paths = subpaths(&points, &starts);
                    frame.push(Command::Fill {
                        paths: paths.into_iter().map(|(path, _)| path).collect(),
                        brush,
                        mix: mix(&options),
                    });
                }
                Ok::<_, rquickjs::Error>(())
            },
        ),
    )?;
    let h = Rc::clone(host);
    object.set(
        "stroke",
        Func::from(
            move |points: Vec<f64>, starts: Vec<f64>, paint: Value<'_>, options: Vec<f64>| {
                let color = brush(&paint)?.middle();
                if let Some(frame) = h.borrow_mut().target() {
                    let [_, _, _, width] = floats(&options);
                    frame.push(Command::Stroke {
                        paths: subpaths(&points, &starts),
                        color,
                        width,
                        mix: mix(&options),
                    });
                }
                Ok::<_, rquickjs::Error>(())
            },
        ),
    )?;
    let h = Rc::clone(host);
    object.set(
        "clip",
        Func::from(move |points: Vec<f64>, parent: f64| {
            let whole = subpaths(&points, &[0.0, 1.0]).pop();
            let outline = whole.map(|(path, _)| path).unwrap_or_default();
            h.borrow_mut()
                .target()
                .map_or(0, |frame| frame.add_clip(outline, parent as usize) as u32)
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "image",
        Func::from(move |id: u32, place: Vec<f64>, options: Vec<f64>| {
            let host = &mut *h.borrow_mut();
            let [ax, ay, bx, by, x, y, u0, v0, u1, v1] = floats(&place);
            let [_, _, _, blur, saturate, bright] = floats(&options);
            let id = host.filter(id, vec2(ax, ay).length(), [blur, saturate, bright]);
            let Some(picture) = host.pictures.get(&id).cloned() else {
                return;
            };
            if let Some(frame) = host.target() {
                frame.pictures.insert(id, picture);
                frame.push(Command::Image {
                    id,
                    axes: [vec2(ax, ay), vec2(bx, by)],
                    origin: pos2(x, y),
                    uv: Rect::from_min_max(pos2(u0, v0), pos2(u1, v1)),
                    mix: mix(&options),
                });
            }
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "text",
        Func::from(move |text: String, paint: Value<'_>, options: Vec<f64>| {
            let brush = brush(&paint)?;
            let [_, _, _, x, y, size, weight, align, baseline, wrap, scale] = floats(&options);
            if let Some(frame) = h.borrow_mut().target() {
                frame.push(Command::Text {
                    text: Text {
                        text,
                        at: pos2(x, y),
                        size,
                        weight: weight as u16,
                        align: align / 2.0,
                        baseline: match baseline as u8 {
                            0 => Baseline::Top,
                            1 => Baseline::Middle,
                            2 => Baseline::Alphabetic,
                            _ => Baseline::Bottom,
                        },
                        wrap,
                        scale: scale.clamp(0.01, 20.0),
                    },
                    brush,
                    mix: mix(&options),
                });
            }
            Ok::<_, rquickjs::Error>(())
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "icon",
        Func::from(move |name: String, paint: Value<'_>, options: Vec<f64>| {
            let color = brush(&paint)?.middle();
            let [_, _, _, x, y, size] = floats(&options);
            if let Some(frame) = h.borrow_mut().target() {
                frame.push(Command::Icon {
                    name,
                    at: pos2(x, y),
                    size,
                    color,
                    mix: mix(&options),
                });
            }
            Ok::<_, rquickjs::Error>(())
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "hit",
        Func::from(move |id: String, label: String, options: Vec<f64>| {
            let host = &mut *h.borrow_mut();
            // Only the view on screen can be clicked, not an exported image.
            if host.exporting.is_some() {
                return;
            }
            if let Some(frame) = host.recording.as_mut()
                && frame.hits.len() < 1000
            {
                let [clip, x, y, width, height] = floats(&options);
                let rect = Rect::from_min_size(pos2(x, y), vec2(width, height))
                    .intersect(frame.clip(clip as usize).rect);
                if rect.is_positive() {
                    frame.hits.push(Hit { id, label, rect });
                }
            }
        }),
    )?;
    let h = Rc::clone(host);
    object.set(
        "measure",
        Func::from(move |text: String, size: f64, weight: f64, wrap: f64| {
            let host = &mut *h.borrow_mut();
            let [size, weight, wrap] = floats(&[size, weight, wrap]);
            let weight = weight as u16;
            let key = (text, [size, wrap].map(f32::to_bits), weight);
            if let Some(known) = host.measured.get(&key) {
                return known.map(f64::from).to_vec();
            }
            let found = super::paint::measure(&host.start.ctx, &key.0, size, weight, wrap);
            if host.measured.len() > 4000 {
                host.measured.clear();
            }
            host.measured.insert(key, found);
            found.map(f64::from).to_vec()
        }),
    )
}

fn start_fetch(
    host: &Rc<RefCell<Host>>,
    id: u32,
    url: &str,
    method: &str,
    headers: &str,
    body: String,
) -> Result<(), String> {
    use reqwest::header::{HOST, HeaderMap, HeaderName, HeaderValue};
    let mut host = host.borrow_mut();
    let url: reqwest::Url = url.parse().map_err(|_| "that is no address".to_string())?;
    let method = match method {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "HEAD" => reqwest::Method::HEAD,
        _ => return Err(format!("{method} requests are not supported")),
    };
    let pairs: Vec<(String, String)> = serde_json::from_str(headers).unwrap_or_default();
    let mut headers = HeaderMap::new();
    for (name, value) in pairs {
        let name: HeaderName = name.parse().map_err(|_| format!("bad header {name}"))?;
        if name == HOST {
            return Err("a plugin cannot set the Host header".into());
        }
        let value = HeaderValue::from_str(&value).map_err(|_| format!("bad header {name}"))?;
        headers.insert(name, value);
    }
    let client = host.start.http.client()?;
    let allowed = host.start.manifest.permissions.clone();
    host.dispatch(id, async move {
        let (status, url, headers, bytes) =
            send(client, allowed, url, method, headers, body, MAX_BODY).await?;
        let headers: BTreeMap<_, _> = headers
            .iter()
            .filter_map(|(name, value)| Some((name.as_str(), value.to_str().ok()?)))
            .collect();
        let head = json!({ "status": status.as_u16(), "url": url.as_str(), "headers": headers });
        Ok(Answer::Response(
            head,
            String::from_utf8_lossy(&bytes).into_owned(),
        ))
    })
}

/// Spotify's covers come from here, and showing one needs no permission.
const COVERS: &str = "i.scdn.co";

fn start_picture(host: &Rc<RefCell<Host>>, id: u32, url: &str) -> Result<(), String> {
    let mut host = host.borrow_mut();
    let cover = lock(&host.start.shared.cover).clone();
    if let Some(cover) = cover.filter(|cover| cover.name == url) {
        // The app shows this one already, wherever it comes from.
        let art = host.start.art.clone();
        return host.dispatch(id, async move {
            let bytes = art.fetch(&cover.url).await?;
            tokio::task::spawn_blocking(move || decode(&bytes))
                .await
                .map_err(|error| error.to_string())?
        });
    }
    let url: reqwest::Url = url.parse().map_err(|_| "that is no address".to_string())?;
    let client = host.start.http.client()?;
    let mut allowed = host.start.manifest.permissions.clone();
    allowed.network.push(COVERS.into());
    host.dispatch(id, async move {
        let (status, _, _, bytes) = send(
            client,
            allowed,
            url,
            reqwest::Method::GET,
            reqwest::header::HeaderMap::new(),
            String::new(),
            MAX_PICTURE_BODY,
        )
        .await?;
        if !status.is_success() {
            return Err(format!("the server answered {status}"));
        }
        tokio::task::spawn_blocking(move || decode(&bytes))
            .await
            .map_err(|error| error.to_string())?
    })
}
