// ---- requests. Whether one may be sent, and its answer read, is settled in mod.rs.
const flights = new Map(), blobs = new Map();
const utf8 = (b) => $.fromUtf8(b[0] === 0xef && b[1] === 0xbb && b[2] === 0xbf ? b.subarray(3) : b);
const dataUrl = (u) => {
  const m = u.match(/^data:([^,]*?)(;base64)?,([^]*)$/i);
  if (!m) return null;
  const bytes = unpercent(m[3]);
  return { status: 200, url: u, headers: [['content-type', m[1] || 'text/plain;charset=US-ASCII']], body: m[2] ? unb64(utf8(bytes)) : bytes };
};
// mode: 0 the answer isn't read, 1 read if the other site allows it, 2 this site only, 3 a script, sheet or picture
const request = (method, url, headers, body, mode, signed) => {
  if (/^(blob|data):/i.test(url)) {
    const b = blobs.get(url), r = b ? { status: 200, url, headers: [['content-type', b.type]], body: b._b } : dataUrl(url);
    return r ? Promise.resolve(r) : Promise.reject(new TypeError('Failed to fetch'));
  }
  const p = Promise.withResolvers();
  flights.set($.fetch(method, url, Object.entries(headers).map(([k, v]) => `${k}: ${v}\r\n`).join(''), body, mode, signed), p);
  return p.promise;
};
// Headers a script may not set.
const BANNED = /^(accept-charset|accept-encoding|access-control-request-(headers|method)|connection|content-length|cookie2?|date|dnt|expect|host|keep-alive|origin|referer|set-cookie|te|trailer|transfer-encoding|upgrade|via|proxy-.*|sec-.*)$/i;
const headName = (k) => { k = S(k); if (!/^[!#$%&'*+.^_`|~0-9a-z-]+$/i.test(k)) throw new TypeError(`Invalid name: '${k}'`); return k.toLowerCase(); };
const headValue = (v) => { v = S(v).replace(/^[\t\n\r ]+|[\t\n\r ]+$/g, ''); if (/[\0\r\n]/.test(v)) throw new TypeError('Invalid value'); return v; };
const pairsOf = (i) => (typeof i[Symbol.iterator] === 'function' ? i : Object.entries(i));
class Headers {
  #m = new Map();
  constructor(i) { if (i) for (const [k, v] of pairsOf(i)) this.append(k, v); }
  append(k, v) { k = headName(k); const o = this.#m.get(k); this.#m.set(k, o === undefined ? headValue(v) : `${o}, ${headValue(v)}`); }
  set(k, v) { this.#m.set(headName(k), headValue(v)); }
  get(k) { return this.#m.get(headName(k)) ?? null; }
  has(k) { return this.#m.has(headName(k)); }
  delete(k) { this.#m.delete(headName(k)); }
  getSetCookie() { return []; }
  forEach(f, t) { for (const [k, v] of this) f.call(t, v, k, this); }
  entries() { return [...this.#m].sort((a, b) => (a[0] < b[0] ? -1 : 1)).values(); }
  keys() { return [...this.entries()].map((x) => x[0]).values(); }
  values() { return [...this.entries()].map((x) => x[1]).values(); }
  [Symbol.iterator]() { return this.entries(); }
}
const toBytes = (b) => (b instanceof ArrayBuffer ? new Uint8Array(b) : ArrayBuffer.isView(b) ? new Uint8Array(b.buffer, b.byteOffset, b.byteLength) : b instanceof Blob ? b._b : null);
// What to send, as bytes and their type.
const bodyOf = (b) => {
  if (b == null) return [null, null];
  const y = toBytes(b);
  if (y) return [y.slice(), (b instanceof Blob && b.type) || null];
  if (b instanceof URLSearchParams) return [$.utf8(b.toString()), 'application/x-www-form-urlencoded;charset=UTF-8'];
  if (b instanceof FormData) return b._pack();
  return [$.utf8(S(b)), 'text/plain;charset=UTF-8'];
};
class Body {
  get body() { if (this._b && !this._rs) this._rs = new ReadableStream({ start: (c) => { c.enqueue(this._b); c.close(); } }); return this._rs; }
  get bodyUsed() { return this._used; }
  // A body given as a stream is gathered first.
  async _take() {
    if (this._used || this._rs?.locked) throw new TypeError('body stream already read');
    this._used = true;
    if (this._b || !this._rs) return this._b ?? new Uint8Array();
    const l = [];
    for await (const x of this._rs) l.push(x);
    return new Blob(l)._b;
  }
  bytes() { return this._take(); }
  async arrayBuffer() { return (await this._take()).slice().buffer; }
  async text() { return utf8(await this._take()); }
  async json() { return JSON.parse(await this.text()); }
  async blob() { return new Blob([await this._take()], { type: this.headers.get('content-type') ?? '' }); }
  async formData() { const f = new FormData(); for (const [k, v] of new URLSearchParams(await this.text())) f.append(k, v); return f; }
}
hide(Body.prototype, { _b: null, _used: false, _rs: null });
class Request extends Body {
  constructor(i, o = {}) {
    super();
    const r = i instanceof Request ? i : null;
    this.url = r ? r.url : $.join($.base(), S(i));
    this.method = S(o.method ?? r?.method ?? 'GET'); if (/^(get|head|post|put|delete|options)$/i.test(this.method)) this.method = this.method.toUpperCase();
    this.headers = new Headers(o.headers ?? r?.headers);
    this.mode = o.mode ?? r?.mode ?? 'cors'; this.credentials = o.credentials ?? r?.credentials ?? 'same-origin';
    this.cache = o.cache ?? 'default'; this.redirect = o.redirect ?? 'follow'; this.referrer = 'about:client'; this.keepalive = !!o.keepalive;
    this.signal = o.signal ?? r?.signal ?? new AbortController().signal;
    const [b, t] = o.body === undefined ? [r?._b ?? null, null] : bodyOf(o.body);
    if (b && /^(GET|HEAD)$/.test(this.method)) throw new TypeError("Failed to construct 'Request': Request with GET/HEAD method cannot have body.");
    this._b = b;
    if (t && !this.headers.has('content-type')) this.headers.set('content-type', t);
  }
  clone() { return new Request(this); }
}
class Response extends Body {
  constructor(b, o) {
    super();
    if (b instanceof ReadableStream) this._rs = b; else { const [y, t] = bodyOf(b); this._b = y; this.headers = new Headers(o?.headers); if (t && !this.headers.has('content-type')) this.headers.set('content-type', t); }
    this.headers ??= new Headers(o?.headers); this.status = o?.status ?? 200; this.statusText = o?.statusText ?? ''; this.type = 'default'; this.url = ''; this.redirected = false;
  }
  get ok() { return this.status >= 200 && this.status < 300; }
  clone() { const r = new Response(null, this); r._b = this._b; r.type = this.type; r.url = this.url; if (this._rs && !this._b) [this._rs, r._rs] = this._rs.tee(); return r; }
  static json(d, o) { const r = new Response(JSON.stringify(d), o); r.headers.set('content-type', 'application/json'); return r; }
  static error() { const r = new Response(); r.type = 'error'; r.status = 0; return r; }
  static redirect(u, s = 302) { return new Response(null, { status: s, headers: { location: u } }); }
}
hide(Request.prototype, { _b: null, _used: false, _rs: null }); hide(Response.prototype, { _b: null, _used: false, _rs: null });
const PHRASES = { 200: 'OK', 201: 'Created', 202: 'Accepted', 204: 'No Content', 206: 'Partial Content', 304: 'Not Modified', 400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden', 404: 'Not Found', 405: 'Method Not Allowed', 409: 'Conflict', 422: 'Unprocessable Entity', 429: 'Too Many Requests', 500: 'Internal Server Error', 502: 'Bad Gateway', 503: 'Service Unavailable' };
const sameSite = (u) => URL.parse(u)?.origin === location.origin;
const fetch = async (i, o) => {
  const r = new Request(i, o);
  r.signal.throwIfAborted();
  const same = sameSite(r.url), head = Object.fromEntries([...r.headers].filter(([k]) => !BANNED.test(k)));
  const stop = new Promise((y, n) => r.signal.addEventListener('abort', () => n(r.signal.reason), { once: true }));
  const x = await Promise.race([stop, request(r.method, r.url.split('#')[0], head, r._b, { 'no-cors': 0, 'same-origin': 2 }[r.mode] ?? 1, r.credentials === 'include' || (r.credentials !== 'omit' && same))]);
  const q = new Response(null, { status: x.status, statusText: PHRASES[x.status], headers: x.headers });
  q._b = r.method === 'HEAD' ? null : x.body; q.url = x.url; q.redirected = !!x.url && x.url !== r.url.split('#')[0]; q.type = x.status === 0 ? 'opaque' : same ? 'basic' : 'cors';
  return q;
};
class AbortSignal extends EventTarget {
  constructor() { super(); this.aborted = false; this.reason = undefined; }
  throwIfAborted() { if (this.aborted) throw this.reason; }
  static abort(r) { const c = new AbortController(); c.abort(r); return c.signal; }
  static timeout(ms) { const c = new AbortController(); setTimeout(() => c.abort(new DOMException('signal timed out', 'TimeoutError')), ms); return c.signal; }
  static any(l) { const c = new AbortController(); for (const s of l) { if (s.aborted) { c.abort(s.reason); break; } s.addEventListener('abort', () => c.abort(s.reason)); } return c.signal; }
}
handled(AbortSignal.prototype, ['abort']);
class AbortController { constructor() { this.signal = new AbortSignal(); } abort(r = new DOMException('signal is aborted without reason', 'AbortError')) { const s = this.signal; if (s.aborted) return; s.aborted = true; s.reason = r; fire(s, new Event('abort')); } }
class XMLHttpRequestEventTarget extends EventTarget {}
handled(XMLHttpRequestEventTarget.prototype, ['loadstart', 'progress', 'abort', 'error', 'load', 'timeout', 'loadend']);
const STATES = { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 };
class XMLHttpRequest extends XMLHttpRequestEventTarget {
  constructor() { super(); this.readyState = 0; this.status = 0; this.statusText = ''; this.responseType = ''; this.responseURL = ''; this.timeout = 0; this.withCredentials = false; this.upload = new XMLHttpRequestEventTarget(); hide(this, { _h: {}, _r: null, _n: 0, _m: '', _u: '' }); }
  open(m, u) { this._m = S(m).toUpperCase(); this._u = $.join($.base(), S(u)); this._h = {}; this._r = null; this._n++; this.status = 0; this._go(1); }
  setRequestHeader(k, v) { if (this.readyState !== 1) throw new DOMException("The object's state must be OPENED.", 'InvalidStateError'); k = headName(k); if (!BANNED.test(k)) this._h[k] = this._h[k] ? `${this._h[k]}, ${headValue(v)}` : headValue(v); }
  _go(s) { this.readyState = s; fire(this, new Event('readystatechange')); }
  send(b) {
    const n = this._n, [y, t] = /^(GET|HEAD)$/.test(this._m) ? [null, null] : bodyOf(b);
    if (t) this._h['content-type'] ??= t;
    const end = (k) => { if (n !== this._n) return; this._n++; const loaded = this._r?.body.length ?? 0, o = { lengthComputable: true, loaded, total: loaded }; this._go(4); fire(this, new kinds.ProgressEvent(k, o)); fire(this, new kinds.ProgressEvent('loadend', o)); };
    fire(this, new kinds.ProgressEvent('loadstart'));
    if (this.timeout) setTimeout(() => end('timeout'), this.timeout);
    request(this._m, this._u.split('#')[0], this._h, y, 1, sameSite(this._u) || this.withCredentials).then((r) => { if (n !== this._n) return; this._r = r; this.status = r.status; this.statusText = PHRASES[r.status] ?? ''; this.responseURL = r.url; this._go(2); this._go(3); end('load'); }, () => end('error'));
  }
  abort() { this._n++; if (this.readyState > 0 && this.readyState < 4) { this.readyState = 4; fire(this, new Event('abort')); } this.readyState = 0; }
  getResponseHeader(k) { return this._r?.headers.filter((h) => h[0].toLowerCase() === lower(k)).map((h) => h[1]).join(', ') || null; }
  getAllResponseHeaders() { return (this._r?.headers ?? []).map(([k, v]) => `${k.toLowerCase()}: ${v}\r\n`).join(''); }
  overrideMimeType() {}
  get responseText() { return this._r ? utf8(this._r.body) : ''; }
  get responseXML() { return this._r ? new DOMParser().parseFromString(this.responseText, 'text/html') : null; }
  get response() {
    const t = this.responseType;
    if (t === '' || t === 'text') return this.responseText;
    if (!this._r || this.readyState !== 4) return null;
    if (t === 'json') try { return JSON.parse(this.responseText); } catch { return null; }
    return t === 'arraybuffer' ? this._r.body.slice().buffer : t === 'blob' ? new Blob([this._r.body], { type: this.getResponseHeader('content-type') ?? '' }) : this.responseXML;
  }
}
handled(XMLHttpRequest.prototype, ['readystatechange']); hide(XMLHttpRequest, STATES); hide(XMLHttpRequest.prototype, STATES);

// ---- files, forms and streams
class Blob {
  constructor(p = [], o) { const l = [...p].map((x) => toBytes(x) ?? $.utf8(S(x))), b = new Uint8Array(l.reduce((n, x) => n + x.length, 0)); let i = 0; for (const x of l) { b.set(x, i); i += x.length; } hide(this, { _b: b }); this.type = lower(o?.type ?? ''); }
  get size() { return this._b.length; }
  slice(a, b, type) { const n = new Blob([], { type }); n._b = this._b.slice(a, b); return n; }
  arrayBuffer() { return Promise.resolve(this._b.slice().buffer); }
  bytes() { return Promise.resolve(this._b.slice()); }
  text() { return Promise.resolve(utf8(this._b)); }
  stream() { return new Response(this).body; }
}
class File extends Blob { constructor(p, n, o) { super(p, o); this.name = S(n); this.lastModified = o?.lastModified ?? Date.now(); this.webkitRelativePath = ''; } }
class FileReader extends EventTarget {
  constructor() { super(); this.readyState = 0; this.result = null; this.error = null; }
  _go(b, f) { this.readyState = 1; setTimeout(() => { this.result = f(b._b); this.readyState = 2; const o = { loaded: b.size, total: b.size, lengthComputable: true }; fire(this, new kinds.ProgressEvent('load', o)); fire(this, new kinds.ProgressEvent('loadend', o)); }); }
  readAsText(b) { this._go(b, utf8); }
  readAsArrayBuffer(b) { this._go(b, (x) => x.slice().buffer); }
  readAsDataURL(b) { this._go(b, (x) => `data:${b.type || 'application/octet-stream'};base64,${b64(x)}`); }
  readAsBinaryString(b) { this._go(b, latin); }
  abort() {}
}
handled(FileReader.prototype, ['load', 'loadend', 'loadstart', 'progress', 'error', 'abort']);
class FormData {
  #l = [];
  constructor(f, b) {
    if (f) for (const e of f.elements) {
      const n = e.getAttribute('name'), t = e.type;
      if (!n || e.disabled || /^(submit|button|reset|image|fieldset|output)$/.test(t)) continue;
      if (t === 'checkbox' || t === 'radio') { if (e.checked) this.append(n, e.value); } else if (e instanceof HTMLSelectElement) for (const o of e.selectedOptions) this.append(n, o.value); else this.append(n, t === 'file' ? new File([], '', { type: 'application/octet-stream' }) : e.value);
    }
    if (b?.name) this.append(b.name, b.value);
  }
  _v(v, n) { return !(v instanceof Blob) ? S(v) : v instanceof File && n === undefined ? v : new File([v], n ?? 'blob', { type: v.type }); }
  append(k, v, n) { this.#l.push([S(k), this._v(v, n)]); }
  set(k, v, n) { k = S(k); const i = this.#l.findIndex((x) => x[0] === k); if (i < 0) this.append(k, v, n); else { this.#l[i] = [k, this._v(v, n)]; this.#l = this.#l.filter((x, j) => j <= i || x[0] !== k); } }
  get(k) { return this.#l.find((x) => x[0] === S(k))?.[1] ?? null; }
  getAll(k) { return this.#l.filter((x) => x[0] === S(k)).map((x) => x[1]); }
  has(k) { return this.#l.some((x) => x[0] === S(k)); }
  delete(k) { this.#l = this.#l.filter((x) => x[0] !== S(k)); }
  forEach(f, t) { for (const [k, v] of this.#l) f.call(t, v, k, this); }
  entries() { return this.#l.map((x) => [...x]).values(); }
  keys() { return this.#l.map((x) => x[0]).values(); }
  values() { return this.#l.map((x) => x[1]).values(); }
  [Symbol.iterator]() { return this.entries(); }
  _pack() {
    const b = '----pwb' + crypto.randomUUID().replaceAll('-', ''), q = (s) => s.replace(/"/g, '%22').replace(/\r\n?|\n/g, '%0D%0A'), p = [];
    for (const [k, v] of this.#l) {
      p.push(`--${b}\r\nContent-Disposition: form-data; name="${q(k)}"`);
      if (v instanceof File) p.push(`; filename="${q(v.name)}"\r\nContent-Type: ${v.type || 'application/octet-stream'}\r\n\r\n`, v, '\r\n'); else p.push(`\r\n\r\n${v}\r\n`);
    }
    p.push(`--${b}--\r\n`);
    return [new Blob(p)._b, `multipart/form-data; boundary=${b}`];
  }
}
// Streams, enough to read an answer piece by piece or pass it through something.
class ReadableStream {
  constructor(src = {}) {
    const end = { value: undefined, done: true };
    const c = {
      enqueue: (value) => { const w = this._w.shift(); if (w) w.resolve({ value, done: false }); else this._q.push(value); },
      close: () => { this._done = true; for (const w of this._w.splice(0)) w.resolve(end); }, error: (e) => { this._err = [e]; for (const w of this._w.splice(0)) w.reject(e); }, get desiredSize() { return 1; },
    };
    hide(this, { _q: [], _w: [], _done: false, _err: null, _src: src, _c: c }); this.locked = false;
    Promise.resolve(src.start?.(c)).catch(c.error);
  }
  _read() {
    if (this._q.length) return Promise.resolve({ value: this._q.shift(), done: false });
    if (this._err) return Promise.reject(this._err[0]);
    if (this._done) return Promise.resolve({ value: undefined, done: true });
    const p = Promise.withResolvers();
    this._w.push(p);
    if (this._src.pull) Promise.resolve(this._src.pull(this._c)).catch(this._c.error);
    return p.promise;
  }
  getReader() { if (this.locked) throw new TypeError('ReadableStream is locked'); this.locked = true; const s = this; return { read: () => s._read(), releaseLock() { s.locked = false; }, cancel: (r) => s.cancel(r), closed: new Promise(() => {}) }; }
  cancel(r) { this._done = true; this._q = []; return Promise.resolve(this._src.cancel?.(r)); }
  tee() { const mk = (mine, other) => new ReadableStream({ pull: async (c) => { let x = mine.shift(); if (!x) { x = await this._read(); other.push(x); } if (x.done) c.close(); else c.enqueue(x.value); } }), a = [], b = []; this.locked = true; return [mk(a, b), mk(b, a)]; }
  pipeThrough(t) { this.pipeTo(t.writable); return t.readable; }
  async pipeTo(w) { const o = w.getWriter(); for await (const x of this) await o.write(x); await o.close(); }
  async *[Symbol.asyncIterator]() { for (;;) { const r = await this._read(); if (r.done) return; yield r.value; } }
}
class WritableStream { constructor(s = {}) { hide(this, { _s: s }); s.start?.({ error() {} }); } getWriter() { const s = this._s; return { write: async (v) => s.write?.(v, {}), close: async () => s.close?.(), abort: async (r) => s.abort?.(r), releaseLock() {}, ready: Promise.resolve(), closed: Promise.resolve() }; } }
class TransformStream { constructor(t = {}) { let c; this.readable = new ReadableStream({ start: (x) => { c = x; } }); const k = { enqueue: (v) => c.enqueue(v), terminate: () => c.close(), error: (e) => c.error(e) }; t.start?.(k); this.writable = new WritableStream({ write: (v) => (t.transform ? t.transform(v, k) : k.enqueue(v)), close: async () => { await t.flush?.(k); c.close(); } }); } }

// ---- text and bytes
const latin = (b) => { let s = ''; for (let i = 0; i < b.length; i += 4096) s += String.fromCharCode(...b.subarray(i, i + 4096)); return s; };
class TextDecoder {
  constructor(l = 'utf-8', o) { l = lower(l).trim(); this.encoding = /^(utf-?8|unicode-1-1-utf-8)$/.test(l) ? 'utf-8' : /^(iso-8859-1|latin1|windows-1252|(us-)?ascii)$/.test(l) ? 'windows-1252' : l === 'utf-16' ? 'utf-16le' : l; if (!/^(utf-8|windows-1252|utf-16[lb]e)$/.test(this.encoding)) throw new RangeError(`The encoding label provided ('${l}') is invalid.`); this.fatal = !!o?.fatal; this.ignoreBOM = !!o?.ignoreBOM; hide(this, { _l: [] }); }
  decode(b, o) {
    let y = b === undefined ? new Uint8Array() : toBytes(b);
    if (!y) throw new TypeError('The provided value is not a buffer');
    if (this.encoding === 'windows-1252') return latin(y);
    if (this._l.length) { y = Uint8Array.from([...this._l, ...y]); this._l = []; }
    if (this.encoding !== 'utf-8') { const [hi, lo] = this.encoding === 'utf-16be' ? [0, 1] : [1, 0]; let s = ''; for (let i = 0; i + 1 < y.length; i += 2) s += String.fromCharCode((y[i + hi] << 8) | y[i + lo]); return s; }
    // Hold back a character cut in two.
    if (o?.stream) for (let i = 1; i <= 3 && i <= y.length; i++) { const c = y[y.length - i]; if (c < 0x80) break; if (c >= 0xc0) { if (i < (c >= 0xf0 ? 4 : c >= 0xe0 ? 3 : 2)) { this._l = [...y.subarray(y.length - i)]; y = y.subarray(0, y.length - i); } break; } }
    if (!this.ignoreBOM && y[0] === 0xef && y[1] === 0xbb && y[2] === 0xbf) y = y.subarray(3);
    const s = $.fromUtf8(y, this.fatal);
    if (s === null) throw new TypeError('The encoded data was not valid.');
    return s;
  }
}
class TextEncoder { get encoding() { return 'utf-8'; } encode(s = '') { return $.utf8(S(s)); } encodeInto(s, b) { const y = $.utf8(S(s)).subarray(0, b.length); b.set(y); return { read: s.length, written: y.length }; } }
class TextDecoderStream extends TransformStream { constructor(l, o) { const d = new TextDecoder(l, o), out = (s, c) => { if (s) c.enqueue(s); }; super({ transform: (v, c) => out(d.decode(v, { stream: true }), c), flush: (c) => out(d.decode(), c) }); } }
const A64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/', N64 = Object.fromEntries([...A64].map((c, i) => [c, i]));
const b64 = (b) => $.b64(b);
const unb64 = (s) => {
  s = S(s).replace(/[\t\n\f\r ]/g, ''); if (s.length % 4 === 0) s = s.replace(/==?$/, '');
  if (s.length % 4 === 1 || /[^A-Za-z0-9+/]/.test(s)) throw new DOMException('The string to be decoded is not correctly encoded.', 'InvalidCharacterError');
  const o = new Uint8Array(Math.floor((s.length * 3) / 4)); let n = 0, bits = 0, k = 0;
  for (const c of s) { n = ((n << 6) | N64[c]) & 0xffffff; bits += 6; if (bits >= 8) { bits -= 8; o[k++] = n >> bits; } }
  return o;
};
const atob = (s) => latin(unb64(s));
const btoa = (s) => { s = S(s); const b = new Uint8Array(s.length); for (let i = 0; i < s.length; i++) { const c = s.charCodeAt(i); if (c > 255) throw new DOMException('The string to be encoded contains characters outside of the Latin1 range.', 'InvalidCharacterError'); b[i] = c; } return b64(b); };
const unpercent = (s) => { const b = $.utf8(s); if (!s.includes('%')) return b; const o = new Uint8Array(b.length); let k = 0; for (let i = 0; i < b.length; i++) { const h = b[i] === 37 ? String.fromCharCode(b[i + 1], b[i + 2]) : ''; if (/^[0-9a-f]{2}$/i.test(h)) { o[k++] = parseInt(h, 16); i += 2; } else o[k++] = b[i]; } return o.slice(0, k); };

// ---- addresses
const PORTS = { 'http:': '80', 'https:': '443', 'ftp:': '21', 'ws:': '80', 'wss:': '443' };
const special = (p) => p in PORTS || p === 'file:';
const enc = (s, keep) => { let o = ''; for (const c of s) { const n = c.charCodeAt(0); o += n < 128 ? (keep.test(c) ? c : '%' + n.toString(16).toUpperCase().padStart(2, '0')) : encodeURIComponent(c.toWellFormed()); } return o; };
const INPATH = /[!$%&'()*+,\-./:;=@\w~|[\]\\^]/, INQUERY = /[!$%&()*+,\-./:;=?@\w~|[\]\\^`{}]/, INHASH = /[!#$%&'()*+,\-./:;=?@\w~|[\]\\^{}]/, INNAME = /[!$%&'()*+,\-.;\w~]/;
const puny = (s) => {
  const c = Array.from(s, (x) => x.codePointAt(0)), basic = c.filter((x) => x < 128), dig = (x) => String.fromCharCode(x + 22 + 75 * (x < 26));
  let n = 128, d = 0, b = 72, h = basic.length, o = String.fromCharCode(...basic) + (h ? '-' : '');
  while (h < c.length) {
    const m = Math.min(...c.filter((x) => x >= n)); d += (m - n) * (h + 1); n = m;
    for (const x of c) {
      if (x < n) d++;
      if (x !== n) continue;
      let q = d, k = 36;
      for (; ; k += 36) { const t = k <= b ? 1 : k >= b + 26 ? 26 : k - b; if (q < t) break; o += dig(t + ((q - t) % (36 - t))); q = Math.floor((q - t) / (36 - t)); }
      o += dig(q); d = h === basic.length ? Math.floor(d / 700) : d >> 1; d += Math.floor(d / (h + 1));
      for (k = 0; d > 455; k += 36) d = Math.floor(d / 35);
      b = k + Math.floor((36 * d) / (d + 38)); d = 0; h++;
    }
    d++; n++;
  }
  return o;
};
// A host as the network wants it, or null if it isn't one. 0x7f.1 and 2130706433 are both 127.0.0.1.
const hostOf = (h) => {
  h = utf8(unpercent(h)).toLowerCase();
  if (/^\[[0-9a-f:.]+\]$/.test(h)) return h;
  if (/[^\x00-\x7f]/.test(h)) h = h.normalize('NFKC').toLowerCase().split('.').map((l) => (/[^\x00-\x7f]/.test(l) ? 'xn--' + puny(l) : l)).join('.');
  if (h === '' || /[\x00-\x20#%/:<>?@[\\\]^|\x7f]/.test(h)) return null;
  const p = h.replace(/\.$/, '').split('.');
  if (!/^(0x[0-9a-f]*|\d+)$/.test(p.at(-1))) return h;
  const n = p.map((x) => (/^0x[0-9a-f]*$/.test(x) ? parseInt(x.slice(2) || '0', 16) : /^0[0-7]+$/.test(x) ? parseInt(x, 8) : /^\d+$/.test(x) ? +x : NaN)), last = n.pop();
  if (p.length > 4 || n.some((x) => !(x <= 255)) || !(last < 256 ** (4 - n.length))) return null;
  const v = n.reduce((s, x, i) => s + x * 256 ** (3 - i), last);
  return [24, 16, 8, 0].map((s) => Math.floor(v / 2 ** s) % 256).join('.');
};
const parseUrl = (s, base) => {
  s = s.replace(/^[\0-\x20]+|[\0-\x20]+$/g, '').replace(/[\t\n\r]/g, '');
  const u = { protocol: '', username: '', password: '', hostname: '', port: '', pathname: '', search: '', hash: '', opaque: false };
  const m = s.match(/^([a-z][a-z0-9+.-]*):/i), p = m?.[1].toLowerCase() + ':';
  let rest = m ? s.slice(m[0].length) : s, own = !!m;
  // "https:page" next to an https page means a page beside it.
  if (own && base?.protocol === p && p in PORTS && !/^[/\\]{2}/.test(rest)) own = false;
  if (!own && (!base || (base.opaque && !rest.startsWith('#')))) return null;
  u.protocol = own ? p : base.protocol;
  const web = special(u.protocol), h = rest.indexOf('#');
  if (h >= 0) { const x = enc(rest.slice(h + 1), INHASH); u.hash = x && '#' + x; rest = rest.slice(0, h); }
  const q = rest.indexOf('?');
  if (q >= 0) { const x = enc(rest.slice(q + 1), web ? INQUERY : /[!$%&'()*+,\-./:;=?@\w~|[\]\\^`{}]/); u.search = x && '?' + x; rest = rest.slice(0, q); }
  if (web) rest = rest.replace(/\\/g, '/');
  if (rest.startsWith('//') || (own && u.protocol in PORTS)) {
    const a = u.protocol in PORTS ? rest.replace(/^\/+/, '') : rest.slice(2), i = a.indexOf('/');
    let hp = i < 0 ? a : a.slice(0, i); rest = i < 0 ? '' : a.slice(i);
    const at = hp.lastIndexOf('@');
    if (at >= 0) { const [n, ...pw] = hp.slice(0, at).split(':'); u.username = enc(n, INNAME); u.password = enc(pw.join(':'), INNAME); hp = hp.slice(at + 1); }
    const pm = hp.match(/^(\[.*\]|[^:]*)(?::(\d*))?$/);
    if (!pm || +pm[2] > 65535) return null;
    const host = u.protocol in PORTS ? hostOf(pm[1]) : pm[1] === 'localhost' && web ? '' : pm[1];
    if (host === null) return null;
    u.hostname = host; u.port = pm[2] && S(+pm[2]) !== PORTS[u.protocol] ? S(+pm[2]) : '';
  } else if (own) { if (!web && !rest.startsWith('/')) { u.opaque = true; u.pathname = enc(rest, /[ -~]/); return u; } } else {
    for (const k of ['username', 'password', 'hostname', 'port']) u[k] = base[k];
    if (rest === '') { u.pathname = base.pathname; if (q < 0) u.search = base.search; u.opaque = base.opaque; return u; }
    if (!rest.startsWith('/')) rest = base.pathname.replace(/[^/]*$/, '') + rest;
  }
  const out = [], seg = rest.replace(/^\//, '').split('/');
  seg.forEach((x, i) => { const l = x.replace(/%2e/gi, '.'), last = i === seg.length - 1; if (l === '..') out.pop(); if (l === '..' || l === '.') { if (last) out.push(''); } else out.push(enc(x, INPATH)); });
  u.pathname = rest === '' && !web ? '' : '/' + out.join('/');
  return u;
};
class URL {
  #u; #q = null;
  constructor(s, b) { const base = b === undefined ? null : parseUrl(S(b), null), u = b !== undefined && !base ? null : parseUrl(S(s), base); if (!u) throw new TypeError(`Failed to construct 'URL': Invalid URL`); this.#u = u; }
  static parse(s, b) { try { return new URL(s, b); } catch { return null; } }
  static canParse(s, b) { return URL.parse(s, b) !== null; }
  static createObjectURL(b) { const u = `blob:${location.origin}/${crypto.randomUUID()}`; blobs.set(u, b); return u; }
  // Kept a moment longer: pages let go of a link the instant after they press it.
  static revokeObjectURL(u) { setTimeout(() => blobs.delete(S(u)), 5000); }
  get href() { const u = this.#u, who = u.username || u.password ? u.username + (u.password && ':' + u.password) + '@' : ''; return u.protocol + (u.hostname || special(u.protocol) ? '//' + who + this.host : '') + u.pathname + u.search + u.hash; }
  set href(v) { const u = parseUrl(S(v), null); if (!u) throw new TypeError("Failed to set the 'href' property on 'URL': Invalid URL"); this.#u = u; this.#q?._from(u.search); }
  toString() { return this.href; }
  toJSON() { return this.href; }
  get origin() { const u = this.#u; return u.protocol === 'blob:' ? URL.parse(u.pathname)?.origin ?? 'null' : u.protocol in PORTS ? `${u.protocol}//${this.host}` : 'null'; }
  get protocol() { return this.#u.protocol; }
  set protocol(v) { const u = this.#u; v = S(v).replace(/:.*$/, '').toLowerCase() + ':'; if (/^[a-z][a-z0-9+.-]*:$/.test(v) && special(v) === special(u.protocol)) { u.protocol = v; if (u.port === PORTS[v]) u.port = ''; } }
  get host() { return this.#u.hostname + (this.#u.port && ':' + this.#u.port); }
  set host(v) { const m = S(v).match(/^([^:/?#]*)(?::(\d+))?/); this.hostname = m[1]; if (m[2]) this.port = m[2]; }
  get hostname() { return this.#u.hostname; }
  set hostname(v) { const h = hostOf(S(v)); if (h) this.#u.hostname = h; }
  get port() { return this.#u.port; }
  set port(v) { const p = parseInt(v); if (S(v) === '') this.#u.port = ''; else if (p >= 0 && p < 65536) this.#u.port = S(p) === PORTS[this.#u.protocol] ? '' : S(p); }
  get username() { return this.#u.username; }
  set username(v) { this.#u.username = enc(S(v), INNAME); }
  get password() { return this.#u.password; }
  set password(v) { this.#u.password = enc(S(v), INNAME); }
  get pathname() { return this.#u.pathname; }
  set pathname(v) { this.#u.pathname = parseUrl(S(v).replace(/^\/?/, '/').replace(/[?#]/g, encodeURIComponent), { ...this.#u, opaque: false })?.pathname ?? this.#u.pathname; }
  get search() { return this.#u.search; }
  set search(v) { v = enc(S(v).replace(/^\?/, ''), INQUERY); this.#u.search = v && '?' + v; this.#q?._from(v); }
  get hash() { return this.#u.hash; }
  set hash(v) { v = enc(S(v).replace(/^#/, ''), INHASH); this.#u.hash = v && '#' + v; }
  get searchParams() { if (!this.#q) { this.#q = new URLSearchParams(this.#u.search); this.#q._to((s) => { this.#u.search = s && '?' + s; }); } return this.#q; }
}
class URLSearchParams {
  #l = []; #cb = null;
  constructor(i = '') { if (typeof i === 'object' && i) for (const [k, v] of pairsOf(i)) this.#l.push([S(k), S(v)]); else this._from(S(i)); }
  _from(s) { const d = (x) => utf8(unpercent(x.replace(/\+/g, ' '))); this.#l = s.replace(/^\?/, '').split('&').filter(Boolean).map((p) => { const i = p.indexOf('='); return i < 0 ? [d(p), ''] : [d(p.slice(0, i)), d(p.slice(i + 1))]; }); }
  _to(f) { this.#cb = f; }
  #s() { this.#cb?.(this.toString()); }
  get size() { return this.#l.length; }
  append(k, v) { this.#l.push([S(k), S(v)]); this.#s(); }
  delete(k, v) { this.#l = this.#l.filter((x) => x[0] !== S(k) || (v !== undefined && x[1] !== S(v))); this.#s(); }
  get(k) { return this.#l.find((x) => x[0] === S(k))?.[1] ?? null; }
  getAll(k) { return this.#l.filter((x) => x[0] === S(k)).map((x) => x[1]); }
  has(k, v) { return this.#l.some((x) => x[0] === S(k) && (v === undefined || x[1] === S(v))); }
  set(k, v) { k = S(k); const i = this.#l.findIndex((x) => x[0] === k); if (i < 0) this.#l.push([k, S(v)]); else { this.#l[i][1] = S(v); this.#l = this.#l.filter((x, j) => j <= i || x[0] !== k); } this.#s(); }
  sort() { this.#l.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this.#s(); }
  forEach(f, t) { for (const [k, v] of this.#l) f.call(t, v, k, this); }
  entries() { return this.#l.map((x) => [...x]).values(); }
  keys() { return this.#l.map((x) => x[0]).values(); }
  values() { return this.#l.map((x) => x[1]).values(); }
  [Symbol.iterator]() { return this.entries(); }
  toString() { const e = (s) => encodeURIComponent(s.toWellFormed()).replace(/%20/g, '+').replace(/[!'()~]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase()); return this.#l.map(([k, v]) => `${e(k)}=${e(v)}`).join('&'); }
}
