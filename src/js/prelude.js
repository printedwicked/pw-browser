// The parts of the language that read best in the language itself.
(function ($) {
'use strict';
const { hidden, isObject, isCtor, proto } = $;
const { apply, defineProperty, ownKeys, getOwnPropertyDescriptor } = Reflect;
const call = (f, t, ...a) => apply(f, t, a);
const fn = (f, what) => { if (typeof f !== 'function') throw new TypeError(`${what || String(f)} is not a function`); return f; };
const need = (o) => { if (!isObject(o)) throw new TypeError('Called on a non-object'); return o; };
const def = (o, k, value) => defineProperty(o, k, { value, writable: true, enumerable: true, configurable: true });
const IterSym = Symbol.iterator;

// ---- Promise ----
const P = Promise;
const cap = (C) => { if (!isObject(C) || !isCtor(C)) throw new TypeError('Promise method called on a non-constructor'); const c = {}; let a, b;
  c.promise = new C((x, y) => { if (a !== undefined || b !== undefined) throw new TypeError('Promise executor has already been invoked with non-undefined arguments'); a = x; b = y; }); fn(a); fn(b); c.resolve = a; c.reject = b; return c; };
const combine = (name, body) => ({ [name](items) {
  const C = this, c = cap(C);
  let it, next, open = false;
  try {
    const resolve = fn(C.resolve, 'Promise resolve');
    it = getIter(items); next = it.next; open = true;
    body(C, c, resolve, () => { let r, d; open = false; r = call(next, it); need(r); d = r.done; if (d) return false; box.v = r.value; open = true; return true; });
  } catch (e) { if (open) { try { const r = it.return; if (r != null) call(r, it); } catch {} } c.reject(e); }
  return c.promise;
} })[name];
const box = { v: undefined };
const getIter = (x) => { const m = x[IterSym]; const it = call(fn(m, 'object is not iterable: Symbol.iterator'), x); return need(it); };
const gather = (each) => (C, c, resolve, step) => {
  const vals = []; let left = 1, i = 0;
  const finish = () => { if (--left === 0) each.end(c, vals); };
  while (step()) { const v = box.v, at = i++; def(vals, at, undefined); const p = call(resolve, C, v); left++; each.one(p, c, vals, at, finish); }
  finish();
};
const once = (f) => { let used = false; return hideName((x) => { if (used) return undefined; used = true; return f(x); }); };
const hideName = (f) => { defineProperty(f, 'name', { value: '' }); return f; };
hidden(P, {
  all: combine('all', gather({ one(p, c, v, i, fin) { p.then(once((x) => { def(v, i, x); fin(); }), c.reject); }, end(c, v) { c.resolve(v); } })),
  allSettled: combine('allSettled', gather({ one(p, c, v, i, fin) { let used = false; p.then(hideName((value) => { if (used) return; used = true; def(v, i, { status: 'fulfilled', value }); fin(); }), hideName((reason) => { if (used) return; used = true; def(v, i, { status: 'rejected', reason }); fin(); })); }, end(c, v) { c.resolve(v); } })),
  any: combine('any', gather({ one(p, c, v, i, fin) { p.then(c.resolve, once((x) => { def(v, i, x); fin(); })); }, end(c, v) { const e = new AggregateError([], 'All promises were rejected'); defineProperty(e, 'errors', { value: v, writable: true, configurable: true, enumerable: false }); c.reject(e); } })),
  race: combine('race', (C, c, resolve, step) => { while (step()) call(resolve, C, box.v).then(c.resolve, c.reject); }),
  try(f, ...args) { need(this); const c = cap(this); try { c.resolve(f(...args)); } catch (e) { c.reject(e); } return c.promise; },
  withResolvers() { const { promise, resolve, reject } = cap(this); return { promise, resolve, reject }; },
});
hidden(P.prototype, {
  catch(f) { return this.then(undefined, f); },
  finally(f) {
    need(this);
    let C = this.constructor; if (C === undefined) C = P; else { need(C); C = C[Symbol.species]; if (C == null) C = P; else if (!isCtor(C)) throw new TypeError('species is not a constructor'); }
    if (typeof f !== 'function') return this.then(f, f);
    return this.then(hideName((v) => C.resolve(f()).then(hideName(() => v))), hideName((e) => C.resolve(f()).then(hideName(() => { throw e; }))));
  },
});

// ---- grouping ----
const group = (items, f, add) => { if (items == null) throw new TypeError('items is null or undefined'); fn(f); let i = 0; for (const x of items) add(f(x, i++), x); };
hidden(Object, { groupBy(items, f) { const m = new Map(); group(items, f, (k, x) => { if (typeof k !== 'symbol') k = `${k}`; const l = m.get(k); if (l) def(l, l.length, x); else m.set(k, [x]); }); const o = Object.create(null); m.forEach((v, k) => { o[k] = v; }); return o; } });
hidden(Map, { groupBy(items, f) { const m = new Map(); group(items, f, (k, x) => { const l = mapGet(m, k); if (l) def(l, l.length, x); else mapSet(m, k, [x]); }); return m; } });
const { get, set, has } = Map.prototype;
const mapGet = (m, k) => call(get, m, k), mapSet = (m, k, v) => call(set, m, k, v);

// ---- Set arithmetic ----
const S = Set, SP = S.prototype;
const sHas = SP.has, sAdd = SP.add, sDel = SP.delete, sEach = SP.values, sSize = getOwnPropertyDescriptor(SP, 'size').get;
const setIterNext = Object.getPrototypeOf(new S().values()).next;
const rec = (o) => { need(o); const n = +o.size; if (n !== n) throw new TypeError("The 'size' property must be a number"); const size = Math.trunc(n); if (size < 0) throw new RangeError("'size' must not be negative"); const h = fn(o.has, "The 'has' property"), k = fn(o.keys, "The 'keys' property"); return { size, has: (v) => !!call(h, o, v), keys(f) { const it = need(call(k, o)), next = it.next; for (;;) { const r = need(call(next, it)); if (r.done) return; if (f(r.value) === false) { const c = it.return; if (c != null) need(call(c, it)); return; } } } }; };
const walk = (s, f) => { const it = call(sEach, s); for (;;) { const r = call(setIterNext, it); if (r.done) return; if (f(r.value) === false) return; } };
const copy = (s) => { const r = new S(); walk(s, (v) => { call(sAdd, r, v); }); return r; };
const size = (s) => call(sSize, s);
hidden(SP, {
  union(other) { size(this); const o = rec(other), out = copyLater(this); o.keys((v) => { call(sAdd, out(), v); }); return out(); },
  intersection(other) { const n = size(this), o = rec(other), r = new S(); if (n <= o.size) walk(this, (v) => { if (o.has(v)) call(sAdd, r, v); }); else o.keys((v) => { if (call(sHas, this, v)) call(sAdd, r, v); }); return r; },
  difference(other) { const n = size(this), o = rec(other), r = copy(this); if (n <= o.size) walk(this, (v) => { if (o.has(v)) call(sDel, r, v); }); else o.keys((v) => { call(sDel, r, v); }); return r; },
  symmetricDifference(other) { size(this); const o = rec(other); const out = copyLater(this); o.keys((v) => { const r = out(); if (call(sHas, this, v)) call(sDel, r, v); else call(sAdd, r, v); }); return out(); },
  isSubsetOf(other) { const n = size(this), o = rec(other); if (n > o.size) return false; let ok = true; walk(this, (v) => (ok = o.has(v))); return ok; },
  isSupersetOf(other) { const n = size(this), o = rec(other); if (n < o.size) return false; let ok = true; o.keys((v) => (ok = call(sHas, this, v))); return ok; },
  isDisjointFrom(other) { const n = size(this), o = rec(other); let ok = true; if (n <= o.size) walk(this, (v) => (ok = !o.has(v))); else o.keys((v) => (ok = !call(sHas, this, v))); return ok; },
});
const copyLater = (s) => { let r; return () => r || (r = copy(s)); };

// ---- iterator helpers ----
const IP = proto('iterator');
function Iterator() { if (new.target === undefined || new.target === Iterator) throw new TypeError('Abstract class Iterator not directly constructable'); }
defineProperty(Iterator, 'prototype', { value: IP, writable: false, enumerable: false, configurable: false });
defineProperty(globalThis, 'Iterator', { value: Iterator, writable: true, enumerable: false, configurable: true });
const weird = (key, value) => defineProperty(IP, key, { get: { get() { return value; } }.get, set: { set(v) { need(this); if (this === IP) throw new TypeError('Cannot assign to this property on Iterator.prototype'); if (Object.prototype.hasOwnProperty.call(this, key)) this[key] = v; else def(this, key, v); } }.set, enumerable: false, configurable: true });
weird('constructor', Iterator); weird(Symbol.toStringTag, 'Iterator');
const direct = (o) => ({ it: o, next: o.next });
const stepOf = (r) => { const x = need(call(r.next, r.it)); return x.done ? null : { v: x.value }; };
const shut = (r) => { const f = r.it.return; if (f != null) need(call(fn(f), r.it)); };
const shutQuiet = (r) => { try { const f = r.it.return; if (f != null) call(f, r.it); } catch {} };
const IH = Object.create(IP), state = new WeakMap();
const helper = (r, make) => { const o = Object.create(IH); state.set(o, { r, gen: make(), started: false, running: false, done: false }); return o; };
const st = (o) => { const s = isObject(o) ? state.get(o) : undefined; if (!s) throw new TypeError('not an Iterator Helper'); return s; };
hidden(IH, {
  next() { const s = st(this); if (s.running) throw new TypeError('Generator is already running'); if (s.done) return { value: undefined, done: true }; s.started = s.running = true; try { const x = s.gen.next(); if (x.done) s.done = true; return x; } catch (e) { s.done = true; throw e; } finally { s.running = false; } },
  return() { const s = st(this); if (s.running) throw new TypeError('Generator is already running'); if (s.done) return { value: undefined, done: true }; s.done = true; if (!s.started) { shut(s.r); return { value: undefined, done: true }; } s.running = true; try { s.gen.return(); } finally { s.running = false; } return { value: undefined, done: true }; },
});
defineProperty(IH, Symbol.toStringTag, { value: 'Iterator Helper', configurable: true });
// Run `body` for each item; if it is left early, tell the source iterator.
function* over(r, body) { let i = 0, ok = false; try { for (;;) { ok = true; const s = stepOf(r); if (!s) return; ok = false; yield* body(s.v, i++); } } catch (e) { if (!ok) shutQuiet(r); ok = true; throw e; } finally { if (!ok) shut(r); } }
const count = (n, r) => { let x; try { x = +n; if (x !== x) throw new RangeError(`${String(n)} must be positive`); x = Math.trunc(x); if (x < 0) throw new RangeError(`${String(n)} must be positive`); } catch (e) { shutQuiet({ it: r }); throw e; } return x; };
const checkFn = (f, it) => { if (typeof f !== 'function') { shutQuiet({ it }); throw new TypeError(`${String(f)} is not a function`); } };
const flatten = (x, strings) => { if (!(isObject(x) || (strings && typeof x === 'string'))) throw new TypeError('value is not an object'); const m = x[IterSym]; const it = m == null ? x : call(fn(m), x); return direct(need(it)); };
hidden(IP, {
  map(f) { need(this); checkFn(f, this); const r = direct(this); return helper(r, () => over(r, function* (v, i) { yield f(v, i); })); },
  filter(f) { need(this); checkFn(f, this); const r = direct(this); return helper(r, () => over(r, function* (v, i) { if (f(v, i)) yield v; })); },
  take(n) { need(this); let left = count(n, this); const r = direct(this); return helper(r, () => (function* () { let ok = false; try { for (;;) { if (left === 0) return; left--; ok = true; const s = stepOf(r); if (!s) return; ok = false; yield s.v; } } finally { if (!ok) shut(r); } })()); },
  drop(n) { need(this); let left = count(n, this); const r = direct(this); return helper(r, () => (function* () { let ok = true; try { while (left > 0) { left--; if (!stepOf(r)) return; } for (;;) { ok = true; const s = stepOf(r); if (!s) return; ok = false; yield s.v; } } finally { if (!ok) shut(r); } })()); },
  flatMap(f) { need(this); checkFn(f, this); const r = direct(this); return helper(r, () => over(r, function* (v, i) { const q = flatten(f(v, i), false); let ok = false; try { for (;;) { ok = true; const s = stepOf(q); if (!s) return; ok = false; yield s.v; } } finally { if (!ok) shut(q); } })); },
  reduce(f, ...init) { need(this); checkFn(f, this); const r = direct(this); let i = 0, acc; if (init.length) acc = init[0]; else { const s = stepOf(r); if (!s) throw new TypeError('Reduce of empty iterator with no initial value'); acc = s.v; i = 1; } for (let s; (s = stepOf(r)); i++) { try { acc = f(acc, s.v, i); } catch (e) { shutQuiet(r); throw e; } } return acc; },
  toArray() { need(this); const r = direct(this), out = []; for (let s; (s = stepOf(r)); ) def(out, out.length, s.v); return out; },
  forEach(f) { need(this); checkFn(f, this); const r = direct(this); for (let s, i = 0; (s = stepOf(r)); i++) { try { f(s.v, i); } catch (e) { shutQuiet(r); throw e; } } },
  some(f) { need(this); checkFn(f, this); const r = direct(this); for (let s, i = 0; (s = stepOf(r)); i++) { let x; try { x = f(s.v, i); } catch (e) { shutQuiet(r); throw e; } if (x) { shut(r); return true; } } return false; },
  every(f) { need(this); checkFn(f, this); const r = direct(this); for (let s, i = 0; (s = stepOf(r)); i++) { let x; try { x = f(s.v, i); } catch (e) { shutQuiet(r); throw e; } if (!x) { shut(r); return false; } } return true; },
  find(f) { need(this); checkFn(f, this); const r = direct(this); for (let s, i = 0; (s = stepOf(r)); i++) { let x; try { x = f(s.v, i); } catch (e) { shutQuiet(r); throw e; } if (x) { shut(r); return s.v; } } return undefined; },
});
const WrapP = Object.create(IP), inner = new WeakMap();
hidden(WrapP, { next() { const r = inner.get(this); return call(r.next, r.it); }, return() { const { it } = inner.get(this); const f = it.return; return f == null ? { value: undefined, done: true } : call(f, it); } });
hidden(Iterator, { from(x) { const r = flatten(x, true); if (IP.isPrototypeOf(r.it)) return r.it; const w = Object.create(WrapP); inner.set(w, r); return w; } });

// ---- Array.fromAsync ----
hidden(Array, { fromAsync(items, f, t) { const C = this; return (async () => {
  if (f !== undefined) fn(f);
  const am = items[Symbol.asyncIterator], sm = am == null ? items[IterSym] : undefined;
  if (am != null) fn(am); if (sm != null) fn(sm);
  const make = (...n) => (isCtor(C) ? new C(...n) : n.length ? new Array(n[0]) : []);
  const put = (o, k, value) => { if (!defineProperty(o, k, { value, writable: true, enumerable: true, configurable: true })) throw new TypeError('Cannot define property'); };
  if (am != null || sm != null) { const out = make(); let i = 0; const src = { [Symbol.asyncIterator]: am == null ? undefined : () => call(am, items), [IterSym]: sm == null ? undefined : () => call(sm, items) }; for await (let x of src) { if (f) { x = await call(f, t, x, i); } put(out, i, x); i++; } out.length = i; return out; }
  const o = Object(items), n = Math.min(Math.max(Math.trunc(+o.length) || 0, 0), 9007199254740991), out = make(n);
  for (let i = 0; i < n; i++) { let x = await o[i]; if (f) x = await call(f, t, x, i); put(out, i, x); }
  out.length = n; return out;
})(); } });
defineProperty(Array.fromAsync, 'length', { value: 1 });

// ---- old string helpers ----
const html = (name, tag, attr) => ({ [name]: attr ? { [name](v) { if (this == null) throw new TypeError(`String.prototype.${name} called on null or undefined`); const s = String(this); return `<${tag} ${attr}="${String(v).replaceAll('"', '&quot;')}">${s}</${tag}>`; } }[name] : { [name]() { if (this == null) throw new TypeError(`String.prototype.${name} called on null or undefined`); return `<${tag}>${String(this)}</${tag}>`; } }[name] });
hidden(String.prototype, { ...html('anchor', 'a', 'name'), ...html('big', 'big'), ...html('blink', 'blink'), ...html('bold', 'b'), ...html('fixed', 'tt'), ...html('fontcolor', 'font', 'color'), ...html('fontsize', 'font', 'size'), ...html('italics', 'i'), ...html('link', 'a', 'href'), ...html('small', 'small'), ...html('strike', 'strike'), ...html('sub', 'sub'), ...html('sup', 'sup') });

// ---- Intl: American English, which is what the owner reads ----
const M = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
const D = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
const SIGN = { USD: '$', EUR: '€', GBP: '£', JPY: '¥', CAD: 'CA$', AUD: 'A$', INR: '₹', CNY: 'CN¥', KRW: '₩', MXN: 'MX$', BRL: 'R$', NZD: 'NZ$', CHF: 'CHF ', IRR: 'IRR ' };
const list = (l) => (l === undefined ? [] : typeof l === 'string' ? [l] : [...l].map((x) => { if (typeof x !== 'string' && !isObject(x)) throw new TypeError('Incorrect locale information provided'); return String(x); })).map((x) => { if (!/^[a-z]{2,8}([-_][a-z0-9]{1,8})*$/i.test(x)) throw new RangeError(`Incorrect locale information provided: ${x}`); return x; });
const pick = (l) => list(l)[0] || 'en-US';
const group3 = (s) => s.replace(/\B(?=(\d{3})+(?!\d))/g, ',');
const roundTo = (x, min, max) => { let s = x.toFixed(max); if (max > min) { s = s.replace(/0+$/, (z) => z.slice(0, Math.max(0, min - (s.length - s.indexOf('.') - 1 - z.length)))); if (s.endsWith('.')) s = s.slice(0, -1); } return s; };
const sig = (x, min, max) => { if (x === 0) return min > 1 ? '0.' + '0'.repeat(min - 1) : '0'; const e = Math.floor(Math.log10(Math.abs(x))); const p = max - 1 - e; let s = p >= 0 ? Number(x.toPrecision(max)).toFixed(Math.min(p, 100)) : String(Math.round(x / 10 ** -p) * 10 ** -p); if (s.includes('.')) { const digits = s.replace(/^0\.0*|\./g, '').length; let cut = digits - min; while (cut-- > 0 && s.endsWith('0')) s = s.slice(0, -1); if (s.endsWith('.')) s = s.slice(0, -1); } return s; };
class NumberFormat {
  #o; #l;
  constructor(l, o = {}) {
    if (o === null) throw new TypeError('Cannot convert null to object');
    this.#l = pick(l);
    const style = o.style ?? 'decimal', compact = o.notation === 'compact';
    if (!['decimal', 'percent', 'currency', 'unit'].includes(style)) throw new RangeError(`Value ${style} out of range for Intl.NumberFormat options property style`);
    if (style === 'currency' && o.currency === undefined) throw new TypeError('Currency code is required with currency style.');
    const cur = o.currency && String(o.currency).toUpperCase(), cd = cur === 'JPY' || cur === 'KRW' ? 0 : 2;
    let min = o.minimumFractionDigits, max = o.maximumFractionDigits;
    for (const d of [min, max]) if (d !== undefined && !(d >= 0 && d <= 100)) throw new RangeError('maximumFractionDigits value is out of range.');
    const dmin = style === 'currency' && !compact ? cd : 0, dmax = style === 'currency' && !compact ? cd : style === 'percent' || compact ? 0 : 3;
    if (min === undefined) min = max === undefined ? dmin : Math.min(dmin, max); if (max === undefined) max = Math.max(dmax, min);
    if (min > max) throw new RangeError('maximumFractionDigits value is out of range.');
    this.#o = { ...o, style, currency: cur, min: Math.floor(min), max: Math.floor(max), compact, auto: compact && o.maximumFractionDigits === undefined && o.maximumSignificantDigits === undefined };
  }
  #body(x) {
    const o = this.#o; let a = Math.abs(typeof x === 'bigint' ? Number(x) : x), tail = '';
    if (typeof x === 'bigint' && !o.compact && o.style === 'decimal') return group3(String(x < 0n ? -x : x));
    if (a !== a) return 'NaN'; if (a === Infinity) return '∞';
    if (o.style === 'percent') a *= 100;
    if (o.compact) { const long = o.compactDisplay === 'long'; for (const [n, s, w] of [[1e12, 'T', ' trillion'], [1e9, 'B', ' billion'], [1e6, 'M', ' million'], [1e3, 'K', ' thousand']]) if (a >= n * 0.9995 || a >= n) { a /= n; tail = long ? w : s; break; } if (o.auto) return roundTo(a, 0, a < 100 && Number(a.toFixed(1)) < 100 ? 1 : 0).replace(/^(\d{3,})\.\d$/, '$1') + tail; }
    let s = o.minimumSignificantDigits || o.maximumSignificantDigits ? sig(a, o.minimumSignificantDigits ?? 1, o.maximumSignificantDigits ?? 21) : roundTo(a, o.min, o.max);
    let [i, f] = s.split('.');
    if (o.minimumIntegerDigits) i = i.padStart(o.minimumIntegerDigits, '0');
    if (o.useGrouping !== false && o.useGrouping !== 'false') i = group3(i);
    return (f ? `${i}.${f}` : i) + tail;
  }
  #text(x) {
    if (typeof x !== 'bigint') x = Number(x);
    const o = this.#o, b = this.#body(x), neg = x < 0 || Object.is(x, -0), zero = !/[1-9∞]/.test(b);
    let sign = neg ? '-' : ''; const d = o.signDisplay;
    if (d === 'never') sign = ''; else if (d === 'always') sign = neg ? '-' : '+'; else if (d === 'exceptZero') sign = zero ? '' : neg ? '-' : '+'; else if (d === 'negative' && zero) sign = '';
    let s = b;
    if (o.style === 'currency') { const c = o.currencyDisplay; s = c === 'code' ? `${o.currency}\u00a0${b}` : c === 'name' ? `${b} ${o.currency}` : (SIGN[o.currency] ?? `${o.currency}\u00a0`) + b; if (o.currencySign === 'accounting' && sign === '-') return `(${s})`; }
    if (o.style === 'percent') s += '%';
    if (o.style === 'unit') { const u = { kilobyte: 'kB', megabyte: 'MB', gigabyte: 'GB', byte: 'byte', kilometer: 'km', meter: 'm', mile: 'mi', celsius: '°C', fahrenheit: '°F', percent: '%', second: 'sec', minute: 'min', hour: 'hr', day: x === 1 ? 'day' : 'days', inch: 'in', foot: 'ft', pound: 'lb', kilogram: 'kg', gram: 'g', liter: 'L' }[o.unit] ?? o.unit; s += /^[°%]/.test(u) ? u : ` ${u}`; }
    return sign + s;
  }
  get format() { return (x) => this.#text(x); }
  formatToParts(x) { return [{ type: 'literal', value: this.#text(x) }]; }
  resolvedOptions() { const o = this.#o; return { locale: this.#l, numberingSystem: 'latn', style: o.style, ...(o.currency ? { currency: o.currency, currencyDisplay: 'symbol' } : {}), minimumIntegerDigits: o.minimumIntegerDigits ?? 1, minimumFractionDigits: o.min, maximumFractionDigits: o.max, useGrouping: o.useGrouping ?? 'auto', notation: o.notation ?? 'standard', signDisplay: o.signDisplay ?? 'auto' }; }
  static supportedLocalesOf(l) { return list(l); }
}
// Hours from UTC and which daylight rule applies: 1 American, 2 European.
const ZONES = { UTC: [0, 0], GMT: [0, 0], 'Etc/UTC': [0, 0], 'America/New_York': [-5, 1], 'America/Detroit': [-5, 1], 'America/Toronto': [-5, 1], 'America/Chicago': [-6, 1], 'America/Denver': [-7, 1], 'America/Phoenix': [-7, 0], 'America/Los_Angeles': [-8, 1], 'America/Vancouver': [-8, 1], 'America/Anchorage': [-9, 1], 'Pacific/Honolulu': [-10, 0], 'America/Sao_Paulo': [-3, 0], 'America/Mexico_City': [-6, 0], 'Europe/London': [0, 2], 'Europe/Dublin': [0, 2], 'Europe/Lisbon': [0, 2], 'Europe/Paris': [1, 2], 'Europe/Berlin': [1, 2], 'Europe/Madrid': [1, 2], 'Europe/Rome': [1, 2], 'Europe/Amsterdam': [1, 2], 'Europe/Stockholm': [1, 2], 'Europe/Athens': [2, 2], 'Europe/Istanbul': [3, 0], 'Europe/Moscow': [3, 0], 'Asia/Tehran': [3.5, 0], 'Asia/Dubai': [4, 0], 'Asia/Karachi': [5, 0], 'Asia/Kolkata': [5.5, 0], 'Asia/Bangkok': [7, 0], 'Asia/Shanghai': [8, 0], 'Asia/Hong_Kong': [8, 0], 'Asia/Singapore': [8, 0], 'Asia/Tokyo': [9, 0], 'Asia/Seoul': [9, 0], 'Australia/Brisbane': [10, 0] };
const sunday = (y, m, n) => { const first = new Date(Date.UTC(y, m, 1)).getUTCDay(); return n > 0 ? 1 + ((7 - first) % 7) + (n - 1) * 7 : (() => { const last = new Date(Date.UTC(y, m + 1, 0)); return last.getUTCDate() - last.getUTCDay(); })(); };
const zoneShift = (z, t) => { const [h, rule] = ZONES[z]; const y = new Date(t).getUTCFullYear(); let dst = false; if (rule === 1) dst = t >= Date.UTC(y, 2, sunday(y, 2, 2), 2 - h) && t < Date.UTC(y, 10, sunday(y, 10, 1), 1 - h); if (rule === 2) dst = t >= Date.UTC(y, 2, sunday(y, 2, -1), 1) && t < Date.UTC(y, 9, sunday(y, 9, -1), 1); return (h + dst) * 3600000; };
const localZone = () => { const o = -new Date(2026, 0, 1).getTimezoneOffset() / 60, dst = new Date(2026, 6, 1).getTimezoneOffset() !== new Date(2026, 0, 1).getTimezoneOffset(); for (const z of ['America/Los_Angeles', 'America/Denver', 'America/Phoenix', 'America/Chicago', 'America/New_York', 'UTC']) if (ZONES[z][0] === o && !!ZONES[z][1] === dst) return z; for (const z in ZONES) if (ZONES[z][0] === o && !!ZONES[z][1] === dst) return z; return 'UTC'; };
const pad2 = (n) => String(n).padStart(2, '0');
class DateTimeFormat {
  #o; #l;
  constructor(l, o = {}, kind = 'date') {
    if (o === null) throw new TypeError('Cannot convert null to object');
    this.#l = pick(l); o = { ...o };
    if (o.timeZone !== undefined) { const z = String(o.timeZone), k = Object.keys(ZONES).find((x) => x.toLowerCase() === z.toLowerCase()); if (!k && !/^[A-Za-z_]+\/[A-Za-z_+\-/0-9]+$/.test(z)) throw new RangeError(`Invalid time zone specified: ${z}`); o.timeZone = k || 'UTC'; }
    const date = ['weekday', 'year', 'month', 'day'].some((k) => o[k] !== undefined), time = ['hour', 'minute', 'second', 'dayPeriod', 'fractionalSecondDigits'].some((k) => o[k] !== undefined);
    if (!date && !time && !o.dateStyle && !o.timeStyle) { if (kind !== 'time') o.year = o.month = o.day = 'numeric'; if (kind !== 'date') o.hour = o.minute = o.second = 'numeric'; }
    else if (!o.dateStyle && !o.timeStyle) { if (kind === 'time' && !time) o.hour = o.minute = o.second = 'numeric'; if (kind === 'day' && !date) o.year = o.month = o.day = 'numeric'; }
    const ds = o.dateStyle, ts = o.timeStyle;
    if (ds) Object.assign(o, ds === 'full' ? { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' } : ds === 'long' ? { year: 'numeric', month: 'long', day: 'numeric' } : ds === 'medium' ? { year: 'numeric', month: 'short', day: 'numeric' } : { year: '2-digit', month: 'numeric', day: 'numeric' });
    if (ts) Object.assign(o, { hour: 'numeric', minute: '2-digit' }, ts !== 'short' && { second: '2-digit' }, (ts === 'full' || ts === 'long') && { timeZoneName: 'short' });
    this.#o = o;
  }
  #parts(d) {
    const o = this.#o, t = d === undefined ? Date.now() : Number(d); if (t !== t || Math.abs(t) > 8.64e15) throw new RangeError('Invalid time value');
    const shift = o.timeZone ? zoneShift(o.timeZone, t) : -new Date(t).getTimezoneOffset() * 60000, x = new Date(t + shift), out = [];
    const add = (type, value) => out.push({ type, value: String(value) }), lit = (v) => out.length && add('literal', v);
    const y = x.getUTCFullYear(), m = x.getUTCMonth(), day = x.getUTCDate(), wd = D[x.getUTCDay()];
    const word = o.month === 'long' || o.month === 'short' || o.month === 'narrow';
    if (o.weekday) add('weekday', o.weekday === 'long' ? wd : o.weekday === 'narrow' ? wd[0] : wd.slice(0, 3));
    const num = (n, s) => (s === '2-digit' ? pad2(n % 100) : n);
    if (o.month) { lit(', '); add('month', word ? (o.month === 'long' ? M[m] : o.month === 'narrow' ? M[m][0] : M[m].slice(0, 3)) : num(m + 1, o.month)); }
    if (o.day) { if (o.month) lit(word ? ' ' : '/'); else if (o.weekday) lit(' '); add('day', num(day, o.day)); }
    if (o.year) { if (o.month || o.day) lit(word ? (o.day ? ', ' : ' ') : '/'); else lit(' '); add('year', num(y, o.year)); }
    if (o.hour || o.minute || o.second) {
      lit(o.dateStyle === 'full' || o.dateStyle === 'long' ? ' at ' : ', ');
      const h = x.getUTCHours(), h24 = o.hour12 === false || o.hourCycle === 'h23' || o.hourCycle === 'h24';
      if (o.hour) add('hour', h24 ? pad2(h) : num(h % 12 || 12, o.hour));
      if (o.minute) { if (o.hour) add('literal', ':'); add('minute', o.hour || o.second ? pad2(x.getUTCMinutes()) : x.getUTCMinutes()); }
      if (o.second) { if (o.minute) add('literal', ':'); add('second', o.minute ? pad2(x.getUTCSeconds()) : x.getUTCSeconds()); if (o.fractionalSecondDigits) { add('literal', '.'); add('fractionalSecond', String(x.getUTCMilliseconds()).padStart(3, '0').slice(0, o.fractionalSecondDigits)); } }
      if (o.hour && !h24) { add('literal', '\u202f'); add('dayPeriod', h < 12 ? 'AM' : 'PM'); }
    }
    if (o.timeZoneName) { lit(o.hour ? ' ' : ', '); const z = o.timeZone || localZone(), h = shift / 3600000, dst = ZONES[z] && h !== ZONES[z][0]; const n = { 'America/Los_Angeles': 'P', 'America/Denver': 'M', 'America/Phoenix': 'M', 'America/Chicago': 'C', 'America/New_York': 'E' }[z]; add('timeZoneName', n ? n + (dst ? 'DT' : 'ST') : h === 0 ? 'UTC' : `GMT${h < 0 ? '-' : '+'}${Math.floor(Math.abs(h))}${h % 1 ? ':30' : ''}`); }
    return out;
  }
  get format() { return (d) => this.#parts(d).map((p) => p.value).join(''); }
  formatToParts(d) { return this.#parts(d); }
  formatRange(a, b) { return `${this.format(a)} – ${this.format(b)}`; }
  resolvedOptions() { return { locale: this.#l, calendar: 'gregory', numberingSystem: 'latn', timeZone: this.#o.timeZone || localZone(), ...this.#o }; }
  static supportedLocalesOf(l) { return list(l); }
}
class Collator { #o; #l; constructor(l, o = {}) { this.#l = pick(l); this.#o = o; } get compare() { return (a, b) => { a = String(a); b = String(b); if (this.#o.sensitivity === 'base' || this.#o.sensitivity === 'accent') { a = a.toLowerCase(); b = b.toLowerCase(); } if (this.#o.numeric) { const x = a.match(/\d+|\D+/g) || [], y = b.match(/\d+|\D+/g) || []; for (let i = 0; i < x.length && i < y.length; i++) { const p = +x[i], q = +y[i]; const c = p === p && q === q ? Math.sign(p - q) : x[i].localeCompare(y[i]); if (c) return c; } return Math.sign(x.length - y.length); } return a.localeCompare(b); }; } resolvedOptions() { return { locale: this.#l, usage: 'sort', sensitivity: 'variant', ...this.#o }; } static supportedLocalesOf(l) { return list(l); } }
class PluralRules { #o; #l; constructor(l, o = {}) { this.#l = pick(l); this.#o = o; } select(n) { n = +n; if (this.#o.type === 'ordinal') { const a = n % 10, b = n % 100; return a === 1 && b !== 11 ? 'one' : a === 2 && b !== 12 ? 'two' : a === 3 && b !== 13 ? 'few' : 'other'; } return n === 1 ? 'one' : 'other'; } resolvedOptions() { return { locale: this.#l, type: this.#o.type ?? 'cardinal', pluralCategories: ['one', 'other'] }; } static supportedLocalesOf(l) { return list(l); } }
class RelativeTimeFormat { #o; #l; constructor(l, o = {}) { this.#l = pick(l); this.#o = o; } format(n, u) { n = +n; u = String(u).replace(/s$/, ''); if (!['second', 'minute', 'hour', 'day', 'week', 'month', 'quarter', 'year'].includes(u)) throw new RangeError(`Invalid unit argument for format() '${u}'`); if (this.#o.numeric === 'auto') { const w = { day: { '-1': 'yesterday', 0: 'today', 1: 'tomorrow' }, second: { 0: 'now' } }[u]?.[n]; if (w) return w; if (u !== 'second' && u !== 'day' && Math.abs(n) <= 1) return `${n < 0 ? 'last' : n > 0 ? 'next' : 'this'} ${u}`; } const a = Math.abs(n), s = `${new NumberFormat().format(a)} ${u}${a === 1 ? '' : 's'}`; return n < 0 || Object.is(n, -0) ? `${s} ago` : `in ${s}`; } formatToParts(n, u) { return [{ type: 'literal', value: this.format(n, u) }]; } resolvedOptions() { return { locale: this.#l, style: 'long', numeric: 'always', ...this.#o }; } static supportedLocalesOf(l) { return list(l); } }
class ListFormat { #o; #l; constructor(l, o = {}) { this.#l = pick(l); this.#o = o; } format(l) { l = [...l]; const w = this.#o.type === 'disjunction' ? 'or' : 'and'; return l.length < 2 ? l.join('') : l.length === 2 ? `${l[0]} ${w} ${l[1]}` : `${l.slice(0, -1).join(', ')}, ${w} ${l[l.length - 1]}`; } resolvedOptions() { return { locale: this.#l, type: 'conjunction', style: 'long', ...this.#o }; } static supportedLocalesOf(l) { return list(l); } }
class Segmenter { #o; #l; constructor(l, o = {}) { this.#l = pick(l); this.#o = o; } segment(s) { s = String(s); const re = this.#o.granularity === 'word' ? /[\p{L}\p{N}_'’]+|[^\p{L}\p{N}_'’]/gu : this.#o.granularity === 'sentence' ? /[^.!?]+[.!?]*\s*/gu : /\p{RI}\p{RI}|\p{Emoji}(\p{EMod}|\uFE0F\u20E3?)?(\u200D\p{Emoji}(\p{EMod}|\uFE0F)?)*\p{M}*|\r\n|.\p{M}*/gsu; return { *[IterSym]() { for (const m of s.matchAll(re)) yield { segment: m[0], index: m.index, input: s, isWordLike: /[\p{L}\p{N}]/u.test(m[0]) }; } }; } resolvedOptions() { return { locale: this.#l, granularity: 'grapheme', ...this.#o }; } static supportedLocalesOf(l) { return list(l); } }
class DisplayNames { #o; constructor(l, o) { this.#o = o; } of(c) { return String(c); } resolvedOptions() { return { ...this.#o }; } static supportedLocalesOf(l) { return list(l); } }
class Locale { constructor(t, o = {}) { this.baseName = pick(t); [this.language, this.region] = this.baseName.split('-'); Object.assign(this, o); } toString() { return this.baseName; } maximize() { return this; } minimize() { return this; } }
const Intl = {};
hidden(Intl, { NumberFormat, DateTimeFormat, Collator, PluralRules, RelativeTimeFormat, ListFormat, Segmenter, DisplayNames, Locale, getCanonicalLocales(l) { return list(l); }, supportedValuesOf(k) { return k === 'timeZone' ? Object.keys(ZONES) : k === 'currency' ? Object.keys(SIGN) : []; } });
// These may be called without `new`.
for (const n of ['NumberFormat', 'DateTimeFormat', 'Collator']) { const C = Intl[n]; const F = { [n]: function (...a) { return new C(a[0], a[1]); } }[n]; F.prototype = C.prototype; hidden(F, { supportedLocalesOf: C.supportedLocalesOf }); hidden(C.prototype, { constructor: F }); hidden(Intl, { [n]: F }); defineProperty(C.prototype, Symbol.toStringTag, { value: `Intl.${n}`, configurable: true }); }
defineProperty(Intl, Symbol.toStringTag, { value: 'Intl', configurable: true });
hidden(globalThis, { Intl });
hidden(Number.prototype, { toLocaleString(l, o) { const n = Number.prototype.valueOf.call(this); return new NumberFormat(l, o).format(n); } });
hidden(BigInt.prototype, { toLocaleString(l, o) { return new NumberFormat(l, o).format(BigInt.prototype.valueOf.call(this)); } });
const dateText = (kind) => function (l, o) { const t = Date.prototype.getTime.call(this); return t !== t ? 'Invalid Date' : new DateTimeFormat(l, o, kind).format(t); };
hidden(Date.prototype, { toLocaleString: { toLocaleString(l, o) { return call(both, this, l, o); } }.toLocaleString, toLocaleDateString(l, o) { return call(dayOnly, this, l, o); }, toLocaleTimeString(l, o) { return call(timeOnly, this, l, o); } });
const both = dateText('both'), dayOnly = dateText('day'), timeOnly = dateText('time');
for (const [o, names] of [[Number.prototype, ['toLocaleString']], [BigInt.prototype, ['toLocaleString']], [Date.prototype, ['toLocaleString', 'toLocaleDateString', 'toLocaleTimeString']]]) for (const n of names) defineProperty(o[n], 'length', { value: 0 });
})
