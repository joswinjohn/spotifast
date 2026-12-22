// What a plugin sees: a small part of the web platform, drawn and fetched by
// Spotifast, and the `spotifast` object. Everything reaches the app through
// the `__host` functions of src/plugins/worker.rs, which check permissions;
// nothing here is a security boundary.
(() => {
	"use strict";
	const host = globalThis.__host;
	delete globalThis.__host;

	/* ------------------------------------------------------------ console */

	const show = (value) => {
		if (typeof value === "string") return value;
		if (value instanceof Error) return `${value.name}: ${value.message}\n${value.stack || ""}`;
		try {
			const text = JSON.stringify(value);
			return text === undefined ? String(value) : text;
		} catch {
			return String(value);
		}
	};
	const logger = (level) => (...parts) => host.log(level, parts.map(show).join(" "));
	globalThis.console = {
		debug: logger(0),
		log: logger(1),
		info: logger(1),
		warn: logger(2),
		error: logger(3),
	};

	const guarded = (fn, ...args) => {
		try {
			return fn(...args);
		} catch (error) {
			console.error(error);
			return undefined;
		}
	};

	/* ------------------------------------------------------------- timers */

	const timers = new Map();
	let nextTimer = 1;
	const addTimer = (fn, delay, every, args) => {
		if (typeof fn !== "function") throw new TypeError("a timer needs a function");
		const wait = Math.max(every ? 4 : 0, Number(delay) || 0);
		const id = nextTimer++;
		timers.set(id, { due: host.now() + wait, every: every ? wait : 0, fn, args });
		return id;
	};
	globalThis.setTimeout = (fn, delay, ...args) => addTimer(fn, delay, false, args);
	globalThis.setInterval = (fn, delay, ...args) => addTimer(fn, delay, true, args);
	globalThis.clearTimeout = globalThis.clearInterval = (id) => void timers.delete(id);
	globalThis.queueMicrotask = (fn) => void Promise.resolve().then(fn);
	globalThis.performance = { now: () => host.now() };

	/* ---------------------------------------------------------- web basics */

	class DOMException extends Error {
		constructor(message = "", name = "Error") {
			super(message);
			this.name = name;
		}
	}
	class AbortSignal {
		constructor() {
			this.aborted = false;
			this.reason = undefined;
			this.listeners = new Set();
		}
		addEventListener(type, fn) {
			if (type === "abort") this.listeners.add(fn);
		}
		removeEventListener(type, fn) {
			if (type === "abort") this.listeners.delete(fn);
		}
		throwIfAborted() {
			if (this.aborted) throw this.reason;
		}
	}
	class AbortController {
		constructor() {
			this.signal = new AbortSignal();
		}
		abort(reason) {
			const signal = this.signal;
			if (signal.aborted) return;
			signal.aborted = true;
			signal.reason = reason === undefined ? new DOMException("aborted", "AbortError") : reason;
			for (const fn of [...signal.listeners]) guarded(fn, { type: "abort", target: signal });
			signal.listeners.clear();
		}
	}
	class URLSearchParams {
		constructor(init) {
			this.list = [];
			if (typeof init === "string") {
				const decode = (text) => decodeURIComponent(text.replace(/\+/g, " "));
				for (const pair of init.replace(/^\?/, "").split("&")) {
					if (!pair) continue;
					const at = pair.indexOf("=");
					this.list.push(at < 0 ? [decode(pair), ""] : [decode(pair.slice(0, at)), decode(pair.slice(at + 1))]);
				}
			} else if (init) {
				const pairs = typeof init[Symbol.iterator] === "function" ? init : Object.entries(init);
				for (const [key, value] of pairs) this.append(key, value);
			}
		}
		append(key, value) {
			this.list.push([String(key), String(value)]);
		}
		set(key, value) {
			this.delete(key);
			this.append(key, value);
		}
		delete(key) {
			this.list = this.list.filter(([name]) => name !== String(key));
		}
		get(key) {
			const found = this.list.find(([name]) => name === String(key));
			return found ? found[1] : null;
		}
		has(key) {
			return this.get(key) !== null;
		}
		[Symbol.iterator]() {
			return this.list[Symbol.iterator]();
		}
		toString() {
			return this.list.map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`).join("&");
		}
	}
	Object.assign(globalThis, { DOMException, AbortSignal, AbortController, URLSearchParams });

	/* ---------------------------------------------------- pending requests */

	const pending = new Map();
	let nextRequest = 1;
	const request = (start) =>
		new Promise((resolve, reject) => {
			const id = nextRequest++;
			pending.set(id, { resolve, reject });
			try {
				start(id);
			} catch (error) {
				pending.delete(id);
				reject(error);
			}
		});

	class Response {
		constructor({ status, url, headers }, body) {
			this.status = status;
			this.ok = status >= 200 && status < 300;
			this.url = url;
			this.body = body;
			this.headers = {
				get: (name) => {
					const value = headers[String(name).toLowerCase()];
					return value === undefined ? null : value;
				},
			};
		}
		async text() {
			return this.body;
		}
		async json() {
			return JSON.parse(this.body);
		}
	}

	globalThis.fetch = (url, options = {}) => {
		const { method = "GET", headers = {}, body, signal } = options || {};
		if (signal && signal.aborted) return Promise.reject(signal.reason);
		let started = 0;
		const answer = request((id) => {
			started = id;
			const entries = headers ? (typeof headers[Symbol.iterator] === "function" ? [...headers] : Object.entries(headers)) : [];
			host.fetch(
				id,
				String(url),
				String(method).toUpperCase(),
				JSON.stringify(entries.map(([k, v]) => [String(k), String(v)])),
				body == null ? "" : String(body)
			);
		});
		if (signal) {
			const stop = () => {
				const waiting = pending.get(started);
				if (!waiting) return;
				pending.delete(started);
				host.abort(started);
				waiting.reject(signal.reason);
			};
			signal.addEventListener("abort", stop);
			const done = () => signal.removeEventListener("abort", stop);
			answer.then(done, done);
		}
		return answer;
	};

	/* ------------------------------------------------------------ storage */

	globalThis.localStorage = {
		getItem(key) {
			const value = host.storageGet(String(key));
			return value === undefined ? null : value;
		},
		setItem(key, value) {
			host.storageSet(String(key), String(value));
		},
		removeItem(key) {
			host.storageRemove(String(key));
		},
		clear() {
			for (const key of host.storageKeys()) host.storageRemove(key);
		},
		key(index) {
			const key = host.storageKeys()[index];
			return key === undefined ? null : key;
		},
		get length() {
			return host.storageKeys().length;
		},
	};

	/* ------------------------------------------------------------- images */

	class Image {
		constructor() {
			this.id = 0;
			this.width = this.height = this.naturalWidth = this.naturalHeight = 0;
			this.complete = false;
			this.colors = null;
			this.onload = this.onerror = null;
			this.address = "";
		}
		get src() {
			return this.address;
		}
		set src(url) {
			this.address = String(url);
			const address = this.address;
			request((id) => host.loadImage(id, address)).then(
				(image) => {
					if (this.address !== address) return;
					this.id = image.id;
					this.width = this.naturalWidth = image.width;
					this.height = this.naturalHeight = image.height;
					this.colors = image.colors;
					this.complete = true;
					if (typeof this.onload === "function") guarded(this.onload);
				},
				(error) => {
					if (this.address !== address) return;
					if (typeof this.onerror === "function") guarded(this.onerror, error);
					else console.warn(error);
				}
			);
		}
	}
	globalThis.Image = Image;

	/* ------------------------------------------------------------- canvas */

	const IDENTITY = [1, 0, 0, 1, 0, 0];
	const multiply = (m, n) => [
		m[0] * n[0] + m[2] * n[1],
		m[1] * n[0] + m[3] * n[1],
		m[0] * n[2] + m[2] * n[3],
		m[1] * n[2] + m[3] * n[3],
		m[0] * n[4] + m[2] * n[5] + m[4],
		m[1] * n[4] + m[3] * n[5] + m[5],
	];
	const scaleOf = (m) => Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2]));
	const FONT = /(?:^|\s)(\d{3}|normal|bold)?\s*(\d+(?:\.\d+)?)px/;
	const ALIGN = { left: 0, start: 0, center: 1, right: 2, end: 2 };
	const BASELINE = { top: 0, hanging: 0, middle: 1, alphabetic: 2, ideographic: 3, bottom: 3 };
	const STATE = ["fillStyle", "strokeStyle", "lineWidth", "lineCap", "lineJoin", "globalAlpha", "globalCompositeOperation", "font", "textAlign", "textBaseline", "filter", "matrix", "clipIndex"];

	class Gradient {
		constructor(radial, circle) {
			this.radial = radial;
			this.circle = circle;
			this.offsets = [];
			this.colors = [];
		}
		addColorStop(offset, color) {
			this.offsets.push(Number(offset));
			this.colors.push(String(color));
		}
	}

	class CanvasRenderingContext2D {
		constructor(x = 0, y = 0, scale = 1) {
			this.base = [scale, 0, 0, scale, x, y];
			this.reset();
		}
		reset() {
			this.fillStyle = this.strokeStyle = "#000";
			this.lineWidth = 1;
			this.lineCap = "butt";
			this.lineJoin = "miter";
			this.globalAlpha = 1;
			this.globalCompositeOperation = "source-over";
			this.font = "400 16px sans-serif";
			this.textAlign = "left";
			this.textBaseline = "alphabetic";
			this.filter = "none";
			this.matrix = this.base;
			this.clipIndex = 0;
			this.stack = [];
			this.beginPath();
		}
		save() {
			this.stack.push(STATE.map((key) => this[key]));
		}
		restore() {
			const state = this.stack.pop();
			if (state) STATE.forEach((key, at) => (this[key] = state[at]));
		}

		/* transforms */
		setTransform(a, b, c, d, e, f) {
			this.matrix = multiply(this.base, a === undefined ? IDENTITY : [a, b, c, d, e, f]);
		}
		resetTransform() {
			this.matrix = this.base;
		}
		transform(a, b, c, d, e, f) {
			this.matrix = multiply(this.matrix, [a, b, c, d, e, f]);
		}
		translate(x, y) {
			this.transform(1, 0, 0, 1, x, y);
		}
		scale(x, y) {
			this.transform(x, 0, 0, y === undefined ? x : y, 0, 0);
		}
		rotate(angle) {
			const c = Math.cos(angle);
			const s = Math.sin(angle);
			this.transform(c, s, -s, c, 0, 0);
		}

		/* paths, kept in view coordinates: flat x, y pairs, and for each
		 * subpath where it starts and whether it is closed */
		beginPath() {
			this.points = [];
			this.starts = [];
			this.pen = null;
		}
		put(x, y) {
			const m = this.matrix;
			this.points.push(m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
			this.pen = [x, y];
		}
		moveTo(x, y) {
			this.starts.push(this.points.length / 2, 0);
			this.put(x, y);
		}
		lineTo(x, y) {
			if (!this.pen) this.moveTo(x, y);
			else this.put(x, y);
		}
		closePath() {
			if (this.starts.length) this.starts[this.starts.length - 1] = 1;
			this.pen = null;
		}
		steps(length) {
			return Math.max(2, Math.min(64, Math.ceil(Math.sqrt(length * scaleOf(this.matrix)) * 0.8)));
		}
		quadraticCurveTo(cx, cy, x, y) {
			if (!this.pen) this.moveTo(cx, cy);
			const [sx, sy] = this.pen;
			const n = this.steps(Math.hypot(cx - sx, cy - sy) + Math.hypot(x - cx, y - cy));
			for (let i = 1; i <= n; i++) {
				const t = i / n;
				const u = 1 - t;
				this.put(u * u * sx + 2 * u * t * cx + t * t * x, u * u * sy + 2 * u * t * cy + t * t * y);
			}
		}
		bezierCurveTo(ax, ay, bx, by, x, y) {
			if (!this.pen) this.moveTo(ax, ay);
			const [sx, sy] = this.pen;
			const n = this.steps(Math.hypot(ax - sx, ay - sy) + Math.hypot(bx - ax, by - ay) + Math.hypot(x - bx, y - by));
			for (let i = 1; i <= n; i++) {
				const t = i / n;
				const u = 1 - t;
				const [a, b, c, d] = [u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t];
				this.put(a * sx + b * ax + c * bx + d * x, a * sy + b * ay + c * by + d * y);
			}
		}
		arc(x, y, r, from, to, back = false) {
			const full = Math.PI * 2;
			let sweep = to - from;
			if (Math.abs(sweep) >= full) sweep = back ? -full : full;
			else if (!back && sweep < 0) sweep += full;
			else if (back && sweep > 0) sweep -= full;
			const n = Math.max(8, Math.min(96, Math.ceil(Math.sqrt(r * scaleOf(this.matrix)) * Math.abs(sweep) * 1.1)));
			const whole = Math.abs(sweep) >= full - 1e-6;
			for (let i = 0; i < (whole ? n : n + 1); i++) {
				const a = from + (sweep * i) / n;
				this.lineTo(x + Math.cos(a) * r, y + Math.sin(a) * r);
			}
			if (whole) this.starts[this.starts.length - 1] = 1;
		}
		arcTo(x1, y1, x2, y2, r) {
			if (!this.pen) this.moveTo(x1, y1);
			const [x0, y0] = this.pen;
			const ax = x0 - x1;
			const ay = y0 - y1;
			const bx = x2 - x1;
			const by = y2 - y1;
			const la = Math.hypot(ax, ay);
			const lb = Math.hypot(bx, by);
			const cross = ax * by - ay * bx;
			if (!la || !lb || !r || Math.abs(cross) < 1e-9) return this.lineTo(x1, y1);
			const half = Math.acos(Math.max(-1, Math.min(1, (ax * bx + ay * by) / (la * lb)))) / 2;
			const along = r / Math.tan(half);
			const px = x1 + (ax / la) * along;
			const py = y1 + (ay / la) * along;
			const qx = x1 + (bx / lb) * along;
			const qy = y1 + (by / lb) * along;
			const middle = Math.hypot(ax / la + bx / lb, ay / la + by / lb);
			const reach = r / Math.sin(half);
			const cx = x1 + ((ax / la + bx / lb) / middle) * reach;
			const cy = y1 + ((ay / la + by / lb) / middle) * reach;
			this.lineTo(px, py);
			this.arc(cx, cy, r, Math.atan2(py - cy, px - cx), Math.atan2(qy - cy, qx - cx), cross > 0);
		}
		rect(x, y, w, h) {
			this.moveTo(x, y);
			this.lineTo(x + w, y);
			this.lineTo(x + w, y + h);
			this.lineTo(x, y + h);
			this.closePath();
		}
		roundRect(x, y, w, h, radius = 0) {
			const r = Math.max(0, Math.min(Number(radius) || 0, w / 2, h / 2));
			if (!r) return this.rect(x, y, w, h);
			const q = Math.PI / 2;
			this.moveTo(x + r, y);
			this.arc(x + w - r, y + r, r, -q, 0);
			this.arc(x + w - r, y + h - r, r, 0, q);
			this.arc(x + r, y + h - r, r, q, 2 * q);
			this.arc(x + r, y + r, r, 2 * q, 3 * q);
			this.closePath();
		}

		/* painting */
		paintOf(style) {
			if (!(style instanceof Gradient)) return String(style);
			const m = this.matrix;
			const at = (x, y) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
			const [x0, y0, r0, x1, y1, r1] = style.circle;
			const k = scaleOf(m);
			return { radial: style.radial, circle: [...at(x0, y0), r0 * k, ...at(x1, y1), r1 * k], offsets: style.offsets, colors: style.colors };
		}
		mix() {
			return [Math.max(0, Math.min(1, this.globalAlpha)), this.globalCompositeOperation === "lighter" ? 1 : 0, this.clipIndex];
		}
		fill() {
			host.fill(this.points, this.starts, this.paintOf(this.fillStyle), this.mix());
		}
		stroke() {
			host.stroke(this.points, this.starts, this.paintOf(this.strokeStyle), [...this.mix(), this.lineWidth * scaleOf(this.matrix)]);
		}
		aside(draw) {
			const { points, starts, pen } = this;
			this.beginPath();
			draw();
			Object.assign(this, { points, starts, pen });
		}
		fillRect(x, y, w, h) {
			this.aside(() => {
				this.rect(x, y, w, h);
				this.fill();
			});
		}
		strokeRect(x, y, w, h) {
			this.aside(() => {
				this.rect(x, y, w, h);
				this.stroke();
			});
		}
		// Every frame starts empty, so there is never anything to clear.
		clearRect() {}
		clip() {
			this.clipIndex = host.clip(this.points, this.clipIndex);
		}
		createLinearGradient(x0, y0, x1, y1) {
			return new Gradient(false, [x0, y0, 0, x1, y1, 0]);
		}
		createRadialGradient(x0, y0, r0, x1, y1, r1) {
			return new Gradient(true, [x0, y0, r0, x1, y1, r1]);
		}
		drawImage(image, ...box) {
			if (!image || !image.id) return;
			let [sx, sy, sw, sh] = [0, 0, image.width, image.height];
			let x, y, w, h;
			if (box.length >= 8) [sx, sy, sw, sh, x, y, w, h] = box;
			else [x, y, w = image.width, h = image.height] = box;
			const m = multiply(this.matrix, [w, 0, 0, h, x, y]);
			const uv = [sx / image.width, sy / image.height, (sx + sw) / image.width, (sy + sh) / image.height];
			const read = (name, fallback) => {
				const found = new RegExp(`${name}\\(([\\d.]+)(px|%)?\\)`).exec(this.filter);
				return found ? Number(found[1]) / (found[2] === "%" ? 100 : 1) : fallback;
			};
			const filter = this.filter === "none" ? [0, 1, 1] : [read("blur", 0), read("saturate", 1), read("brightness", 1)];
			host.image(image.id, [...m, ...uv], [...this.mix(), ...filter]);
		}

		/* text */
		fontOf() {
			const [, weight, size] = FONT.exec(this.font) || [];
			return [Number(size) || 16, weight === "bold" ? 700 : Number(weight) || 400];
		}
		/** `width` is an extension: wrap to that many units. */
		measureText(text, width = 0) {
			const [size, weight] = this.fontOf();
			const [w, h, rows] = host.measure(String(text), size, weight, width);
			return { width: w, height: h, rows };
		}
		fillText(text, x, y) {
			this.paintText(text, x, y, 0);
		}
		/** An extension: wrapped text, `y` at the top of the first line. */
		fillParagraph(text, x, y, width) {
			this.paintText(text, x, y, width);
		}
		paintText(text, x, y, wrap) {
			const m = this.matrix;
			const [size, weight] = this.fontOf();
			const at = [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
			const place = [ALIGN[this.textAlign] || 0, wrap ? 0 : (BASELINE[this.textBaseline] ?? 2)];
			host.text(String(text), this.paintOf(this.fillStyle), [...this.mix(), ...at, size, weight, ...place, wrap, scaleOf(m)]);
		}
		/** An extension: one of Spotifast's icons, centred on a point. */
		drawIcon(name, x, y, size) {
			const m = this.matrix;
			host.icon(String(name), this.paintOf(this.fillStyle), [...this.mix(), m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5], size * scaleOf(m)]);
		}
		/** A part of the view that can be clicked, reached with Tab and read by
		 * screen readers. A click arrives as the `click` event. */
		addHitRegion({ id, label = "", x, y, width, height }) {
			const m = this.matrix;
			const k = scaleOf(m);
			host.hit(String(id), String(label), [this.clipIndex, m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5], width * k, height * k]);
		}
	}
	globalThis.CanvasRenderingContext2D = CanvasRenderingContext2D;

	/* ---------------------------------------------------------- spotifast */

	const listeners = new Map();
	const emit = (name, value) => {
		for (const fn of [...(listeners.get(name) || [])]) guarded(fn, value);
	};
	let track = null;
	let painter = null;
	let lyricsWaiting = [];
	const settleLyrics = (uri, lyrics) => {
		const waiting = lyricsWaiting;
		lyricsWaiting = waiting.filter((entry) => uri !== null && entry.uri !== uri);
		for (const entry of waiting) if (uri === null || entry.uri === uri) entry.resolve(lyrics);
	};
	const context = new CanvasRenderingContext2D();

	globalThis.spotifast = Object.freeze({
		apiVersion: 1,
		locale: host.locale,
		on(name, fn) {
			if (!listeners.has(name)) listeners.set(name, new Set());
			listeners.get(name).add(fn);
			return () => listeners.get(name).delete(fn);
		},
		player: Object.freeze({
			get track() {
				return track;
			},
			get playing() {
				return host.playing();
			},
			get positionMs() {
				return host.position();
			},
			seek: (ms) => host.control("seek", Math.max(0, Math.round(Number(ms) || 0))),
			play: () => host.control("play", 0),
			pause: () => host.control("pause", 0),
			next: () => host.control("next", 0),
			previous: () => host.control("previous", 0),
		}),
		lyrics: Object.freeze({
			/** The playing track's lyrics as Spotifast finds them, or null. */
			get() {
				if (!track) return Promise.resolve(null);
				const { uri } = track;
				host.wantLyrics();
				return new Promise((resolve) => lyricsWaiting.push({ uri, resolve }));
			},
		}),
		audio: Object.freeze({
			/** 75 bands from low to high, 0 to 1, or null while no sound from
			 * this computer can be seen. */
			spectrum: () => host.spectrum() ?? null,
		}),
		settings: Object.freeze({
			get: (key) => JSON.parse(host.settingGet(String(key)) ?? "null"),
			set: (key, value) => host.settingSet(String(key), JSON.stringify(value)),
		}),
		view: Object.freeze({
			context,
			/** `fn(context, frame)` draws the view. Return true to be asked
			 * again for the next frame. */
			onFrame(fn) {
				painter = fn;
				host.invalidate();
			},
			invalidate: () => host.invalidate(),
		}),
		ui: Object.freeze({
			toast: (text) => host.toast(String(text)),
			setFullscreen: (on) => host.fullscreen(!!on),
			openSettings: () => host.openSettings(),
			/** Draws an image of its own and copies it or saves it to the
			 * Downloads folder. Only answers right after a click. */
			exportImage({ width, height, draw, name = "image", to = "save" }) {
				return request((id) => {
					host.beginExport(width, height);
					try {
						draw(new CanvasRenderingContext2D());
					} finally {
						host.endExport(id, String(name), to === "copy");
					}
				});
			},
		}),
	});

	/* ----------------------------------------------- calls from the worker */

	return {
		event(name, json) {
			const value = JSON.parse(json);
			if (name === "track") {
				track = value && Object.freeze(value);
				for (const entry of lyricsWaiting) if (!track || entry.uri !== track.uri) entry.resolve(null);
				lyricsWaiting = lyricsWaiting.filter((entry) => track && entry.uri === track.uri);
			}
			if (name === "lyrics") return settleLyrics(value.uri, value.lyrics);
			emit(name, value);
		},
		settle(id, ok, json, body) {
			const waiting = pending.get(id);
			if (!waiting) return;
			pending.delete(id);
			if (!ok) return waiting.reject(new Error(json));
			const value = JSON.parse(json);
			waiting.resolve(body === undefined || body === null ? value : new Response(value, body));
		},
		timers() {
			const now = host.now();
			for (const [id, timer] of [...timers]) {
				if (timer.due > now || !timers.has(id)) continue;
				if (timer.every) timer.due = now + timer.every;
				else timers.delete(id);
				guarded(timer.fn, ...timer.args);
			}
			let next = Infinity;
			for (const timer of timers.values()) next = Math.min(next, timer.due);
			return Number.isFinite(next) ? Math.max(0, next - host.now()) : -1;
		},
		frame(json) {
			if (!painter) return false;
			context.reset();
			return painter(context, JSON.parse(json)) === true;
		},
	};
})();
