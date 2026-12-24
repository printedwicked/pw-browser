// ---- the document
let ready = 'loading', focused = null, current = null, shown = true, loadedAt = 0;
const view = () => $.view(), scroll = () => $.view().slice(2);
class Document extends Node {
  constructor() { super(); adopt(this, $.parsePage('')); }
  get nodeName() { return '#document'; }
  get nodeType() { return 9; }
  get documentElement() { return this.firstElementChild; }
  get head() { let h = this.querySelector('head'); if (!h && this === document && this.documentElement) this.documentElement.prepend((h = this.createElement('head'))); return h; }
  get body() { return this.querySelector('body'); }
  set body(v) { const b = this.body; if (b) b.replaceWith(v); else this.documentElement.append(v); }
  get title() { return (this.querySelector('title')?.textContent ?? '').trim().replace(/\s+/g, ' '); }
  set title(v) { let t = this.querySelector('title'); if (!t) this.head.append((t = this.createElement('title'))); t.textContent = v; }
  createElement(t) { t = lower(t); if (!/^[a-z_:\u0080-\uffff][^\s/>]*$/.test(t)) throw new DOMException(`Failed to execute 'createElement' on 'Document': The tag name provided ('${t}') is not a valid name.`, 'InvalidCharacterError'); return wrap($.make(1, t)); }
  createElementNS(n, t) { t = S(t).replace(/^.*:/, '').toLowerCase(); const id = $.make(1, t); return n === SVG && byTag[t] ? adopt(Object.create(SVGGraphicsElement.prototype), id) : wrap(id); }
  createTextNode(s) { return wrap($.make(3, S(s))); }
  createComment(s) { return wrap($.make(8, S(s))); }
  createDocumentFragment() { return new DocumentFragment(); }
  createAttribute(n) { return new Attr(null, lower(n)); }
  createEvent(t) { return new (kinds[S(t).replace(/s$/, '')] ?? Event)(''); }
  createRange() { return new Range(); }
  createTreeWalker(r, w = -1, f = null) { return new TreeWalker(r, w, f); }
  createNodeIterator(r, w = -1, f = null) { const t = new TreeWalker(r, w, f); let first = t._ok(r) === 1; return { root: r, nextNode() { if (first) { first = false; return r; } return t.nextNode(); }, detach() {} }; }
  getElementById(i) { i = S(i); return i === '' ? null : this.querySelector(`[id="${i.replace(/["\\]/g, '\\$&')}"]`); }
  getElementsByName(n) { return this.querySelectorAll(`[name="${CSS.escape(n)}"]`); }
  importNode(n, d) { return n.cloneNode(d); }
  adoptNode(n) { take(n); return n; }
  hasFocus() { return shown; }
  get activeElement() { return focused?.isConnected ? focused : this.body; }
  elementFromPoint(x, y) { return wrap($.hitAt(+x, +y)); }
  elementsFromPoint(x, y) { const l = []; for (let e = this.elementFromPoint(x, y); e; e = e.parentElement) l.push(e); return l; }
  get readyState() { return this === document ? ready : 'complete'; }
  get currentScript() { return current; }
  get URL() { return $.url(); }
  get documentURI() { return $.url(); }
  get location() { return location; }
  set location(v) { location.href = v; }
  get domain() { return location.hostname; }
  get referrer() { return ''; }
  get cookie() { return $.cookie(); }
  set cookie(v) { $.cookie(S(v)); }
  get lastModified() { return new Date().toLocaleString(); }
  get forms() { return this.getElementsByTagName('form'); }
  get images() { return this.getElementsByTagName('img'); }
  get scripts() { return this.getElementsByTagName('script'); }
  get links() { return this.querySelectorAll('a[href], area[href]'); }
  get styleSheets() { return list([...this.querySelectorAll('style, link[rel~=stylesheet]')].map((e) => e.sheet)); }
  get adoptedStyleSheets() { return adopted; }
  set adoptedStyleSheets(v) { adopted = [...v]; adoptSheets(); }
  get defaultView() { return this === document ? g : null; }
  get scrollingElement() { return this.documentElement; }
  get hidden() { return !shown; }
  get visibilityState() { return shown ? 'visible' : 'hidden'; }
  get compatMode() { return 'CSS1Compat'; }
  get characterSet() { return 'UTF-8'; }
  get charset() { return 'UTF-8'; }
  get contentType() { return 'text/html'; }
  get doctype() { return { name: 'html', publicId: '', systemId: '', nodeType: 10 }; }
  get implementation() { return { createHTMLDocument: (t = '') => new DOMParser().parseFromString(`<!doctype html><title>${t}</title><body>`, 'text/html'), createDocument: () => new Document(), hasFeature: () => true }; }
  get fonts() { return fonts; }
  get timeline() { return { currentTime: $.now() }; }
  get dir() { return this.documentElement.dir; }
  set dir(v) { this.documentElement.dir = v; }
  get designMode() { return 'off'; }
  get fullscreenElement() { return null; }
  get fullscreenEnabled() { return false; }
  get pointerLockElement() { return null; }
  write(...a) { const f = fragmentOf(a.join('')); each(f, (e) => { e._ran = undefined; }); if (current?.isConnected) current.after(f); else this.body?.append(f); }
  writeln(...a) { this.write(...a, '\n'); }
  open() { return this; }
  close() {}
  execCommand() { return false; }
  queryCommandSupported() { return false; }
  getSelection() { return selection; }
  exitFullscreen() { return Promise.resolve(); }
  exitPointerLock() {}
  startViewTransition(f) { const p = Promise.resolve().then(typeof f === 'function' ? f : f?.update); return { finished: p, ready: p, updateCallbackDone: p, skipTransition() {} }; }
}
class HTMLDocument extends Document {}
handled(Document.prototype, NAMES);
for (const m of [Parent, Finders, Child]) hide(Element.prototype, m);
for (const m of [Parent, Finders]) hide(Document.prototype, m);
hide(DocumentFragment.prototype, Parent); hide(CharacterData.prototype, Child);
const document = adopt(Object.create(HTMLDocument.prototype), 0);
class NodeFilter {}
hide(NodeFilter, { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256 });
class TreeWalker {
  constructor(r, w, f) { this.root = r; this.whatToShow = w >>> 0; this.filter = f; this.currentNode = r; }
  _ok(n) { const f = this.filter; return !((1 << (n.nodeType - 1)) & this.whatToShow) ? 3 : !f ? 1 : typeof f === 'function' ? f(n) : f.acceptNode(n); }
  _to(n) { return (this.currentNode = n); }
  nextNode() {
    let n = this.currentNode, r = 1;
    for (;;) {
      if (r !== 2 && n.firstChild) n = n.firstChild; else { while (n && n !== this.root && !n.nextSibling) n = n.parentNode; if (!n || n === this.root) return null; n = n.nextSibling; }
      r = this._ok(n); if (r === 1) return this._to(n);
    }
  }
  previousNode() { let n = this.currentNode; while (n !== this.root) { let p = n.previousSibling; if (p) while (p.lastChild) p = p.lastChild; n = p ?? n.parentNode; if (!n) return null; if (this._ok(n) === 1) return this._to(n); } return null; }
  parentNode() { let n = this.currentNode; while (n && n !== this.root) { n = n.parentNode; if (n && this._ok(n) === 1) return this._to(n); } return null; }
  _side(c, k) { for (; c; c = c[k]) if (this._ok(c) === 1) return this._to(c); return null; }
  firstChild() { return this._side(this.currentNode.firstChild, 'nextSibling'); }
  lastChild() { return this._side(this.currentNode.lastChild, 'previousSibling'); }
  nextSibling() { return this._side(this.currentNode.nextSibling, 'nextSibling'); }
  previousSibling() { return this._side(this.currentNode.previousSibling, 'previousSibling'); }
}
const at = (n) => $.kids(n.parentNode[ID]).indexOf(n[ID]);
class Range {
  constructor() { this.startContainer = this.endContainer = document; this.startOffset = this.endOffset = 0; }
  get collapsed() { return this.startContainer === this.endContainer && this.startOffset === this.endOffset; }
  get commonAncestorContainer() { let n = this.startContainer; while (n && !n.contains(this.endContainer)) n = n.parentNode; return n; }
  setStart(n, o) { this.startContainer = n; this.startOffset = o; }
  setEnd(n, o) { this.endContainer = n; this.endOffset = o; }
  setStartBefore(n) { this.setStart(n.parentNode, at(n)); }
  setStartAfter(n) { this.setStart(n.parentNode, at(n) + 1); }
  setEndBefore(n) { this.setEnd(n.parentNode, at(n)); }
  setEndAfter(n) { this.setEnd(n.parentNode, at(n) + 1); }
  selectNode(n) { this.setStartBefore(n); this.setEndAfter(n); }
  selectNodeContents(n) { this.setStart(n, 0); this.setEnd(n, n.length ?? n.childNodes.length); }
  collapse(s) { if (s) this.setEnd(this.startContainer, this.startOffset); else this.setStart(this.endContainer, this.endOffset); }
  _in() { const s = this.startContainer; return s !== this.endContainer ? null : s instanceof CharacterData ? s : [...s.childNodes].slice(this.startOffset, this.endOffset); }
  deleteContents() { const x = this._in(); if (x instanceof CharacterData) x.deleteData(this.startOffset, this.endOffset - this.startOffset); else x?.forEach(take); this.collapse(true); }
  extractContents() { const f = this.cloneContents(); this.deleteContents(); return f; }
  cloneContents() { const f = new DocumentFragment(), x = this._in(); if (x instanceof CharacterData) f.append(this.toString()); else x?.forEach((n) => f.append(n.cloneNode(true))); return f; }
  insertNode(n) { const s = this.startContainer; if (s instanceof Text) s.splitText(this.startOffset).before(n); else put(s, n, s.childNodes[this.startOffset] ?? null); }
  surroundContents(n) { n.append(this.extractContents()); this.insertNode(n); }
  createContextualFragment(h) { const f = fragmentOf(h); each(f, (e) => { e._ran = undefined; }); return f; }
  cloneRange() { return Object.assign(new Range(), this); }
  getBoundingClientRect() { const c = this.commonAncestorContainer; return (c instanceof Element ? c : c?.parentElement)?.getBoundingClientRect() ?? new DOMRect(); }
  getClientRects() { return [this.getBoundingClientRect()]; }
  toString() { const x = this._in(); return x instanceof CharacterData ? x.data.slice(this.startOffset, this.endOffset) : x?.map((n) => n.textContent).join('') ?? ''; }
  detach() {}
}
class Selection {
  #r = null;
  get rangeCount() { return this.#r ? 1 : 0; }
  get isCollapsed() { return this.#r?.collapsed ?? true; }
  get type() { return this.#r ? (this.isCollapsed ? 'Caret' : 'Range') : 'None'; }
  get anchorNode() { return this.#r?.startContainer ?? null; }
  get focusNode() { return this.#r?.endContainer ?? null; }
  get anchorOffset() { return this.#r?.startOffset ?? 0; }
  get focusOffset() { return this.#r?.endOffset ?? 0; }
  getRangeAt(i) { if (!this.#r) throw new DOMException(`${i} is not a valid index.`, 'IndexSizeError'); return this.#r; }
  addRange(r) { this.#r = r; }
  removeAllRanges() { this.#r = null; }
  removeRange() { this.#r = null; }
  empty() { this.#r = null; }
  setBaseAndExtent(a, b, c, d) { this.#r = new Range(); this.#r.setStart(a, b); this.#r.setEnd(c, d); }
  collapse(n, o = 0) { if (n) this.setBaseAndExtent(n, o, n, o); else this.#r = null; }
  selectAllChildren(n) { this.#r = new Range(); this.#r.selectNodeContents(n); }
  extend(n, o = 0) { this.#r?.setEnd(n, o); }
  containsNode() { return false; }
  modify() {}
  toString() { return this.#r?.toString() ?? ''; }
}
const selection = new Selection();
const fonts = Object.assign(new EventTarget(), { status: 'loaded', load: () => Promise.resolve([]), check: () => true, add() {}, delete() {}, clear() {}, forEach() {}, size: 0 });
fonts.ready = Promise.resolve(fonts);
class DOMParser { parseFromString(s) { return wrap($.parsePage(S(s))); } }
class XMLSerializer { serializeToString(n) { return $.html(n[ID], true); } }

// ---- running the page's scripts
const runCode = (src, url, e) => { const was = current; current = e; try { $.run(src, url); } catch (err) { fail(err); } finally { if (!was) try { $.jobs(); } catch (err) { fail(err); } current = was; } };
let inlines = 0;
const inlineName = () => `${$.url().split('#')[0]}#script${++inlines}`;
// classic, module, map, or null for something that isn't a script at all
const scriptKind = (e) => {
  const t = lower(e.getAttribute('type') ?? '').trim();
  if (t === 'module') return 'module';
  if (t === 'importmap') return 'map';
  return (t === '' || /^(text|application)\/(x-)?(java|ecma)script$/.test(t)) && !e.hasAttribute('nomodule') ? 'classic' : null;
};
const readMap = (e) => guard(() => { for (const [k, u] of Object.entries(JSON.parse(e.textContent).imports ?? {})) $.importMap(k, $.join($.base(), u)); });
const askedFor = new Map();
const fetchScript = (e) => { const u = $.join($.base(), e.getAttribute('src')); let p = askedFor.get(u); if (!p) { askedFor.set(u, p = askScript(u)); const drop = () => askedFor.delete(u); p.then(() => setTimeout(drop, 15000), drop); } return p; };
const askScript = async (u) => { const r = await request('GET', u, {}, null, 3, true); if (r.status >= 400) throw new Error(`${u} answered ${r.status}`); return { src: utf8(r.body), url: u }; };
const lost = (e, err) => { $.log('error', S(err?.message ?? err)); fire(e, new Event('error')); };
const runModule = async (e, src, url) => { try { await $.module(url, src); if (e.hasAttribute('src')) fire(e, new Event('load')); } catch (err) { fail(err); fire(e, new Event('error')); } };
const runFetched = (e, kind, r) => { if (kind === 'module') return runModule(e, r.src, r.url); runCode(r.src, r.url, e); fire(e, new Event('load')); };
// A script element put in by another script: run now if inline, once fetched if not.
const runScript = (e) => {
  const kind = scriptKind(e), src = e.hasAttribute('src');
  if (e._ran || !kind || !e.isConnected || (!src && !e.textContent)) return;
  e._ran = true;
  if (kind === 'map') readMap(e); else if (src) fetchScript(e).then((r) => runFetched(e, kind, r), (err) => lost(e, err)); else if (kind === 'module') runModule(e, e.textContent, inlineName()); else runCode(e.textContent, inlineName(), e);
};
const start = async () => {
  const all = [...document.querySelectorAll('script')].map((e) => ({ e, kind: scriptKind(e), src: e.hasAttribute('src') })).filter((s) => s.kind), after = [], loose = [];
  for (const { e, kind } of all) if (kind === 'map') { e._ran = true; readMap(e); }
  // Everything is asked for at once, and run in the order written.
  for (const s of all) if (s.src && s.kind !== 'map') s.got = fetchScript(s.e).catch((err) => ({ err }));
  for (const e of document.querySelectorAll('img')) loadPicture(e);
  for (const e of document.querySelectorAll('link')) loadSheet(e);
  const run = async (s) => { if (!s.src) return s.kind === 'module' ? runModule(s.e, s.e.textContent, inlineName()) : runCode(s.e.textContent, inlineName(), s.e); const r = await s.got; return r.err ? lost(s.e, r.err) : runFetched(s.e, s.kind, r); };
  for (const s of all) {
    const has = (k) => s.e.hasAttribute(k);
    if (s.e._ran) continue;
    s.e._ran = true;
    if (has('async') && (s.src || s.kind === 'module')) loose.push(run(s)); else if (s.kind === 'module' || (s.src && has('defer'))) after.push(s); else if (s.src) await run(s); else run(s);
  }
  ready = 'interactive'; fire(document, new Event('readystatechange'));
  for (const s of after) await run(s);
  fire(document, new Event('DOMContentLoaded', { bubbles: true }));
  await Promise.all(loose);
  const pics = [...pictures.values()].flat().filter((e) => e.isConnected && e.loading !== 'lazy');
  if (pics.length) await Promise.race([Promise.allSettled(pics.map((e) => e.decode())), new Promise((r) => setTimeout(r, 8000))]);
  ready = 'complete'; loadedAt = $.now();
  fire(document, new Event('readystatechange')); fire(g, new Event('load')); fire(g, new kinds.PageTransitionEvent('pageshow'));
};

// ---- errors and the console
const report = (e) => {
  const text = $.why(e), m = text.match(/((?:https?|file):[^\s()]+?):(\d+):(\d+)/);
  if (fire(g, new kinds.ErrorEvent('error', { cancelable: true, message: 'Uncaught ' + text.split('\n')[0], filename: m?.[1] ?? '', lineno: +(m?.[2] ?? 0), colno: +(m?.[3] ?? 0), error: e }))) $.log('error', text);
};
const counts = {}, clocks = {};
let indent = '';
const format = (a) => {
  if (typeof a[0] !== 'string' || !/%[sdifoOc]/.test(a[0])) return a;
  let i = 1;
  const f = a[0].replace(/%([sdifoOc%])/g, (m, c) => { if (c === '%') return '%'; if (i >= a.length) return m; const v = a[i++]; return c === 'c' ? '' : c === 'd' || c === 'i' ? S(parseInt(v)) : c === 'f' ? S(+v) : typeof v === 'object' ? $.why(v) : S(v); });
  return [f, ...a.slice(i)];
};
const say = (k) => (...a) => { a = format(a); $.log(k, ...(indent ? [indent, ...a] : a)); };
const clock = (l) => `${l}: ${($.now() - (clocks[l] ?? $.now())).toFixed(1)} ms`;
const console = {
  log: say('log'), info: say('info'), warn: say('warn'), error: say('error'), debug: say('debug'), trace: say('log'), dir: say('log'), dirxml: say('log'), table: say('log'),
  assert(c, ...a) { if (!c) console.error('Assertion failed:', ...a); }, count(l = 'default') { console.log(`${l}: ${(counts[l] = (counts[l] || 0) + 1)}`); }, countReset(l = 'default') { counts[l] = 0; },
  group(...a) { if (a.length) console.log(...a); indent += '  '; }, groupCollapsed(...a) { console.group(...a); }, groupEnd() { indent = indent.slice(2); },
  time(l = 'default') { clocks[l] = $.now(); }, timeEnd(l = 'default') { console.log(clock(l)); delete clocks[l]; }, timeLog(l = 'default', ...a) { console.log(clock(l), ...a); }, clear() {}, timeStamp() {}, profile() {}, profileEnd() {},
};

// ---- time
const timers = new Map(), byTimer = new Map();
let handles = 0, deep = 0, frames = [];
const later = (f, ms, rep, a) => {
  const h = ++handles, depth = deep + 1;
  if (typeof f !== 'function') { const s = S(f); f = () => $.run(s, $.url()); }
  ms = Math.max(+ms || 0, rep || depth > 5 ? 4 : 0);
  const t = { h, f, a, ms, rep, depth, i: $.timer(ms) };
  timers.set(h, t); byTimer.set(t.i, t);
  return h;
};
const setTimeout = (f, ms, ...a) => later(f, ms, false, a), setInterval = (f, ms, ...a) => later(f, ms, true, a);
const clearTimeout = (h) => { const t = timers.get(+h); if (t) { timers.delete(t.h); byTimer.delete(t.i); $.noTimer(t.i); } };
const requestAnimationFrame = (f) => { const id = ++handles; frames.push({ id, f }); $.frame(); return id; };
const cancelAnimationFrame = (id) => { const x = frames.find((q) => q.id === id); if (x) x.f = null; };
const requestIdleCallback = (f) => setTimeout(() => f({ didTimeout: false, timeRemaining: () => 12 }), 1);
const queueMicrotask = (f) => { if (typeof f !== 'function') throw new TypeError("parameter 1 is not of type 'Function'."); Promise.resolve().then(() => guard(f)); };

// ---- where the page is
class Location {
  get href() { return $.url(); }
  set href(v) { go(v, false); }
  assign(v) { go(v, false); }
  replace(v) { go(v, true); }
  reload() { $.go($.url(), 1); }
  toString() { return this.href; }
  get ancestorOrigins() { return []; }
}
for (const k of ['protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin']) dp(Location.prototype, k, { get() { return URL.parse($.url())?.[k] ?? ''; }, set(v) { const u = new URL($.url()); if (k !== 'origin') { u[k] = v; go(u.href, false); } }, enumerable: true, configurable: true });
const location = new Location(), entries = [{ s: null, u: $.url() }];
let state = null, place = 0;
const bare = (u) => u.split('#')[0];
const go = (v, rep) => {
  v = S(v);
  if (/^\s*javascript:/i.test(v)) { runCode(utf8(unpercent(v.replace(/^\s*javascript:/i, ''))), $.url(), null); return; }
  const newURL = $.join($.base(), v), oldURL = $.url();
  if (!newURL.includes('#') || bare(newURL) !== bare(oldURL)) { $.go(newURL, rep ? 1 : 0); return; }
  if (newURL !== oldURL) { remember(null, newURL, rep); setTimeout(() => { fire(g, new kinds.PopStateEvent('popstate', { state: null })); fire(g, new kinds.HashChangeEvent('hashchange', { oldURL, newURL })); }); }
  toHash();
};
const toHash = () => { const h = utf8(unpercent(location.hash.slice(1))); if (h === '' || h === 'top') $.scroll(scroll()[0], 0); else (document.getElementById(h) ?? document.getElementsByName(h)[0])?.scrollIntoView(); };
const remember = (s, u, rep) => { if (!$.setUrl(u, rep)) return false; state = s; if (!rep) entries.splice(++place); entries[place] = { s, u }; return true; };
class History {
  get length() { return entries.length; }
  get state() { return state; }
  get scrollRestoration() { return 'auto'; }
  set scrollRestoration(v) {}
  _set(s, u, rep) { const full = u == null ? $.url() : $.join($.base(), S(u)); if (!remember(structuredClone(s ?? null), full, rep)) throw new DOMException(`A history state object with URL '${full}' cannot be created in a document with origin '${location.origin}'.`, 'SecurityError'); }
  pushState(s, t, u) { this._set(s, u, false); }
  replaceState(s, t, u) { this._set(s, u, true); }
  back() { this.go(-1); }
  forward() { this.go(1); }
  go(n = 0) { if (n) $.step(n); else location.reload(); }
}
// The window went back or forward within this page.
const moved = (newURL) => {
  const oldURL = entries[place].u;
  let i = [place - 1, place + 1].find((k) => entries[k]?.u === newURL) ?? entries.findIndex((e) => e.u === newURL);
  if (i < 0) { i = place + 1; entries.splice(i, Infinity, { s: null, u: newURL }); }
  place = i; state = entries[i].s;
  fire(g, new kinds.PopStateEvent('popstate', { state }));
  if (oldURL !== newURL && bare(oldURL) === bare(newURL)) { fire(g, new kinds.HashChangeEvent('hashchange', { oldURL, newURL })); toHash(); }
};

// ---- storage
class Storage {
  constructor(m, save) {
    hide(this, { _m: m, _s: save });
    const own = (k) => typeof k === 'symbol' || k in Storage.prototype || k === '_m' || k === '_s';
    return new Proxy(this, {
      get: (t, k) => { const v = own(k) ? t[k] : t._m().get(k); return typeof v === 'function' ? v.bind(t) : v; }, set: (t, k, v) => { t.setItem(k, v); return true; }, has: (t, k) => own(k) || t._m().has(k), deleteProperty: (t, k) => { t.removeItem(k); return true; },
      ownKeys: (t) => [...t._m().keys()], getOwnPropertyDescriptor: (t, k) => (t._m().has(k) ? { value: t._m().get(k), writable: true, enumerable: true, configurable: true } : undefined), defineProperty: (t, k, d) => { t.setItem(k, d.value); return true; },
    });
  }
  get length() { return this._m().size; }
  key(i) { return [...this._m().keys()][i] ?? null; }
  getItem(k) { return this._m().get(S(k)) ?? null; }
  setItem(k, v) { k = S(k); v = S(v); const m = this._m(); if (m.get(k) === v) return; if (k.length + v.length > 5e6) throw new DOMException(`Setting the value of '${k}' exceeded the quota.`, 'QuotaExceededError'); m.set(k, v); this._s(); }
  removeItem(k) { if (this._m().delete(S(k))) this._s(); }
  clear() { if (this._m().size) { this._m().clear(); this._s(); } }
}
hide(Storage.prototype, { _m: null, _s: null });
let kept = null, saving = false;
const local = () => { if (!kept) try { kept = new Map(Object.entries(JSON.parse($.stored() ?? '{}'))); } catch { kept = new Map(); } return kept; };
const saveNow = () => { if (saving) { saving = false; $.store(JSON.stringify(Object.fromEntries(kept))); } };
const localStorage = new Storage(local, () => { if (!saving) { saving = true; setTimeout(saveNow, 200); } });
const session = new Map(), sessionStorage = new Storage(() => session, () => {});

// ---- observers are asked after each time the page has been drawn
const queries = new Set(), seers = new Set(), sizers = new Set();
class MediaQueryList extends EventTarget { constructor(q) { super(); this.media = q; hide(this, { _was: $.media(q) }); queries.add(this); } get matches() { return $.media(this.media); } addListener(f) { this.addEventListener('change', f); } removeListener(f) { this.removeEventListener('change', f); } }
handled(MediaQueryList.prototype, ['change']);
let asked = false;
const observe = () => { for (const o of [...sizers, ...seers]) o._look(); };
const askSoon = () => { if (!asked) { asked = true; setTimeout(() => { asked = false; observe(); }); } };
class IntersectionObserver {
  constructor(f, o) { hide(this, { _f: f, _m: new Map() }); this.root = o?.root ?? null; this.rootMargin = o?.rootMargin || '0px'; this.thresholds = [].concat(o?.threshold ?? 0).map(Number).sort((a, b) => a - b); }
  observe(e) { if (!this._m.has(e)) this._m.set(e, null); seers.add(this); askSoon(); }
  unobserve(e) { this._m.delete(e); }
  disconnect() { this._m.clear(); seers.delete(this); }
  takeRecords() { return []; }
  _look() {
    const [vw, vh, sx, sy] = $.view(), m = this.rootMargin.trim().split(/\s+/), rootBounds = this.root instanceof Element ? this.root.getBoundingClientRect() : new DOMRect(0, 0, vw, vh);
    const grow = (i, size) => { const x = m[i] ?? m[i - 2] ?? m[0]; return px(x) * (x.endsWith('%') ? size / 100 : 1); };
    const T = rootBounds.top - grow(0, rootBounds.height), R = rootBounds.right + grow(1, rootBounds.width), B = rootBounds.bottom + grow(2, rootBounds.height), L = rootBounds.left - grow(3, rootBounds.width), out = [];
    for (const [e, was] of this._m) {
      const b = $.rect(e[ID]), r = b ? new DOMRect(b[0] - sx, b[1] - sy, b[2], b[3]) : new DOMRect();
      const x = Math.max(r.left, L), y = Math.max(r.top, T), w = Math.min(r.right, R) - x, h = Math.min(r.bottom, B) - y, hit = !!b && w >= 0 && h >= 0, area = r.width * r.height;
      const ratio = !hit ? 0 : area > 0 ? (w * h) / area : 1, step = hit ? this.thresholds.filter((t) => ratio >= t).length : -1;
      if (step === was) continue;
      this._m.set(e, step);
      out.push({ target: e, isIntersecting: step > 0, intersectionRatio: ratio, boundingClientRect: r, intersectionRect: hit ? new DOMRect(x, y, w, h) : new DOMRect(), rootBounds, time: $.now() });
    }
    if (out.length) guard(() => this._f.call(this, out, this));
  }
}
class ResizeObserver {
  constructor(f) { hide(this, { _f: f, _m: new Map() }); }
  observe(e) { if (!this._m.has(e)) this._m.set(e, null); sizers.add(this); askSoon(); }
  unobserve(e) { this._m.delete(e); }
  disconnect() { this._m.clear(); sizers.delete(this); }
  _look() {
    const out = [];
    for (const [e, was] of this._m) {
      const [, , w, h] = $.rect(e[ID]) ?? [0, 0, 0, 0], k = `${w}x${h}`;
      if (k === was) continue;
      this._m.set(e, k);
      const pad = (s) => px($.computed(e[ID], `padding-${s}`)), l = pad('left'), t = pad('top'), inlineSize = Math.max(0, w - l - pad('right') - edge(e, 'left') - edge(e, 'right')), blockSize = Math.max(0, h - t - pad('bottom') - edge(e, 'top') - edge(e, 'bottom')), size = [{ inlineSize, blockSize }];
      out.push({ target: e, contentRect: new DOMRect(l, t, inlineSize, blockSize), contentBoxSize: size, devicePixelContentBoxSize: size, borderBoxSize: [{ inlineSize: w, blockSize: h }] });
    }
    if (out.length) guard(() => this._f.call(this, out, this));
  }
}
class PerformanceObserver { observe() {} disconnect() {} takeRecords() { return []; } static get supportedEntryTypes() { return []; } }

// ---- odds and ends
const marks = [], born = Date.now() - $.now();
class Performance extends EventTarget {
  now() { return $.now(); }
  get timeOrigin() { return born; }
  mark(name) { const m = { name: S(name), entryType: 'mark', startTime: $.now(), duration: 0 }; marks.push(m); return m; }
  measure(name, a, b) { const find = (n) => marks.findLast((x) => x.name === n)?.startTime, startTime = find(a) ?? 0, m = { name: S(name), entryType: 'measure', startTime, duration: (find(b) ?? $.now()) - startTime }; marks.push(m); return m; }
  getEntries() { return marks.slice(); }
  getEntriesByName(n) { return marks.filter((m) => m.name === n); }
  getEntriesByType(t) { return t === 'navigation' ? [{ entryType: t, name: $.url(), startTime: 0, duration: loadedAt, type: 'navigate', domContentLoadedEventEnd: loadedAt, loadEventEnd: loadedAt, responseStart: 0 }] : marks.filter((m) => m.entryType === t); }
  clearMarks() { marks.length = 0; }
  clearMeasures() {}
  setResourceTimingBufferSize() {}
  get timing() { return { navigationStart: born, responseStart: born, domContentLoadedEventEnd: born + loadedAt, loadEventEnd: born + loadedAt }; }
  get navigation() { return { type: 0, redirectCount: 0 }; }
}
const performance = new Performance();
const crypto = {
  getRandomValues(a) { if (!ArrayBuffer.isView(a)) throw new TypeError('parameter 1 is not a typed array'); if (a.byteLength > 65536) throw new DOMException('Too many bytes asked for at once', 'QuotaExceededError'); return $.random(a); },
  randomUUID() { const b = $.random(new Uint8Array(16)); b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128; return Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('').replace(/^(.{8})(.{4})(.{4})(.{4})/, '$1-$2-$3-$4-'); },
  subtle: { digest: async (a, d) => { if (lower(a?.name ?? a) !== 'sha-256') throw new DOMException('Only SHA-256 is available', 'NotSupportedError'); return $.sha256(toBytes(d)).buffer; } },
};
const structuredClone = (v) => {
  const seen = new Map(), no = (x) => { throw new DOMException(`${S(x)} could not be cloned.`, 'DataCloneError'); };
  const copy = (x) => {
    if (typeof x === 'function' || typeof x === 'symbol') no(x);
    if (typeof x !== 'object' || x === null) return x;
    if (seen.has(x)) return seen.get(x);
    if (x instanceof Node) no('A node');
    const keep = (y) => { seen.set(x, y); return y; };
    if (x instanceof Blob || x instanceof ImageData || x instanceof ImageBitmap) return keep(x);
    if (x instanceof Date) return keep(new Date(+x));
    if (x instanceof RegExp) return keep(new RegExp(x.source, x.flags));
    if (x instanceof ArrayBuffer) return keep(x.slice(0));
    if (x instanceof DataView) return keep(new DataView(copy(x.buffer), x.byteOffset, x.byteLength));
    if (ArrayBuffer.isView(x)) return keep(new x.constructor(x));
    if (x instanceof Number || x instanceof String || x instanceof Boolean) return keep(Object(x.valueOf()));
    if (x instanceof Map) { const o = keep(new Map()); for (const [k, y] of x) o.set(copy(k), copy(y)); return o; }
    if (x instanceof Set) { const o = keep(new Set()); for (const y of x) o.add(copy(y)); return o; }
    if (x instanceof Error) { const o = keep(new ({ TypeError, RangeError, SyntaxError, ReferenceError, EvalError, URIError }[x.name] ?? Error)(x.message)); o.stack = x.stack; if ('cause' in x) o.cause = copy(x.cause); return o; }
    const o = keep(Array.isArray(x) ? new Array(x.length) : {});
    for (const k of Object.keys(x)) o[k] = copy(x[k]);
    return o;
  };
  return copy(v);
};
const post = (t, d, x) => setTimeout(() => fire(t, new kinds.MessageEvent('message', { data: d, ...x })));
class MessagePort extends EventTarget { constructor() { super(); hide(this, { _o: null, _q: [], _on: false }); } postMessage(d) { const o = this._o; if (!o) return; d = structuredClone(d); if (o._on || handlers.get(o)?.message) post(o, d); else o._q.push(d); } start() { this._on = true; for (const d of this._q.splice(0)) post(this, d); } close() { this._o = null; } }
handled(MessagePort.prototype, ['message', 'messageerror']);
class MessageChannel { constructor() { this.port1 = new MessagePort(); this.port2 = new MessagePort(); this.port1._o = this.port2; this.port2._o = this.port1; } }
const channels = new Set();
class BroadcastChannel extends EventTarget { constructor(n) { super(); this.name = S(n); channels.add(this); } postMessage(d) { d = structuredClone(d); for (const c of channels) if (c !== this && c.name === this.name) post(c, d); } close() { channels.delete(this); } }
handled(BroadcastChannel.prototype, ['message', 'messageerror']);
// What a property is when nothing sets it.
const UNSET = { display: 'inline', position: 'static', visibility: 'visible', opacity: '1', float: 'none', clear: 'none', overflow: 'visible', 'overflow-x': 'visible', 'overflow-y': 'visible', transform: 'none', 'z-index': 'auto', 'text-align': 'start', 'white-space': 'normal', cursor: 'auto', 'pointer-events': 'auto', 'background-color': 'rgba(0, 0, 0, 0)', 'background-image': 'none', color: 'rgb(0, 0, 0)', 'font-weight': '400', 'font-style': 'normal', 'flex-direction': 'row', 'box-sizing': 'content-box', 'transition-duration': '0s', 'transition-delay': '0s', 'transition-property': 'all', 'animation-duration': '0s', 'animation-delay': '0s', 'animation-name': 'none', direction: 'ltr', 'line-height': 'normal', 'user-select': 'auto', content: 'normal', width: 'auto', height: 'auto', 'max-width': 'none', 'max-height': 'none', 'min-width': 'auto', 'min-height': 'auto', top: 'auto', left: 'auto', right: 'auto', bottom: 'auto', filter: 'none', 'clip-path': 'none', 'box-shadow': 'none' };
const getComputedStyle = (e, part) => {
  if (!(e instanceof Element)) throw new TypeError("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'.");
  const box = /^::?before$/.test(part ?? '') ? 0 : /^::?after$/.test(part ?? '') ? 1 : -1;
  return extra(e, 'cs' + box, () => {
    const val = (k) => { const v = box < 0 ? $.computed(e[ID], k) : $.added(e[ID], box, k) ?? (k === 'content' ? 'none' : null); return v === null ? UNSET[k] ?? (/^(margin|padding|border-.*-?(width|radius)|letter-spacing|gap|row-gap|column-gap)/.test(k) ? '0px' : '') : k === 'font-weight' ? { normal: '400', bold: '700' }[v] ?? v : v; };
    const own = { getPropertyValue: (k) => val(propName(k)), getPropertyPriority: () => '', removeProperty: () => '', item: () => '', length: 0, cssText: '', setProperty() { throw new DOMException('These styles are computed, and therefore read-only.', 'NoModificationAllowedError'); } };
    return new Proxy(Object.create(CSSStyleDeclaration.prototype), { get: (t, k) => (Object.hasOwn(own, k) ? own[k] : typeof k === 'symbol' ? undefined : val(dash(k))), set: () => true, has: () => true });
  });
};
const CSS = {
  escape: (s) => S(s).replace(/[\0-\x1f\x7f]|^-?\d|^-$|[^\w\u0080-\uffff-]/g, (c) => { const l = c.at(-1); return c === '\0' ? '\ufffd' : /[\0-\x1f\x7f\d]/.test(l) ? `${c.length > 1 ? '-' : ''}\\${l.charCodeAt(0).toString(16)} ` : '\\' + c; }),
  supports: (a, b) => { a = S(a); if (/^selector\(/.test(a)) return $.cssOk(a.slice(9, -1)); const p = b === undefined ? a.replace(/^\(|\)$/g, '').split(':')[0].trim() : a; return /^(--|display$|position$|color|background|margin|padding|border|flex|grid|gap|width|height|font|transform|opacity|overflow|object-|aspect-ratio|inset|top|left|right|bottom|z-index|text-|line-height|letter-spacing|max-|min-|align-|justify-|float|clear|visibility|white-space|word-|box-|list-style|vertical-align|cursor)/.test(p); },
  registerProperty() {},
};

// ---- what the person does
const typable = (e) => (e instanceof HTMLTextAreaElement || (e instanceof HTMLInputElement && !/^(hidden|checkbox|radio|submit|button|reset|image|file|range|color)$/.test(e.type))) && !e.readOnly && !e.disabled;
const changed = (e) => { if (e._dirty) { e._dirty = false; fire(e, new Event('change', { bubbles: true })); } };
const setFocus = (e) => {
  if (e === focused || e?.disabled) return;
  const old = focused;
  focused = e;
  if (old?.isConnected) { changed(old); fire(old, new FocusEvent('blur', { relatedTarget: e })); fire(old, new FocusEvent('focusout', { bubbles: true, relatedTarget: e })); }
  if (e) { fire(e, new FocusEvent('focus', { relatedTarget: old })); fire(e, new FocusEvent('focusin', { bubbles: true, relatedTarget: old })); }
  if (focused === e) $.tell(e && typable(e) ? 'focus' : 'blur', e ? e[ID] : 0);
};
const mods = (m) => ({ shiftKey: !!(m & 1), ctrlKey: !!(m & 2), altKey: !!(m & 4) });
const mouse = (x, y, m, o) => ({ bubbles: true, cancelable: true, composed: true, view: g, detail: 1, clientX: x, clientY: y, screenX: x, screenY: y, ...mods(m), ...o });
const real = (e) => { e.isTrusted = true; return e; };
// A click: tell the page, then do what the thing clicked normally does.
const userClick = (e, x, y, button, m, trusted) => {
  if (e.closest('button:disabled, input:disabled, select:disabled, textarea:disabled')) return;
  const box = e instanceof HTMLInputElement && /^(checkbox|radio)$/.test(e.type), was = box && e.checked, before = box && e.type === 'radio' ? mates(e).find((r) => r.checked) : null;
  if (box) e.checked = e.type === 'radio' || !was;
  const ev = new PointerEvent('click', mouse(x, y, m, { button })), ok = fire(e, trusted ? real(ev) : ev);
  if (box) {
    if (!ok) { e.checked = was; if (before) before.checked = true; } else if (e.checked !== was) { fire(e, new Event('input', { bubbles: true })); fire(e, new Event('change', { bubbles: true })); }
    return;
  }
  if (ok) for (let n = e; n instanceof Element; n = n.parentElement) if (act(n, e, x, y, m, trusted)) return;
};
const act = (n, e, x, y, m, trusted) => {
  if (n instanceof HTMLAnchorElement && n.hasAttribute('href')) {
    if (n.hasAttribute('download') && /^(blob|data):/i.test(n.href)) { const h = n.href; request('GET', h).then((r) => $.save(n.download || 'download', r.body), () => {}); } else if (n.hasAttribute('download') || m & 2 || n.target === '_blank') $.go(n.href, 2); else go(n.getAttribute('href'), false);
  } else if (n instanceof HTMLButtonElement || (n instanceof HTMLInputElement && /^(submit|image|reset|button)$/.test(n.type))) {
    const f = formOf(n);
    if (f && n.type === 'reset') f.reset(); else if (f && n.type !== 'button') submitForm(f, n);
  } else if (n instanceof HTMLLabelElement) {
    const c = n.control;
    if (!c || c.contains(e)) return false;
    if (/^(checkbox|radio)$/.test(c.type) || c instanceof HTMLButtonElement) userClick(c, x, y, 0, 0, trusted); else setFocus(c);
  } else if (n.localName === 'summary' && n.parentElement?.localName === 'details') n.parentElement.open = !n.parentElement.open;
  else if (n instanceof HTMLSelectElement) $.tell('choose', n[ID]);
  else return false;
  return true;
};
// The mouse went from one thing to another.
let over = null;
const crossed = (e, o) => {
  const p = over?.isConnected ? over : null, up = (n, other) => { const l = []; for (; n && !(other && n.contains(other)); n = n.parentElement) l.push(n); return l; };
  over = e;
  if (p) { fire(p, new PointerEvent('pointerout', { ...o, relatedTarget: e })); fire(p, new MouseEvent('mouseout', { ...o, relatedTarget: e })); }
  for (const n of up(p, e)) { fire(n, new PointerEvent('pointerleave', { ...o, bubbles: false, relatedTarget: e })); fire(n, new MouseEvent('mouseleave', { ...o, bubbles: false, relatedTarget: e })); }
  fire(e, new PointerEvent('pointerover', { ...o, relatedTarget: p })); fire(e, new MouseEvent('mouseover', { ...o, relatedTarget: p }));
  for (const n of up(e, p).reverse()) { fire(n, new PointerEvent('pointerenter', { ...o, bubbles: false, relatedTarget: p })); fire(n, new MouseEvent('mouseenter', { ...o, bubbles: false, relatedTarget: p })); }
};
// A slider follows the mouse.
let sliding = null;
const slide = (e, x) => {
  if (e.disabled) return;
  sliding = e;
  const r = e.getBoundingClientRect(), lo = +(e.min || 0), hi = +(e.max || 100), st = e.step === 'any' ? 0 : +e.step || 1, k = Math.min(1, Math.max(0, (x - r.left - 8) / Math.max(1, r.width - 16)));
  let v = lo + (hi - lo) * k;
  if (st) v = Math.min(hi, lo + Math.round((v - lo) / st) * st);
  v = S(+v.toFixed(6));
  if (v !== e.value) { e.value = v; e._dirty = true; fire(e, real(new Event('input', { bubbles: true }))); }
};
const keyTarget = (n) => (n ? wrap(n) : focused?.isConnected ? focused : document.body ?? document.documentElement);
let title = null;
const drawn = () => { observe(); if (title !== document.title) { title = document.title; $.tell('title', 0, title); } };
const both = (e, name, o) => { fire(e, real(new PointerEvent('pointer' + name, o))); return fire(e, real(new MouseEvent('mouse' + name, o))); };
// Everything the page's thread hands in. Mouse and keys: node, x, y, key, code, button, modifiers, value.
const hooks = {
  start() { start().catch(fail); },
  timer(i) {
    const t = byTimer.get(i);
    if (!t) return;
    byTimer.delete(i); if (!t.rep) timers.delete(t.h);
    deep = t.depth; guard(() => t.f.apply(g, t.a)); deep = 0;
    if (t.rep && timers.has(t.h)) { t.i = $.timer(t.ms); byTimer.set(t.i, t); }
  },
  frame(t) { const l = frames; frames = []; for (const x of l) if (x.f) guard(() => x.f(t)); drawn(); },
  painted: drawn, picture: arrived,
  reply(i, status, url, hs, body) { const p = flights.get(i); if (!p) return; flights.delete(i); if (status < 0) { p.reject(new TypeError(`Failed to fetch: ${url}`)); return; } const headers = []; for (let k = 0; k < hs.length; k += 2) headers.push([hs[k], hs[k + 1]]); p.resolve({ status, url, headers, body }); },
  resize() { fire(g, new UIEvent('resize')); for (const q of queries) { const m = q.matches; if (m !== q._was) { q._was = m; fire(q, new kinds.MediaQueryListEvent('change', { media: q.media, matches: m })); } } observe(); },
  scroll() { fire(document, new Event('scroll', { bubbles: true })); observe(); },
  shown(b) { shown = b; fire(document, new Event('visibilitychange', { bubbles: true })); },
  hash() { moved($.url()); },
  leave() { fire(g, new kinds.PageTransitionEvent('pagehide')); shown = false; fire(document, new Event('visibilitychange', { bubbles: true })); saveNow(); },
  rejection(reason, promise) { if (fire(g, new kinds.PromiseRejectionEvent('unhandledrejection', { cancelable: true, promise, reason }))) $.log('error', 'Unhandled promise rejection: ' + $.why(reason)); },
  down(n, x, y, k, c, button, m) { const e = wrap(n); if (!(e instanceof Element)) return; const go = both(e, 'down', mouse(x, y, m, { button, buttons: 1 << button, pressure: 0.5 })) && !button; if (go && e.type === 'range') slide(e, x); if (go) { const f = e.closest('input, textarea, select, button, a[href], [tabindex], label'); if (!(f instanceof HTMLLabelElement)) setFocus(f); } },
  up(n, x, y, k, c, button, m) { const e = wrap(n); sliding = null; if (e instanceof Element) { both(e, 'up', mouse(x, y, m, { button })); if (e._dirty && e.type === 'range') changed(e); } },
  click(n, x, y, k, c, button, m) { const e = wrap(n); if (!(e instanceof Element)) return; if (button === 2) fire(e, real(new MouseEvent('contextmenu', mouse(x, y, m, { button })))); else userClick(e, x, y, button, m, true); },
  dbl(n, x, y, k, c, button, m) { const e = wrap(n); if (e instanceof Element) fire(e, real(new MouseEvent('dblclick', mouse(x, y, m, { detail: 2 })))); },
  move(n, x, y, k, c, buttons, m) { const e = wrap(n), o = mouse(x, y, m, { buttons, detail: 0 }); if (!(e instanceof Element)) return; if (over !== e) crossed(e, o); both(e, 'move', o); if (sliding && buttons & 1) slide(sliding, x); },
  wheel(n, x, y, k, c, b, m, v) { const e = wrap(n); if (e instanceof Element) return !fire(e, real(new WheelEvent('wheel', mouse(x, y, m, { deltaY: +v })))); },
  keydown(n, x, y, key, code, keyCode, m) {
    const e = keyTarget(n);
    if (!fire(e, real(new KeyboardEvent('keydown', { bubbles: true, cancelable: true, composed: true, view: g, key, code, keyCode, repeat: !!(m & 8), ...mods(m) })))) return true;
    if (key === 'Enter' && e instanceof HTMLInputElement && typable(e)) {
      changed(e);
      const f = formOf(e), b = f?.elements.find((q) => q.type === 'submit');
      if (b) userClick(b, 0, 0, 0, 0, true); else if (f) submitForm(f, null);
      return true;
    } else if ((key === 'Enter' && e instanceof HTMLAnchorElement) || ((key === 'Enter' || key === ' ') && e instanceof HTMLButtonElement)) { userClick(e, 0, 0, 0, m, true); return true; }
  },
  keyup(n, x, y, key, code, keyCode, m) { fire(keyTarget(n), real(new KeyboardEvent('keyup', { bubbles: true, cancelable: true, composed: true, view: g, key, code, keyCode, ...mods(m) }))); },
  // The box on screen does the typing and says what it holds now.
  input(n, x, y, k, c, b, m, v) { const e = wrap(n); if (!(e instanceof Element)) return; keepDefault(e); $.setAttr(n, 'value', v); e._dirty = true; fire(e, real(new InputEvent('input', { bubbles: true, composed: true, inputType: 'insertText' }))); },
  focus(n) { const e = wrap(n); if (e !== focused) { focused = e; fire(e, new FocusEvent('focus')); fire(e, new FocusEvent('focusin', { bubbles: true })); } },
  blur(n) { const e = wrap(n); if (e !== focused) { changed(e); return; } focused = null; changed(e); fire(e, new FocusEvent('blur')); fire(e, new FocusEvent('focusout', { bubbles: true })); },
  chose(n, x) { const e = wrap(n); if (e instanceof HTMLSelectElement && e.selectedIndex !== x) { e.selectedIndex = x; fire(e, new Event('input', { bubbles: true })); fire(e, new Event('change', { bubbles: true })); } },
};
$.hook((k, ...a) => hooks[k]?.(...a));

// ---- the window
class Window extends EventTarget {}
class Navigator {}
const navigator = Object.create(Navigator.prototype), denied = () => Promise.reject(new DOMException('Not allowed', 'NotAllowedError')), userAgent = $.agent();
hide(Navigator.prototype, {
  userAgent, appVersion: userAgent.replace(/^Mozilla\//, ''), appName: 'Netscape', appCodeName: 'Mozilla', product: 'Gecko', platform: 'Win32', vendor: '', language: 'en-US', languages: Object.freeze(['en-US', 'en']), onLine: true, cookieEnabled: true, hardwareConcurrency: 4, maxTouchPoints: 0,
  doNotTrack: '1', globalPrivacyControl: true, webdriver: false, pdfViewerEnabled: false, plugins: [], mimeTypes: [], javaEnabled: () => false, vibrate: () => false,
  sendBeacon(u, d) { fetch(u, { method: 'POST', body: d, mode: 'no-cors', credentials: 'include' }).catch(() => {}); return true; },
  clipboard: { writeText: denied, readText: denied, write: denied, read: denied }, permissions: { query: async () => Object.assign(new EventTarget(), { state: 'denied' }) },
  storage: { estimate: async () => ({ usage: 0, quota: 5e6 }), persist: async () => false, persisted: async () => false }, userActivation: { isActive: true, hasBeenActive: true },
});
const screen = { get width() { return Math.round(view()[0]); }, get height() { return Math.round(view()[1]); }, get availWidth() { return this.width; }, get availHeight() { return this.height; }, availLeft: 0, availTop: 0, colorDepth: 24, pixelDepth: 24, orientation: Object.assign(new EventTarget(), { type: 'landscape-primary', angle: 0 }) };
function Image(w, h) { const e = document.createElement('img'); if (w !== undefined) e.width = w; if (h !== undefined) e.height = h; return e; }
function Audio(s) { const e = document.createElement('audio'); if (s !== undefined) e.src = s; return e; }
function Option(t, v, d, s) { const e = document.createElement('option'); if (t !== undefined) e.text = t; if (v !== undefined) e.value = v; if (s) e.selected = true; return e; }
Image.prototype = HTMLImageElement.prototype; Audio.prototype = byTag.audio.prototype; Option.prototype = HTMLOptionElement.prototype;
Object.setPrototypeOf(g, Window.prototype);
// An element's id is a name scripts can use, if nothing else has that name.
const byName = (k) => (typeof k === 'string' && k ? document.getElementById(k) ?? undefined : undefined);
Object.setPrototypeOf(Window.prototype, new Proxy(EventTarget.prototype, { get: (t, k, r) => (k in t ? Reflect.get(t, k, r) : byName(k)), has: (t, k) => k in t || byName(k) !== undefined, getOwnPropertyDescriptor: (t, k) => Reflect.getOwnPropertyDescriptor(t, k) }));
handled(g, NAMES);
// ---- things pages expect to find, kept small: what can't work here says so the way it would when it fails
const blank = (n, P = Object) => ({ [n]: class extends P { constructor() { throw new TypeError('Illegal constructor'); } } })[n];
const lateFail = (o, ...events) => { setTimeout(() => { for (const e of events) fire(o, e()); }); return o; };
class Worker extends EventTarget { constructor(u) { super(); this._u = S(u); lateFail(this, () => new kinds.ErrorEvent('error', { message: "This browser doesn't run background scripts yet.", cancelable: true })); } postMessage() {} terminate() {} }
class SharedWorker extends EventTarget { constructor(u) { super(); this.port = new MessageChannel().port1; lateFail(this, () => new Event('error')); } }
handled(Worker.prototype, ['message', 'messageerror', 'error']); handled(SharedWorker.prototype, ['error']);
class WebSocket extends EventTarget {
  constructor(u, p) { super(); u = new URL(S(u), $.base()); u.protocol = u.protocol.replace('http', 'ws'); if (!/^wss?:$/.test(u.protocol)) throw new DOMException('The address must start with ws or wss.', 'SyntaxError'); hide(this, { url: u.href, readyState: 0, protocol: '', extensions: '', bufferedAmount: 0, binaryType: 'blob' }); setTimeout(() => { if (this.readyState !== 3) { this.readyState = 3; fire(this, new Event('error')); fire(this, new kinds.CloseEvent('close', { code: 1006, wasClean: false })); } }); }
  send() { if (!this.readyState) throw new DOMException('Still connecting.', 'InvalidStateError'); }
  close() { if (this.readyState < 2) { this.readyState = 3; post2(this, new kinds.CloseEvent('close', { code: 1000, wasClean: true })); } }
}
const post2 = (t, e) => setTimeout(() => fire(t, e));
Object.entries({ CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 }).forEach(([k, value]) => { dp(WebSocket, k, { value }); dp(WebSocket.prototype, k, { value }); });
handled(WebSocket.prototype, ['open', 'message', 'error', 'close']);
class EventSource extends EventTarget { constructor(u) { super(); hide(this, { url: new URL(S(u), $.base()).href, readyState: 0, withCredentials: false }); setTimeout(() => { this.readyState = 2; fire(this, new Event('error')); }); } close() { this.readyState = 2; } }
Object.entries({ CONNECTING: 0, OPEN: 1, CLOSED: 2 }).forEach(([k, value]) => { dp(EventSource, k, { value }); dp(EventSource.prototype, k, { value }); });
handled(EventSource.prototype, ['open', 'message', 'error']);
class Notification extends EventTarget { constructor() { super(); post2(this, new Event('error')); } close() {} static requestPermission(f) { f?.('denied'); return Promise.resolve('denied'); } }
hide(Notification, { permission: 'denied', maxActions: 0 }); handled(Notification.prototype, ['click', 'close', 'error', 'show']);
// Nothing is kept in a database: opening one fails, as it does in other browsers' private windows.
class IDBRequest extends EventTarget {} class IDBOpenDBRequest extends IDBRequest {} handled(IDBRequest.prototype, ['success', 'error', 'blocked', 'upgradeneeded']);
class IDBFactory { open() { const r = new IDBOpenDBRequest(); hide(r, { result: undefined, error: null, readyState: 'pending', source: null, transaction: null }); setTimeout(() => { r.error = new DOMException('This browser keeps no databases.', 'InvalidStateError'); r.readyState = 'done'; fire(r, new Event('error', { bubbles: true, cancelable: true })); }); return r; } deleteDatabase() { return this.open(); } databases() { return Promise.resolve([]); } cmp(a, b) { return a < b ? -1 : a > b ? 1 : 0; } }
const cookieList = () => document.cookie.split('; ').filter(Boolean).map((c) => { const i = c.indexOf('='); return { name: i < 0 ? '' : c.slice(0, i), value: c.slice(i + 1) }; });
class CookieStore extends EventTarget {
  async getAll(n) { n = n?.name ?? n; return cookieList().filter((c) => n === undefined || typeof n === 'object' || c.name === n); }
  async get(n) { return (await this.getAll(n))[0] ?? null; }
  async set(n, v) { const o = typeof n === 'object' ? n : { name: n, value: v }; document.cookie = `${o.name}=${o.value ?? ''}; path=${o.path ?? '/'}${o.domain ? `; domain=${o.domain}` : ''}${o.expires != null ? `; expires=${new Date(+o.expires).toUTCString()}` : ''}; samesite=${o.sameSite ?? 'strict'}; secure`; }
  async delete(n) { const o = typeof n === 'object' ? n : { name: n }; await this.set({ ...o, value: '', expires: 0 }); }
}
handled(CookieStore.prototype, ['change']);
class Scheduler { postTask(f, o = {}) { return new Promise((ok, no) => { if (o.signal?.aborted) return no(o.signal.reason); setTimeout(() => { try { ok(f()); } catch (e) { no(e); } }, o.delay ?? 0); }); } yield() { return new Promise((r) => setTimeout(r)); } }
class LockManager { async request(n, o, f) { f ??= o; while (locks.has(n)) { if (o?.ifAvailable) return f(null); await locks.get(n); } const p = (async () => f({ name: S(n), mode: o?.mode ?? 'exclusive' }))(); const done = p.then(() => {}, () => {}).then(() => { if (locks.get(n) === done) locks.delete(n); }); locks.set(n, done); return p; } async query() { return { held: [], pending: [] }; } }
const locks = new Map();
class Geolocation { getCurrentPosition(ok, no) { setTimeout(() => no?.({ code: 1, message: 'Not allowed', PERMISSION_DENIED: 1, POSITION_UNAVAILABLE: 2, TIMEOUT: 3 })); } watchPosition(ok, no) { this.getCurrentPosition(ok, no); return 0; } clearWatch() {} }
hide(Navigator.prototype, { locks: new LockManager(), geolocation: new Geolocation() });
for (const k of 'atomic autoComplete braille braillelabel brailleRoleDescription busy checked colCount colIndex colSpan current description disabled expanded hasPopup hidden invalid keyShortcuts label level live modal multiLine multiSelectable orientation placeholder posInSet pressed readOnly relevant required roleDescription rowCount rowIndex rowSpan selected setSize sort valueMax valueMin valueNow valueText'.split(' ')) {
  const a = 'aria-' + k.toLowerCase(), p = 'aria' + k[0].toUpperCase() + k.slice(1);
  dp(Element.prototype, p, { get() { return this.getAttribute(a); }, set(v) { if (v == null) this.removeAttribute(a); else this.setAttribute(a, v); }, enumerable: true, configurable: true });
}
if (!('role' in Element.prototype)) dp(Element.prototype, 'role', { get() { return this.getAttribute('role'); }, set(v) { if (v == null) this.removeAttribute('role'); else this.setAttribute('role', v); }, enumerable: true, configurable: true });
const spares = { Worker, SharedWorker, WebSocket, EventSource, Notification, IDBFactory, IDBRequest, IDBOpenDBRequest, CookieStore, Scheduler, LockManager, Geolocation, SVGAnimatedString, SVGPathElement: byTag.path, SVGUseElement: byTag.use, SVGGElement: byTag.g };
for (const n of 'DocumentType ProcessingInstruction CDATASection NamedNodeMap DOMStringMap StyleSheetList CSSRule CSSRuleList MediaList NodeIterator StaticRange RadioNodeList DOMQuad SVGAnimatedLength SVGLength SVGPoint SVGMatrix IDBDatabase IDBTransaction IDBObjectStore IDBIndex IDBCursor IDBKeyRange ReportingObserver'.split(' ')) if (!(n in g)) spares[n] = blank(n);
spares.CSSStyleRule = class CSSStyleRule extends spares.CSSRule {}; spares.CSSMediaRule = class CSSMediaRule extends spares.CSSRule {};
const ctors = {
  ...spares,
  Window, Navigator, Location, History, Storage, EventTarget, Event, ...kinds, DOMException, Node, Element, HTMLElement, SVGElement, SVGGraphicsElement, SVGSVGElement, ...classes, CharacterData, Text, Comment, Attr, Document, HTMLDocument, DocumentFragment, ShadowRoot, NodeList, HTMLCollection, DOMTokenList, CSSStyleDeclaration, CSSStyleSheet, DOMRect, DOMRectReadOnly, DOMPoint, DOMMatrix, Animation,
  MutationObserver, IntersectionObserver, ResizeObserver, PerformanceObserver, Performance, NodeFilter, TreeWalker, Range, Selection, DOMParser, XMLSerializer, CustomElementRegistry, MediaQueryList, Headers, Request, Response, AbortController, AbortSignal, XMLHttpRequest, XMLHttpRequestEventTarget, Blob, File, FileReader, FormData, ReadableStream, WritableStream, TransformStream, TextDecoder, TextEncoder, TextDecoderStream, URL, URLSearchParams,
  MessageChannel, MessagePort, BroadcastChannel, CanvasRenderingContext2D, OffscreenCanvasRenderingContext2D, CanvasGradient, CanvasPattern, OffscreenCanvas, WebGLRenderingContext, WebGL2RenderingContext, ...glClasses, WebGLActiveInfo, WebGLShaderPrecisionFormat, ImageBitmap, ImageData, TextMetrics, Path2D,
};
for (const [n, C] of Object.entries(ctors)) if (!Object.hasOwn(C.prototype, Symbol.toStringTag)) dp(C.prototype, Symbol.toStringTag, { value: n, configurable: true });
hide(g, ctors);
hide(g, {
  window: g, self: g, frames: g, parent: g, top: g, document, history: new History(), navigator, clientInformation: navigator, screen, console, performance, crypto, localStorage, sessionStorage, customElements: new CustomElementRegistry(), CSS, Image, Audio, Option, XMLDocument: Document, webkitURL: URL, StyleSheet: CSSStyleSheet,
  fetch, setTimeout, setInterval, clearTimeout, clearInterval: clearTimeout, requestAnimationFrame, cancelAnimationFrame, requestIdleCallback, cancelIdleCallback: clearTimeout, queueMicrotask, indexedDB: new IDBFactory(), cookieStore: new CookieStore(), scheduler: new Scheduler(), btoa, atob, structuredClone, createImageBitmap, getComputedStyle, reportError: fail, matchMedia: (q) => new MediaQueryList(S(q)), getSelection: () => selection,
  postMessage(d) { post(g, structuredClone(d), { origin: location.origin, source: g }); },
  scrollTo(a, b) { const o = whereTo(a, b), s = scroll(); $.scroll(+(o.left ?? s[0]) || 0, +(o.top ?? s[1]) || 0); }, scrollBy(a, b) { const o = whereTo(a, b), s = scroll(); $.scroll(s[0] + (+o.left || 0), s[1] + (+o.top || 0)); },
  alert(m = '') { $.dialog('alert', S(m), ''); }, confirm(m = '') { return $.dialog('confirm', S(m), '') !== null; }, prompt(m = '', d = '') { return $.dialog('prompt', S(m), S(d)); },
  open(u) { if (u) $.go($.join($.base(), S(u)), 2); return null; }, print() {}, close() {}, stop() {}, focus() {}, blur() {}, moveTo() {}, moveBy() {}, resizeTo() {}, resizeBy() {},
  devicePixelRatio: 1, name: '', closed: false, length: 0, opener: null, frameElement: null, origin: location.origin, isSecureContext: /^(https|file):/.test($.url()), crossOriginIsolated: false, status: '', event: undefined, screenX: 0, screenY: 0, screenLeft: 0, screenTop: 0,
  get innerWidth() { return Math.round(view()[0]); }, get innerHeight() { return Math.round(view()[1]); }, get outerWidth() { return Math.round(view()[0]); }, get outerHeight() { return Math.round(view()[1]) + 84; },
  get scrollX() { return scroll()[0]; }, get scrollY() { return scroll()[1]; }, get pageXOffset() { return scroll()[0]; }, get pageYOffset() { return scroll()[1]; },
});
hide(g, { scroll: g.scrollTo, visualViewport: hide(new EventTarget(), { scale: 1, offsetLeft: 0, offsetTop: 0, pageLeft: 0, get pageTop() { return scroll()[1]; }, get width() { return view()[0]; }, get height() { return view()[1]; } }) });
dp(g, 'location', { get: () => location, set: (v) => go(v, false), enumerable: true, configurable: false });
})
