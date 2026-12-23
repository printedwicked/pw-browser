// ---- films and sound: Windows' engine does the playing (media.rs), these are its handles

class TimeRanges {
  #r;
  constructor(r) { this.#r = r; }
  get length() { return this.#r.length / 2; }
  start(i) { if (!(i >= 0 && i < this.length)) throw new DOMException('The index is out of range.', 'IndexSizeError'); return this.#r[i * 2]; }
  end(i) { if (!(i >= 0 && i < this.length)) throw new DOMException('The index is out of range.', 'IndexSizeError'); return this.#r[i * 2 + 1]; }
}
class MediaError { constructor(code, message) { this.code = code; this.message = message; } }
['MEDIA_ERR_ABORTED', 'MEDIA_ERR_NETWORK', 'MEDIA_ERR_DECODE', 'MEDIA_ERR_SRC_NOT_SUPPORTED'].forEach((k, i) => { MediaError[k] = MediaError.prototype[k] = i + 1; });
class TextTrackCue extends EventTarget { constructor(a, b, t) { super(); this.startTime = a; this.endTime = b; this.text = t; this.id = ''; } }
class VTTCue extends TextTrackCue { getCueAsHTML() { const f = document.createDocumentFragment(); f.append(S(this.text).replace(/<[^>]*>/g, '')); return f; } }
class TextTrack extends EventTarget {
  constructor(kind, label, language) { super(); this.kind = kind; this.label = label; this.language = language; this.mode = 'disabled'; this.id = ''; this.cues = []; this.activeCues = []; }
  addCue(c) { this.cues.push(c); }
  removeCue(c) { const i = this.cues.indexOf(c); if (i >= 0) this.cues.splice(i, 1); }
}
class TextTrackList extends EventTarget { get length() { return this._l.length; } [Symbol.iterator]() { return this._l[Symbol.iterator](); } getTrackById(id) { return this._l.find((t) => t.id === id) ?? null; } }
const trackList = () => { const l = new TextTrackList(); hide(l, { _l: [] }); return l; };

// The engine's own numbers for what happened.
const FILM = { 1: 'loadstart', 2: 'progress', 3: 'suspend', 4: 'abort', 6: 'emptied', 7: 'stalled', 8: 'play', 9: 'pause', 10: 'loadedmetadata', 11: 'loadeddata', 12: 'waiting', 13: 'playing', 14: 'canplay', 15: 'canplaythrough', 16: 'seeking', 17: 'seeked', 18: 'timeupdate', 19: 'ended', 20: 'ratechange', 21: 'durationchange', 22: 'volumechange' };
// Listening for one of these means the page wants the film looked at.
const KEEN = new Set(['loadedmetadata', 'loadeddata', 'canplay', 'canplaythrough', 'durationchange']);
const STREAM = /^(application\/(vnd\.apple\.mpegurl|x-mpegurl)|audio\/(x-)?mpegurl)/i;
// Has the person done anything on this page yet? Until then, nothing may make a noise.
let acted = false;

const HTMLMediaElement = make('HTMLMediaElement', '', class extends HTMLElement {
  // What it should play: a feed, its own address, or the first of its sources that can be played.
  _pick() {
    if (this._ob) return this._ob;
    if (this.hasAttribute('src')) return this.src ? { src: this.src } : null;
    const l = [...this.children].filter((c) => c.localName === 'source' && c.src).slice(this._nth);
    const c = l.find((c) => !c.type || this.canPlayType(c.type));
    return c ? { src: c.src, from: c } : null;
  }
  // Get going, unless it is already.
  _open() {
    if (this._on) return true;
    const p = this._pick();
    if (!p) return false;
    const feed = p instanceof MediaSource ? p : blobs.get(p.src);
    let n = 0;
    if (feed instanceof MediaSource) { if (!feed._e) n = $.filmOpen(this[ID], null); if (n) { feed._e = this; this._ms = feed; } } else if (!feed) n = $.filmOpen(this[ID], p.src);
    this._from = p.from ?? null;
    this.error = null; this._cur = p.src ?? '';
    if (!n) { queueMicrotask(() => this._fail(4, 'This browser has nothing to play that with.')); return true; }
    this._on = n; this._meta = false;
    $.film(this[ID], 'loud', this._vol); $.film(this[ID], 'mute', this.muted ? 1 : 0); $.film(this[ID], 'loop', this.loop ? 1 : 0);
    if (this._rate !== 1) $.film(this[ID], 'rate', this._rate);
    if (this._at) { const t = this._at; this._at = 0; this._goto = t; }
    if ($.attr(this[ID], '#film') !== 'live') $.setAttr(this[ID], '#film', 'own');
    return true;
  }
  _close() {
    if (this._ms) { const m = this._ms; this._ms = null; m._e = null; m._shut(); }
    if (this._on) { $.filmClose(this[ID]); this._on = 0; $.setAttr(this[ID], '#film', null); fire(this, new Event('emptied')); }
    this._stop('AbortError', 'The play() request was interrupted by a new load request.');
  }
  _stop(name, why) { const l = this._plays; this._plays = []; for (const p of l) p[1](new DOMException(why, name)); }
  _fail(code, why) {
    // The next of its sources, if there is one.
    if (this._from && !this._meta) {
      const all = [...this.children].filter((c) => c.localName === 'source' && c.src);
      fire(this._from, new Event('error'));
      this._nth = all.indexOf(this._from) + 1;
      if (this._nth > 0 && this._nth < all.length) { const go = this._plays; this._plays = []; if (this._on) { $.filmClose(this[ID]); this._on = 0; } if (this._open()) { this._plays = go; if (go.length) $.film(this[ID], 'play'); return; } }
    }
    this.error = new MediaError(code, why);
    fire(this, new Event('error'));
    this._stop(code === 4 ? 'NotSupportedError' : 'AbortError', code === 4 ? 'The element has no supported sources.' : why);
  }
  // Something new to play. Pages set several things in a row, so it waits for the end of their turn.
  _new() { this._close(); this._nth = 0; this._want = true; queueMicrotask(() => { if (!this._want) return; this._want = false; if (this.preload !== 'none' || this.autoplay || this._plays.length) this._open(); if (this._plays.length || this.autoplay && (this.muted || acted)) $.film(this[ID], 'play'); }); }
  // Its place on the page says to start by itself; only a silent one may.
  _auto() { if (this.autoplay && !this._want && (this.muted || acted) && this.paused && this._pick()) { if (this._open() && this._on) $.film(this[ID], 'play'); } }
  _news(what, x) {
    if (what >= 3000) { this._ms?.sourceBuffers._l.find((b) => b._i === ((what - 3000) / 10 | 0))?._news(what % 10, x); return; }
    if (what > 2000) { this._ms?._news(what - 2000); return; }
    if (what === 5) { this._fail(x || 4, 'The film could not be played.'); return; }
    const type = FILM[what];
    if (!type) return;
    if (what === 10) { this._meta = true; const w = this.videoWidth, h = this.videoHeight; if (w) $.filmSize(this[ID], w, h); if (this._goto) { $.film(this[ID], 'seek', this._goto); this._goto = 0; } }
    if ((what === 13 || what === 17 || what === 11 && !this.hasAttribute('poster')) && this.videoWidth && $.attr(this[ID], '#film') === 'own') $.setAttr(this[ID], '#film', 'live');
    if (what === 13 || what === 8) { const l = what === 13 ? this._plays : []; if (what === 13) this._plays = []; for (const p of l) p[0](); }
    if (what === 18 && this._fr?.length) this._frames();
    fire(this, new Event(type));
    if (what === 10 && this.videoWidth) fire(this, new Event('resize'));
  }
  addEventListener(t, f, o) { super.addEventListener(t, f, o); if (KEEN.has(t) && !this._on && !this._want && this.isConnected && this.preload !== 'none') this._open(); }
  get _live() { return !!this._on; }
  get src() { const v = this.getAttribute('src'); return v === null ? '' : /^blob:/i.test(v) ? v : $.join($.base(), v); }
  set src(v) { this.setAttribute('src', v); }
  get currentSrc() { return this._cur ?? ''; }
  get srcObject() { return this._ob ?? null; }
  set srcObject(v) { if (v !== null && !(v instanceof MediaSource)) throw new TypeError("Failed to set the 'srcObject' property on 'HTMLMediaElement': only a MediaSource can be played."); this._ob = v; this._new(); }
  get paused() { return this._live ? !!$.film(this[ID], 'paused') : !this._plays.length; }
  get ended() { return this._live && !!$.film(this[ID], 'ended'); }
  get seeking() { return this._live && !!$.film(this[ID], 'seeking'); }
  get duration() { if (!this._live) return NaN; if (this._ms) return this._ms.duration; const d = $.film(this[ID], 'length'); return d; }
  get readyState() { return this._live ? $.film(this[ID], 'ready') : 0; }
  get networkState() { return this._live ? $.film(this[ID], 'network') : this.error ? 3 : 0; }
  get buffered() { return new TimeRanges(this._live ? $.filmRanges(this[ID], -1) : []); }
  get seekable() { return new TimeRanges(this._live ? $.filmRanges(this[ID], -2) : []); }
  get played() { return new TimeRanges(this._live ? $.filmRanges(this[ID], -3) : []); }
  get currentTime() { return this._goto || (this._live ? Math.max(0, $.film(this[ID], 'time')) : this._at); }
  set currentTime(v) { v = +v; if (!Number.isFinite(v)) throw new TypeError("Failed to set the 'currentTime' property on 'HTMLMediaElement': The provided double value is non-finite."); v = Math.max(0, v); if (this._live && this._meta) $.film(this[ID], 'seek', v); else if (this._live) this._goto = v; else this._at = v; }
  fastSeek(t) { this.currentTime = t; }
  get volume() { return this._vol; }
  set volume(v) { v = +v; if (!(v >= 0 && v <= 1)) throw new DOMException(`The volume provided (${v}) is outside the range [0, 1].`, 'IndexSizeError'); this._vol = v; if (this._live) $.film(this[ID], 'loud', v); else soon(this, 'volumechange'); }
  get muted() { return this._mu ?? this.hasAttribute('muted'); }
  set muted(v) { this._mu = !!v; if (this._live) $.film(this[ID], 'mute', v ? 1 : 0); else soon(this, 'volumechange'); }
  get defaultMuted() { return this.hasAttribute('muted'); }
  set defaultMuted(v) { this.toggleAttribute('muted', !!v); }
  get playbackRate() { return this._rate; }
  set playbackRate(v) { this._rate = +v; if (this._live) $.film(this[ID], 'rate', +v); else soon(this, 'ratechange'); }
  get loop() { return this.hasAttribute('loop'); }
  set loop(v) { this.toggleAttribute('loop', !!v); if (this._live) $.film(this[ID], 'loop', v ? 1 : 0); }
  get textTracks() { return (this._tt ??= trackList()); }
  get audioTracks() { return (this._at_ ??= trackList()); }
  get videoTracks() { return (this._vt ??= trackList()); }
  addTextTrack(kind, label = '', language = '') { const t = new TextTrack(kind, label, language), l = this.textTracks; l[l._l.length] = t; l._l.push(t); return t; }
  play() {
    if (!this.muted && this._vol > 0 && !acted) return Promise.reject(new DOMException("play() failed because the user didn't interact with the document first.", 'NotAllowedError'));
    return new Promise((y, n) => {
      if (this._live && !$.film(this[ID], 'paused') && $.film(this[ID], 'ready') >= 3) { y(); return; }
      this._plays.push([y, n]);
      if (this._want) return;
      if (this._open() && this._on) $.film(this[ID], 'play');
    });
  }
  pause() { if (this._live) $.film(this[ID], 'pause'); this._stop('AbortError', 'The play() request was interrupted by a call to pause().'); }
  load() { this._new(); }
  canPlayType(t) { t = S(t).trim(); if (STREAM.test(t)) return 'maybe'; if (/^application\/dash/i.test(t) || !$.filmPlayable(t)) return ''; return /codecs/i.test(t) ? 'probably' : 'maybe'; }
  setSinkId() { return Promise.resolve(); }
  captureStream() { throw new DOMException('Not supported', 'NotSupportedError'); }
  setMediaKeys() { return Promise.reject(new DOMException('Copy-protected films are not supported.', 'NotSupportedError')); }
}, { autoplay: 'b', controls: 'b', preload: ['s', 'preload', 'metadata'], crossOrigin: 's' });
hide(HTMLMediaElement.prototype, { _on: 0, _want: false, _meta: false, _nth: 0, _at: 0, _goto: 0, _vol: 1, _rate: 1, _mu: undefined, _ms: null, _ob: null, _from: null, _cur: '', _tt: undefined, _at_: undefined, _vt: undefined, _fr: undefined, error: null, defaultPlaybackRate: 1, preservesPitch: true, sinkId: '', mediaKeys: null, remote: undefined });
dp(HTMLMediaElement.prototype, '_plays', { configurable: true, get() { const l = []; dp(this, '_plays', { value: l, writable: true, configurable: true }); return l; }, set(v) { dp(this, '_plays', { value: v, writable: true, configurable: true }); } });
['HAVE_NOTHING', 'HAVE_METADATA', 'HAVE_CURRENT_DATA', 'HAVE_FUTURE_DATA', 'HAVE_ENOUGH_DATA'].forEach((k, i) => { HTMLMediaElement[k] = i; hide(HTMLMediaElement.prototype, { [k]: i }); });
['NETWORK_EMPTY', 'NETWORK_IDLE', 'NETWORK_LOADING', 'NETWORK_NO_SOURCE'].forEach((k, i) => { HTMLMediaElement[k] = i; hide(HTMLMediaElement.prototype, { [k]: i }); });
let frameCalls = 0;
make('HTMLVideoElement', 'video', class extends HTMLMediaElement {
  get videoWidth() { return this._live ? $.film(this[ID], 'width') : 0; }
  get videoHeight() { return this._live ? $.film(this[ID], 'height') : 0; }
  getVideoPlaybackQuality() { return { totalVideoFrames: Math.round(this.currentTime * 30), droppedVideoFrames: 0, corruptedVideoFrames: 0, creationTime: performance.now() }; }
  requestVideoFrameCallback(f) { const id = ++frameCalls, tick = () => { if (!this._fr?.includes(id)) return; const t = this.currentTime; if (this.paused || t === this._ft) { setTimeout(tick, 15); return; } this._ft = t; this._fr = this._fr.filter((x) => x !== id); const now = performance.now(); guard(() => f(now, { mediaTime: t, presentationTime: now, expectedDisplayTime: now, width: this.videoWidth, height: this.videoHeight, presentedFrames: Math.round(t * 30) })); }; (this._fr ??= []).push(id); setTimeout(tick, 15); return id; }
  cancelVideoFrameCallback(id) { this._fr = this._fr?.filter((x) => x !== id); }
  _frames() {}
  requestPictureInPicture() { return Promise.reject(new DOMException('Not supported', 'NotSupportedError')); }
  get webkitDecodedFrameCount() { return Math.round(this.currentTime * 30); }
  get webkitDroppedFrameCount() { return 0; }
}, { width: 'n', height: 'n', poster: 'u', playsInline: 'b', disablePictureInPicture: 'b' });
make('HTMLAudioElement', 'audio', class extends HTMLMediaElement {});

class SourceBufferList extends EventTarget { get length() { return this._l.length; } [Symbol.iterator]() { return this._l[Symbol.iterator](); } _set(l, type) { for (let i = 0; i < Math.max(l.length, this._l.length); i++) if (i < l.length) this[i] = l[i]; else delete this[i]; this._l = l; soon(this, type); } }
const bufferList = () => { const l = new SourceBufferList(); hide(l, { _l: [] }); return l; };
const wrong = (t) => { throw new DOMException(t, 'InvalidStateError'); };
class SourceBuffer extends EventTarget {
  constructor(ms, i) { super(); hide(this, { _m: ms, _i: i, _turn: 0, _shift: 0, _a: 0, _z: Infinity, _mode: 'segments' }); this.updating = false; this.audioTracks = trackList(); this.videoTracks = trackList(); this.textTracks = trackList(); }
  get _n() { return this._m?._e?.[ID]; }
  _ready() { if (!this._m) wrong('This SourceBuffer has been removed from the parent media source.'); if (this.updating) wrong('This SourceBuffer is still processing an append or remove operation.'); if (this._n === undefined) wrong('The media source is closed.'); }
  get buffered() { if (!this._m) wrong('This SourceBuffer has been removed from the parent media source.'); return new TimeRanges(this._n === undefined ? [] : $.filmRanges(this._n, this._i)); }
  get timestampOffset() { return this._shift; }
  set timestampOffset(v) { this._ready(); this._m._wake(); this._shift = +v; $.film(this._n, 'shift', this._i, +v); }
  get appendWindowStart() { return this._a; }
  set appendWindowStart(v) { this._ready(); this._a = +v; $.film(this._n, 'from', this._i, +v); }
  get appendWindowEnd() { return this._z; }
  set appendWindowEnd(v) { this._ready(); this._z = +v; $.film(this._n, 'to', this._i, +v); }
  get mode() { return this._mode; }
  set mode(v) { this._ready(); if (v !== 'segments' && v !== 'sequence') return; this._mode = v; $.film(this._n, 'order', this._i, v === 'sequence' ? 1 : 0); }
  appendBuffer(b) {
    this._ready();
    if (!(b instanceof ArrayBuffer || ArrayBuffer.isView(b))) throw new TypeError("Failed to execute 'appendBuffer' on 'SourceBuffer': parameter 1 is not of type 'ArrayBuffer'.");
    this._m._wake();
    const t = $.filmAppend(this._n, this._i, b);
    if (!t) throw new DOMException('The SourceBuffer is full, and cannot free space to append additional buffers.', 'QuotaExceededError');
    this._busy(t);
  }
  _busy(t) { this._turn = t; this.updating = true; soon(this, 'updatestart'); }
  remove(a, z) {
    this._ready();
    if (!(a >= 0) || !(z > a)) throw new TypeError("Failed to execute 'remove' on 'SourceBuffer': the range is not valid.");
    this._m._wake();
    const t = $.film(this._n, 'remove', this._i, +a, z === Infinity ? 1e9 : +z);
    if (t) this._busy(t); else { this._busy(-1); setTimeout(() => this._news(4, -1)); }
  }
  abort() {
    if (!this._m) wrong('This SourceBuffer has been removed from the parent media source.');
    if (this._m.readyState !== 'open') wrong("The parent media source is not in the 'open' state.");
    const was = this.updating;
    this._turn = -2; this.updating = false;
    $.film(this._n, 'stop', this._i);
    this._a = 0; this._z = Infinity;
    if (was) { soon(this, 'abort'); soon(this, 'updateend'); }
  }
  // Only news of the latest turn counts.
  _news(what, turn) {
    if (!this.updating || turn !== this._turn) return;
    if (what === 2) { this.updating = false; fire(this, new Event('error')); fire(this, new Event('updateend')); if (this._m?.readyState === 'open') this._m.endOfStream('decode'); } else if (what === 4) { this.updating = false; if (this._shift && this._mode === 'sequence') this._shift = $.film(this._n, 'shifted', this._i) ?? this._shift; fire(this, new Event('update')); fire(this, new Event('updateend')); }
  }
}
class MediaSource extends EventTarget {
  constructor() { super(); hide(this, { _e: null, _len: NaN }); this.readyState = 'closed'; this.sourceBuffers = bufferList(); this.activeSourceBuffers = bufferList(); }
  static isTypeSupported(t) { t = S(t).trim(); return !!t && !STREAM.test(t) && $.filmPlayable(t); }
  get duration() { if (this.readyState === 'closed') return NaN; const d = $.film(this._e[ID], 'feed length'); return d >= 9e9 ? Infinity : d; }
  set duration(v) {
    v = +v;
    if (Number.isNaN(v) || v < 0) throw new TypeError("Failed to set the 'duration' property on 'MediaSource': the value is not valid.");
    if (this.readyState !== 'open') wrong("The MediaSource's readyState is not 'open'.");
    if (this.sourceBuffers._l.some((b) => b.updating)) wrong("The 'updating' attribute is true on one or more of this MediaSource's SourceBuffers.");
    $.film(this._e[ID], 'set length', v);
  }
  addSourceBuffer(t) {
    t = S(t);
    if (!t) throw new TypeError("Failed to execute 'addSourceBuffer' on 'MediaSource': The type provided is empty.");
    if (!MediaSource.isTypeSupported(t)) throw new DOMException(`The type provided ('${t}') is unsupported.`, 'NotSupportedError');
    if (this.readyState !== 'open') wrong("The MediaSource's readyState is not 'open'.");
    const i = $.filmAdd(this._e[ID], t);
    if (i < 0) throw new DOMException('This MediaSource has reached the limit of SourceBuffer objects it can handle.', 'QuotaExceededError');
    const b = new SourceBuffer(this, i);
    this.sourceBuffers._set([...this.sourceBuffers._l, b], 'addsourcebuffer'); this.activeSourceBuffers._set([...this.activeSourceBuffers._l, b], 'addsourcebuffer');
    return b;
  }
  removeSourceBuffer(b) {
    if (!this.sourceBuffers._l.includes(b)) throw new DOMException('The SourceBuffer provided is not contained in this MediaSource.', 'NotFoundError');
    $.film(this._e[ID], 'drop', b._i); b.updating = false; b._m = null;
    for (const l of [this.sourceBuffers, this.activeSourceBuffers]) l._set(l._l.filter((x) => x !== b), 'removesourcebuffer');
  }
  endOfStream(why) {
    if (this.readyState !== 'open') wrong("The MediaSource's readyState is not 'open'.");
    if (this.sourceBuffers._l.some((b) => b.updating)) wrong("The 'updating' attribute is true on one or more of this MediaSource's SourceBuffers.");
    this.readyState = 'ended';
    $.film(this._e[ID], 'finish', why === 'network' ? 1 : why === 'decode' ? 2 : 0);
    soon(this, 'sourceended');
  }
  setLiveSeekableRange() {}
  clearLiveSeekableRange() {}
  // More came after the end: it's open again.
  _wake() { if (this.readyState === 'ended') { this.readyState = 'open'; soon(this, 'sourceopen'); } }
  _news(what) { if (what === 1 && this.readyState === 'closed') { this.readyState = 'open'; fire(this, new Event('sourceopen')); } }
  _shut() { if (this.readyState === 'closed') return; this.readyState = 'closed'; for (const b of this.sourceBuffers._l) { b.updating = false; b._m = null; } this.sourceBuffers._set([], 'removesourcebuffer'); this.activeSourceBuffers._set([], 'removesourcebuffer'); soon(this, 'sourceclose'); }
}
handled(MediaSource.prototype, ['sourceopen', 'sourceended', 'sourceclose']);
handled(SourceBuffer.prototype, ['updatestart', 'update', 'updateend', 'error', 'abort']);
handled(SourceBufferList.prototype, ['addsourcebuffer', 'removesourcebuffer']);
handled(TextTrackList.prototype, ['change', 'addtrack', 'removetrack']);

// ---- the whole screen
let fullOn = null;
const goFull = (e) => {
  if (e === fullOn) return;
  const old = fullOn;
  if (old) $.setAttr(old[ID], '#full', null);
  fullOn = e;
  if (e) $.setAttr(e[ID], '#full', '');
  $.full(e ? e[ID] : null);
  setTimeout(() => { fire(e ?? old, new Event('fullscreenchange', { bubbles: true })); fire(e ?? old, new Event('webkitfullscreenchange', { bubbles: true })); });
};
const askFull = (e) => (acted && e.isConnected ? (goFull(e), Promise.resolve()) : Promise.reject(new TypeError('Permissions check failed')));
