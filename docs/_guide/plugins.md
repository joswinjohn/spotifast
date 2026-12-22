---
title: Plugins
description: Add plugins to Spotifast, see what they are allowed to do, and write your own in JavaScript.
nav_order: 6
---

A plugin replaces Spotifast's lyrics view with one of its own: the lyrics panel
and full screen lyrics. Plugins are written in JavaScript and drawn by
Spotifast itself, without a browser engine.

## Add a plugin

1. Open **Settings**, find **Plugins**, and click **Open folder**.
2. Put the plugin's folder in there, so that
   `plugins/<any name>/spotifast-plugin.json` exists. A link to a folder works
   too.
3. Click **Refresh** and turn the plugin on.

A plugin is off until you turn it on. Its row says what it may do: which web
addresses it connects to, and whether it controls playback, reads the playing
song's lyrics or sees the sound being played. It can do nothing beyond that
list. When an update asks for more, the plugin is off until you turn it on
again.

A plugin runs its author's code, and one that may read your lyrics and connect
to a server can send that server what you listen to. Turn on only plugins you
trust. No plugin is given your Spotify sign-in, your files or your account.

A plugin that fails or stops answering is stopped, its row says why, and the
built-in lyrics come back. **Refresh** starts it again.

If several plugins draw lyrics, the one whose `id` comes first in the alphabet
does.

## Write a plugin

A plugin is a folder with a `spotifast-plugin.json` and its scripts:

```json
{
  "id": "big-words",
  "name": "Big Words",
  "version": "1.0.0",
  "description": "The line being sung, and nothing else.",
  "author": "You",
  "api": 1,
  "scripts": ["main.js"],
  "permissions": { "lyrics": true },
  "surfaces": ["lyrics"],
  "settings": [
    { "key": "shout", "title": "Capitals", "type": "toggle", "default": false }
  ]
}
```

```js
let lyrics = null;

spotifast.on("track", async (track) => {
  lyrics = null;
  lyrics = await spotifast.lyrics.get();
  spotifast.view.invalidate();
});

spotifast.view.onFrame((c, frame) => {
  const at = spotifast.player.positionMs;
  const line = lyrics && lyrics.lines.findLast((line) => line.startMs <= at);
  let text = line ? line.text : "♪";
  if (spotifast.settings.get("shout")) text = text.toUpperCase();
  c.fillStyle = "#101014";
  c.fillRect(0, 0, frame.width, frame.height);
  c.fillStyle = frame.accent;
  c.font = "700 32px sans-serif";
  c.textAlign = "center";
  c.fillParagraph(text, 16, frame.height * 0.4, frame.width - 32);
  return spotifast.player.playing;
});
```

### The manifest

| Field | Meaning |
| --- | --- |
| `id` | Lower-case letters, digits and hyphens. Names the plugin's saved data, so keep it |
| `name`, `version` | Shown in Settings, with the optional `description` and `author` |
| `api` | The version of this interface: `1` |
| `scripts` | Files in the plugin's folder, run in this order in one shared scope, as classic scripts |
| `permissions.network` | Host names the plugin may ask over HTTPS. `*.example.com` covers subdomains only |
| `permissions.playback` | Seek, play, pause and skip |
| `permissions.lyrics` | The playing song's lyrics |
| `permissions.audio` | The spectrum of what this computer plays |
| `surfaces` | `["lyrics"]` |
| `settings` | Rows in Settings: `toggle`, `select` (with `options` as `[value, name]` pairs), `range` (with `min` and `max`) and `button`. Each has a `key`, a `title`, an optional `description` and, except a button, a `default` |

### `spotifast`

| Member | What it does |
| --- | --- |
| `on(event, fn)` | Listens, and returns a function that stops listening |
| `player.track` | `{ uri, id, title, artists, album, artUrl, durationMs, episode }`, or `null` |
| `player.playing`, `player.positionMs` | The playback clock, exact at any moment |
| `player.seek(ms)`, `play()`, `pause()`, `next()`, `previous()` | Needs `playback` |
| `lyrics.get()` | A promise of `{ synced, instrumental, lines: [{ startMs, text }] }`, or `null`. Needs `lyrics` |
| `audio.spectrum()` | 75 levels from 0 to 1, low to high, or `null` in silence or while another device plays. Needs `audio` |
| `settings.get(key)`, `settings.set(key, value)` | The plugin's own settings |
| `view.onFrame(fn)` | `fn(context, frame)` draws the view. Return `true` to be called again for the next frame |
| `view.invalidate()` | Asks for a new frame |
| `ui.toast(text)`, `ui.openSettings()`, `ui.setFullscreen(on)` | Entering full screen only works after a click |
| `ui.exportImage({ width, height, draw, name, to })` | Draws a picture up to 2400 by 2400 and copies it (`to: "copy"`) or saves it as a PNG in Downloads (`to: "save"`). Only works after a click |
| `locale` | The interface language, such as `en` |

| Event | Sent with |
| --- | --- |
| `track` | The new track, or `null`. Also sent once at the start |
| `playback` | `{ playing }` |
| `seek` | `{ positionMs }` |
| `setting` | `{ key, value }`, after any change |
| `action` | `{ key }`, for a `button` setting |
| `click` | `{ id }` of a hit region, or `{ id: null, x, y }` |
| `scroll` | `{ x, y }`, positive to the right and down |

`frame` has `width`, `height`, `mode` (`"panel"` or `"fullscreen"`), `pointer`
(`{ x, y }` or `null`), `hovered` (a hit region's id or `null`),
`reducedMotion`, `dark`, `accent` and `text`. Respect `reducedMotion`: draw the
end of an animation instead of the way there.

### Drawing

The context has the usual canvas methods: paths, `arc`, `arcTo`, curves,
`rect`, `roundRect`, `fill`, `stroke`, `clip`, transforms, `save` and
`restore`, linear and radial gradients, `drawImage`, `fillText`, `measureText`,
`globalAlpha`, `globalCompositeOperation` (`"source-over"` or `"lighter"`) and,
for images, `filter` with `blur`, `saturate` and `brightness`. Every frame
starts empty. Of `font`, the weight and size count; the typeface is
Spotifast's.

It adds:

- `fillParagraph(text, x, y, width)` draws wrapped text from its top, and
  `measureText(text, width)` also returns its `height`.
- `drawIcon(name, x, y, size)` draws one of Spotifast's icons around a point:
  `alert`, `check`, `copy`, `expand`, `eye`, `eye-off`, `globe`, `heart`,
  `info`, `mic`, `minus`, `music`, `next`, `pause`, `play`, `plus`, `previous`,
  `refresh`, `search`, `settings`, `share`, `shrink`, `sparkles`, `square`, `x`.
- `addHitRegion({ id, label, x, y, width, height })` makes a place to click.
  Tab reaches it, and a screen reader says its `label`.

Not there: shadows, blurred text, dashes, gradients on strokes and text (a
colour from the middle of the gradient is used), and clips that are neither a
rectangle nor convex (the box around them is used).

### The rest

`fetch`, `AbortController`, `URLSearchParams`, `Image`, `localStorage` (5 MB),
`setTimeout`, `setInterval`, `performance.now` and `console` work as on the
web, with these limits: `fetch` takes text up to 4 MB, 16 requests run at once,
and a redirect to a host that is not on the list fails. An `Image` also has
`colors`, `{ vibrant, average }`, once loaded. Spotify's covers and
`player.track.artUrl` need no permission. `console` writes to
[Spotifast's log](/settings-and-files/).

There is no DOM, no `import` and no access to files. A plugin has 96 MB of
memory and must hand back control within a second, or it is stopped.
