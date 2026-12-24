// ---- lists
class NodeList extends Array {
  static get [Symbol.species]() { return Array; }
  item(i) { return this[i] ?? null; }
  namedItem(n) { return this.find((e) => e.id === n || e.getAttribute?.('name') === n) ?? null; }
}
class HTMLCollection extends NodeList {}
const list = (a, C = NodeList) => { const l = new C(); for (let i = 0; i < a.length; i++) l[i] = a[i]; return l; };
const wrapAll = (ids, C = NodeList) => { const l = new C(); for (let i = 0; i < ids.length; i++) l[i] = wrap(ids[i]); return l; };
// A list that keeps up with the document.
const live = (get, C = HTMLCollection) => new Proxy(new C(), {
  get(t, k) {
    const l = get(), v = l[k];
    if (typeof v === 'function') return v.bind(l);
    return v === undefined && typeof k === 'string' && C === HTMLCollection && !/^\d+$/.test(k) ? l.namedItem(k) ?? undefined : v;
  },
  has: (t, k) => k in get(),
  ownKeys: () => Reflect.ownKeys(get()),
  getOwnPropertyDescriptor(t, k) { const d = Object.getOwnPropertyDescriptor(get(), k); if (d && k !== 'length') d.configurable = true; return d; },
  set: () => true,
});

// ---- nodes
const wrap = (id) => {
  if (id === null || id === undefined) return null;
  const n = nodes.get(id);
  if (n) return n;
  const t = $.type(id), tag = t === 1 || t === 11 ? $.tag(id) : null;
  if (t === 1) {
    const def = custom.get(tag);
    if (def) { const e = adopt(Object.create(HTMLElement.prototype), id); upgrade(e, def); return e; }
  }
  const C = t === 1 ? classFor(tag) : t === 3 ? Text : t === 8 ? Comment : tag === '#document' ? HTMLDocument : DocumentFragment;
  return adopt(Object.create(C.prototype), id);
};
const adopt = (n, id) => { dp(n, ID, { value: id }); nodes.set(id, n); return n; };
const idOf = (n) => { if (!(n instanceof Node)) throw new TypeError("parameter 1 is not of type 'Node'."); return n[ID]; };
class Node extends EventTarget {
  constructor() { super(); if (new.target === Node) throw new TypeError('Illegal constructor'); }
  get nodeType() { return $.type(this[ID]); }
  get parentNode() { return wrap($.near(this[ID], 0)); }
  get parentElement() { const p = this.parentNode; return p instanceof Element ? p : null; }
  get firstChild() { return wrap($.near(this[ID], 1)); }
  get lastChild() { return wrap($.near(this[ID], 2)); }
  get nextSibling() { return wrap($.near(this[ID], 3)); }
  get previousSibling() { return wrap($.near(this[ID], 4)); }
  get childNodes() { const i = this[ID]; return extra(this, 'kids', () => live(() => wrapAll($.kids(i)), NodeList)); }
  hasChildNodes() { return $.near(this[ID], 1) !== null; }
  get isConnected() { return $.attached(this[ID]); }
  get ownerDocument() { return this === document ? null : document; }
  get baseURI() { return $.base(); }
  getRootNode() { let n = this; for (let p; (p = n.parentNode); ) n = p; return n; }
  get nodeValue() { return $.data(this[ID]); }
  set nodeValue(v) { if (this instanceof CharacterData) this.data = v; }
  get textContent() { const t = this.nodeType; return t === 9 ? null : t === 1 || t === 11 ? $.words(this[ID]) : $.data(this[ID]); }
  set textContent(v) {
    v = v == null ? '' : S(v);
    if (this instanceof CharacterData) { this.data = v; return; }
    const only = $.kids(this[ID]);
    // Changing the words of a lone text node is far cheaper than swapping it.
    if (v && only.length === 1 && $.type(only[0]) === 3 && !watchers.size && !nodes.has(only[0])) { $.setData(only[0], v); return; }
    clear(this);
    if (v) put(this, document.createTextNode(v), null);
  }
  appendChild(n) { return put(this, n, null); }
  insertBefore(n, b) { if (b === undefined) throw new TypeError("Failed to execute 'insertBefore' on 'Node': 2 arguments required, but only 1 present."); return put(this, n, b); }
  removeChild(n) { if (!(n instanceof Node) || n.parentNode !== this) throw new DOMException("Failed to execute 'removeChild' on 'Node': The node to be removed is not a child of this node.", 'NotFoundError'); take(n); return n; }
  replaceChild(n, o) { if (o.parentNode !== this) throw new DOMException("Failed to execute 'replaceChild' on 'Node': The node to be replaced is not a child of this node.", 'NotFoundError'); if (n !== o) { put(this, n, o); take(o); } return o; }
  cloneNode(deep = false) { const c = wrap($.clone(this[ID], !!deep)); if (deep) copyExtras(this, c); return c; }
  contains(n) { return !!n && $.holds(this[ID], n[ID]); }
  compareDocumentPosition(n) { return $.order(this[ID], idOf(n)); }
  isSameNode(n) { return n === this; }
  isEqualNode(n) { return !!n && $.html(this[ID], true) === $.html(n[ID], true); }
  normalize() {
    let p = null;
    for (const c of [...this.childNodes]) {
      if (!(c instanceof Text)) { p = null; c.normalize(); } else if (!c.data) take(c); else if (p) { p.data += c.data; take(c); } else p = c;
    }
  }
  lookupNamespaceURI() { return HTML; }
  isDefaultNamespace() { return true; }
}
const TYPES = { ELEMENT_NODE: 1, ATTRIBUTE_NODE: 2, TEXT_NODE: 3, CDATA_SECTION_NODE: 4, PROCESSING_INSTRUCTION_NODE: 7, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_TYPE_NODE: 10, DOCUMENT_FRAGMENT_NODE: 11, DOCUMENT_POSITION_DISCONNECTED: 1, DOCUMENT_POSITION_PRECEDING: 2, DOCUMENT_POSITION_FOLLOWING: 4, DOCUMENT_POSITION_CONTAINS: 8, DOCUMENT_POSITION_CONTAINED_BY: 16 };
hide(Node, TYPES); hide(Node.prototype, TYPES);
hide(Node.prototype, { _host: undefined, _ce: undefined, _ran: undefined, _content: undefined, _shadow: undefined, _dirty: false });
// Small per-node things: class list, style, dataset.
const extras = new WeakMap();
const extra = (e, k, make) => { let m = extras.get(e); if (!m) extras.set(e, (m = {})); return (m[k] ??= make()); };
const copyExtras = (a, b) => {
  if (a._content) b._content = a._content.cloneNode(true);
  if (!a.hasChildNodes()) return;
  const x = $.kids(a[ID]), y = $.kids(b[ID]);
  for (let i = 0; i < x.length; i++) if (nodes.has(x[i]) && $.type(x[i]) === 1 && y[i] !== undefined) copyExtras(wrap(x[i]), wrap(y[i]));
};
const clear = (n) => {
  const old = wrapAll($.kids(n[ID])), on = old.length > 0 && n.isConnected;
  for (const c of old) $.detach(c[ID]);
  if (old.length && watchers.size) record('childList', n, { removedNodes: old });
  if (on) old.forEach(left);
};
const take = (n) => {
  const p = n.parentNode;
  if (!p) return;
  const on = p.isConnected, near = watchers.size ? { removedNodes: list([n]), previousSibling: n.previousSibling, nextSibling: n.nextSibling } : null;
  $.detach(n[ID]);
  if (near) record('childList', p, near);
  if (on) left(n);
};
const put = (p, n, b) => {
  idOf(n);
  if (b === n) b = n.nextSibling;
  if (b != null && b.parentNode !== p) throw new DOMException("Failed to execute 'insertBefore' on 'Node': The node before which the new node is to be inserted is not a child of this node.", 'NotFoundError');
  const bag = n instanceof DocumentFragment, added = bag ? [...wrapAll($.kids(n[ID]))] : [n];
  if (!bag && n.contains(p)) throw new DOMException('The new child element contains the parent.', 'HierarchyRequestError');
  for (const x of added) { if (!bag) take(x); $.insert(p[ID], x[ID], b ? b[ID] : null); }
  if (!added.length) return n;
  if (watchers.size) record('childList', p, { addedNodes: list(added), previousSibling: added[0].previousSibling, nextSibling: b ?? null });
  if (p.isConnected) { added.forEach(came); if (p instanceof HTMLScriptElement) runScript(p); }
  return n;
};
// Something entered or left the page: scripts run, sheets load, custom elements hear about it.
const each = (n, f) => { if (n instanceof Element) f(n); if (!(n instanceof CharacterData)) for (const i of $.kids(n[ID])) if ($.type(i) === 1) each(wrap(i), f); };
const came = (n) => {
  if (n instanceof CharacterData) return;
  each(n, (e) => {
    const t = $.tag(e[ID]);
    if (t === 'script') runScript(e); else if (t === 'link') loadSheet(e); else if (t === 'img') loadPicture(e); else if (t === 'style') soon(e, 'load');
    if (e._ce) call(e, 'connectedCallback');
  });
};
const left = (n) => {
  if (custom.size && !(n instanceof CharacterData)) each(n, (e) => { if (e._ce) call(e, 'disconnectedCallback'); });
  if (focused && n.contains(focused)) { focused = null; $.tell('blur', 0); }
};
const call = (e, k, ...a) => { if (typeof e[k] === 'function') guard(() => e[k](...a)); };

class CharacterData extends Node {
  get data() { return $.data(this[ID]); }
  set data(v) { const oldValue = this.data; $.setData(this[ID], v == null ? '' : S(v)); if (watchers.size) record('characterData', this, { oldValue }); }
  get length() { return this.data.length; }
  appendData(s) { this.data += s; }
  deleteData(i, n) { this.replaceData(i, n, ''); }
  insertData(i, s) { this.replaceData(i, 0, s); }
  replaceData(i, n, s) { const d = this.data; this.data = d.slice(0, i) + s + d.slice(i + n); }
  substringData(i, n) { return this.data.substr(i, n); }
}
class Text extends CharacterData {
  constructor(s = '') { super(); adopt(this, $.make(3, S(s))); }
  get nodeName() { return '#text'; }
  get wholeText() { return this.data; }
  get assignedSlot() { return null; }
  splitText(i) { const n = new Text(this.data.slice(i)); this.data = this.data.slice(0, i); this.parentNode?.insertBefore(n, this.nextSibling); return n; }
}
class Comment extends CharacterData { constructor(s = '') { super(); adopt(this, $.make(8, S(s))); } get nodeName() { return '#comment'; } }

const toNode = (x) => (x instanceof Node ? x : document.createTextNode(S(x)));
const pack = (a) => { if (a.length === 1) return toNode(a[0]); const f = new DocumentFragment(); for (const x of a) f.appendChild(toNode(x)); return f; };
const query = (n, s, mode) => { const r = $.find(n[ID], S(s), mode); if (r === false) throw new DOMException(`'${s}' is not a valid selector.`, 'SyntaxError'); return r; };
const elementKids = (n) => $.kids(n[ID]).filter((c) => $.type(c) === 1);
// Shared by documents, fragments and elements.
const Parent = {
  querySelector(s) { return wrap(query(this, s, 0)[0]); },
  querySelectorAll(s) { return wrapAll(query(this, s, 1)); },
  get children() { return extra(this, 'els', () => live(() => wrapAll(elementKids(this), HTMLCollection))); },
  get childElementCount() { return elementKids(this).length; },
  get firstElementChild() { return wrap(elementKids(this)[0]); },
  get lastElementChild() { return wrap(elementKids(this).at(-1)); },
  append(...a) { if (a.length) put(this, pack(a), null); },
  prepend(...a) { if (a.length) put(this, pack(a), this.firstChild); },
  replaceChildren(...a) { clear(this); if (a.length) put(this, pack(a), null); },
};
const Finders = {
  getElementsByTagName(t) { t = lower(t); const s = t === '*' ? '*' : CSS.escape(t); return live(() => wrapAll(query(this, s, 1), HTMLCollection)); },
  getElementsByTagNameNS(n, t) { return this.getElementsByTagName(t); },
  getElementsByClassName(c) { const s = S(c).trim().split(/\s+/).filter(Boolean).map((x) => '.' + CSS.escape(x)).join(''); return live(() => (s ? wrapAll(query(this, s, 1), HTMLCollection) : new HTMLCollection())); },
};
const step = (n, k) => { do n = n[k]; while (n && !(n instanceof Element)); return n; };
const Child = {
  remove() { take(this); },
  before(...a) { const p = this.parentNode; if (p) put(p, pack(a), this); },
  after(...a) { const p = this.parentNode; if (p) put(p, pack(a), this.nextSibling); },
  replaceWith(...a) { const p = this.parentNode; if (!p) return; const n = this.nextSibling; take(this); if (a.length) put(p, pack(a), n?.parentNode === p ? n : null); },
  get nextElementSibling() { return step(this, 'nextSibling'); },
  get previousElementSibling() { return step(this, 'previousSibling'); },
};
class DocumentFragment extends Node {
  constructor() { super(); adopt(this, $.make(1, '#fragment')); }
  get nodeName() { return '#document-fragment'; }
  getElementById(i) { return this.querySelector(`#${CSS.escape(i)}`); }
}
class ShadowRoot extends DocumentFragment {
  constructor() { super(); throw new TypeError('Illegal constructor'); }
  get innerHTML() { return $.html(this[ID], false); }
  set innerHTML(v) { setHtml(this, v, 'div'); }
  get nodeType() { return 11; }
  get activeElement() { return focused && this.contains(focused) ? focused : null; }
}

class DOMTokenList {
  constructor(e, a) { hide(this, { _e: e, _a: a }); }
  _l() { return [...new Set((this._e.getAttribute(this._a) || '').split(/\s+/).filter(Boolean))]; }
  _w(l) { this._e.setAttribute(this._a, l.join(' ')); }
  get length() { return this._l().length; }
  get value() { return this._e.getAttribute(this._a) || ''; }
  set value(v) { this._e.setAttribute(this._a, v); }
  item(i) { return this._l()[i] ?? null; }
  contains(c) { return this._l().includes(S(c)); }
  add(...c) { c = tokens(c); const l = this._l(), n = l.length; for (const x of c) if (!l.includes(x)) l.push(x); if (l.length !== n) this._w(l); }
  remove(...c) { c = tokens(c); const l = this._l(), m = l.filter((x) => !c.includes(x)); if (m.length !== l.length) this._w(m); }
  toggle(c, f) { [c] = tokens([c]); const has = this.contains(c); if (f === undefined ? has : !f) { this.remove(c); return false; } if (!has) this.add(c); return true; }
  replace(a, b) { [a, b] = tokens([a, b]); const l = this._l(), i = l.indexOf(a); if (i < 0) return false; l[i] = b; this._w([...new Set(l)]); return true; }
  supports(x) { return ['stylesheet', 'preload', 'modulepreload', 'prefetch', 'icon', 'noopener', 'noreferrer'].includes(x); }
  forEach(f, t) { this._l().forEach((x, i) => f.call(t, x, i, this)); }
  keys() { return this._l().keys(); }
  values() { return this._l().values(); }
  entries() { return this._l().entries(); }
  [Symbol.iterator]() { return this._l().values(); }
  toString() { return this.value; }
}
const tokens = (c) => c.map((x) => {
  x = S(x);
  if (x === '') throw new DOMException('The token provided must not be empty.', 'SyntaxError');
  if (/\s/.test(x)) throw new DOMException(`The token provided ('${x}') contains HTML space characters, which are not valid in tokens.`, 'InvalidCharacterError');
  return x;
});
for (let i = 0; i < 16; i++) dp(DOMTokenList.prototype, i, { get() { return this._l()[i]; }, configurable: true });

// ---- style
const dash = (k) => (k === 'cssFloat' ? 'float' : k.startsWith('--') ? k : k.replace(/^(webkit|moz|ms)(?=[A-Z])/, '-$1').replace(/[A-Z]/g, (c) => '-' + c.toLowerCase()));
const propName = (k) => { k = S(k); return k.startsWith('--') ? k : k.toLowerCase(); };
const readStyle = (t) => {
  const m = new Map();
  for (const part of splitAt(t, ';')) {
    const i = part.indexOf(':');
    if (i <= 0) continue;
    let v = part.slice(i + 1).trim(), p = '';
    const im = v.match(/\s*!\s*important$/i);
    if (im) { v = v.slice(0, im.index).trim(); p = 'important'; }
    const k = propName(part.slice(0, i).trim());
    if (v) { m.delete(k); m.set(k, [v, p]); }
  }
  return m;
};
// Split on a mark that is outside quotes and brackets.
const splitAt = (t, mark) => {
  if (!/["'(]/.test(t)) return t.split(mark);
  const out = []; let from = 0, depth = 0, q = '';
  for (let i = 0; i < t.length; i++) {
    const c = t[i];
    if (q) { if (c === '\\') i++; else if (c === q) q = ''; } else if (c === '"' || c === "'") q = c; else if (c === '(') depth++; else if (c === ')') depth--; else if (c === mark && depth <= 0) { out.push(t.slice(from, i)); from = i + 1; }
  }
  out.push(t.slice(from));
  return out;
};
const SIDES = ['top', 'right', 'bottom', 'left'];
const fromShort = (m, k) => {
  const x = k.match(/^(margin|padding)-(top|right|bottom|left)$/), whole = x && m.get(x[1]);
  if (!whole) return '';
  const v = whole[0].split(/\s+/), i = SIDES.indexOf(x[2]);
  return v[i] ?? v[i === 3 ? 1 : 0] ?? v[0];
};
class CSSStyleDeclaration {
  constructor(get, set) { hide(this, { _g: get, _s: set, _t: null, _m: null }); return new Proxy(this, styleTraps); }
  _r() { const t = this._g(); if (t !== this._t) { this._t = t; this._m = readStyle(t); } return this._m; }
  _w() { this._t = [...this._m].map(([k, [v, p]]) => `${k}: ${v}${p ? ' !important' : ''};`).join(' '); this._s(this._t); }
  getPropertyValue(k) { k = propName(k); const m = this._r(); return m.get(k)?.[0] ?? fromShort(m, k); }
  getPropertyPriority(k) { return this._r().get(propName(k))?.[1] ?? ''; }
  setProperty(k, v, p = '') {
    k = propName(k); v = v == null ? '' : S(v).trim(); p = p ? 'important' : '';
    if (v === '') { this.removeProperty(k); return; }
    if (splitAt(v, ';').length > 1) return;
    const m = this._r(), o = m.get(k);
    if (o && o[0] === v && o[1] === p) return;
    m.set(k, [v, p]); this._w();
  }
  removeProperty(k) { k = propName(k); const v = this.getPropertyValue(k); if (this._r().delete(k)) this._w(); return v; }
  get length() { return this._r().size; }
  item(i) { return [...this._r().keys()][i] ?? ''; }
  get cssText() { return this._g(); }
  set cssText(v) { this._s(S(v)); }
  get parentRule() { return null; }
  [Symbol.iterator]() { return this._r().keys(); }
}
const styleTraps = {
  get(t, k) { if (typeof k === 'symbol' || k in t) { const v = t[k]; return typeof v === 'function' ? v.bind(t) : v; } return /^\d+$/.test(k) ? t.item(+k) || undefined : t.getPropertyValue(dash(k)); },
  set(t, k, v) { if (k in t) t[k] = v; else t.setProperty(dash(k), v); return true; },
  has: (t, k) => k in t || (typeof k === 'string' && /^-?[a-z][a-zA-Z-]*$/.test(k)),
};

const setHtml = (n, v, tag) => {
  v = v == null ? '' : S(v);
  const ids = v === '' ? [] : $.parse(v, tag);
  clear(n);
  if (!ids.length) return;
  for (const i of ids) $.insert(n[ID], i, null);
  const on = n.isConnected;
  if (!on && !watchers.size && !/<script/i.test(v)) return;
  const kids = wrapAll(ids);
  // Scripts that arrive as markup never run.
  if (/<script/i.test(v)) for (const k of kids) each(k, (e) => { if (e instanceof HTMLScriptElement) e._ran = true; });
  if (watchers.size) record('childList', n, { addedNodes: kids });
  if (on) kids.forEach(came);
};
const fragmentOf = (h, tag = 'div') => { const f = new DocumentFragment(); setHtml(f, h, tag); return f; };
class Element extends Node {
  get localName() { return $.tag(this[ID]); }
  get tagName() { return this.localName.toUpperCase(); }
  get nodeName() { return this.tagName; }
  get prefix() { return null; }
  get namespaceURI() { return HTML; }
  get id() { return $.attr(this[ID], 'id') ?? ''; }
  set id(v) { this.setAttribute('id', v); }
  get className() { return $.attr(this[ID], 'class') ?? ''; }
  set className(v) { this.setAttribute('class', v); }
  get slot() { return this.getAttribute('slot') ?? ''; }
  set slot(v) { this.setAttribute('slot', v); }
  get role() { return this.getAttribute('role'); }
  set role(v) { this.setAttribute('role', v); }
  get classList() { return extra(this, 'cl', () => new DOMTokenList(this, 'class')); }
  set classList(v) { this.className = v; }
  get part() { return extra(this, 'pt', () => new DOMTokenList(this, 'part')); }
  getAttribute(k) { return $.attr(this[ID], lower(k)); }
  getAttributeNS(n, k) { return this.getAttribute(k); }
  hasAttribute(k) { return $.attr(this[ID], lower(k)) !== null; }
  hasAttributeNS(n, k) { return this.hasAttribute(k); }
  hasAttributes() { return $.attrs(this[ID]).length > 0; }
  getAttributeNames() { return $.attrs(this[ID]); }
  setAttribute(k, v) { k = S(k); if (k === '' || /[\s>=/]/.test(k)) throw new DOMException(`Failed to execute 'setAttribute' on 'Element': '${k}' is not a valid attribute name.`, 'InvalidCharacterError'); setAttr(this, k.toLowerCase(), S(v)); }
  setAttributeNS(n, k, v) { setAttr(this, lower(k), S(v)); }
  removeAttribute(k) { setAttr(this, lower(k), null); }
  removeAttributeNS(n, k) { this.removeAttribute(k); }
  toggleAttribute(k, f) { const has = this.hasAttribute(k); if (f === undefined ? has : !f) { this.removeAttribute(k); return false; } if (!has) this.setAttribute(k, ''); return true; }
  get attributes() {
    const e = this, l = $.attrs(this[ID]).map((n) => new Attr(e, n));
    return hide(l, { item: (i) => l[i] ?? null, getNamedItem: (n) => l.find((a) => a.name === n) ?? null, setNamedItem: (a) => e.setAttribute(a.name, a.value), removeNamedItem: (n) => e.removeAttribute(n) });
  }
  getAttributeNode(k) { return this.hasAttribute(k) ? new Attr(this, lower(k)) : null; }
  setAttributeNode(a) { this.setAttribute(a.name, a.value); return null; }
  removeAttributeNode(a) { this.removeAttribute(a.name); return a; }
  matches(s) { return query(this, s, 2).length > 0; }
  webkitMatchesSelector(s) { return this.matches(s); }
  closest(s) { return wrap(query(this, s, 3)[0]); }
  get innerHTML() { return $.html((this._content ?? this)[ID], false); }
  set innerHTML(v) { setHtml(this instanceof HTMLTemplateElement ? this.content : this, v, this.localName); }
  get outerHTML() { return $.html(this[ID], true); }
  set outerHTML(v) { const p = this.parentNode; if (p) this.replaceWith(fragmentOf(v, p.localName)); }
  getHTML() { return this.innerHTML; }
  setHTMLUnsafe(v) { this.innerHTML = v; }
  insertAdjacentHTML(w, h) { this.insertAdjacentElement(w, fragmentOf(h, this.localName)); }
  insertAdjacentText(w, t) { this.insertAdjacentElement(w, document.createTextNode(t)); }
  insertAdjacentElement(w, n) {
    switch (lower(w)) {
      case 'beforebegin': this.before(n); return n;
      case 'afterbegin': this.prepend(n); return n;
      case 'beforeend': this.append(n); return n;
      case 'afterend': this.after(n); return n;
    }
    throw new DOMException(`The value provided ('${w}') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.`, 'SyntaxError');
  }
  getBoundingClientRect() { const r = $.rect(this[ID]); if (!r) return new DOMRect(); const s = scroll(); return new DOMRect(r[0] - s[0], r[1] - s[1], r[2], r[3]); }
  getClientRects() { const r = this.getBoundingClientRect(); return r.width || r.height ? [r] : []; }
  get clientWidth() { return isRoot(this) ? Math.round(view()[0]) : inner(this, 2, 'left', 'right'); }
  get clientHeight() { return isRoot(this) ? Math.round(view()[1]) : inner(this, 3, 'top', 'bottom'); }
  get clientTop() { return edge(this, 'top'); }
  get clientLeft() { return edge(this, 'left'); }
  get scrollWidth() { return isRoot(this) ? Math.round($.pageSize()[0]) : Math.max(this.clientWidth, reach(this, 0)); }
  get scrollHeight() { return isRoot(this) ? Math.round($.pageSize()[1]) : Math.max(this.clientHeight, reach(this, 1)); }
  get scrollTop() { return isRoot(this) ? scroll()[1] : extras.get(this)?.top ?? 0; }
  set scrollTop(v) { v = +v || 0; if (isRoot(this)) $.scroll(scroll()[0], v); else { extra(this, 'top', () => 0); extras.get(this).top = Math.max(0, Math.min(v, this.scrollHeight - this.clientHeight)); } }
  get scrollLeft() { return isRoot(this) ? scroll()[0] : extras.get(this)?.left ?? 0; }
  set scrollLeft(v) { v = +v || 0; if (isRoot(this)) $.scroll(v, scroll()[1]); else { extra(this, 'left', () => 0); extras.get(this).left = Math.max(0, Math.min(v, this.scrollWidth - this.clientWidth)); } }
  scrollTo(a, b) { const o = whereTo(a, b); if (o.left !== undefined) this.scrollLeft = o.left; if (o.top !== undefined) this.scrollTop = o.top; }
  scroll(a, b) { this.scrollTo(a, b); }
  scrollBy(a, b) { const o = whereTo(a, b); this.scrollTo(this.scrollLeft + (o.left || 0), this.scrollTop + (o.top || 0)); }
  scrollIntoView(o) {
    const r = $.rect(this[ID]), h = view()[1], s = scroll();
    if (!r) return;
    const at = o === false ? 'end' : o?.block ?? 'start';
    let y = r[1];
    if (at === 'center') y -= (h - r[3]) / 2; else if (at === 'end') y -= h - r[3];
    else if (at === 'nearest') { if (y >= s[1] && y + r[3] <= s[1] + h) return; if (y > s[1]) y -= h - r[3]; }
    $.scroll(s[0], y);
  }
  attachShadow(o) { if (this._shadow) throw new DOMException('Shadow root cannot be created on a host which already hosts a shadow tree.', 'NotSupportedError'); return (this._shadow = shadowOf(this, o?.mode ?? 'open')); }
  get shadowRoot() { return this._shadow?.mode === 'open' ? this._shadow : null; }
  get assignedSlot() { return null; }
  animate(k, o) { return new Animation(this, k, o); }
  getAnimations() { return []; }
  setPointerCapture() {}
  releasePointerCapture() {}
  hasPointerCapture() { return false; }
  requestPointerLock() {}
  requestFullscreen() { return Promise.reject(new TypeError('Fullscreen is not available')); }
  checkVisibility() { return !!$.rect(this[ID]); }
}
handled(Element.prototype, NAMES);
const whereTo = (a, b) => (typeof a === 'object' && a ? a : { left: a, top: b });
// A shadow tree is kept as an ordinary child here, so its contents show; styles in it reach the whole page.
const shadowOf = (e, mode) => {
  const light = [...e.childNodes], id = $.make(1, 'pwb-shadow'), r = adopt(Object.create(ShadowRoot.prototype), id);
  hide(r, { _host: e }); r.host = e; r.mode = mode;
  $.setAttr(id, 'style', 'display:contents');
  $.insert(e[ID], id, null);
  const place = () => {
    for (const s of r.querySelectorAll('slot')) for (const k of light) if (k.parentNode === e && (k.getAttribute?.('slot') || '') === (s.getAttribute('name') || '')) $.insert(s[ID], k[ID], null);
    for (const k of light) if (k.parentNode === e && k instanceof Text) $.detach(k[ID]);
  };
  new MutationObserver(place).observe(r, { childList: true, subtree: true });
  return r;
};
const isRoot = (e) => { const t = $.tag(e[ID]); return (t === 'html' || t === 'body') && e.isConnected; };
const px = (v) => parseFloat(v) || 0;
const edge = (e, s) => { const st = $.computed(e[ID], `border-${s}-style`); return !st || st === 'none' ? 0 : Math.round(px($.computed(e[ID], `border-${s}-width`) ?? '3')); };
const inner = (e, i, a, b) => { const r = $.rect(e[ID]); return r ? Math.max(0, Math.round(r[i] - edge(e, a) - edge(e, b))) : 0; };
const reach = (e, i) => { const r = $.rect(e[ID]); let m = 0; if (r) for (const c of elementKids(e)) { const k = $.rect(c); if (k) m = Math.max(m, k[i] + k[i + 2] - r[i]); } return Math.round(m); };
const setAttr = (e, k, v) => {
  const id = e[ID], old = $.attr(id, k), t = $.tag(id);
  $.setAttr(id, k, v);
  if (watchers.size) record('attributes', e, { attributeName: k, oldValue: old });
  if (k.startsWith('on')) { const h = handlers.get(e); if (h) delete h[k.slice(2)]; if (v !== null) want(k.slice(2)); }
  if (e._ce?.seen.includes(k)) call(e, 'attributeChangedCallback', k, old, v, null);
  if (t === 'canvas' && (k === 'width' || k === 'height')) { e._reset(); return; }
  if (v === null || old === v) return;
  if (t === 'img' && (k === 'src' || k === 'srcset')) loadPicture(e);
  else if (t === 'script' && k === 'src' && e.isConnected) runScript(e);
  else if (t === 'link' && (k === 'href' || k === 'rel') && e.isConnected) loadSheet(e);
};
class Attr {
  constructor(e, n) { hide(this, { _e: e, _v: '' }); this.name = this.localName = this.nodeName = n; this.specified = true; this.namespaceURI = null; }
  get value() { return this._e?.getAttribute(this.name) ?? this._v; }
  set value(v) { if (this._e) this._e.setAttribute(this.name, v); else this._v = S(v); }
  get nodeValue() { return this.value; }
  get ownerElement() { return this._e; }
}
class DOMRectReadOnly {
  constructor(x = 0, y = 0, width = 0, height = 0) { this.x = x; this.y = y; this.width = width; this.height = height; }
  get left() { return Math.min(this.x, this.x + this.width); }
  get top() { return Math.min(this.y, this.y + this.height); }
  get right() { return Math.max(this.x, this.x + this.width); }
  get bottom() { return Math.max(this.y, this.y + this.height); }
  toJSON() { const { x, y, width, height, top, right, bottom, left } = this; return { x, y, width, height, top, right, bottom, left }; }
}
class DOMRect extends DOMRectReadOnly {}
// Animations jump to their end: the page looks finished rather than half-way.
class Animation extends EventTarget {
  constructor(e, k, o) {
    super();
    const done = Promise.withResolvers(), fill = o?.fill;
    this.playState = 'running'; this.currentTime = 0; this.effect = null; this.finished = done.promise; this.ready = Promise.resolve(this);
    const last = Array.isArray(k) ? k.at(-1) : k;
    hide(this, { _end: () => {
      if (this.playState !== 'running') return;
      this.playState = 'finished';
      if (last && (fill === 'forwards' || fill === 'both')) for (const p in last) if (!['offset', 'easing', 'composite'].includes(p)) e.style[p] = Array.isArray(last[p]) ? last[p].at(-1) : last[p];
      done.resolve(this); fire(this, new Event('finish'));
    } });
    if (o?.iterations !== Infinity) setTimeout(this._end, Number(typeof o === 'object' ? o?.duration : o) || 0);
  }
  play() {}
  pause() {}
  reverse() {}
  persist() {}
  commitStyles() {}
  updatePlaybackRate() {}
  finish() { this._end(); }
  cancel() { this.playState = 'idle'; }
}
handled(Animation.prototype, ['finish', 'cancel', 'remove']);

// ---- HTML elements
// Properties that mirror attributes: s text, b yes/no, n number, u address.
const reflect = (C, m) => {
  for (const [k, d] of Object.entries(m)) {
    const [type, attr = k.toLowerCase(), def] = [].concat(d);
    dp(C.prototype, k, {
      enumerable: true, configurable: true,
      get() { const v = this.getAttribute(attr); return type === 'b' ? v !== null : type === 'n' ? (Number.isNaN(parseInt(v)) ? def ?? 0 : parseInt(v)) : type === 'u' ? (v === null ? '' : $.join($.base(), v)) : v ?? def ?? ''; },
      set(v) { if (type === 'b') this.toggleAttribute(attr, !!v); else this.setAttribute(attr, v); },
    });
  }
};
class HTMLElement extends Element {
  constructor() {
    super();
    let def = null;
    for (const d of custom.values()) if (d.C === new.target) def = d;
    if (!def) throw new TypeError('Illegal constructor');
    if (def.up) { const e = def.up; def.up = null; Object.setPrototypeOf(e, new.target.prototype); return e; }
    adopt(this, $.make(1, def.name)); this._ce = def;
  }
  get style() { return extra(this, 'st', () => new CSSStyleDeclaration(() => $.attr(this[ID], 'style') ?? '', (t) => setAttr(this, 'style', t))); }
  set style(v) { this.setAttribute('style', v); }
  get dataset() {
    const e = this, at = (k) => (typeof k === 'string' ? e.getAttribute('data-' + dash(k)) : null);
    return extra(this, 'ds', () => new Proxy({}, {
      get: (t, k) => at(k) ?? undefined, has: (t, k) => at(k) !== null,
      set: (t, k, v) => { e.setAttribute('data-' + dash(k), v); return true; }, deleteProperty: (t, k) => { e.removeAttribute('data-' + dash(k)); return true; },
      ownKeys: () => e.getAttributeNames().filter((n) => n.startsWith('data-')).map((n) => n.slice(5).replace(/-([a-z])/g, (m, c) => c.toUpperCase())),
      getOwnPropertyDescriptor: (t, k) => { const value = at(k); return value === null ? undefined : { value, writable: true, enumerable: true, configurable: true }; },
    }));
  }
  get innerText() { return $.words(this[ID]); }
  set innerText(v) { clear(this); S(v).split(/\r?\n/).forEach((l, i) => { if (i) this.append(document.createElement('br')); if (l) this.append(l); }); }
  get outerText() { return this.innerText; }
  get offsetWidth() { return Math.round($.rect(this[ID])?.[2] ?? 0); }
  get offsetHeight() { return Math.round($.rect(this[ID])?.[3] ?? 0); }
  get offsetParent() { if (!$.rect(this[ID]) || this.localName === 'body') return null; for (let p = this.parentElement; p; p = p.parentElement) if (p.localName === 'body' || !['static', null].includes($.computed(p[ID], 'position'))) return p; return null; }
  get offsetTop() { return offset(this, 1); }
  get offsetLeft() { return offset(this, 0); }
  click() { if (!this.disabled) userClick(this, 0, 0, 0, 0); }
  focus() { setFocus(this); }
  blur() { if (focused === this) setFocus(null); }
  get tabIndex() { const t = parseInt(this.getAttribute('tabindex')); return Number.isNaN(t) ? (/^(a|button|input|select|textarea)$/.test(this.localName) ? 0 : -1) : t; }
  set tabIndex(v) { this.setAttribute('tabindex', v); }
  get isContentEditable() { return !!this.closest('[contenteditable=""],[contenteditable="true"]'); }
  get contentEditable() { return this.getAttribute('contenteditable') ?? 'inherit'; }
  set contentEditable(v) { this.setAttribute('contenteditable', v); }
  get draggable() { return this.getAttribute('draggable') === 'true'; }
  set draggable(v) { this.setAttribute('draggable', v); }
  showPopover() { this.style.display = 'block'; }
  hidePopover() { this.style.display = ''; }
  togglePopover() { this.style.display = this.style.display ? '' : 'block'; }
  attachInternals() { return { setFormValue() {}, setValidity() {}, states: new Set(), form: null }; }
}
const offset = (e, i) => { const r = $.rect(e[ID]), p = e.offsetParent; return r ? Math.round(r[i] - (p && p.localName !== 'body' ? $.rect(p[ID])?.[i] ?? 0 : 0)) : 0; };
reflect(HTMLElement, { title: 's', lang: 's', dir: 's', hidden: 'b', accessKey: 's', inert: 'b', nonce: 's', autofocus: 'b', enterKeyHint: 's', inputMode: 's', spellcheck: 's', translate: 's', popover: 's' });
const byTag = Object.create(null), classes = {};
const make = (name, tags, C = class extends HTMLElement {}, props = {}) => { dp(C, 'name', { value: name }); for (const t of tags.split(' ')) if (t) byTag[t] = C; classes[name] = C; reflect(C, props); return C; };
const plain = (name, tags, props) => make(name, tags, class extends HTMLElement {}, props);
for (const [n, t] of Object.entries({ BR: 'br', Body: 'body', Div: 'div', Span: 'span', Head: 'head', Html: 'html', Heading: 'h1 h2 h3 h4 h5 h6', Paragraph: 'p', Pre: 'pre', UList: 'ul', HR: 'hr', DList: 'dl', Picture: 'picture', Unknown: '', Legend: 'legend', TableCaption: 'caption', Menu: 'menu', Param: 'param', Map: 'map' })) plain(`HTML${n}Element`, t);
const Relations = (e) => extra(e, 'rl', () => new DOMTokenList(e, 'rel'));
const HTMLAnchorElement = make('HTMLAnchorElement', 'a', class extends HTMLElement { get text() { return this.textContent; } set text(v) { this.textContent = v; } get relList() { return Relations(this); } toString() { return this.href; } }, { href: 'u', target: 's', rel: 's', download: 's', hreflang: 's', type: 's', referrerPolicy: 's', ping: 's' });
for (const k of ['protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin', 'username', 'password']) dp(HTMLAnchorElement.prototype, k, { get() { return URL.parse(this.href)?.[k] ?? ''; }, set(v) { const u = URL.parse(this.href); if (u) { u[k] = v; this.href = u.href; } }, configurable: true, enumerable: true });
plain('HTMLAreaElement', 'area', { href: 'u', alt: 's', coords: 's', shape: 's', target: 's' });
plain('HTMLOListElement', 'ol', { start: ['n', 'start', 1], reversed: 'b', type: 's' });
plain('HTMLLIElement', 'li', { value: 'n' });
plain('HTMLQuoteElement', 'q blockquote', { cite: 'u' });
plain('HTMLModElement', 'ins del', { cite: 'u', dateTime: 's' });
plain('HTMLTimeElement', 'time', { dateTime: 's' });
plain('HTMLDataElement', 'data', { value: 's' });
plain('HTMLBaseElement', 'base', { href: 'u', target: 's' });
plain('HTMLMetaElement', 'meta', { name: 's', content: 's', httpEquiv: ['s', 'http-equiv'], media: 's' });
make('HTMLTitleElement', 'title', class extends HTMLElement { get text() { return this.textContent; } set text(v) { this.textContent = v; } });

// ---- style sheets
class CSSStyleSheet {
  constructor() { hide(this, { _r: [], _n: null, _own: 0 }); this.disabled = false; }
  get cssRules() { return this._r; }
  get rules() { return this._r; }
  get ownerNode() { return this._n; }
  _sync() { if (this._n) $.addSheet(this._n[ID], this._r.filter((r) => !r._was).map((r) => r.cssText).join('\n')); else if (adopted.includes(this)) adoptSheets(); }
  insertRule(t, i = 0) { this._r.splice(i, 0, rule(S(t), this)); this._sync(); return i; }
  deleteRule(i) { const [r] = this._r.splice(i, 1); if (r?._was && this._n.localName === 'style') { const keep = this._r.filter((x) => x._was).map((x) => x.cssText).join('\n'); if (this._n.firstChild) $.setData(this._n.firstChild[ID], keep); } this._sync(); }
  addRule(s, t) { return this.insertRule(`${s}{${t}}`, this._r.length); }
  replaceSync(t) { this._r = splitRules(S(t)).map((x) => rule(x, this)); this._sync(); }
  replace(t) { this.replaceSync(t); return Promise.resolve(this); }
}
const splitRules = (t) => {
  const out = []; let depth = 0, from = 0;
  t = t.replace(/\/\*[^]*?\*\//g, '');
  for (let i = 0; i < t.length; i++) { const c = t[i]; if (c === '{') depth++; else if ((c === '}' && --depth === 0) || (c === ';' && depth === 0)) { out.push(t.slice(from, i + 1).trim()); from = i + 1; } }
  return out.filter(Boolean);
};
const rule = (t, sheet, was = false) => {
  const i = t.indexOf('{'), r = hide({ cssText: t, parentStyleSheet: sheet, type: t[0] === '@' ? 4 : 1 }, { _was: was });
  let body = t.slice(i + 1, t.lastIndexOf('}'));
  if (t[0] === '@') { if (i > 0) { r.conditionText = t.slice(t.indexOf(' ') + 1, i).trim(); r.cssRules = /\{/.test(body) ? splitRules(body).map((x) => rule(x, sheet, true)) : []; } return r; }
  r.selectorText = t.slice(0, i).trim();
  // A changed rule is written out again after the sheet, where it wins.
  dp(r, 'style', { enumerable: true, value: new CSSStyleDeclaration(() => body, (b) => { body = b; r.cssText = `${r.selectorText} { ${b} }`; r._was = false; sheet._sync(); }) });
  return r;
};
let adopted = [];
const adoptSheets = () => $.addSheet(0, adopted.map((s) => s._r.map((r) => r.cssText).join('\n')).join('\n'));
const sheetOf = (e) => extra(e, 'sh', () => { const s = new CSSStyleSheet(); s._n = e; s.href = e.href || null; if (e.localName === 'style') s._r = splitRules(e.textContent).map((x) => rule(x, s, true)); return s; });
make('HTMLStyleElement', 'style', class extends HTMLElement { get sheet() { return this.isConnected ? sheetOf(this) : null; } }, { media: 's', type: 's' });
make('HTMLLinkElement', 'link', class extends HTMLElement { get relList() { return Relations(this); } get sheet() { return this.isConnected && this.relList.contains('stylesheet') ? sheetOf(this) : null; } }, { href: 'u', rel: 's', media: 's', type: 's', as: 's', crossOrigin: 's', integrity: 's', sizes: 's', disabled: 'b', referrerPolicy: 's', fetchPriority: 's' });
const loadSheet = (e) => {
  const rel = lower(e.getAttribute('rel') ?? '').split(/\s+/), href = e.getAttribute('href');
  if (!href) return;
  const u = $.join($.base(), href);
  if (!rel.includes('stylesheet') || $.hasSheet(u)) { soon(e, 'load'); return; }
  request('GET', u, {}, null, 3, true).then((r) => {
    if (r.status >= 400) throw r.status;
    $.gotSheet(u, utf8(r.body), r.url || u);
    fire(e, new Event('load'));
  }).catch(() => fire(e, new Event('error')));
};
const HTMLScriptElement = make('HTMLScriptElement', 'script', class extends HTMLElement { get text() { return this.textContent; } set text(v) { this.textContent = v; } static supports(t) { return t === 'classic' || t === 'module' || t === 'importmap'; } }, { src: 'u', type: 's', async: 'b', defer: 'b', noModule: 'b', charset: 's', crossOrigin: 's', integrity: 's', referrerPolicy: 's', fetchPriority: 's' });
const HTMLTemplateElement = make('HTMLTemplateElement', 'template', class extends HTMLElement { get content() { if (!this._content) { const f = new DocumentFragment(); for (const k of $.kids(this[ID])) $.insert(f[ID], k, null); this._content = f; } return this._content; } });

// ---- pictures and media
const pictures = new Map();
const loadPicture = (e) => {
  const u = $.source(e[ID]);
  if (!u || (e._pic === u && !e._st)) return;
  e._pic = u; e._st = 0;
  const known = $.pictureSize(u);
  if (known) { queueMicrotask(() => gotPicture(e, u, known)); return; }
  if (pictures.has(u)) { pictures.get(u).push(e); return; }
  pictures.set(u, [e]);
  if (u.startsWith('blob:')) { const b = blobs.get(u); setTimeout(() => arrived(u, b ? $.decode(u, b._b) : null)); } else $.picture(u);
};
const arrived = (u, s) => { const l = pictures.get(u) ?? []; pictures.delete(u); for (const e of l) gotPicture(e, u, s); };
const gotPicture = (e, u, s) => { if (e._pic !== u || e._st) return; e._st = s ? 1 : 2; e._sz = s; e._far = $.far(u); fire(e, new Event(s ? 'load' : 'error')); };
const HTMLImageElement = make('HTMLImageElement', 'img', class extends HTMLElement {
  get complete() { return !this._pic || !!this._st; }
  get naturalWidth() { return this._sz?.[0] ?? 0; }
  get naturalHeight() { return this._sz?.[1] ?? 0; }
  get currentSrc() { return this._pic ? $.join($.base(), this._pic) : ''; }
  get width() { return (this.isConnected && this.offsetWidth) || parseInt(this.getAttribute('width')) || this.naturalWidth; }
  set width(v) { this.setAttribute('width', v); }
  get height() { return (this.isConnected && this.offsetHeight) || parseInt(this.getAttribute('height')) || this.naturalHeight; }
  set height(v) { this.setAttribute('height', v); }
  get x() { return this.getBoundingClientRect().x; }
  get y() { return this.getBoundingClientRect().y; }
  decode() { const bad = () => new DOMException('The source image cannot be decoded.', 'EncodingError'); return this._st === 1 ? Promise.resolve() : this._st === 2 ? Promise.reject(bad()) : new Promise((y, n) => { this.addEventListener('load', () => y(), { once: true }); this.addEventListener('error', () => n(bad()), { once: true }); }); }
}, { src: 'u', alt: 's', srcset: 's', sizes: 's', loading: ['s', 'loading', 'eager'], decoding: ['s', 'decoding', 'auto'], crossOrigin: 's', useMap: 's', isMap: 'b', referrerPolicy: 's', fetchPriority: 's' });
hide(HTMLImageElement.prototype, { _pic: undefined, _st: 0, _sz: null, _far: false });
// The window plays nothing itself: a player sees one that never gets going.
const newTrack = (e) => Object.assign(new EventTarget(), { cues: [], activeCues: [], mode: 'disabled', kind: e?.kind ?? 'subtitles', label: e?.label ?? '', language: e?.getAttribute('srclang') ?? '', addCue(c) { this.cues.push(c); }, removeCue() {} });
const HTMLMediaElement = make('HTMLMediaElement', '', class extends HTMLElement {
  get paused() { return true; } get ended() { return false; } get seeking() { return false; } get duration() { return NaN; } get readyState() { return 0; } get networkState() { return 0; } get error() { return null; } get textTracks() { return this._tt ??= Object.assign([...this.querySelectorAll('track')].map((t) => t.track), { addEventListener() {}, removeEventListener() {} }); } get buffered() { return { length: 0, start() {}, end() {} }; }
  play() { return Promise.reject(new DOMException('This browser downloads video instead of playing it.', 'NotSupportedError')); }
  pause() {} load() {} canPlayType() { return ''; } addTextTrack() { return newTrack(); }
}, { src: 'u', autoplay: 'b', loop: 'b', controls: 'b', muted: 'b', preload: 's', crossOrigin: 's' });
hide(HTMLMediaElement.prototype, { volume: 1, currentTime: 0, playbackRate: 1, defaultPlaybackRate: 1, srcObject: null });
make('HTMLVideoElement', 'video', class extends HTMLMediaElement { get videoWidth() { return 0; } get videoHeight() { return 0; } requestVideoFrameCallback() { return 0; } cancelVideoFrameCallback() {} }, { width: 'n', height: 'n', poster: 'u', playsInline: 'b' });
make('HTMLAudioElement', 'audio', class extends HTMLMediaElement {});
plain('HTMLSourceElement', 'source', { src: 'u', srcset: 's', type: 's', media: 's', sizes: 's' });
make('HTMLTrackElement', 'track', class extends HTMLElement { get track() { return this._t ??= newTrack(this); } get readyState() { return 0; } }, { src: 'u', kind: 's', label: 's', srclang: 's', default: 'b' });
hide(classes.HTMLTrackElement.prototype, { _t: undefined }); hide(HTMLMediaElement.prototype, { _tt: undefined });
make('HTMLIFrameElement', 'iframe', class extends HTMLElement { get contentWindow() { return null; } get contentDocument() { return null; } }, { src: 'u', srcdoc: 's', name: 's', allow: 's', width: 's', height: 's', allowFullscreen: 'b', loading: 's' });
plain('HTMLEmbedElement', 'embed', { src: 'u', type: 's' });
plain('HTMLObjectElement', 'object', { data: 'u', type: 's' });

// ---- forms
const FIELDS = 'button, input, select, textarea, output, fieldset';
const formOf = (e) => { const f = e.getAttribute('form'); return f ? document.getElementById(f) : e.closest('form'); };
const mates = (e) => (e.name ? [...document.querySelectorAll('input[type=radio]')].filter((r) => r.name === e.name && formOf(r) === formOf(e)) : [e]);
const validity = (e) => {
  const v = e.value ?? '', t = e.type, has = v !== '', num = has && (t === 'number' || t === 'range'), lo = parseFloat(e.getAttribute('min')), hi = parseFloat(e.getAttribute('max')), p = e.getAttribute('pattern');
  const o = {
    valueMissing: e.hasAttribute('required') && (t === 'checkbox' ? !e.checked : t === 'radio' ? !mates(e).some((r) => r.checked) : !has),
    typeMismatch: has && ((t === 'email' && !/^[^\s@]+@[^\s@]+$/.test(v)) || (t === 'url' && !URL.canParse(v))), patternMismatch: false,
    rangeUnderflow: num && +v < lo, rangeOverflow: num && +v > hi, tooLong: false, tooShort: false, stepMismatch: false, badInput: false, customError: !!e._msg,
  };
  if (p && has) try { o.patternMismatch = !new RegExp(`^(?:${p})$`, 'v').test(v); } catch {}
  o.valid = !Object.values(o).includes(true);
  return o;
};
const Field = {
  get form() { return formOf(this); },
  get labels() { const w = this.closest('label'); return this.id ? document.querySelectorAll(`label[for="${CSS.escape(this.id)}"]`) : list(w ? [w] : []); },
  get validity() { return validity(this); },
  get willValidate() { return !this.disabled; },
  get validationMessage() { const v = validity(this); return this._msg || (v.valid ? '' : v.valueMissing ? 'Please fill out this field.' : 'Please match the requested format.'); },
  setCustomValidity(m) { this._msg = S(m); },
  checkValidity() { const ok = this.disabled || validity(this).valid; if (!ok) fire(this, new Event('invalid', { cancelable: true })); return ok; },
  reportValidity() { return this.checkValidity(); },
};
// Where the cursor is in a box. The window's own box does the typing, so this is only what scripts set.
const Picking = {
  select() { this.setSelectionRange(0, this.value.length); },
  setSelectionRange(a, b) { this._sel = [a, b]; },
  get selectionStart() { return Math.min(this._sel?.[0] ?? Infinity, this.value.length); },
  set selectionStart(v) { this._sel = [v, this.selectionEnd]; },
  get selectionEnd() { return Math.min(this._sel?.[1] ?? Infinity, this.value.length); },
  set selectionEnd(v) { this._sel = [this.selectionStart, v]; },
  get selectionDirection() { return 'none'; },
  setRangeText(t, a = this.selectionStart, b = this.selectionEnd) { this.value = this.value.slice(0, a) + t + this.value.slice(b); },
};
const showValue = (e, v) => { if ($.attr(e[ID], 'value') === v) return; $.setAttr(e[ID], 'value', v); if (focused === e) $.tell('value', e[ID], v); };
const INPUTS = new Set('button checkbox color date datetime-local email file hidden image month number password radio range reset search submit tel text time url week'.split(' '));
const HTMLInputElement = make('HTMLInputElement', 'input', class extends HTMLElement {
  get type() { const t = lower(this.getAttribute('type') ?? 'text'); return INPUTS.has(t) ? t : 'text'; }
  set type(v) { this.setAttribute('type', v); }
  get value() { return $.attr(this[ID], 'value') ?? (/^(checkbox|radio)$/.test(this.type) ? 'on' : this.type === 'color' ? '#000000' : this.type === 'range' ? '50' : ''); }
  set value(v) { keepDefault(this); showValue(this, v == null ? '' : S(v)); }
  get defaultValue() { return this._def ?? this.getAttribute('value') ?? ''; }
  set defaultValue(v) { this._def = S(v); showValue(this, S(v)); }
  get checked() { return $.attr(this[ID], 'checked') !== null; }
  set checked(v) { this._dc ??= this.checked; if (v && this.type === 'radio') for (const r of mates(this)) $.setAttr(r[ID], 'checked', null); $.setAttr(this[ID], 'checked', v ? '' : null); }
  get defaultChecked() { return this._dc ?? this.checked; }
  set defaultChecked(v) { this.checked = v; this._dc = !!v; }
  get valueAsNumber() { return this.value === '' ? NaN : this.type === 'date' ? Date.parse(this.value) : +this.value; }
  set valueAsNumber(n) { this.value = S(n); }
  get valueAsDate() { return this.value ? new Date(this.value) : null; }
  get files() { return this.type === 'file' ? list([]) : null; }
  get list() { const l = this.getAttribute('list'); return l ? document.getElementById(l) : null; }
  stepUp(n = 1) { this.value = S((+this.value || 0) + n * (+this.step || 1)); }
  stepDown(n = 1) { this.stepUp(-n); }
  showPicker() {}
}, { name: 's', placeholder: 's', disabled: 'b', readOnly: 'b', required: 'b', multiple: 'b', min: 's', max: 's', step: 's', pattern: 's', accept: 's', autocomplete: 's', maxLength: ['n', 'maxlength', -1], minLength: ['n', 'minlength', -1], size: ['n', 'size', 20], src: 'u', alt: 's', width: 'n', height: 'n', formAction: 'u', formMethod: 's', formNoValidate: 'b' });
const keepDefault = (e) => { if (e instanceof HTMLInputElement) e._def ??= e.getAttribute('value') ?? ''; };
const HTMLTextAreaElement = make('HTMLTextAreaElement', 'textarea', class extends HTMLElement {
  get type() { return 'textarea'; }
  get value() { return $.attr(this[ID], 'value') ?? this.textContent.replace(/^\n/, ''); }
  set value(v) { showValue(this, v == null ? '' : S(v)); }
  get defaultValue() { return this.textContent; }
  set defaultValue(v) { this.textContent = v; }
  get textLength() { return this.value.length; }
}, { name: 's', placeholder: 's', disabled: 'b', readOnly: 'b', required: 'b', rows: ['n', 'rows', 2], cols: ['n', 'cols', 20], maxLength: ['n', 'maxlength', -1], wrap: 's' });
const picked = (o) => $.attr(o[ID], 'selected') !== null, pick = (o, on) => $.setAttr(o[ID], 'selected', on ? '' : null);
const HTMLOptionElement = make('HTMLOptionElement', 'option', class extends HTMLElement {
  get value() { return this.getAttribute('value') ?? this.text; }
  set value(v) { this.setAttribute('value', v); }
  get text() { return this.textContent.trim().replace(/\s+/g, ' '); }
  set text(v) { this.textContent = v; }
  get label() { return this.getAttribute('label') ?? this.text; }
  set label(v) { this.setAttribute('label', v); }
  get selected() { const s = this.closest('select'); return s && !s.multiple ? s._pick() === this : picked(this); }
  set selected(v) { const s = this.closest('select'); if (v && s && !s.multiple) for (const o of s.options) pick(o, false); pick(this, v); }
  get index() { return [...(this.closest('select')?.options ?? [this])].indexOf(this); }
  get form() { return formOf(this); }
}, { disabled: 'b', defaultSelected: ['b', 'selected'] });
plain('HTMLOptGroupElement', 'optgroup', { label: 's', disabled: 'b' });
const HTMLSelectElement = make('HTMLSelectElement', 'select', class extends HTMLElement {
  get type() { return this.multiple ? 'select-multiple' : 'select-one'; }
  get options() { const l = wrapAll(query(this, 'option', 1), HTMLCollection); const s = this; dp(l, 'selectedIndex', { get: () => s.selectedIndex, set: (v) => { s.selectedIndex = v; } }); return hide(l, { add: (x, b) => s.add(x, b), remove: (i) => s.remove(i) }); }
  _pick() { const o = [...this.options]; return o.findLast(picked) ?? (this._none || this.multiple ? null : o.find((x) => !x.disabled) ?? null); }
  get selectedOptions() { return list([...this.options].filter((o) => o.selected), HTMLCollection); }
  get selectedIndex() { const p = this.multiple ? [...this.options].find(picked) : this._pick(); return p ? p.index : -1; }
  set selectedIndex(i) { this._none = i < 0; this.options.forEach((o, k) => pick(o, k === +i)); }
  get value() { return (this.multiple ? this.selectedOptions[0] : this._pick())?.value ?? ''; }
  set value(v) { this.selectedIndex = this.options.findIndex((o) => o.value === S(v)); }
  get length() { return this.options.length; }
  item(i) { return this.options[i] ?? null; }
  add(o, b) { const at = typeof b === 'number' ? this.options[b] : b; if (at) at.before(o); else this.append(o); }
  remove(i) { if (i === undefined) take(this); else this.options[i]?.remove(); }
  showPicker() { $.tell('choose', this[ID]); }
}, { name: 's', disabled: 'b', required: 'b', multiple: 'b', size: 'n', autocomplete: 's' });
const HTMLButtonElement = make('HTMLButtonElement', 'button', class extends HTMLElement { get type() { const t = lower(this.getAttribute('type')); return t === 'reset' || t === 'button' ? t : 'submit'; } set type(v) { this.setAttribute('type', v); } }, { name: 's', value: 's', disabled: 'b', formAction: 'u', formMethod: 's', formNoValidate: 'b', formTarget: 's' });
const HTMLLabelElement = make('HTMLLabelElement', 'label', class extends HTMLElement { get control() { return this.htmlFor ? document.getElementById(this.htmlFor) : this.querySelector('button, input:not([type=hidden]), meter, output, progress, select, textarea'); } get form() { return this.control?.form ?? null; } }, { htmlFor: ['s', 'for'] });
make('HTMLFieldSetElement', 'fieldset', class extends HTMLElement { get elements() { return this.querySelectorAll(FIELDS); } get type() { return 'fieldset'; } }, { name: 's', disabled: 'b' });
make('HTMLDataListElement', 'datalist', class extends HTMLElement { get options() { return this.querySelectorAll('option'); } });
make('HTMLOutputElement', 'output', class extends HTMLElement { get value() { return this.textContent; } set value(v) { this.textContent = v; } get type() { return 'output'; } }, { name: 's' });
for (const [n, t] of [['HTMLProgressElement', 'progress'], ['HTMLMeterElement', 'meter']]) make(n, t, class extends HTMLElement { get value() { return +this.getAttribute('value') || 0; } set value(v) { this.setAttribute('value', v); } get max() { return +(this.getAttribute('max') ?? 1); } set max(v) { this.setAttribute('max', v); } get position() { return this.hasAttribute('value') ? this.value / this.max : -1; } });
for (const t of ['input', 'textarea', 'select', 'button', 'fieldset', 'output']) hide(byTag[t].prototype, Field), hide(byTag[t].prototype, { _msg: '', _sel: null, _def: undefined, _dc: undefined, _none: false });
hide(HTMLInputElement.prototype, Picking); hide(HTMLInputElement.prototype, { indeterminate: false }); hide(HTMLTextAreaElement.prototype, Picking);
make('HTMLFormElement', 'form', class extends HTMLElement {
  get elements() {
    const l = list([...document.querySelectorAll(FIELDS)].filter((e) => e.type !== 'image' && formOf(e) === this), HTMLCollection);
    for (const e of l) for (const k of [e.getAttribute('name'), e.id]) if (k && !(k in l)) { const same = l.filter((x) => x.getAttribute('name') === k && x.type === 'radio'); dp(l, k, { value: same.length > 1 ? radios(same) : e, configurable: true }); }
    return l;
  }
  get length() { return this.elements.length; }
  get action() { return $.join($.base(), this.getAttribute('action') || $.url()); }
  set action(v) { this.setAttribute('action', v); }
  submit() { $.tell('submit', this[ID], null); }
  requestSubmit(b = null) { submitForm(this, b); }
  reset() {
    if (!fire(this, new Event('reset', { bubbles: true, cancelable: true }))) return;
    for (const e of this.elements) if (e instanceof HTMLTextAreaElement) $.setAttr(e[ID], 'value', null); else if (e instanceof HTMLInputElement) { if (e._dc !== undefined) e.checked = e._dc; if (e._def !== undefined) e.value = e._def; }
  }
  checkValidity() { return this.elements.filter((e) => !(e.checkValidity?.() ?? true)).length === 0; }
  reportValidity() { return this.checkValidity(); }
  [Symbol.iterator]() { return this.elements.values(); }
}, { method: ['s', 'method', 'get'], target: 's', name: 's', noValidate: 'b', enctype: ['s', 'enctype', 'application/x-www-form-urlencoded'], autocomplete: ['s', 'autocomplete', 'on'], acceptCharset: ['s', 'accept-charset'] });
const radios = (r) => { const n = list(r); dp(n, 'value', { get: () => r.find((x) => x.checked)?.value ?? '', set: (v) => { const x = r.find((y) => y.value === v); if (x) x.checked = true; } }); return n; };
const submitForm = (f, b) => {
  if (!f.noValidate && !b?.formNoValidate) { const bad = f.elements.find((e) => !(e.checkValidity?.() ?? true)); if (bad) { setFocus(bad); return; } }
  if (fire(f, new kinds.SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: b }))) $.tell('submit', f[ID], b ? b[ID] : null);
};

// ---- tables, details, dialog, slots
const rowsOf = { get rows() { return this.querySelectorAll('tr'); }, insertRow(i = -1) { const r = document.createElement('tr'), l = this.rows; if (i < 0 || i >= l.length) (this.localName === 'table' ? this.tBodies.at(-1) ?? this : this).append(r); else l[i].before(r); return r; }, deleteRow(i) { this.rows.at(i)?.remove(); } };
const HTMLTableElement = make('HTMLTableElement', 'table', class extends HTMLElement { get tBodies() { return this.querySelectorAll('tbody'); } get tHead() { return this.querySelector('thead'); } get tFoot() { return this.querySelector('tfoot'); } get caption() { return this.querySelector('caption'); } createTHead() { let h = this.tHead; if (!h) this.prepend((h = document.createElement('thead'))); return h; } createTBody() { const b = document.createElement('tbody'); this.append(b); return b; } });
hide(HTMLTableElement.prototype, rowsOf); hide(plain('HTMLTableSectionElement', 'tbody thead tfoot').prototype, rowsOf);
make('HTMLTableRowElement', 'tr', class extends HTMLElement { get cells() { return this.querySelectorAll('td, th'); } get rowIndex() { return [...(this.closest('table')?.rows ?? [])].indexOf(this); } insertCell(i = -1) { const c = document.createElement('td'); put(this, c, i < 0 ? null : this.cells[i] ?? null); return c; } deleteCell(i) { this.cells.at(i)?.remove(); } });
make('HTMLTableCellElement', 'td th', class extends HTMLElement { get cellIndex() { return [...(this.parentElement?.cells ?? [])].indexOf(this); } }, { colSpan: ['n', 'colspan', 1], rowSpan: ['n', 'rowspan', 1], headers: 's', scope: 's' });
plain('HTMLTableColElement', 'col colgroup', { span: ['n', 'span', 1] });
make('HTMLDetailsElement', 'details', class extends HTMLElement { get open() { return this.hasAttribute('open'); } set open(v) { if (this.open === !!v) return; this.toggleAttribute('open', !!v); queueMicrotask(() => fire(this, new kinds.ToggleEvent('toggle', { newState: v ? 'open' : 'closed', oldState: v ? 'closed' : 'open' }))); } });
make('HTMLDialogElement', 'dialog', class extends HTMLElement { show() { this.open = true; } showModal() { this.open = true; } close(v) { if (!this.open) return; if (v !== undefined) this.returnValue = S(v); this.open = false; queueMicrotask(() => fire(this, new Event('close'))); } }, { open: 'b' });
hide(byTag.dialog.prototype, { returnValue: '' });
make('HTMLSlotElement', 'slot', class extends HTMLElement { assignedNodes() { return [...this.childNodes]; } assignedElements() { return [...this.children]; } }, { name: 's' });

// ---- SVG
class SVGAnimatedString { constructor(e, a) { hide(this, { _e: e, _a: a }); } get baseVal() { return this._e.getAttribute(this._a) ?? ''; } set baseVal(v) { this._e.setAttribute(this._a, v); } get animVal() { return this.baseVal; } toString() { return this.baseVal; } }
class SVGElement extends Element {
  get tagName() { return this.localName; }
  get namespaceURI() { return SVG; }
  get className() { return new SVGAnimatedString(this, 'class'); }
  set className(v) { this.setAttribute('class', v); }
  get ownerSVGElement() { return this.parentElement?.closest('svg') ?? null; }
  get viewportElement() { return this.ownerSVGElement; }
}
for (const k of ['style', 'dataset', 'focus', 'blur', 'tabIndex']) dp(SVGElement.prototype, k, Object.getOwnPropertyDescriptor(HTMLElement.prototype, k));
class SVGGraphicsElement extends SVGElement { getBBox() { const r = $.rect(this[ID]) ?? [0, 0, 0, 0]; return new DOMRect(0, 0, r[2], r[3]); } getCTM() { return new DOMMatrix(); } getScreenCTM() { return new DOMMatrix(); } getTotalLength() { return 0; } getPointAtLength() { return new DOMPoint(); } }
class SVGSVGElement extends SVGGraphicsElement { createSVGPoint() { return new DOMPoint(); } createSVGMatrix() { return new DOMMatrix(); } get viewBox() { const [x, y, width, height] = (this.getAttribute('viewbox') || '0 0 0 0').split(/[\s,]+/).map(Number); return { baseVal: { x, y, width, height } }; } }
for (const t of 'a circle clipPath defs desc ellipse filter foreignObject g image line linearGradient marker mask metadata path pattern polygon polyline radialGradient rect script stop style switch symbol text textPath title tspan use view'.split(' ')) {
  const n = `SVG${t[0].toUpperCase()}${t.slice(1).replace(/^span$/, 'Span')}Element`.replace('SVGTspan', 'SVGTSpan');
  const C = ({ [n]: class extends SVGGraphicsElement {} })[n];
  classes[n] = C;
  if (!byTag[t.toLowerCase()]) byTag[t.toLowerCase()] = C;
}
const SVGTAGS = new Set('g path circle ellipse rect line polyline polygon text tspan textpath defs use symbol marker mask clippath lineargradient radialgradient stop filter foreignobject pattern image animate animatetransform animatemotion set desc view switch fegaussianblur fecolormatrix feblend feoffset fecomposite feflood femerge femergenode feturbulence fedisplacementmap femorphology fedropshadow fecomponenttransfer fefuncr fefuncg fefuncb fefunca'.split(' '));
const PLAIN = new Set('abbr address article aside b bdi bdo center cite code dd dfn dt em figcaption figure footer header hgroup i kbd main mark nav noscript rp rt ruby s samp search section small strong sub summary sup u var wbr font tt big strike nobr'.split(' '));
const classFor = (t) => byTag[t] ?? (t === 'svg' ? SVGSVGElement : SVGTAGS.has(t) ? SVGGraphicsElement : PLAIN.has(t) || t.includes('-') ? HTMLElement : classes.HTMLUnknownElement);

// ---- custom elements
const custom = new Map(), waiting = new Map();
const upgrade = (e, def) => {
  if (e._ce) return;
  e._ce = def; def.up = e;
  guard(() => { if (new def.C() !== e) throw new TypeError('The custom element constructor returned a different object'); });
  def.up = null;
  for (const k of e.getAttributeNames()) if (def.seen.includes(k)) call(e, 'attributeChangedCallback', k, null, e.getAttribute(k), null);
};
class CustomElementRegistry {
  define(name, C) {
    name = S(name);
    if (!/^[a-z][^A-Z\s]*-[^A-Z\s]*$/.test(name)) throw new DOMException(`Failed to execute 'define' on 'CustomElementRegistry': "${name}" is not a valid custom element name`, 'SyntaxError');
    if (custom.has(name)) throw new DOMException(`the name "${name}" has already been used with this registry`, 'NotSupportedError');
    const def = { name, C, seen: [...(C.observedAttributes ?? [])].map(lower), up: null };
    const old = $.find(0, name, 1).map((i) => { const had = nodes.get(i); return had ?? i; });
    custom.set(name, def); $.defined(name);
    for (const x of old) { const e = typeof x === 'number' ? wrap(x) : x; upgrade(e, def); if (e.isConnected) call(e, 'connectedCallback'); }
    waiting.get(name)?.resolve(C);
  }
  get(n) { return custom.get(n)?.C; }
  getName(C) { for (const [n, d] of custom) if (d.C === C) return n; return null; }
  whenDefined(n) { if (custom.has(n)) return Promise.resolve(custom.get(n).C); if (!waiting.has(n)) waiting.set(n, Promise.withResolvers()); return waiting.get(n).promise; }
  upgrade() {}
}
