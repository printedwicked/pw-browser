// What a page's scripts see: the document, events, requests and the rest of the browser's side of the web.
// Five files, one function: events.js, dom.js, canvas.js, net.js, main.js. `$` holds the natives in mod.rs.
(function ($) {
'use strict';
const g = globalThis, { defineProperty: dp, defineProperties } = Object;
// Copy members on without making them show up in loops.
const hide = (o, m) => { for (const k of Reflect.ownKeys(m)) { const d = Object.getOwnPropertyDescriptor(m, k); d.enumerable = false; d.configurable = true; dp(o, k, d); } return o; };
const ID = Symbol('id'), nodes = new Map(), S = String;
const fail = (e) => { try { report(e); } catch { $.log('error', 'an error handler failed'); } };
const lower = (s) => S(s).toLowerCase();
const HTML = 'http://www.w3.org/1999/xhtml', SVG = 'http://www.w3.org/2000/svg';

const CODES = { IndexSizeError: 1, HierarchyRequestError: 3, InvalidCharacterError: 5, NotFoundError: 8, NotSupportedError: 9, InvalidStateError: 11, SyntaxError: 12, SecurityError: 18, AbortError: 20, QuotaExceededError: 22, TimeoutError: 23, DataCloneError: 25 };
class DOMException extends Error {
  #n;
  constructor(m = '', n = 'Error') { super(m); this.#n = S(n); }
  get name() { return this.#n; }
  get code() { return CODES[this.#n] || 0; }
}

// ---- events
class Event {
  constructor(type, o) {
    hide(this, { _t: S(type), _b: !!o?.bubbles, _c: !!o?.cancelable, _comp: !!o?.composed, _p: false, _s: 0, _path: [], _time: $.now(), _going: false, _passive: false });
    this.isTrusted = false; this.target = null; this.currentTarget = null; this.eventPhase = 0;
  }
  get type() { return this._t; }
  get bubbles() { return this._b; }
  get cancelable() { return this._c; }
  get composed() { return this._comp; }
  get timeStamp() { return this._time; }
  get defaultPrevented() { return this._p; }
  get returnValue() { return !this._p; }
  set returnValue(v) { if (!v) this.preventDefault(); }
  get srcElement() { return this.target; }
  get cancelBubble() { return this._s > 0; }
  set cancelBubble(v) { if (v) this.stopPropagation(); }
  preventDefault() { if (this._c && !this._passive) this._p = true; }
  stopPropagation() { this._s = Math.max(this._s, 1); }
  stopImmediatePropagation() { this._s = 2; }
  composedPath() { return this._path.slice(); }
  initEvent(t, b, c) { this._t = S(t); this._b = !!b; this._c = !!c; }
}
hide(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
hide(Event.prototype, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
const kinds = {};
const kind = (Base, name, fields) => (kinds[name] = { [name]: class extends Base { constructor(t, o) { super(t, o); for (const k in fields) this[k] = o?.[k] ?? fields[k]; } } }[name]);
const CustomEvent = kind(Event, 'CustomEvent', { detail: null });
hide(CustomEvent.prototype, { initCustomEvent(t, b, c, d) { this.initEvent(t, b, c); this.detail = d; } });
const UIEvent = kind(Event, 'UIEvent', { view: null, detail: 0 });
const MODS = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
const modState = { getModifierState(k) { return !!this[{ Control: 'ctrlKey', Shift: 'shiftKey', Alt: 'altKey', Meta: 'metaKey' }[k]]; } };
const MouseEvent = kind(UIEvent, 'MouseEvent', { screenX: 0, screenY: 0, clientX: 0, clientY: 0, button: 0, buttons: 0, relatedTarget: null, movementX: 0, movementY: 0, ...MODS });
hide(MouseEvent.prototype, modState);
const within = (e, side, at) => { const r = e.target?.getBoundingClientRect?.(); return r ? at - r[side] : at; };
defineProperties(MouseEvent.prototype, {
  x: { get() { return this.clientX; } }, y: { get() { return this.clientY; } },
  pageX: { get() { return this.clientX + scroll()[0]; } }, pageY: { get() { return this.clientY + scroll()[1]; } },
  offsetX: { get() { return within(this, 'left', this.clientX); } }, offsetY: { get() { return within(this, 'top', this.clientY); } },
  which: { get() { return this.button + 1; } },
});
const PointerEvent = kind(MouseEvent, 'PointerEvent', { pointerId: 1, width: 1, height: 1, pressure: 0, tangentialPressure: 0, tiltX: 0, tiltY: 0, twist: 0, pointerType: 'mouse', isPrimary: true });
hide(PointerEvent.prototype, { getCoalescedEvents() { return [this]; }, getPredictedEvents() { return []; } });
const WheelEvent = kind(MouseEvent, 'WheelEvent', { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
const KeyboardEvent = kind(UIEvent, 'KeyboardEvent', { key: '', code: '', location: 0, repeat: false, isComposing: false, keyCode: 0, charCode: 0, ...MODS });
hide(KeyboardEvent.prototype, modState);
dp(KeyboardEvent.prototype, 'which', { get() { return this.keyCode; } });
const InputEvent = kind(UIEvent, 'InputEvent', { data: null, inputType: '', isComposing: false });
const FocusEvent = kind(UIEvent, 'FocusEvent', { relatedTarget: null });
kind(MouseEvent, 'DragEvent', { dataTransfer: null });
for (const [n, f] of Object.entries({
  ErrorEvent: { message: '', filename: '', lineno: 0, colno: 0, error: null }, PromiseRejectionEvent: { promise: null, reason: undefined }, MessageEvent: { data: null, origin: '', lastEventId: '', source: null, ports: [] },
  ProgressEvent: { lengthComputable: false, loaded: 0, total: 0 }, PopStateEvent: { state: null }, HashChangeEvent: { oldURL: '', newURL: '' }, PageTransitionEvent: { persisted: false }, SubmitEvent: { submitter: null },
  TransitionEvent: { propertyName: '', elapsedTime: 0, pseudoElement: '' }, AnimationEvent: { animationName: '', elapsedTime: 0, pseudoElement: '' }, StorageEvent: { key: null, oldValue: null, newValue: null, url: '', storageArea: null },
  CloseEvent: { wasClean: false, code: 0, reason: '' }, WebGLContextEvent: { statusMessage: '' }, MediaQueryListEvent: { media: '', matches: false }, ClipboardEvent: { clipboardData: null }, ToggleEvent: { oldState: '', newState: '' }, BeforeUnloadEvent: {},
})) kind(Event, n, f);

const lists = new WeakMap(), handlers = new WeakMap();
// The window only sends keys and mouse movement once something listens for them.
const KEYS = new Set(['keydown', 'keyup', 'keypress']);
const MOVES = new Set(['mousemove', 'pointermove', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave']);
const want = (t) => { const k = KEYS.has(t) ? 1 : MOVES.has(t) ? 2 : t === 'wheel' ? 4 : 0; if (k) $.wants(k); };
const capture = (o) => (typeof o === 'boolean' ? o : !!o?.capture);
class EventTarget {
  addEventListener(type, f, o) {
    if (f == null) return;
    type = S(type);
    const t = this ?? g, cap = capture(o);
    let m = lists.get(t); if (!m) lists.set(t, (m = new Map()));
    let l = m.get(type); if (!l) m.set(type, (l = []));
    if (o?.signal?.aborted || l.some((x) => x.f === f && x.cap === cap)) return;
    want(type);
    l.push({ f, cap, once: !!o?.once, passive: !!o?.passive, gone: false });
    o?.signal?.addEventListener('abort', () => EventTarget.prototype.removeEventListener.call(t, type, f, cap));
  }
  removeEventListener(type, f, o) {
    const l = lists.get(this ?? g)?.get(S(type)), cap = capture(o);
    const i = l ? l.findIndex((x) => x.f === f && x.cap === cap) : -1;
    if (i >= 0) { l[i].gone = true; l.splice(i, 1); }
  }
  dispatchEvent(e) {
    if (!(e instanceof Event)) throw new TypeError("Failed to execute 'dispatchEvent': parameter 1 is not of type 'Event'.");
    if (e._going) throw new DOMException('The event is already being dispatched.', 'InvalidStateError');
    return fire(this ?? g, e);
  }
}
const above = (t) => (t instanceof Node ? (t === document ? g : t._host ?? t.parentNode) : null);
const guard = (f) => { try { f(); } catch (e) { fail(e); } };
const listen = (t, e, phase) => {
  const l = lists.get(t)?.get(e._t);
  e.currentTarget = t; e.eventPhase = phase;
  if (l) for (const x of l.slice()) {
    if (e._s === 2) return;
    if (x.gone || (phase === 1 && !x.cap) || (phase === 3 && x.cap)) continue;
    if (x.once) { x.gone = true; l.splice(l.indexOf(x), 1); }
    e._passive = x.passive;
    guard(() => (typeof x.f === 'function' ? x.f.call(t, e) : x.f.handleEvent(e)));
    e._passive = false;
  }
  const h = phase !== 1 && e._s !== 2 ? handlerOf(t, e._t) : null;
  if (h) guard(() => {
    const oops = t === g && e instanceof kinds.ErrorEvent;
    const r = oops ? h.call(t, e.message, e.filename, e.lineno, e.colno, e.error) : h.call(t, e);
    if (oops ? r === true : r === false) e.preventDefault();
  });
};
// Give an event to something and everything above it: down first, then back up. False if a script said no.
const fire = (target, e) => {
  e._going = true; e.target = target;
  const path = [];
  for (let t = target; t; t = above(t)) { if (t === g && e._t === 'load' && target !== g) break; path.push(t); }
  e._path = path;
  for (let i = path.length - 1; i > 0 && !e._s; i--) listen(path[i], e, 1);
  if (!e._s) listen(target, e, 2);
  if (e._b) for (let i = 1; i < path.length && !e._s; i++) listen(path[i], e, 3);
  e._going = false; e.currentTarget = null; e.eventPhase = 0;
  return !e._p;
};
const soon = (t, type) => setTimeout(() => fire(t, new Event(type)));
const NAMES = 'abort animationcancel animationend animationiteration animationstart auxclick beforeinput beforeunload blur cancel canplay canplaythrough change click close contextmenu copy cut dblclick drag dragend dragenter dragleave dragover dragstart drop durationchange emptied ended error focus focusin focusout formdata hashchange input invalid keydown keypress keyup languagechange load loadeddata loadedmetadata loadstart message messageerror mousedown mouseenter mouseleave mousemove mouseout mouseover mouseup offline online pagehide pageshow paste pause play playing pointercancel pointerdown pointerenter pointerleave pointermove pointerout pointerover pointerup popstate progress ratechange readystatechange rejectionhandled reset resize scroll scrollend seeked seeking select selectionchange selectstart stalled storage submit suspend timeupdate toggle transitionend transitionstart unhandledrejection unload visibilitychange volumechange waiting wheel'.split(' ');
// onclick and friends: set by a script, or written in the page.
const handlerOf = (t, type) => {
  const h = handlers.get(t)?.[type];
  if (h !== undefined) return h;
  const code = t instanceof Element ? $.attr(t[ID], 'on' + type) : null;
  if (code === null) return null;
  let f = null;
  guard(() => { f = new Function('event', code); });
  setHandler(t, type, f);
  return f;
};
const setHandler = (t, type, f) => {
  let h = handlers.get(t); if (!h) handlers.set(t, (h = Object.create(null)));
  h[type] = typeof f === 'function' ? f : null;
  if (h[type]) want(type);
};
const handled = (proto, names) => { for (const n of names) dp(proto, 'on' + n, { get() { return handlerOf(this ?? g, n); }, set(f) { setHandler(this ?? g, n, f); }, enumerable: true, configurable: true }); };

// ---- mutation observers
const watchers = new Set(), asking = { childList: new Set(), attributes: new Set(), characterData: new Set() };
let queued = false;
const record = (type, target, x) => {
  let told = false;
  // What each asked for is checked before where it is: a busy page has hundreds of these.
  for (const w of asking[type]) for (const [n, o] of w._on) {
    if (type === 'childList') { if (!o.childList) continue; }
    else if (type === 'attributes') { if (!(o.attributes ?? (o.attributeOldValue || o.attributeFilter)) || (o.attributeFilter && !o.attributeFilter.includes(x.attributeName))) continue; }
    else if (!(o.characterData ?? o.characterDataOldValue)) continue;
    if (n !== target && !(o.subtree && $.holds(n[ID], target[ID]))) continue;
    const old = type === 'attributes' ? o.attributeOldValue : o.characterDataOldValue;
    w._q.push({ type, target, addedNodes: list([]), removedNodes: list([]), previousSibling: null, nextSibling: null, attributeName: null, attributeNamespace: null, ...x, oldValue: old ? x.oldValue ?? null : null });
    told = true;
    break;
  }
  if (!told) return;
  if (queued) return;
  queued = true;
  queueMicrotask(() => {
    queued = false;
    for (const w of [...watchers]) { const q = w._q; if (q.length) { w._q = []; guard(() => w._f.call(w, q, w)); } }
  });
};
class MutationObserver {
  constructor(f) { hide(this, { _f: f, _q: [], _on: new Map() }); }
  observe(n, o) {
    if (!o || !(o.childList || o.attributes || o.characterData || o.attributeFilter || o.attributeOldValue || o.characterDataOldValue)) throw new TypeError("The options object must set at least one of 'attributes', 'characterData', or 'childList' to true.");
    this._on.set(n, { ...o }); watchers.add(this);
    if (o.childList) asking.childList.add(this);
    if (o.attributes ?? (o.attributeOldValue || o.attributeFilter)) asking.attributes.add(this);
    if (o.characterData ?? o.characterDataOldValue) asking.characterData.add(this);
  }
  disconnect() { this._on.clear(); this._q = []; watchers.delete(this); for (const k in asking) asking[k].delete(this); }
  takeRecords() { const q = this._q; this._q = []; return q; }
}
