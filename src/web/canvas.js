// ---- canvas: the drawing itself is in canvas.rs, these are its handles
class CanvasGradient {
  constructor(k, p) { hide(this, { _i: [k, p, []] }); }
  addColorStop(o, c) { if (!(o >= 0 && o <= 1)) throw new DOMException(`The provided value (${o}) is outside the range (0.0, 1.0).`, 'IndexSizeError'); this._i[2].push([+o, S(c)]); }
}
class CanvasPattern { constructor(src, r, far) { hide(this, { _i: ['pattern', src, r], _far: far }); } setTransform() {} }
class ImageData {
  constructor(a, b, c) { if (typeof a === 'number') { this.width = a; this.height = b; this.data = new Uint8ClampedArray(a * b * 4); } else { this.data = a; this.width = b; this.height = c ?? a.length / 4 / b; } this.colorSpace = 'srgb'; }
}
class TextMetrics { constructor(w, a, d) { this.width = w; this.actualBoundingBoxAscent = this.fontBoundingBoxAscent = this.emHeightAscent = a; this.actualBoundingBoxDescent = this.fontBoundingBoxDescent = this.emHeightDescent = d; this.actualBoundingBoxLeft = 0; this.actualBoundingBoxRight = w; } }
class Path2D {
  constructor(p) { hide(this, { _o: [] }); if (p instanceof Path2D) this._o.push(...p._o); else if (p !== undefined) svgPath(S(p), this); }
  addPath(p) { this._o.push(...p._o); }
}
// Path steps, for a canvas (which takes them at once) or a Path2D (which keeps them).
const pathSteps = (P, emit) => {
  const steps = { closePath: ['close', 0], moveTo: ['move', 2], lineTo: ['line', 2], bezierCurveTo: ['curve', 6], quadraticCurveTo: ['quad', 4], rect: ['rect', 4], arcTo: ['arcTo', 5] };
  for (const [k, [op, n]] of Object.entries(steps)) hide(P, { [k](...a) { a.length = n; emit(this, op, a.map(Number)); } });
  hide(P, {
    arc(x, y, r, a, b, c) { if (r < 0) throw new DOMException(`The radius provided (${r}) is negative.`, 'IndexSizeError'); emit(this, 'ellipse', [+x, +y, +r, +r, 0, +a, +b, c ? 1 : 0]); },
    ellipse(x, y, rx, ry, t, a, b, c) { emit(this, 'ellipse', [+x, +y, +rx, +ry, +t, +a, +b, c ? 1 : 0]); },
    roundRect(x, y, w, h, r = 0) {
      let q = [].concat(r).map((v) => Math.min(typeof v === 'object' ? v.x : +v, Math.abs(w) / 2, Math.abs(h) / 2));
      q = [q[0], q[1] ?? q[0], q[2] ?? q[0], q[3] ?? q[1] ?? q[0]];
      this.moveTo(x + q[0], y); this.lineTo(x + w - q[1], y); this.arcTo(x + w, y, x + w, y + q[1], q[1]); this.lineTo(x + w, y + h - q[2]); this.arcTo(x + w, y + h, x + w - q[2], y + h, q[2]);
      this.lineTo(x + q[3], y + h); this.arcTo(x, y + h, x, y + h - q[3], q[3]); this.lineTo(x, y + q[0]); this.arcTo(x, y, x + q[0], y, q[0]); this.closePath();
    },
  });
};
pathSteps(Path2D.prototype, (p, op, a) => { p._o.push([op, a]); });
// The d="" of an SVG path.
const svgPath = (d, p) => {
  const t = d.match(/[a-df-z]|[-+]?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?/gi) ?? [];
  let i = 0, x = 0, y = 0, sx = 0, sy = 0, cx = 0, cy = 0, c = '', last = '';
  const n = () => +t[i++];
  while (i < t.length) {
    if (/^[a-z]/i.test(t[i])) c = t[i++]; else if (!c || /z/i.test(c)) return;
    const rel = c >= 'a', X = () => n() + (rel ? x : 0), Y = () => n() + (rel ? y : 0), C = c.toUpperCase();
    if (C === 'M') { [x, y] = [X(), Y()]; p.moveTo(x, y); sx = x; sy = y; c = rel ? 'l' : 'L'; } else if (C === 'L') { [x, y] = [X(), Y()]; p.lineTo(x, y); } else if (C === 'H') { x = X(); p.lineTo(x, y); } else if (C === 'V') { y = Y(); p.lineTo(x, y); } else if (C === 'Z') { p.closePath(); x = sx; y = sy; }
    else if (C === 'C' || C === 'S') {
      const smooth = /[CS]/.test(last), a = C === 'C' ? X() : smooth ? 2 * x - cx : x, b = C === 'C' ? Y() : smooth ? 2 * y - cy : y;
      cx = X(); cy = Y(); const e = X(), f = Y(); p.bezierCurveTo(a, b, cx, cy, e, f); x = e; y = f;
    } else if (C === 'Q' || C === 'T') {
      const smooth = /[QT]/.test(last);
      if (C === 'Q') { cx = X(); cy = Y(); } else { cx = smooth ? 2 * x - cx : x; cy = smooth ? 2 * y - cy : y; }
      const e = X(), f = Y(); p.quadraticCurveTo(cx, cy, e, f); x = e; y = f;
    } else if (C === 'A') {
      let rx = Math.abs(n()), ry = Math.abs(n());
      const ph = (n() * Math.PI) / 180, large = n(), sweep = n(), e = X(), f = Y(), co = Math.cos(ph), si = Math.sin(ph), dx = (x - e) / 2, dy = (y - f) / 2, x1 = co * dx + si * dy, y1 = co * dy - si * dx;
      if (!rx || !ry) { p.lineTo(e, f); x = e; y = f; last = C; continue; }
      const l = x1 ** 2 / rx ** 2 + y1 ** 2 / ry ** 2;
      if (l > 1) { rx *= Math.sqrt(l); ry *= Math.sqrt(l); }
      const k = rx ** 2 * y1 ** 2 + ry ** 2 * x1 ** 2, q = Math.sqrt(Math.max(0, (rx ** 2 * ry ** 2 - k) / (k || 1))) * (large === sweep ? -1 : 1), c1 = (q * rx * y1) / ry, c2 = (-q * ry * x1) / rx;
      p.ellipse(co * c1 - si * c2 + (x + e) / 2, si * c1 + co * c2 + (y + f) / 2, rx, ry, ph, Math.atan2((y1 - c2) / ry, (x1 - c1) / rx), Math.atan2((-y1 - c2) / ry, (-x1 - c1) / rx), !sweep);
      x = e; y = f;
    } else return;
    last = C;
  }
};
// A canvas's picture as it is now, whichever way it is drawn.
const padOf = (c) => { if (!c._cx) c.getContext('2d'); if (c._3d) $.glShow(c._pad); return c._pad; };
// What drawImage can take: the picture's name on the other side, and its size.
const sourceOf = (o) => {
  if (o instanceof HTMLCanvasElement || o instanceof OffscreenCanvas) { return ['canvas:' + padOf(o), o.width, o.height]; }
  if (o instanceof HTMLMediaElement) return o._live ? $.filmFrame(o[ID]) : null;
  if (o instanceof ImageBitmap) return [o._k, o.width, o.height];
  if (o instanceof HTMLImageElement) { if (o._st === 2) throw new DOMException("The HTMLImageElement provided is in the 'broken' state.", 'InvalidStateError'); return o._sz ? [o._pic, ...o._sz] : null; }
  return null;
};
const PEN = { fillStyle: '#000000', strokeStyle: '#000000', lineWidth: 1, lineCap: 'butt', lineJoin: 'miter', miterLimit: 10, lineDashOffset: 0, globalAlpha: 1, globalCompositeOperation: 'source-over', font: '10px sans-serif', textAlign: 'start', textBaseline: 'alphabetic', direction: 'ltr', letterSpacing: '0px', wordSpacing: '0px', fontKerning: 'auto', shadowBlur: 0, shadowColor: 'rgba(0, 0, 0, 0)', shadowOffsetX: 0, shadowOffsetY: 0, imageSmoothingEnabled: true, imageSmoothingQuality: 'low', filter: 'none' };
class CanvasRenderingContext2D {
  constructor(c, p) { hide(this, { _p: p, _v: { ...PEN }, _d: [], _st: [] }); this.canvas = c; }
  save() { this._st.push([{ ...this._v }, this._d]); $.draw(this._p, 'save'); }
  restore() { if (this._st.length) { [this._v, this._d] = this._st.pop(); $.draw(this._p, 'restore'); } }
  reset() { this.canvas._reset(); }
  isContextLost() { return false; }
  scale(x, y) { $.draw(this._p, 'mul', +x, 0, 0, +y, 0, 0); }
  translate(x, y) { $.draw(this._p, 'mul', 1, 0, 0, 1, +x, +y); }
  rotate(a) { const c = Math.cos(a), s = Math.sin(a); $.draw(this._p, 'mul', c, s, -s, c, 0, 0); }
  transform(a, b, c, d, e, f) { $.draw(this._p, 'mul', +a, +b, +c, +d, +e, +f); }
  setTransform(a = 1, b = 0, c = 0, d = 1, e = 0, f = 0) { if (typeof a === 'object') ({ a, b, c, d, e, f } = a); $.draw(this._p, 'set', +a, +b, +c, +d, +e, +f); }
  resetTransform() { this.setTransform(); }
  getTransform() { return new DOMMatrix($.draw(this._p, 'matrix')); }
  beginPath() { $.draw(this._p, 'begin'); }
  // Do something with the current path, or with a Path2D in its place.
  _with(p, r, f) {
    if (!(p instanceof Path2D)) return f(p);
    $.draw(this._p, 'keep');
    for (const [op, a] of p._o) $.draw(this._p, op, ...a);
    try { return f(r); } finally { $.draw(this._p, 'back'); }
  }
  fill(p, r) { this._with(p, r, (q) => $.draw(this._p, 'fill', q === 'evenodd' ? 1 : 0)); }
  stroke(p) { this._with(p, undefined, () => $.draw(this._p, 'stroke')); }
  clip(p, r) { this._with(p, r, (q) => $.draw(this._p, 'clip', q === 'evenodd' ? 1 : 0)); }
  isPointInPath(...a) { const p = a[0] instanceof Path2D ? a.shift() : undefined; return this._with(p, undefined, () => $.draw(this._p, 'inside', +a[0], +a[1], a[2] === 'evenodd' ? 1 : 0)); }
  isPointInStroke() { return false; }
  clearRect(x, y, w, h) { $.draw(this._p, 'clear', +x, +y, +w, +h); }
  fillRect(x, y, w, h) { $.draw(this._p, 'fillRect', +x, +y, +w, +h); }
  strokeRect(x, y, w, h) { $.draw(this._p, 'strokeRect', +x, +y, +w, +h); }
  drawImage(o, ...a) {
    const s = sourceOf(o);
    if (!s) { if (o instanceof Element) return; throw new TypeError("Failed to execute 'drawImage' on 'CanvasRenderingContext2D': The provided value is not of type '(CanvasImageSource)'."); }
    const [k, w, h] = s;
    a = a.map(Number);
    if (o._tainted || o._far) this.canvas._tainted = true;
    $.draw(this._p, 'image', k, ...(a.length > 4 ? a : [0, 0, w, h, a[0], a[1], a[2] ?? w, a[3] ?? h]));
  }
  createImageData(a, b) { return typeof a === 'object' ? new ImageData(a.width, a.height) : new ImageData(Math.abs(a | 0), Math.abs(b | 0)); }
  getImageData(x, y, w, h) { untainted(this.canvas); w |= 0; h |= 0; if (!w || !h) throw new DOMException('The source width or height is 0.', 'IndexSizeError'); return new ImageData(new Uint8ClampedArray($.padRead(this._p, x | 0, y | 0, w, h).buffer), w, h); }
  putImageData(d, x, y, a = 0, b = 0, w = d.width, h = d.height) { $.padWrite(this._p, d.data, d.width, d.height, x | 0, y | 0, a | 0, b | 0, w | 0, h | 0); }
  createLinearGradient(...a) { return new CanvasGradient('linear', a.map(Number)); }
  createRadialGradient(...a) { return new CanvasGradient('radial', a.map(Number)); }
  createConicGradient(...a) { return new CanvasGradient('conic', a.map(Number)); }
  createPattern(o, r) { const s = sourceOf(o); return s ? new CanvasPattern(s[0], r || 'repeat', !!(o._tainted || o._far)) : null; }
  measureText(t) { return new TextMetrics(...$.letters(S(t), this._v.font)); }
  _text(t, x, y) {
    t = S(t).replace(/[\t\n\f\r]/g, ' '); x = +x; y = +y;
    const [w, a, d] = $.letters(t, this._v.font), al = this._v.textAlign, b = this._v.textBaseline;
    if (al === 'center') x -= w / 2; else if (al === 'right' || al === 'end') x -= w;
    if (b === 'top' || b === 'hanging') y += a; else if (b === 'middle') y += (a - d) / 2; else if (b === 'bottom' || b === 'ideographic') y -= d;
    $.draw(this._p, 'text', t, this._v.font, x, y);
  }
  fillText(t, x, y) { this._text(t, x, y); }
  strokeText(t, x, y) { ink(this, 0, this._v.strokeStyle); this._text(t, x, y); ink(this, 0, this._v.fillStyle); }
  setLineDash(d) { d = [...d].map(Number); if (d.some((v) => !(v >= 0))) return; this._d = d.length % 2 ? d.concat(d) : d; $.draw(this._p, 'dash', this._d, this._v.lineDashOffset); }
  getLineDash() { return this._d.slice(); }
  getContextAttributes() { return { alpha: true, desynchronized: false, colorSpace: 'srgb', willReadFrequently: false }; }
  drawFocusIfNeeded() {}
}
pathSteps(CanvasRenderingContext2D.prototype, (c, op, a) => { $.draw(c._p, op, ...a); });
const untainted = (c) => { if (c._tainted) throw new DOMException('The canvas has been tainted by cross-origin data.', 'SecurityError'); };
const ink = (c, w, v) => $.draw(c._p, 'ink', w, typeof v === 'string' ? v : v._i);
const paint = (w) => (c, v) => { if (!(v instanceof CanvasGradient || v instanceof CanvasPattern)) v = S(v); if (v._far) c.canvas._tainted = true; const r = ink(c, w, v); return r === true ? v : r || undefined; };
const above0 = (op) => (c, v) => { v = +v; if (!(v > 0 && v < Infinity)) return; $.draw(c._p, op, v); return v; };
const oneOf = (op, l) => (c, v) => { const i = l.indexOf(v); if (i < 0) return; $.draw(c._p, op, i); return v; };
// Each returns the value to keep, or nothing if it isn't one.
const PENS = {
  fillStyle: paint(0), strokeStyle: paint(1), lineWidth: above0('width'), miterLimit: above0('miter'), lineCap: oneOf('cap', ['butt', 'round', 'square']), lineJoin: oneOf('join', ['miter', 'round', 'bevel']),
  globalAlpha: (c, v) => { v = +v; if (!(v >= 0 && v <= 1)) return; $.draw(c._p, 'alpha', v); return v; }, globalCompositeOperation: (c, v) => { $.draw(c._p, 'mode', S(v)); return S(v); },
  imageSmoothingEnabled: (c, v) => { $.draw(c._p, 'smooth', v ? 1 : 0); return !!v; }, lineDashOffset: (c, v) => { $.draw(c._p, 'dash', c._d, +v); return +v; }, font: (c, v) => (/\d/.test(v) ? S(v) : undefined),
};
for (const k of Object.keys(PEN)) dp(CanvasRenderingContext2D.prototype, k, {
  get() { return this._v[k]; },
  set(v) { if (v === this._v[k] && typeof v !== 'object') return; const p = PENS[k]; if (p) v = p(this, v); if (v === undefined) return; this._v[k] = v; if (k.startsWith('shadow')) $.draw(this._p, 'shadow', S(this._v.shadowColor), +this._v.shadowBlur, +this._v.shadowOffsetX, +this._v.shadowOffsetY); },
  enumerable: true, configurable: true,
});
class OffscreenCanvasRenderingContext2D extends CanvasRenderingContext2D {}
const blobOf = (c) => { untainted(c); return new Blob([$.png(padOf(c))], { type: 'image/png' }); };
const Drawable = {
  getContext(k, o) {
    k = S(k);
    const deep = { webgl: 1, 'experimental-webgl': 1, webgl2: 2 }[k] ?? 0;
    if (!deep && k !== '2d') return null;
    // A canvas is one kind for good.
    if (this._cx) return this._3d === deep ? this._cx : null;
    if (deep) { if (gl3d(this, k, o)) this._3d = deep; return this._cx; }
    { this._pad = this[ID] ?? $.make(1, '#pad'); $.pad(this._pad, this.width, this.height); this._cx = new (this instanceof OffscreenCanvas ? OffscreenCanvasRenderingContext2D : CanvasRenderingContext2D)(this, this._pad); }
    return this._cx;
  },
  // Setting a canvas's size wipes it.
  _reset() { if (this._3d) { $.glSize(this._pad, this.width, this.height); return; } if (this._cx) { $.pad(this._pad, this.width, this.height); this._cx._v = { ...PEN }; this._cx._d = []; this._cx._st = []; this._tainted = false; } },
  _cx: null, _pad: null, _3d: 0, _tainted: false,
};
const sizeAttr = (e, k, def) => { const v = parseInt(e.getAttribute(k)); return v >= 0 ? v : def; };
const HTMLCanvasElement = make('HTMLCanvasElement', 'canvas', class extends HTMLElement {
  get width() { return sizeAttr(this, 'width', 300); }
  set width(v) { this.setAttribute('width', Math.max(0, v | 0)); }
  get height() { return sizeAttr(this, 'height', 150); }
  set height(v) { this.setAttribute('height', Math.max(0, v | 0)); }
  toDataURL() { untainted(this); return 'data:image/png;base64,' + b64($.png(padOf(this))); }
  toBlob(f) { const b = blobOf(this); setTimeout(() => f(b)); }
  captureStream() { return { getTracks: () => [] }; }
});
class OffscreenCanvas extends EventTarget {
  constructor(w, h) { super(); hide(this, { _w: w | 0, _h: h | 0 }); }
  get width() { return this._w; }
  set width(v) { this._w = v | 0; this._reset(); }
  get height() { return this._h; }
  set height(v) { this._h = v | 0; this._reset(); }
  convertToBlob() { return Promise.resolve(blobOf(this)); }
  transferToImageBitmap() { return bitmapOf(this, this.width, this.height, (x) => x.drawImage(this, 0, 0)); }
}
hide(HTMLCanvasElement.prototype, Drawable); hide(OffscreenCanvas.prototype, Drawable);
class ImageBitmap { constructor(k, w, h) { hide(this, { _k: k, _tainted: false }); this.width = w; this.height = h; } close() {} }
const bitmapOf = (o, w, h, f) => { const c = new OffscreenCanvas(w, h); f(c.getContext('2d')); const b = new ImageBitmap('canvas:' + c._pad, w, h); b._tainted = c._tainted; return b; };
let bitmaps = 0;
const createImageBitmap = async (s, ...a) => {
  if (s instanceof Blob) { const k = 'bitmap:' + ++bitmaps, z = $.decode(k, s._b); if (!z) throw new DOMException('The source image could not be decoded.', 'InvalidStateError'); s = new ImageBitmap(k, z[0], z[1]); }
  if (s instanceof ImageData) { const d = s; s = bitmapOf(null, d.width, d.height, (x) => x.putImageData(d, 0, 0)); }
  const q = sourceOf(s);
  if (!q) throw new TypeError('The provided value is not an image source');
  const [x, y, w, h] = typeof a[0] === 'number' ? a : [0, 0, q[1], q[2]], o = a.find((v) => typeof v === 'object') ?? {}, rw = o.resizeWidth ?? w, rh = o.resizeHeight ?? h;
  return bitmapOf(s, rw, rh, (c) => c.drawImage(s, x, y, w, h, 0, 0, rw, rh));
};
class DOMPoint {
  constructor(x = 0, y = 0, z = 0, w = 1) { this.x = x; this.y = y; this.z = z; this.w = w; }
  matrixTransform(m) { return new DOMPoint(m.a * this.x + m.c * this.y + m.e, m.b * this.x + m.d * this.y + m.f); }
  static fromPoint(p) { return new DOMPoint(p.x, p.y, p.z, p.w); }
}
class DOMMatrix {
  constructor(i) {
    let v = [1, 0, 0, 1, 0, 0];
    if (typeof i === 'string') { const m = i.match(/^matrix\((.*)\)$/); if (m) v = m[1].split(',').map(Number); } else if (i) v = i.length === 16 ? [i[0], i[1], i[4], i[5], i[12], i[13]] : [...i];
    [this.a, this.b, this.c, this.d, this.e, this.f] = v; this.is2D = true;
  }
  get m11() { return this.a; } get m12() { return this.b; } get m21() { return this.c; } get m22() { return this.d; } get m41() { return this.e; } get m42() { return this.f; }
  get isIdentity() { return this.a === 1 && this.d === 1 && !this.b && !this.c && !this.e && !this.f; }
  multiply(o) { const t = this; return new DOMMatrix([t.a * o.a + t.c * o.b, t.b * o.a + t.d * o.b, t.a * o.c + t.c * o.d, t.b * o.c + t.d * o.d, t.a * o.e + t.c * o.f + t.e, t.b * o.e + t.d * o.f + t.f]); }
  translate(x = 0, y = 0) { return this.multiply({ a: 1, b: 0, c: 0, d: 1, e: x, f: y }); }
  scale(x = 1, y = x) { return this.multiply({ a: x, b: 0, c: 0, d: y, e: 0, f: 0 }); }
  rotate(deg = 0) { const r = (deg * Math.PI) / 180, a = Math.cos(r), b = Math.sin(r); return this.multiply({ a, b, c: -b, d: a, e: 0, f: 0 }); }
  inverse() { const { a, b, c, d, e, f } = this, k = a * d - b * c; return new DOMMatrix([d / k, -b / k, -c / k, a / k, (c * f - d * e) / k, (b * e - a * f) / k]); }
  transformPoint(p) { return new DOMPoint(p.x, p.y).matrixTransform(this); }
  toString() { return `matrix(${this.a}, ${this.b}, ${this.c}, ${this.d}, ${this.e}, ${this.f})`; }
}
