---
name: update-spotifast
description: Update the spotifast checkout to a newer upstream version and put the plugin system (which 404Lyrics runs on) back on top. Use when the user wants to update, upgrade, pull or rebase spotifast, or when plugins are missing or broken after an update.
---

# Update spotifast and keep plugins

This repository is a private copy of `crmne/spotifast`, which has no plugin
system. Ours is committed on `main`, on top of upstream's history, so an update
is a merge from upstream. `plugin_strings.py` here adds the plugin strings to
the translation catalogs. It is safe to run twice.

404Lyrics is a separate repository, checked out next to this one, with its own
local changes (`spotifast-plugin.json`, `spotifast/`, a hook in
`src/visualizer.js`, a README section). It is GPL-3.0 and this repository is
MIT, so its code never goes in here. Updating spotifast does not touch it. Leave
it alone unless the plugin API has to change.

## 1. Look first

Run in this repository:

```bash
git status --short; git branch -vv; git remote -v
git fetch upstream --tags
git tag --sort=-creatordate | head -5
git log --oneline HEAD..upstream/main | wc -l
```

- `upstream` must be `https://github.com/crmne/spotifast`, and `origin` the
  user's private repository. If `upstream` is missing, `origin` may still be
  crmne's: check, and ask before changing remotes.
- Take the version the user names. Otherwise take the newest stable `v*` tag, or
  `upstream/main` if HEAD already contains that tag. Never go backwards.
- If nothing is newer, say so and stop.
- If there are uncommitted changes, ask what to do with them first.
- Read the release notes, and `git log HEAD..<target> -- <file>` for the files
  in the table below. If upstream now has plugins of its own, stop and tell the
  user: the two need a decision, not a merge.

## 2. Merge

Merge on a branch, so `main` keeps working until the new version is checked:

```bash
git switch -c update-<version>
git merge --no-commit --no-ff <target>
```

If `Cargo.lock` or files in `assets/i18n/` conflict, take upstream's side of
those (`git checkout --theirs -- <file>`, for `Cargo.lock`, `*.po` and `*.pot`
only). Then always run the script, which fills in what is missing. Cargo does
the same for `Cargo.lock` at the next build.

```bash
python .claude/skills/update-spotifast/plugin_strings.py
```

To give up, `git merge --abort` puts everything back. Do not use `reset --hard`
or `clean`.

## 3. Resolve conflicts

Nearly all the code is in files upstream does not have (`src/plugins/`, `src/ui/plugins.rs`,
`docs/_guide/plugins.md`). It is attached at these places, and each must survive:

| File | What must be there |
| --- | --- |
| `Cargo.toml` | the `rquickjs` dependency |
| `src/lib.rs`, `src/ui/mod.rs` | `pub mod plugins;`, `mod plugins;`, and `lyrics` as `pub(crate)` |
| `src/paths.rs` | `plugins_dir`, `plugins_file`, `plugin_state_dir` |
| `src/backend.rs` | a `runtime` handle kept in `Backend`, and `runtime()` |
| `src/model.rs` | `OpenPluginsFolder`, `ReloadPlugins`, `SetPlugin(String, bool)` |
| `src/app.rs` | the `plugins` field; `tick_plugins`, called right after `tick(ctx)`; the three actions; `plugins.set_proxy` where a new proxy is applied; `plugins.shutdown()` before `flush_files` |
| `src/ui/lyrics.rs` | `scaled` as `pub(crate)`; `plugins::panel` in front of `contents` in `side_panel`; `plugins::fullscreen` at the top of `fullscreen`, before the background |
| `src/ui/settings.rs` | `matches` and `setting_slider` as `pub(super)`; the Plugins section before Storage |
| `src/demo.rs` | the `settings-plugins` state, for screenshots |

Keep upstream's new behaviour and attach the hook to it again. Do not bring back
old upstream code that came along inside a conflict. If upstream renamed or
rewrote something, find what now does that job.

A merge without conflicts can still be wrong. Most likely to break:

- `NowPlaying` in `src/app.rs`: new fields break `playing()` in
  `src/plugins/tests.rs`.
- `Http`, `ArtLoader` or `AudioTap` changed: see `src/plugins/worker.rs`.
- An egui upgrade, the likeliest one (compare the `egui` lines in `Cargo.toml`
  before and after). Tried on v0.17.0, on an older egui, the change had one
  conflict, in `src/ui/lyrics.rs`; every hook compiled, and what failed was
  `ColorImage::pixels()` and `resolution()`, `ClippedShape::new`, `egui::Role`
  and `Ui::scope_id`, in `src/plugins/{paint,worker,mod,tests}.rs` and
  `src/ui/plugins.rs`. See how upstream's own code makes the same calls now.
- A dependency upstream drops. The plugin code uses `directories`, `sha2`,
  `reqwest`, `tokio` and `serde_json` from upstream's `Cargo.toml`.
- A new language in `assets/i18n/`: `plugin_strings.py` names it. Add its
  translations to `T` there, and run it again.

- The files found in the local files folder are upstream's `LocalFiles` in
  `src/app.rs`. Ours in it: `iter()`, and `too_short`, which leaves out files
  under a second.
- Upstream's bookkeeping for plays (`mark_queue_start`, `drop_held_requests`,
  `note_playback_choice`, `remember_remote_play`): `play_file` and `play_song`
  must do the same as `start_play`. The sleep timer at the end of a song is
  minded in `follow_mix` and `after_file`.

Read `AGENTS.md` and `CONTRIBUTING.md` again if they changed.

The Local files page is a second change of ours. Its own code is
`src/local_files.rs` and `local_files` in `src/ui/collection.rs`. Search for
`local_files::`, `Page::LocalFiles` and `local_files_` to find where it is
attached: `src/app.rs` (above all `start_play`, which turns the list's URI into
its songs, and the `LocalFiles` event), `src/model.rs`, `src/session_reads.rs`
(`local_song`), `src/ui/{mod,sidebar,widgets,settings}.rs`. If upstream adds such
a page itself, prefer upstream's and drop ours.

The Spotify theme is a third. It is `assets/themes/Spotify.json`, installed by
`install_spotify_theme` in `src/theme.rs`, and the palette colour `backdrop`,
which turns on the card layout. Search for `has_cards` and `palette.card(` to
find every place that reads it: `src/ui/{mod,topbar,sidebar,player_bar,queue,lyrics,friends,collection}.rs`.
Without a `backdrop` the app must look exactly as upstream's does.

With Soloist on, files play on the built-in player and songs on Soloist. The
order is `src/mix.rs`; the rest is in `src/app.rs`: search for `Turn::` and
`mix`. It hangs on `target`, `start_play`, `handle_local`, `tick`,
`set_shuffle`, `set_repeat`, Next and Previous. The settings row for local files
stays visible with Soloist, which upstream hides.

## 4. Check

Use the pinned toolchain: running `cargo` in this repository picks it. Run one
build at a time, with `-j 4`, in the background. Two at once ran this computer
out of memory. The user has no vcpkg, so MilkDrop is left out.

```bash
cargo test -j 4 --no-default-features --features demo,soloist-native-audio --no-fail-fast -- --test-threads 6
cargo clippy -j 4 --no-default-features --features demo,soloist-native-audio --all-targets
cargo fmt --all --check
python .github/scripts/check-dependency-sources.py
```

Without MilkDrop, clippy warns about unused code that is upstream's own
(`wmp.rs`, `milkdrop.rs`, `plain_milkdrop_wanted`, `backdrop_dim`, `lyric_at`).
Only warnings in `plugins` files are ours.

Then look at it running, with separate data. A normal run shares the settings
and data of the user's installed Spotifast, so always pass `--demo-data`:

On a Mac, `lyrics-fullscreen` only shows the panel, as a window in the background
gets no full screen: use `--demo-show lyrics-fullscreen-view`. MilkDrop builds
there, so leave out `--no-default-features`. Install with
`packaging/macos/bundle.sh target/release/spotifast <app> <version>`, and keep
automatic updates off in Settings: they put upstream's app over ours.

1. In a scratch folder, make `demo/config/plugins/` and link the `404Lyrics` checkout in it
   (`New-Item -ItemType Junction`).
2. Turn it on in `demo/config/plugins.json`: `{"404lyrics": "<fingerprint>"}`.
   The fingerprint is `Permissions::fingerprint` in `src/plugins/manifest.rs`.
   As written there, for hosts `a` and `b` and all permissions, it is the SHA-256
   in hex of `["a", "b"] true true true` (hosts sorted, then playback, lyrics,
   audio).
3. Take pictures and look at each one:

```bash
target/debug/spotifast.exe --demo --demo-data <scratch>/demo --demo-show lyrics --demo-shot <scratch>/panel.png --demo-shot-delay 8000 --demo-size 1300x800
```

Do the same with `--demo-show lyrics-fullscreen`, and with
`--demo-page settings --demo-show settings-plugins`. The log lines with `plugin`
show errors. The lyrics must be drawn by 404Lyrics (its orb is in full screen),
not by Spotifast.

## 5. Finish

1. If a hook moved or something new broke, update the table or the list above.
2. When the checks pass, show the user what changed and ask before committing the
   merge and bringing it to `main` (`git switch main`, then
   `git merge --ff-only update-<version>`).
3. Give the user the release build command. They must quit Spotifast, also from
   the tray, first: Windows cannot replace a program that is running.

```powershell
cargo build --release --no-default-features --features soloist-native-audio -j 4
.\target\release\spotifast.exe
```

4. Report the old and new version, what conflicted, what was checked and what
   was not.

Commit or push only when the user asks, and push only to `origin`, never to
`upstream`. Never push tags: a `v*` tag starts upstream's release workflow. Never
print or commit `.env`, which is in the folder above this one.
