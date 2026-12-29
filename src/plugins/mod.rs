//! Plugins: folders of JavaScript the listener adds, each run on a thread of
//! its own with only the permissions its manifest names and the listener
//! turned on. See docs/_guide/plugins.md for the interface they are given.

pub mod canvas;
pub mod manifest;
pub mod paint;
pub mod worker;

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use canvas::Frame;
use manifest::{Manifest, Surface};
use worker::{Answer, Cover, Message, Position, Request, Shared, Start, View, lock};

use crate::paths::AppDirs;
use crate::settings::ProxyConfig;

/// Deep enough for the JavaScript stack limit with room for our own calls.
const THREAD_STACK: usize = 8 << 20;
/// How long quitting waits for plugins to save.
const GOODBYE: Duration = Duration::from_secs(1);
/// A position this far from where the clock said it would be is a seek.
const SEEK_MS: f64 = 1500.0;

/// A folder in the plugins folder.
#[derive(Clone, Debug)]
pub struct Found {
    pub folder: PathBuf,
    /// The manifest, or why the folder cannot be used.
    pub manifest: Result<Arc<Manifest>, String>,
}

impl Found {
    pub fn folder_name(&self) -> String {
        self.folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// Which plugins are on: for each id, the permissions it was turned on with.
type Allowed = BTreeMap<String, String>;

struct Scan {
    found: Vec<Found>,
    /// Read along with the first scan.
    allowed: Option<Allowed>,
}

struct Running {
    manifest: Arc<Manifest>,
    shared: Arc<Shared>,
    sender: Sender<Message>,
    thread: Option<JoinHandle<()>>,
    asked: Option<(View, Instant)>,
    textures: HashMap<u32, egui::TextureHandle>,
}

#[derive(Default)]
pub struct Plugins {
    found: Vec<Found>,
    allowed: Allowed,
    known: bool,
    scan: Option<Receiver<Scan>>,
    running: BTreeMap<String, Running>,
    /// Threads told to stop, which may still be saving.
    ending: HashMap<String, JoinHandle<()>>,
    files: OnceLock<fastframe_file::Writer>,
    http: Option<(ProxyConfig, crate::http::Http)>,
    track: Option<Value>,
    cover: Option<Cover>,
    position: Position,
}

/// What the app hands the plugins on each tick.
pub struct Surroundings<'a> {
    pub ctx: &'a egui::Context,
    pub dirs: &'a AppDirs,
    pub proxy: &'a ProxyConfig,
    pub tap: &'a Arc<crate::vis::AudioTap>,
    pub runtime: &'a tokio::runtime::Handle,
    pub art: &'a crate::images::ArtLoader,
    pub locale: &'a str,
    pub now: Option<&'a crate::app::NowPlaying>,
    /// The playing track's lyrics, once they are known.
    pub lyrics: Option<(&'a str, Option<&'a crate::lyrics::Lyrics>)>,
}

/// What came of a tick for the app to do.
#[derive(Default)]
pub struct Asked {
    pub requests: Vec<Request>,
    pub wants_lyrics: bool,
}

/// Reads every folder in `root`. Runs off the UI's thread.
fn read_all(root: &Path) -> Vec<Found> {
    let mut folders: Vec<_> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    folders.sort();
    let mut taken = HashMap::new();
    folders
        .into_iter()
        .map(|folder| {
            let manifest = Manifest::read(&folder).and_then(|manifest| {
                let name = folder.display().to_string();
                match taken.insert(manifest.id.clone(), name) {
                    Some(first) => {
                        let error = format!("{:?} is already the id of {first}", manifest.id);
                        taken.insert(manifest.id, first);
                        Err(error)
                    }
                    None => Ok(Arc::new(manifest)),
                }
            });
            Found { folder, manifest }
        })
        .collect()
}

fn read_allowed(path: &Path) -> Allowed {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            log::warn!("{}: {error}", path.display());
            Allowed::default()
        }),
        Err(_) => Allowed::default(),
    }
}

impl Plugins {
    /// Looks through the plugins folder again and starts everything afresh.
    pub fn reload(&mut self, ctx: &egui::Context, dirs: &AppDirs) {
        for id in self.running.keys().cloned().collect::<Vec<_>>() {
            self.stop(&id);
        }
        let (sender, receiver) = channel();
        let (root, file) = (dirs.plugins_dir(), dirs.plugins_file());
        let (known, ctx) = (self.known, ctx.clone());
        let spawned = std::thread::Builder::new()
            .name("plugin-scan".into())
            .spawn(move || {
                let allowed = (!known).then(|| read_allowed(&file));
                let found = read_all(&root);
                let _ = sender.send(Scan { found, allowed });
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => self.scan = Some(receiver),
            Err(error) => log::warn!("unable to look for plugins: {error}"),
        }
    }

    /// Whether the folder has been read, which ends with a repaint.
    #[cfg(test)]
    pub(crate) fn read(&self) -> bool {
        self.known
    }

    pub fn found(&self) -> &[Found] {
        &self.found
    }

    pub fn enabled(&self, manifest: &Manifest) -> bool {
        self.allowed.get(&manifest.id) == Some(&manifest.permissions.fingerprint())
    }

    /// It was on, and now asks for something else than it was allowed.
    pub fn changed_permissions(&self, manifest: &Manifest) -> bool {
        self.allowed.contains_key(&manifest.id) && !self.enabled(manifest)
    }

    pub fn failure(&self, id: &str) -> Option<String> {
        lock(&self.running.get(id)?.shared.failed).clone()
    }

    pub fn setting(&self, id: &str, key: &str) -> Option<Value> {
        lock(&self.running.get(id)?.shared.settings)
            .get(key)
            .cloned()
    }

    pub fn set_setting(&self, id: &str, key: &str, value: Value) {
        if let Some(running) = self.running.get(id) {
            lock(&running.shared.settings).insert(key.to_owned(), value.clone());
            let _ = running.sender.send(Message::Setting(key.to_owned(), value));
        }
    }

    /// Tells one plugin that something happened.
    pub fn send(&self, id: &str, name: &'static str, value: Value) {
        if let Some(running) = self.running.get(id) {
            let _ = running.sender.send(Message::Event(name, value));
        }
    }

    /// A plugin's button or view was pressed: for a moment it may do what
    /// only a listener's press allows.
    pub fn click(&self, id: &str, name: &'static str, value: Value) {
        if let Some(running) = self.running.get(id) {
            *lock(&running.shared.clicked) = Some(Instant::now());
            self.send(id, name, value);
        }
    }

    pub fn set_enabled(&mut self, manifest: &Manifest, on: bool, dirs: &AppDirs) {
        if on {
            let print = manifest.permissions.fingerprint();
            self.allowed.insert(manifest.id.clone(), print);
        } else {
            self.allowed.remove(&manifest.id);
            self.stop(&manifest.id);
        }
        if let Ok(text) = serde_json::to_string_pretty(&self.allowed) {
            self.files.get_or_init(fastframe_file::Writer::new).write(
                &dirs.plugins_file(),
                text,
                fastframe_file::Access::Default,
            );
        }
    }

    fn stop(&mut self, id: &str) {
        if let Some(mut running) = self.running.remove(id) {
            running.shared.stop.store(true, Ordering::Relaxed);
            let _ = running.sender.send(Message::Stop);
            if let Some(thread) = running.thread.take() {
                self.ending.insert(id.to_owned(), thread);
            }
        }
    }

    /// Stops every plugin and gives them a moment to save.
    pub fn shutdown(&mut self) {
        for id in self.running.keys().cloned().collect::<Vec<_>>() {
            self.stop(&id);
        }
        let until = Instant::now() + GOODBYE;
        while self.ending.values().any(|thread| !thread.is_finished()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(files) = self.files.get() {
            files.flush(fastframe_file::FLUSH_TIMEOUT);
        }
    }

    pub fn tick(&mut self, around: &Surroundings<'_>) -> Asked {
        let mut asked = Asked::default();
        // Text cannot be measured before the first pass has loaded the fonts.
        if around.ctx.cumulative_pass_nr() == 0 {
            return asked;
        }
        if !self.known && self.scan.is_none() {
            self.reload(around.ctx, around.dirs);
        }
        if let Some(scan) = self.scan.as_ref().and_then(|scan| scan.try_recv().ok()) {
            self.scan = None;
            self.known = true;
            self.found = scan.found;
            if let Some(allowed) = scan.allowed {
                self.allowed = allowed;
            }
        }
        if self.scan.is_none() {
            self.start_missing(around);
        }

        let mut sought = false;
        for running in self.running.values_mut() {
            let requests = std::mem::take(&mut *lock(&running.shared.requests));
            sought |= requests.iter().any(|r| matches!(r, Request::Seek(_)));
            for request in requests {
                match request {
                    Request::Export {
                        id,
                        frame,
                        name,
                        copy,
                    } => export(around, running, id, *frame, name, copy),
                    request => asked.requests.push(request),
                }
            }
            if running.shared.wants_lyrics.load(Ordering::Acquire) {
                if let (Some(now), Some((uri, lyrics))) = (around.now, around.lyrics)
                    && now.uri == uri
                {
                    running.shared.wants_lyrics.store(false, Ordering::Release);
                    let value = json!({ "uri": uri, "lyrics": lyrics.map(lyrics_value) });
                    let _ = running.sender.send(Message::Event("lyrics", value));
                } else {
                    asked.wants_lyrics = true;
                }
            }
        }
        self.tell(around.now, sought);
        asked
    }

    /// Passes on what is playing, where it differs from what was last told.
    fn tell(&mut self, now: Option<&crate::app::NowPlaying>, sought: bool) {
        let track = now.map(track_value);
        let changed = track != self.track;
        if changed {
            self.track = track;
            self.cover = now.and_then(cover);
            for running in self.running.values() {
                lock(&running.shared.cover).clone_from(&self.cover);
            }
            self.broadcast("track", self.track.as_ref().unwrap_or(&Value::Null));
        }
        // A seek of the plugin's own is on its way and moved its clock
        // already.
        if sought {
            return;
        }
        let position = Position {
            ms: now.map_or(0.0, |now| f64::from(now.position_ms)),
            playing: now.is_some_and(|now| now.playing),
            at: Instant::now(),
        };
        let before = std::mem::replace(&mut self.position, position);
        for running in self.running.values() {
            *lock(&running.shared.position) = position;
        }
        if changed || before.playing != position.playing {
            self.broadcast("playback", &json!({ "playing": position.playing }));
        }
        if !changed && (before.now() - position.ms).abs() > SEEK_MS {
            self.broadcast("seek", &json!({ "positionMs": position.ms }));
        }
    }

    fn broadcast(&self, name: &'static str, value: &Value) {
        for running in self.running.values() {
            let _ = running.sender.send(Message::Event(name, value.clone()));
        }
    }

    fn start_missing(&mut self, around: &Surroundings<'_>) {
        for found in self.found.clone() {
            let Ok(manifest) = &found.manifest else {
                continue;
            };
            if self.running.contains_key(&manifest.id) || !self.enabled(manifest) {
                continue;
            }
            let shared = Arc::new(Shared::default());
            *lock(&shared.position) = self.position;
            lock(&shared.cover).clone_from(&self.cover);
            let (sender, receiver) = channel();
            let start = Start {
                manifest: Arc::clone(manifest),
                folder: found.folder.clone(),
                file: around
                    .dirs
                    .plugin_state_dir()
                    .join(format!("{}.json", manifest.id)),
                shared: Arc::clone(&shared),
                ctx: around.ctx.clone(),
                tap: Arc::clone(around.tap),
                http: self.http(around.proxy),
                runtime: around.runtime.clone(),
                art: around.art.clone(),
                sender: sender.clone(),
                locale: around.locale.to_owned(),
            };
            // The last run of it saves before this one reads.
            let last = self.ending.remove(&manifest.id);
            let thread = std::thread::Builder::new()
                .name(format!("plugin-{}", manifest.id))
                .stack_size(THREAD_STACK)
                .spawn(move || {
                    if let Some(last) = last {
                        let _ = last.join();
                    }
                    worker::run(start, &receiver);
                });
            if let Err(error) = &thread {
                *lock(&shared.failed) = Some(error.to_string());
            }
            let _ = sender.send(Message::Event(
                "track",
                self.track.clone().unwrap_or_default(),
            ));
            self.running.insert(
                manifest.id.clone(),
                Running {
                    manifest: Arc::clone(manifest),
                    shared,
                    sender,
                    thread: thread.ok(),
                    asked: None,
                    textures: HashMap::new(),
                },
            );
        }
    }

    /// The client plugins' requests go through: the app's proxy, and no
    /// redirect followed before it is checked.
    fn http(&mut self, proxy: &ProxyConfig) -> crate::http::Http {
        if let Some((_, http)) = &self.http {
            return http.clone();
        }
        let http = match crate::http::build_collection_client(proxy) {
            Ok(client) => crate::http::Http::new(client),
            Err(error) => crate::http::Http::unavailable(error),
        };
        self.http = Some((proxy.clone(), http.clone()));
        http
    }

    /// Moves plugins' requests to another proxy.
    pub fn set_proxy(&mut self, proxy: &ProxyConfig) {
        if let Some((used, http)) = &mut self.http {
            *used = proxy.clone();
            match crate::http::build_collection_client(proxy) {
                Ok(client) => http.replace(client),
                Err(error) => http.block(error),
            }
        }
    }

    /// The plugin that draws `surface`: the first one that is on and well.
    pub fn drawing(&self, surface: Surface) -> Option<String> {
        self.running
            .iter()
            .find(|(_, running)| {
                running.manifest.surfaces.contains(&surface)
                    && lock(&running.shared.failed).is_none()
            })
            .map(|(id, _)| id.clone())
    }

    /// The latest frame of plugin `id` as shapes at `offset`. Asks for the
    /// next one when `view` changed or the plugin is moving, at most `fps` a
    /// second (0 for each pass, `None` for not now).
    pub fn draw(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        view: View,
        offset: egui::Vec2,
        fps: Option<u32>,
    ) -> Option<(Arc<Frame>, Vec<egui::epaint::ClippedShape>)> {
        let running = self.running.get_mut(id)?;
        let frame = lock(&running.shared.frame).clone();
        let animate = frame.as_ref().is_some_and(|frame| frame.animate);
        let drawing = running.shared.drawing.load(Ordering::Acquire);
        let wanted = running.shared.stale.load(Ordering::Acquire)
            || running.asked.as_ref().is_none_or(|(last, _)| *last != view);
        if let Some(fps) = fps {
            let due = if fps == 0 {
                Duration::ZERO
            } else {
                // A pass comes a little early now and then; skipping one
                // for that would halve the rate.
                Duration::from_secs_f64(0.8 / f64::from(fps))
            };
            let rested = running
                .asked
                .as_ref()
                .is_none_or(|(_, at)| at.elapsed() >= due);
            if !drawing && (wanted || (animate && rested)) {
                running.shared.drawing.store(true, Ordering::Release);
                running.asked = Some((view.clone(), Instant::now()));
                let _ = running.sender.send(Message::Frame(view));
            }
            // The first frame of a moving view does not ask for a pass itself.
            if animate || running.shared.drawing.load(Ordering::Acquire) {
                crate::theme::visualiser_frame(ctx, Some(fps));
            }
        }
        let frame = frame?;
        running
            .textures
            .retain(|id, _| frame.pictures.contains_key(id));
        for (id, picture) in &frame.pictures {
            running.textures.entry(*id).or_insert_with(|| {
                ctx.load_texture(
                    format!("plugin-picture-{id}"),
                    Arc::clone(&picture.pixels),
                    egui::TextureOptions::LINEAR,
                )
            });
        }
        let textures = &running.textures;
        let shapes = paint::shapes(ctx, &frame, offset, &|id| {
            textures.get(&id).map(egui::TextureHandle::id)
        });
        Some((frame, shapes))
    }

    #[cfg(test)]
    fn wait_for<T>(&self, id: &str, mut look: impl FnMut(&Shared) -> Option<T>) -> T {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let shared = &self.running[id].shared;
            if let Some(found) = look(shared) {
                return found;
            }
            let failed = lock(&shared.failed).clone();
            assert!(Instant::now() < until, "nothing came: {failed:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn cover(now: &crate::app::NowPlaying) -> Option<Cover> {
    Some(Cover::new(&now.uri, now.art_url.as_deref()?))
}

fn track_value(now: &crate::app::NowPlaying) -> Value {
    json!({
        "uri": now.uri,
        "id": now.id,
        "title": now.title,
        "artists": now.artists.iter().map(|artist| &artist.name).collect::<Vec<_>>(),
        "album": now.album_name,
        "artUrl": cover(now).map(|cover| cover.name),
        "durationMs": now.duration_ms,
        "episode": now.is_episode,
    })
}

fn lyrics_value(lyrics: &crate::lyrics::Lyrics) -> Value {
    json!({
        "synced": lyrics.synced,
        "instrumental": lyrics.instrumental,
        "lines": lyrics.lines.iter().map(|line| json!({
            "startMs": line.at_ms,
            "text": line.text,
        })).collect::<Vec<_>>(),
    })
}

/// Draws an exported frame into a picture. Off the UI's thread: a large one
/// takes a while.
fn picture_of(ctx: &egui::Context, frame: &Frame) -> egui::ColorImage {
    let shapes = paint::shapes(ctx, frame, egui::Vec2::ZERO, &|id| {
        Some(egui::TextureId::User(u64::from(id)))
    });
    let primitives = ctx.tessellate(shapes, 1.0);
    let letters = Arc::new(ctx.fonts(|fonts| fonts.image()));
    paint::rasterize(
        &primitives,
        [frame.size.x as usize, frame.size.y as usize],
        &|id| match id {
            egui::TextureId::User(id) => frame
                .pictures
                .get(&(id as u32))
                .map(|picture| Arc::clone(&picture.pixels)),
            egui::TextureId::Managed(0) => Some(Arc::clone(&letters)),
            egui::TextureId::Managed(_) => None,
        },
    )
}

fn export(
    around: &Surroundings<'_>,
    running: &Running,
    id: u32,
    frame: Frame,
    name: String,
    copy: bool,
) {
    let (ctx, sender) = (around.ctx.clone(), running.sender.clone());
    let shared = Arc::clone(&running.shared);
    around.runtime.spawn_blocking(move || {
        let picture = picture_of(&ctx, &frame);
        let answer = if copy {
            lock(&shared.requests).push(Request::Copy(picture));
            Ok(json!({ "copied": true }))
        } else {
            save(&picture, &name)
                .map(|path| json!({ "file": path.file_name().map(|name| name.to_string_lossy()) }))
        };
        let _ = sender.send(Message::Answer(id, answer.map(Answer::Value)));
        ctx.request_repaint();
    });
}

/// `name` as a file name every system takes, without its extension.
fn file_stem(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(80)
        .collect();
    let safe = safe.split_whitespace().collect::<Vec<_>>().join(" ");
    let safe = safe.trim_matches(['.', ' ']);
    if safe.is_empty() {
        "image".into()
    } else {
        // Windows keeps CON, NUL and others for itself, whatever follows
        // the first dot; none of them ends in a word of ours.
        format!("{safe} - Spotifast")
    }
}

fn save(picture: &egui::ColorImage, name: &str) -> Result<PathBuf, String> {
    use std::io::Write;
    let user = directories::UserDirs::new().ok_or("no home folder")?;
    let folder = match user.download_dir() {
        Some(folder) => folder.to_path_buf(),
        None => user.home_dir().join("Downloads"),
    };
    let bytes: Vec<u8> = picture
        .pixels()
        .iter()
        .flat_map(egui::Color32::to_srgba_unmultiplied)
        .collect();
    let mut png = Vec::new();
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(&mut png),
        &bytes,
        picture.width() as u32,
        picture.height() as u32,
        image::ExtendedColorType::Rgba8,
    )
    .map_err(|error| error.to_string())?;
    let stem = file_stem(name);
    for count in 1..1000 {
        let path = folder.join(match count {
            1 => format!("{stem}.png"),
            count => format!("{stem} ({count}).png"),
        });
        // Never over a file that is there.
        match std::fs::File::create_new(&path) {
            Ok(mut file) => {
                return file
                    .write_all(&png)
                    .map(|()| path)
                    .map_err(|error| error.to_string());
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("too many files of that name".into())
}

#[cfg(test)]
mod tests;
