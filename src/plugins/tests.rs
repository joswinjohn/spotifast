use super::*;
use crate::app::NowPlaying;
use crate::lyrics::{Line, Lyrics};

struct Bench {
    root: PathBuf,
    dirs: AppDirs,
    ctx: egui::Context,
    runtime: tokio::runtime::Runtime,
    tap: Arc<crate::vis::AudioTap>,
    art: crate::images::ArtLoader,
    plugins: Plugins,
}

impl Bench {
    /// A plugins folder with one plugin, `script`, turned on.
    fn new(name: &str, extra: &str, script: &str) -> Self {
        let root = std::env::temp_dir().join(format!("spotifast-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let folder = dirs.plugins_dir().join("one");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("main.js"), script).unwrap();
        let manifest = format!(
            r#"{{"id":"one","name":"One","version":"1","api":1,"scripts":["main.js"],
                "surfaces":["lyrics"]{extra}}}"#
        );
        std::fs::write(folder.join(manifest::FILE), &manifest).unwrap();
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx, &crate::theme::Palette::dark());
        ctx.run_ui(egui::RawInput::default(), |_| {})
            .textures_delta
            .clear();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let art = crate::images::ArtLoader::new(
            crate::http::Http::default(),
            runtime.handle().clone(),
            root.join("cache"),
        );
        let mut bench = Self {
            art,
            root,
            dirs,
            ctx,
            runtime,
            tap: crate::vis::AudioTap::new(),
            plugins: Plugins::default(),
        };
        let until = Instant::now() + Duration::from_secs(20);
        while !bench.plugins.known {
            bench.tick(None, None);
            assert!(Instant::now() < until);
        }
        assert!(bench.plugins.running.is_empty(), "a plugin is off at first");
        let manifest = Manifest::parse(&manifest).unwrap();
        bench.plugins.set_enabled(&manifest, true, &bench.dirs);
        bench.tick(None, None);
        bench
    }

    fn tick(&mut self, now: Option<&NowPlaying>, lyrics: Option<(&str, Option<&Lyrics>)>) -> Asked {
        self.plugins.tick(&Surroundings {
            ctx: &self.ctx,
            dirs: &self.dirs,
            proxy: &ProxyConfig::Off,
            tap: &self.tap,
            runtime: self.runtime.handle(),
            art: &self.art,
            locale: "en",
            now,
            lyrics,
        })
    }

    fn value(&self, key: &str) -> Value {
        self.plugins.setting("one", key).unwrap_or_default()
    }

    /// Waits until the plugin has set its `said` setting to `value`.
    fn says(&self, value: &str) {
        self.plugins.wait_for("one", |shared| {
            let said = lock(&shared.settings).get("said").cloned();
            (said == Some(value.into())).then_some(())
        });
    }

    fn fails(&self) -> String {
        self.plugins
            .wait_for("one", |shared| lock(&shared.failed).clone())
    }

    fn frame(&mut self, pointer: Option<egui::Pos2>) -> Arc<Frame> {
        let view = View {
            size: egui::vec2(200.0, 100.0),
            mode: "panel",
            pointer,
            hovered: None,
            reduced_motion: false,
            dark: true,
            accent: "#00ff00".into(),
            text: "#ffffff".into(),
        };
        let ctx = self.ctx.clone();
        self.plugins
            .draw(&ctx, "one", view, egui::Vec2::ZERO, Some(0));
        self.plugins
            .wait_for("one", |shared| lock(&shared.frame).clone())
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.plugins.shutdown();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A setting that can hold what the tests' scripts say.
fn says(options: &[&str]) -> String {
    let options: Vec<_> = options.iter().map(|o| format!("[{o:?},{o:?}]")).collect();
    format!(
        r#","settings":[{{"key":"said","title":"S","type":"select","default":"","options":[["",""],{}]}}]"#,
        options.join(",")
    )
}

fn playing(uri: &str) -> NowPlaying {
    NowPlaying {
        local: true,
        device_name: None,
        device_kind: None,
        uri: uri.into(),
        id: None,
        title: "Song".into(),
        artists: vec![],
        subtitle: String::new(),
        album_name: "Album".into(),
        album_id: None,
        show_id: None,
        art_url: None,
        art_small: None,
        duration_ms: 200_000,
        position_ms: 1000,
        playing: true,
        loading: false,
        shuffle: false,
        repeat: crate::player::RepeatMode::Off,
        volume_percent: 50,
        can_control: true,
        can_set_volume: true,
        is_episode: false,
        resuming: false,
    }
}

#[test]
fn a_plugin_draws_and_its_buttons_are_found() {
    let mut bench = Bench::new(
        "draws",
        "",
        "spotifast.view.onFrame((c, f) => {
            c.fillStyle = '#ff0000';
            c.fillRect(0, 0, f.width, f.height);
            c.font = '700 20px sans-serif';
            if (c.measureText('wide').width <= c.measureText('w').width) throw new Error('widths');
            c.fillStyle = '#000000';
            c.fillText('hello', 10, 40);
            c.addHitRegion({ id: 'b', label: 'Press', x: 10, y: 10, width: 30, height: 20 });
        });",
    );
    let frame = bench.frame(None);
    assert_eq!(frame.commands.len(), 2);
    assert_eq!(frame.hits[0].label, "Press");
    let picture = picture_of(&bench.ctx, &frame);
    assert_eq!(picture[(150, 80)], egui::Color32::RED);
    assert!(
        picture.pixels().contains(&egui::Color32::BLACK),
        "the letters show"
    );
}

#[test]
fn timers_storage_and_settings_outlive_a_restart() {
    let script = "
        if (localStorage.getItem('seen')) spotifast.settings.set('said', 'again');
        else setTimeout(() => {
            localStorage.setItem('seen', 'yes');
            spotifast.settings.set('said', 'first');
        }, 5);";
    let mut bench = Bench::new("storage", &says(&["first", "again"]), script);
    bench.says("first");
    let (ctx, dirs) = (bench.ctx.clone(), bench.dirs.clone());
    bench.plugins.reload(&ctx, &dirs);
    let until = Instant::now() + Duration::from_secs(20);
    while bench.plugins.running.is_empty() && Instant::now() < until {
        bench.tick(None, None);
    }
    bench.says("again");
}

#[test]
fn playing_and_lyrics_reach_a_plugin_once_they_are_known() {
    let script = "spotifast.on('track', async (track) => {
        if (!track) return;
        const lyrics = await spotifast.lyrics.get();
        spotifast.settings.set('said', `${track.title} ${lyrics.lines[0].startMs}`);
        spotifast.player.seek(5000);
    });";
    let extra = says(&["Song 70"]) + r#","permissions":{"lyrics":true,"playback":true}"#;
    let mut bench = Bench::new("lyrics", &extra, script);
    let now = playing("spotify:track:a");
    let until = Instant::now() + Duration::from_secs(20);
    while !bench.tick(Some(&now), None).wants_lyrics {
        assert!(Instant::now() < until);
    }
    let lyrics = Lyrics {
        lines: vec![Line {
            at_ms: Some(70),
            text: "la".into(),
            words: Vec::new(),
        }],
        synced: true,
        instrumental: false,
    };
    bench.tick(Some(&now), Some((&now.uri, Some(&lyrics))));
    bench.says("Song 70");
    let sought = |asked: Asked| {
        asked
            .requests
            .iter()
            .any(|r| matches!(r, Request::Seek(5000)))
    };
    while !sought(bench.tick(Some(&now), None)) {
        assert!(Instant::now() < until);
    }
}

#[test]
fn nothing_is_reached_without_permission() {
    let script = "
        const refused = (fn) => { try { fn(); return false; } catch { return true; } };
        fetch('https://example.com/').then(() => 'open', () => 'refused').then((net) => {
            const all = refused(() => spotifast.player.seek(1))
                && refused(() => spotifast.audio.spectrum())
                && typeof __host === 'undefined' && typeof __calls === 'undefined'
                && typeof require === 'undefined' && net === 'refused';
            spotifast.settings.set('said', all ? 'closed' : 'open');
        });";
    let bench = Bench::new("refused", &says(&["closed", "open"]), script);
    bench.says("closed");
}

#[test]
fn an_image_is_exported_only_after_a_click() {
    let script = "
        const go = () => spotifast.ui.exportImage({ width: 10, height: 10, to: 'copy', draw() {} });
        go().catch(() => spotifast.settings.set('said', 'refused'));
        spotifast.on('click', () => go().then(() => spotifast.settings.set('said', 'done')));";
    let mut bench = Bench::new("export", &says(&["refused", "done"]), script);
    bench.says("refused");
    bench.plugins.click("one", "click", json!({ "id": "x" }));
    let until = Instant::now() + Duration::from_secs(20);
    while !bench
        .tick(None, None)
        .requests
        .iter()
        .any(|request| matches!(request, Request::Copy(_)))
    {
        assert!(Instant::now() < until);
    }
    bench.says("done");
}

#[test]
fn a_plugin_that_never_ends_is_stopped() {
    let bench = Bench::new("endless", "", "while (true) {}");
    assert!(
        bench.fails().contains("without a break"),
        "{}",
        bench.fails()
    );
    assert!(bench.plugins.drawing(Surface::Lyrics).is_none());
}

#[test]
fn a_plugin_that_fills_memory_or_the_stack_is_stopped() {
    let hungry = Bench::new(
        "hungry",
        "",
        "const a = []; while (true) a.push('x'.repeat(1e6) + a.length);",
    );
    hungry.fails();
    let deep = Bench::new("deep", "", "const f = () => f() + 1; f();");
    assert!(deep.fails().contains("main.js"), "{}", deep.fails());
}

#[test]
fn a_view_that_throws_stops_the_plugin_and_says_where() {
    let mut bench = Bench::new(
        "throws",
        "",
        "spotifast.view.onFrame(() => { throw new Error('no view'); });",
    );
    let ctx = bench.ctx.clone();
    let view = View {
        size: egui::vec2(10.0, 10.0),
        mode: "panel",
        pointer: None,
        hovered: None,
        reduced_motion: false,
        dark: true,
        accent: String::new(),
        text: String::new(),
    };
    bench
        .plugins
        .draw(&ctx, "one", view, egui::Vec2::ZERO, Some(60));
    assert!(bench.fails().contains("no view"));
}

#[test]
fn wanting_more_turns_a_plugin_off_until_it_is_allowed() {
    let bench = Bench::new("more", "", "");
    let more = r#"{"id":"one","name":"One","version":"2","api":1,"scripts":["main.js"],
        "permissions":{"playback":true}}"#;
    let more = Manifest::parse(more).unwrap();
    assert!(!bench.plugins.enabled(&more));
    assert!(bench.plugins.changed_permissions(&more));
    assert_eq!(bench.value("nothing"), Value::Null);
}

#[test]
fn a_local_files_cover_does_not_say_where_the_file_is() {
    let mut now = playing("spotify:local:a:b:c:1");
    now.art_url = Some("tag:///home/someone/Music/a.mp3".into());
    let told = track_value(&now).to_string();
    assert!(!told.contains("someone"), "{told}");
    assert_eq!(cover(&now).unwrap().url, now.art_url.unwrap());
}

#[test]
fn file_names_are_safe_everywhere() {
    assert_eq!(file_stem("AC/DC: Live?"), "AC DC Live - Spotifast");
    assert_eq!(file_stem("../.."), "image");
    assert_eq!(file_stem("NUL"), "NUL - Spotifast");
}
