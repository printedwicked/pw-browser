// ---- 3D canvas: names, objects and state as a page sees them. gpu.rs checks what goes to the card.
const [GL1, GL2] = $.glNames().split('\n').map((l) => Object.fromEntries(l.split(' ').map((p) => { const [k, v] = p.split('='); return [k, v[0] === '-' ? +v : parseInt(v, 16)]; })));
class WebGLObject { constructor(c, n, k) { hide(this, { _c: c, _n: n, _k: k, _x: null, _gone: false }); } }
const glClass = (name) => ({ [name]: class extends WebGLObject {} }[name]);
const MADE = ['Buffer', 'Texture', 'Framebuffer', 'Renderbuffer', 'VertexArray', 'Sampler', 'Query', 'TransformFeedback'], glClasses = {};
for (const k of [...MADE, 'Program', 'Shader', 'UniformLocation', 'Sync']) { const n = 'WebGL' + (k === 'VertexArray' ? 'VertexArrayObject' : k); glClasses[n] = glClass(n); }
const glMake = (k) => glClasses['WebGL' + (k === 'VertexArray' ? 'VertexArrayObject' : k)];
class WebGLActiveInfo { constructor(name, size, type) { this.name = name; this.size = size; this.type = type; } }
class WebGLShaderPrecisionFormat { constructor(a, b, c) { this.rangeMin = a; this.rangeMax = b; this.precision = c; } }
const num = (o) => o?._n ?? 0;
const words32 = (v, C) => (v instanceof C ? v : new C(v));
const cut = (v, at = 0, n = 0) => (at || n ? v.subarray(at, n ? at + n : undefined) : v);
const upTo = (n, C, l) => new C(l.slice(0, n));

class WebGLRenderingContext {
  constructor(c, id, o, old) {
    // _b: what is bound where, by the constant that asks for it.
    hide(this, { _i: id, _o: o, _old: old, _b: new Map(), _t: new Map(), _u: 0, _p: null, _q: new Map(), _ext: null, _on: new Map() });
    this.canvas = c; this.drawingBufferColorSpace = 'srgb'; this.unpackColorSpace = 'srgb';
  }
  get drawingBufferWidth() { return Math.max(1, this.canvas.width); }
  get drawingBufferHeight() { return Math.max(1, this.canvas.height); }
  getContextAttributes() { return { ...this._o }; }
  isContextLost() { return false; }
  getError() { return $.glError(this._i); }
  _e(e) { $.glFail(this._i, e); return null; }

  // objects
  _new(k) { return new (glMake(MADE[k]))(this, $.glNew(this._i, k), k); }
  _del(o) { if (!o || o._gone || o._c !== this) return; o._gone = true; for (const m of [this._b, this._t]) for (const [k, v] of m) if (v === o) m.set(k, null); $.glDel(this._i, o._k, o._n); }
  _is(o, k) { return o instanceof glMake(k) && o._c === this && !o._gone; }
  createProgram() { return new glClasses.WebGLProgram(this, this._op('CreateProgram')); }
  createShader(t) { const s = new glClasses.WebGLShader(this, this._op('CreateShader', t)); hide(s, { _s: '', _type: t }); return s; }
  deleteProgram(p) { if (p && !p._gone) { p._gone = true; this._op('DeleteProgram', p._n); } }
  deleteShader(p) { if (p && !p._gone) { p._gone = true; this._op('DeleteShader', p._n); } }
  attachShader(p, s) { hide(p, { _x: [...(p._x ?? []), s] }); this._op('AttachShader', p._n, s._n); }
  detachShader(p, s) { hide(p, { _x: (p._x ?? []).filter((x) => x !== s) }); this._op('DetachShader', p._n, s._n); }
  getAttachedShaders(p) { return [...(p._x ?? [])]; }
  shaderSource(s, t) { s._s = S(t); $.glSource(this._i, s._n, s._s); }
  getShaderSource(s) { return s._s; }
  compileShader(s) { this._op('CompileShader', s._n); }
  linkProgram(p) { this._op('LinkProgram', p._n); }
  validateProgram(p) { this._op('ValidateProgram', p._n); }
  useProgram(p) { this._p = p; this._op('UseProgram', num(p)); }
  getShaderInfoLog(s) { return $.glLog(this._i, false, s._n); }
  getProgramInfoLog(p) { return $.glLog(this._i, true, p._n); }
  getShaderParameter(s, w) { if (w === GL1.SHADER_TYPE) return s._type; if (w === GL1.DELETE_STATUS) return s._gone; const [v] = this._ask(3, s._n, w); return w === GL1.COMPILE_STATUS ? !!v : v; }
  getProgramParameter(p, w) { if (w === GL1.DELETE_STATUS) return p._gone; if (w === 0x91b1) return true; const [v] = this._ask(2, p._n, w); return w === GL1.LINK_STATUS || w === GL1.VALIDATE_STATUS ? !!v : v; }
  getShaderPrecisionFormat(s, p) { const r = this._ask(15, s, p); return new WebGLShaderPrecisionFormat(r[0], r[1], r[2]); }
  bindAttribLocation(p, i, n) { $.glNameInput(this._i, p._n, i, S(n)); }
  getAttribLocation(p, n) { return $.glFind(this._i, 1, p._n, S(n)); }
  getUniformLocation(p, n) { const i = $.glFind(this._i, 0, p._n, S(n)); return i < 0 ? null : new glClasses.WebGLUniformLocation(this, i, p); }
  getActiveUniform(p, i) { return this._active(0, p, i); }
  getActiveAttrib(p, i) { return this._active(1, p, i); }
  _active(k, p, i) { const r = $.glActive(this._i, k, p._n, i); return r ? new WebGLActiveInfo(...r) : null; }

  // binding
  bindBuffer(t, b) { this._b.set({ [GL1.ARRAY_BUFFER]: GL1.ARRAY_BUFFER_BINDING, [GL1.ELEMENT_ARRAY_BUFFER]: GL1.ELEMENT_ARRAY_BUFFER_BINDING, [GL2.PIXEL_PACK_BUFFER]: GL2.PIXEL_PACK_BUFFER_BINDING, [GL2.PIXEL_UNPACK_BUFFER]: GL2.PIXEL_UNPACK_BUFFER_BINDING, [GL2.UNIFORM_BUFFER]: GL2.UNIFORM_BUFFER_BINDING, [GL2.TRANSFORM_FEEDBACK_BUFFER]: GL2.TRANSFORM_FEEDBACK_BUFFER_BINDING, [GL2.COPY_READ_BUFFER]: GL2.COPY_READ_BUFFER_BINDING, [GL2.COPY_WRITE_BUFFER]: GL2.COPY_WRITE_BUFFER_BINDING }[t], b ?? null); if (t === GL1.ELEMENT_ARRAY_BUFFER) (this._b.get('vao') ?? this)._el = b; $.glBind(this._i, 0, t, num(b)); }
  bindFramebuffer(t, f) { if (t !== GL2.READ_FRAMEBUFFER) this._b.set(GL1.FRAMEBUFFER_BINDING, f ?? null); if (t !== GL2.DRAW_FRAMEBUFFER) this._b.set(GL2.READ_FRAMEBUFFER_BINDING, f ?? null); $.glBind(this._i, 1, t, num(f)); }
  bindRenderbuffer(t, r) { this._b.set(GL1.RENDERBUFFER_BINDING, r ?? null); this._op('BindRenderbuffer', t, num(r)); }
  bindTexture(t, x) { this._t.set(this._u * 65536 + t, x ?? null); this._op('BindTexture', t, num(x)); }
  activeTexture(t) { this._u = t - GL1.TEXTURE0; this._op('ActiveTexture', t); }
  _vao(v) { this._b.set('vao', v ?? null); this._b.set(GL1.ELEMENT_ARRAY_BUFFER_BINDING, (v ?? this)._el ?? null); $.glBind(this._i, 2, 0, num(v)); }

  // memory
  bufferData(t, d, u, at, n) {
    if (typeof d === 'number') { $.glBufferData(this._i, t, d, u); return; }
    if (d == null) { this._e(GL1.INVALID_VALUE); return; }
    $.glBufferData(this._i, t, ArrayBuffer.isView(d) && !(d instanceof DataView) ? cut(d, at, n) : d, u);
  }
  bufferSubData(t, o, d, at, n) { $.glBufferSub(this._i, t, o, ArrayBuffer.isView(d) && !(d instanceof DataView) ? cut(d, at, n) : d); }
  pixelStorei(k, v) { $.glStore(this._i, k, typeof v === 'boolean' ? +v : v); }
  // The tail of a texture call: sizes, format and bytes, or format and a picture.
  _tex(deep, sub, t, l, inside, at, a) {
    let w, h, d, f, k, src, off;
    const sized = a.length > (deep ? 6 : 3);
    if (sized) { if (deep) [w, h, d, ...a] = a; else { [w, h, ...a] = a; d = 1; } if (!sub) a.shift(); [f, k, src, off] = a; } else [f, k, src] = a;
    if (src && !ArrayBuffer.isView(src) && typeof src === 'object') {
      if (src instanceof ImageData) { w ??= src.width; h ??= src.height; src = src.data; const keep = [GL1.UNPACK_ALIGNMENT, 0xcf2, 0xcf3, 0xcf4].map((p) => [p, $.glStored(this._i, p)]); for (const [p] of keep) $.glStore(this._i, p, p === GL1.UNPACK_ALIGNMENT ? 1 : 0); $.glTexture(this._i, deep, sub, t, l, inside, ...at, w, h, d ?? 1, f, k, src); for (const [p, v] of keep) $.glStore(this._i, p, v); return; }
      const s = sourceOf(src);
      if (!s) { if (src instanceof Element) { if (!sub) $.glTexture(this._i, deep, sub, t, l, inside, ...at, 1, 1, 1, f, k, null); return; } throw new TypeError('Overload resolution failed.'); }
      if (src._tainted || src._far) throw new DOMException('The image element contains cross-origin data, and may not be loaded.', 'SecurityError');
      $.glTexture(this._i, deep, sub, t, l, inside, ...at, w ?? s[1], h ?? s[2], d ?? 1, f, k, s[0]);
      return;
    }
    $.glTexture(this._i, deep, sub, t, l, inside, ...at, w ?? 0, h ?? 0, d ?? 1, f, k, off ? cut(src, off) : src ?? null);
  }
  texImage2D(t, l, i, ...a) { this._tex(false, false, t, l, i, [0, 0, 0], a); }
  texSubImage2D(t, l, x, y, ...a) { this._tex(false, true, t, l, 0, [x, y, 0], a); }
  compressedTexImage2D() { this._e(GL1.INVALID_ENUM); }
  compressedTexSubImage2D() { this._e(GL1.INVALID_ENUM); }
  renderbufferStorage(t, f, w, h) { $.glRender(this._i, 0, f, w, h); }
  framebufferTexture2D(t, a, x, o, l) { this._op('FramebufferTexture2D', t, a, x, num(o), l); this._held(t, a, o); }
  framebufferRenderbuffer(t, a, x, o) { this._op('FramebufferRenderbuffer', t, a, x, num(o)); this._held(t, a, o); }
  _held(t, a, o) { const f = this._b.get(t === GL2.READ_FRAMEBUFFER ? GL2.READ_FRAMEBUFFER_BINDING : GL1.FRAMEBUFFER_BINDING); if (f) { f._x ??= new Map(); f._x.set(a, o ?? null); } }
  getFramebufferAttachmentParameter(t, a, w) { if (w === GL1.FRAMEBUFFER_ATTACHMENT_OBJECT_NAME) return this._b.get(GL1.FRAMEBUFFER_BINDING)?._x?.get(a) ?? null; const f = this._b.get(GL1.FRAMEBUFFER_BINDING); if (!f) a = { [GL1.BACK]: GL1.COLOR_ATTACHMENT0, [GL2.DEPTH]: GL1.DEPTH_ATTACHMENT, [GL2.STENCIL]: GL1.STENCIL_ATTACHMENT }[a] ?? a; return this._ask(8, t, a, w)[0]; }
  readPixels(x, y, w, h, f, k, d, off) { if (d == null) { this._e(GL1.INVALID_VALUE); return; } $.glRead(this._i, x, y, w, h, f, k, typeof d === 'number' ? d : off ? cut(d, off) : d); }

  // drawing
  enableVertexAttribArray(i) { $.glInput(this._i, i, true); }
  disableVertexAttribArray(i) { $.glInput(this._i, i, false); }
  vertexAttribPointer(i, n, k, norm, stride, at) { $.glPointer(this._i, false, i, n, k, !!norm, stride, at); this._from(i); }
  _from(i) { const v = this._b.get('vao') ?? this; v._in ??= []; v._in[i] = this._b.get(GL1.ARRAY_BUFFER_BINDING); }
  drawElements(m, n, k, at) { $.glElements(this._i, m, n, k, at, 1); }

  // questions
  _ask(k, a = 0, b = 0, c = 0) { return $.glAsk(this._i, k, a, b, c); }
  getParameter(p) {
    if (this._b.has(p)) return this._b.get(p);
    const n = (k) => this._ask(0, p).slice(0, k), r = (k) => new Float32Array($.glReal(this._i, 0, p, 0).slice(0, k)), stored = $.glStored(this._i, p);
    if (stored !== null) return p === GL1.UNPACK_FLIP_Y_WEBGL || p === GL1.UNPACK_PREMULTIPLY_ALPHA_WEBGL ? !!stored : stored;
    switch (p) {
      case GL1.VERSION: return this._old ? 'WebGL 1.0 (pwb)' : 'WebGL 2.0 (pwb)';
      case GL1.SHADING_LANGUAGE_VERSION: return this._old ? 'WebGL GLSL ES 1.0 (pwb)' : 'WebGL GLSL ES 3.00 (pwb)';
      case GL1.VENDOR: case GL1.RENDERER: return 'pwb';
      case GL1.CURRENT_PROGRAM: return this._p;
      case GL2.VERTEX_ARRAY_BINDING: return this._b.get('vao') ?? null;
      case GL1.TEXTURE_BINDING_2D: return this._t.get(this._u * 65536 + GL1.TEXTURE_2D) ?? null;
      case GL1.TEXTURE_BINDING_CUBE_MAP: return this._t.get(this._u * 65536 + GL1.TEXTURE_CUBE_MAP) ?? null;
      case GL2.TEXTURE_BINDING_3D: return this._t.get(this._u * 65536 + GL2.TEXTURE_3D) ?? null;
      case GL2.TEXTURE_BINDING_2D_ARRAY: return this._t.get(this._u * 65536 + GL2.TEXTURE_2D_ARRAY) ?? null;
      case GL1.ARRAY_BUFFER_BINDING: case GL1.ELEMENT_ARRAY_BUFFER_BINDING: case GL1.FRAMEBUFFER_BINDING: case GL2.READ_FRAMEBUFFER_BINDING: case GL1.RENDERBUFFER_BINDING: case GL2.UNIFORM_BUFFER_BINDING: case GL2.PIXEL_PACK_BUFFER_BINDING: case GL2.PIXEL_UNPACK_BUFFER_BINDING: case GL2.COPY_READ_BUFFER_BINDING: case GL2.COPY_WRITE_BUFFER_BINDING: case GL2.TRANSFORM_FEEDBACK_BUFFER_BINDING: case GL2.TRANSFORM_FEEDBACK_BINDING: case GL2.SAMPLER_BINDING: return null;
      case GL1.COMPRESSED_TEXTURE_FORMATS: return new Uint32Array();
      case GL1.UNPACK_COLORSPACE_CONVERSION_WEBGL: return GL1.BROWSER_DEFAULT_WEBGL;
      case GL1.MAX_VERTEX_ATTRIBS: return Math.min(16, n(1)[0]);
      case GL1.MAX_TEXTURE_SIZE: case GL1.MAX_CUBE_MAP_TEXTURE_SIZE: case GL1.MAX_RENDERBUFFER_SIZE: return Math.min(16384, n(1)[0]);
      case GL2.MAX_CLIENT_WAIT_TIMEOUT_WEBGL: return 0;
      case GL1.VIEWPORT: case GL1.SCISSOR_BOX: return upTo(4, Int32Array, n(4));
      case GL1.MAX_VIEWPORT_DIMS: return upTo(2, Int32Array, n(2));
      case GL1.COLOR_CLEAR_VALUE: case GL1.BLEND_COLOR: return r(4);
      case GL1.DEPTH_RANGE: case GL1.ALIASED_LINE_WIDTH_RANGE: case GL1.ALIASED_POINT_SIZE_RANGE: return r(2);
      case GL1.COLOR_WRITEMASK: return n(4).map((x) => !!x);
      case GL1.DEPTH_CLEAR_VALUE: case GL1.LINE_WIDTH: case GL1.POLYGON_OFFSET_FACTOR: case GL1.POLYGON_OFFSET_UNITS: case GL1.SAMPLE_COVERAGE_VALUE: case 0x84ff: case GL2.MAX_TEXTURE_LOD_BIAS: return r(1)[0];
      case GL1.DEPTH_WRITEMASK: case GL1.SAMPLE_COVERAGE_INVERT: case GL1.BLEND: case GL1.CULL_FACE: case GL1.DEPTH_TEST: case GL1.DITHER: case GL1.POLYGON_OFFSET_FILL: case GL1.SAMPLE_ALPHA_TO_COVERAGE: case GL1.SAMPLE_COVERAGE: case GL1.SCISSOR_TEST: case GL1.STENCIL_TEST: case GL2.RASTERIZER_DISCARD: case GL2.TRANSFORM_FEEDBACK_ACTIVE: case GL2.TRANSFORM_FEEDBACK_PAUSED: return !!n(1)[0];
      case GL1.STENCIL_WRITEMASK: case GL1.STENCIL_BACK_WRITEMASK: case GL1.STENCIL_VALUE_MASK: case GL1.STENCIL_BACK_VALUE_MASK: case GL2.MAX_ELEMENT_INDEX: return n(1)[0] >>> 0;
    }
    const v = n(1)[0];
    return !this._b.get(GL1.FRAMEBUFFER_BINDING) && p >= 0x8825 && p <= 0x8834 && v === GL1.COLOR_ATTACHMENT0 ? GL1.BACK : v;
  }
  isEnabled(k) { return !!this._op('IsEnabled', k); }
  getBufferParameter(t, w) { return this._ask(5, t, w)[0]; }
  getRenderbufferParameter(t, w) { return this._ask(6, t, w)[0]; }
  getTexParameter(t, w) { const v = this._ask(7, t, w)[0]; return w === 0x912f ? !!v : v; }
  getVertexAttrib(i, w) { if (w === GL1.CURRENT_VERTEX_ATTRIB) return new Float32Array($.glReal(this._i, 2, i, w).slice(0, 4)); if (w === GL1.VERTEX_ATTRIB_ARRAY_BUFFER_BINDING) return (this._b.get('vao') ?? this)._in?.[i] ?? null; const [v] = this._ask(4, i, w); return w === GL1.VERTEX_ATTRIB_ARRAY_ENABLED || w === GL1.VERTEX_ATTRIB_ARRAY_NORMALIZED || w === GL2.VERTEX_ATTRIB_ARRAY_INTEGER ? !!v : v; }
  getVertexAttribOffset() { return 0; }
  getUniform(p, l) {
    const n = this.getProgramParameter(p, GL1.ACTIVE_UNIFORMS);
    for (let i = 0; i < n; i++) {
      const u = this.getActiveUniform(p, i), base = u.name.replace(/\[0\]$/, '');
      for (let k = 0; k < u.size; k++) {
        if ($.glFind(this._i, 0, p._n, u.size > 1 ? `${base}[${k}]` : u.name) !== l._n) continue;
        const t = u.type, real = () => $.glReal(this._i, 1, p._n, l._n), whole = () => this._ask(14, p._n, l._n), size = { [GL1.FLOAT_VEC2]: 2, [GL1.FLOAT_VEC3]: 3, [GL1.FLOAT_VEC4]: 4, [GL1.FLOAT_MAT2]: 4, [GL1.FLOAT_MAT3]: 9, [GL1.FLOAT_MAT4]: 16 }[t], ints = { [GL1.INT_VEC2]: 2, [GL1.INT_VEC3]: 3, [GL1.INT_VEC4]: 4, [GL1.BOOL_VEC2]: 2, [GL1.BOOL_VEC3]: 3, [GL1.BOOL_VEC4]: 4 }[t];
        if (t === GL1.FLOAT) return real()[0];
        if (size) return new Float32Array(real().slice(0, size));
        if (ints) return t >= GL1.BOOL_VEC2 && t <= GL1.BOOL_VEC4 ? whole().slice(0, ints).map(Boolean) : new Int32Array(whole().slice(0, ints));
        return t === GL1.BOOL ? !!whole()[0] : whole()[0];
      }
    }
    return null;
  }
  getSupportedExtensions() { return Object.keys(this._exts()); }
  getExtension(n) { const l = this._exts(), k = Object.keys(l).find((x) => x.toLowerCase() === lower(n)); return k ? extra(this, 'x' + k, () => l[k](this)) : null; }
  _exts() {
    if (this._ext) return this._ext;
    const has = new Set($.glExtensions(this._i)), any = (...l) => l.some((x) => has.has('GL_' + x)), c = this, o = {};
    const plain = (props = {}) => () => Object.freeze(props), add = (n, ok, f = plain()) => { if (ok) o[n] = f; };
    add('EXT_texture_filter_anisotropic', any('EXT_texture_filter_anisotropic', 'ARB_texture_filter_anisotropic'), plain({ TEXTURE_MAX_ANISOTROPY_EXT: 0x84fe, MAX_TEXTURE_MAX_ANISOTROPY_EXT: 0x84ff }));
    add('OES_texture_float_linear', any('OES_texture_float_linear', 'ARB_texture_float'));
    add('WEBGL_lose_context', true, () => ({ loseContext() {}, restoreContext() {} }));
    if (!this._old) {
      add('EXT_color_buffer_float', true); add('EXT_color_buffer_half_float', true, plain({ RGBA16F_EXT: 0x881a, RGB16F_EXT: 0x881b })); add('EXT_float_blend', true);
      add('KHR_parallel_shader_compile', true, plain({ COMPLETION_STATUS_KHR: 0x91b1 }));
      return (this._ext = o);
    }
    const D = { VERTEX_ATTRIB_ARRAY_DIVISOR_ANGLE: 0x88fe };
    add('ANGLE_instanced_arrays', true, plain({ ...D, drawArraysInstancedANGLE: (...a) => c._op('DrawArraysInstanced', ...a), drawElementsInstancedANGLE: (m, n, k, at, t) => $.glElements(c._i, m, n, k, at, t), vertexAttribDivisorANGLE: (i, d) => c._op('VertexAttribDivisor', i, d) }));
    add('OES_vertex_array_object', true, plain({ VERTEX_ARRAY_BINDING_OES: 0x85b5, createVertexArrayOES: () => c._new(4), deleteVertexArrayOES: (v) => c._del(v), isVertexArrayOES: (v) => c._is(v, 'VertexArray'), bindVertexArrayOES: (v) => c._vao(v) }));
    add('OES_element_index_uint', true); add('OES_standard_derivatives', true, plain({ FRAGMENT_SHADER_DERIVATIVE_HINT_OES: 0x8b8b })); add('OES_texture_float', true); add('OES_texture_half_float', true, plain({ HALF_FLOAT_OES: 0x8d61 })); add('OES_texture_half_float_linear', true);
    add('EXT_blend_minmax', true, plain({ MIN_EXT: 0x8007, MAX_EXT: 0x8008 })); add('WEBGL_depth_texture', true, plain({ UNSIGNED_INT_24_8_WEBGL: 0x84fa })); add('EXT_shader_texture_lod', any('EXT_shader_texture_lod')); add('EXT_frag_depth', any('EXT_frag_depth')); add('WEBGL_color_buffer_float', true, plain({ RGBA32F_EXT: 0x8814 })); add('EXT_color_buffer_half_float', true, plain({ RGBA16F_EXT: 0x881a }));
    add('WEBGL_draw_buffers', any('EXT_draw_buffers'), plain({ ...Object.fromEntries(Array.from({ length: 16 }, (x, i) => [[`COLOR_ATTACHMENT${i}_WEBGL`, 0x8ce0 + i], [`DRAW_BUFFER${i}_WEBGL`, 0x8825 + i]]).flat()), MAX_COLOR_ATTACHMENTS_WEBGL: 0x8cdf, MAX_DRAW_BUFFERS_WEBGL: 0x8824, drawBuffersWEBGL: (l) => $.glDrawBuffers(c._i, [...l]) }));
    return (this._ext = o);
  }
  hint() {}
}
class WebGL2RenderingContext extends WebGLRenderingContext {
  bindVertexArray(v) { this._vao(v); }
  bindBufferBase(t, i, b) { this._slot(t, i, b); this._op('BindBufferBase', t, i, num(b)); }
  bindBufferRange(t, i, b, o, n) { this._slot(t, i, b); this._op('BindBufferRange', t, i, num(b), o, n); }
  _slot(t, i, b) { this._on.set(`${t}:${i}`, b ?? null); this._b.set(t === GL2.UNIFORM_BUFFER ? GL2.UNIFORM_BUFFER_BINDING : GL2.TRANSFORM_FEEDBACK_BUFFER_BINDING, b ?? null); }
  bindSampler(u, s) { this._op('BindSampler', u, num(s)); }
  bindTransformFeedback(t, f) { this._b.set(GL2.TRANSFORM_FEEDBACK_BINDING, f ?? null); this._op('BindTransformFeedback', t, num(f)); }
  getIndexedParameter(t, i) { const at = { [GL2.UNIFORM_BUFFER_BINDING]: GL2.UNIFORM_BUFFER, [GL2.TRANSFORM_FEEDBACK_BUFFER_BINDING]: GL2.TRANSFORM_FEEDBACK_BUFFER }[t]; return at ? this._on.get(`${at}:${i}`) ?? null : this._ask(1, t, i)[0]; }
  getBufferSubData(t, o, d, at, n) { $.glBufferRead(this._i, t, o, d instanceof DataView ? d : cut(d, at, n)); }
  copyBufferSubData(a, b, x, y, n) { this._op('CopyBufferSubData', a, b, x, y, n); }
  texImage3D(t, l, i, ...a) { this._tex(true, false, t, l, i, [0, 0, 0], a); }
  texSubImage3D(t, l, x, y, z, ...a) { this._tex(true, true, t, l, 0, [x, y, z], a); }
  texStorage2D(t, n, f, w, h) { $.glStorage(this._i, false, t, n, f, w, h, 1); }
  texStorage3D(t, n, f, w, h, d) { $.glStorage(this._i, true, t, n, f, w, h, d); }
  compressedTexImage3D() { this._e(GL1.INVALID_ENUM); }
  compressedTexSubImage3D() { this._e(GL1.INVALID_ENUM); }
  renderbufferStorageMultisample(t, s, f, w, h) { $.glRender(this._i, s, f, w, h); }
  framebufferTextureLayer(t, a, o, l, z) { this._op('FramebufferTextureLayer', t, a, num(o), l, z); this._held(t, a, o); }
  invalidateFramebuffer() {}
  invalidateSubFramebuffer() {}
  getInternalformatParameter(t, f, w) { const n = this._ask(9, t, f, GL2.NUM_SAMPLE_COUNTS ?? 0x9380)[0]; return w === GL2.SAMPLES ? new Int32Array(this._ask(9, t, f, w).slice(0, n)) : null; }
  drawBuffers(l) { $.glDrawBuffers(this._i, [...l]); }
  drawElementsInstanced(m, n, k, at, t) { $.glElements(this._i, m, n, k, at, t); }
  drawRangeElements(m, a, b, n, k, at) { $.glElements(this._i, m, n, k, at, 1); }
  vertexAttribIPointer(i, n, k, stride, at) { $.glPointer(this._i, true, i, n, k, false, stride, at); this._from(i); }
  vertexAttribI4iv(i, v) { this._op('VertexAttribI4i', i, v[0], v[1], v[2], v[3]); }
  vertexAttribI4uiv(i, v) { this._op('VertexAttribI4ui', i, v[0], v[1], v[2], v[3]); }
  clearBufferfv(b, i, v, at = 0) { $.glClearBuffer(this._i, 0, b, i, words32(v, Float32Array).subarray(at)); }
  clearBufferiv(b, i, v, at = 0) { $.glClearBuffer(this._i, 1, b, i, words32(v, Int32Array).subarray(at)); }
  clearBufferuiv(b, i, v, at = 0) { $.glClearBuffer(this._i, 2, b, i, words32(v, Uint32Array).subarray(at)); }
  getFragDataLocation(p, n) { return $.glFind(this._i, 2, p._n, S(n)); }
  getUniformBlockIndex(p, n) { return $.glFind(this._i, 3, p._n, S(n)); }
  getActiveUniformBlockName(p, i) { return $.glActive(this._i, 3, p._n, i)?.[0] ?? null; }
  getActiveUniformBlockParameter(p, i, w) { const v = this._ask(12, p._n, i, w); return w === GL2.UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES ? new Uint32Array(v.slice(0, this._ask(12, p._n, i, GL2.UNIFORM_BLOCK_ACTIVE_UNIFORMS)[0])) : w === GL2.UNIFORM_BLOCK_REFERENCED_BY_VERTEX_SHADER || w === GL2.UNIFORM_BLOCK_REFERENCED_BY_FRAGMENT_SHADER ? !!v[0] : v[0]; }
  getActiveUniforms(p, l, w) { l = [...l]; const v = $.glAsk(this._i, 13, p._n, w, 0, l).slice(0, l.length); return w === GL2.UNIFORM_IS_ROW_MAJOR ? v.map(Boolean) : v; }
  getUniformIndices(p, l) { return $.glNamed(this._i, p._n, [...l].map(S), null); }
  transformFeedbackVaryings(p, l, m) { $.glNamed(this._i, p._n, [...l].map(S), m); }
  getTransformFeedbackVarying(p, i) { return this._active(2, p, i); }
  uniformBlockBinding(p, i, b) { this._op('UniformBlockBinding', p._n, i, b); }
  beginQuery(t, q) { this._q.set(t, q); this._op('BeginQuery', t, num(q)); }
  endQuery(t) { this._q.delete(t); this._op('EndQuery', t); }
  getQuery(t) { return this._q.get(t) ?? null; }
  getQueryParameter(q, w) { const v = this._ask(10, q._n, w)[0] >>> 0; return w === GL2.QUERY_RESULT_AVAILABLE ? !!v : v; }
  samplerParameteri(s, k, v) { this._op('SamplerParameteri', s._n, k, v); }
  samplerParameterf(s, k, v) { this._op('SamplerParameterf', s._n, k, v); }
  getSamplerParameter(s, w) { return this._ask(11, s._n, w)[0]; }
  // The card is waited for each frame anyway, so a fence is always already passed.
  fenceSync() { this._op('Flush'); return new glClasses.WebGLSync(this, 1); }
  isSync(s) { return s instanceof glClasses.WebGLSync && !s._gone; }
  deleteSync(s) { if (s) s._gone = true; }
  clientWaitSync() { return GL2.ALREADY_SIGNALED; }
  waitSync() {}
  getSyncParameter(s, w) { return { [GL2.OBJECT_TYPE]: GL2.SYNC_FENCE, [GL2.SYNC_STATUS]: GL2.SIGNALED, [GL2.SYNC_CONDITION]: GL2.SYNC_GPU_COMMANDS_COMPLETE, [GL2.SYNC_FLAGS]: 0 }[w] ?? null; }
}
{
  const P = WebGLRenderingContext.prototype, P2 = WebGL2RenderingContext.prototype, ops = Object.fromEntries($.glOps().split(' ').map((n, i) => [n, i]));
  hide(P, { _op(n, ...a) { return $.glOp(this._i, ops[n], ...a); }, _el: null, _in: null });
  hide(glClasses.WebGLVertexArrayObject.prototype, { _el: null, _in: null });
  // Everything that is only numbers goes straight through.
  const straight = (T, l) => { for (const n of l.split(' ')) { const i = ops[{ clearDepth: 'ClearDepthf', depthRange: 'DepthRangef' }[n] ?? n[0].toUpperCase() + n.slice(1)]; hide(T, { [n](...a) { return $.glOp(this._i, i, ...a); } }); } };
  straight(P, 'blendColor blendEquation blendEquationSeparate blendFunc blendFuncSeparate checkFramebufferStatus clear clearColor clearDepth clearStencil colorMask copyTexImage2D copyTexSubImage2D cullFace depthFunc depthMask depthRange disable drawArrays enable finish flush frontFace generateMipmap lineWidth polygonOffset sampleCoverage scissor stencilFunc stencilFuncSeparate stencilMask stencilMaskSeparate stencilOp stencilOpSeparate texParameterf texParameteri vertexAttrib4f viewport');
  straight(P2, 'beginTransformFeedback blitFramebuffer clearBufferfi copyTexSubImage3D drawArraysInstanced endTransformFeedback pauseTransformFeedback readBuffer resumeTransformFeedback vertexAttribDivisor vertexAttribI4i vertexAttribI4ui');
  const uniform = (T, n) => { const i = ops[n[0].toUpperCase() + n.slice(1)]; hide(T, { [n](l, ...a) { if (l) $.glOp(this._i, i, l._n, ...a); } }); };
  for (const k of [1, 2, 3, 4]) { uniform(P, `uniform${k}f`); uniform(P, `uniform${k}i`); uniform(P2, `uniform${k}ui`); }
  const lists = [['f', Float32Array, P], ['i', Int32Array, P], ['ui', Uint32Array, P2]];
  lists.forEach(([s, C, T], j) => { for (const k of [1, 2, 3, 4]) hide(T, { [`uniform${k}${s}v`](l, v, at, n) { if (l) $.glUniform(this._i, j * 4 + k - 1, l._n, false, cut(words32(v, C), at, n)); } }); });
  ['2', '3', '4', '2x3', '3x2', '2x4', '4x2', '3x4', '4x3'].forEach((s, j) => hide(j < 3 ? P : P2, { [`uniformMatrix${s}fv`](l, turn, v, at, n) { if (l) $.glUniform(this._i, 12 + j, l._n, !!turn, cut(words32(v, Float32Array), at, n)); } }));
  for (const k of [1, 2, 3, 4]) hide(P, { [`vertexAttrib${k}fv`](i, v) { this[`vertexAttrib${k}f`](i, ...Array.from(v).slice(0, k)); }, ...(k < 4 && { [`vertexAttrib${k}f`](i, a, b = 0, c = 0) { this._op('VertexAttrib4f', i, a, b, c, 1); } }) });
  MADE.forEach((n, k) => { if (n === 'Texture' || n === 'Buffer' || n.endsWith('buffer')) hide(P, { [`create${n}`]() { return this._new(k); }, [`delete${n}`](o) { this._del(o); }, [`is${n}`](o) { return this._is(o, n); } }); else hide(P2, { [`create${n}`]() { return this._new(k); }, [`delete${n}`](o) { if (n === 'VertexArray' && o && this._b.get('vao') === o) this._vao(null); this._del(o); }, [`is${n}`](o) { return this._is(o, n); } }); });
  for (const n of ['Program', 'Shader']) hide(P, { [`is${n}`](o) { return this._is(o, n); } });
  for (const C of [WebGLRenderingContext, WebGL2RenderingContext]) for (const T of [C, C.prototype]) for (const l of C === WebGLRenderingContext ? [GL1] : [GL1, GL2]) for (const k in l) dp(T, k, { value: l[k], enumerable: true });
}
// A canvas's 3D context, or null where there is no card to draw it.
const gl3d = (c, kind, o) => {
  const old = kind !== 'webgl2', w = { alpha: o?.alpha !== false, antialias: o?.antialias !== false, depth: o?.depth !== false, stencil: !!o?.stencil, premultipliedAlpha: o?.premultipliedAlpha !== false, preserveDrawingBuffer: !!o?.preserveDrawingBuffer, powerPreference: 'default', failIfMajorPerformanceCaveat: false, desynchronized: false };
  const pad = c[ID] ?? $.make(1, '#pad');
  if (!$.glStart(pad, c.width, c.height, w.alpha, w.antialias, w.premultipliedAlpha, old)) { fire(c, new kinds.WebGLContextEvent('webglcontextcreationerror', { statusMessage: 'The graphics card could not be reached.' })); return null; }
  c._pad = pad;
  const g = (c._cx = new (old ? WebGLRenderingContext : WebGL2RenderingContext)(c, pad, w, old));
  g.viewport(0, 0, g.drawingBufferWidth, g.drawingBufferHeight); g.scissor(0, 0, g.drawingBufferWidth, g.drawingBufferHeight);
  return g;
};
