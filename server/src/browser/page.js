// Runs in an isolated world of a page Workbench's browser shows (Page.createIsolatedWorld): the
// page's own scripts never see these globals, and it sees the page's DOM only. It reads the page
// for agents (text with numbered interactive elements) and finds those elements again when an
// agent acts on one. Installed once per world; returns true.
(() => {
  if (globalThis.__wb) return true
  const refs = new Map()
  let next = 1
  const ROLES = new Set([
    'button', 'link', 'checkbox', 'radio', 'tab', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'option',
    'switch', 'combobox', 'textbox', 'searchbox', 'slider', 'spinbutton', 'treeitem', 'select', 'file',
  ])
  const SKIP = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK', 'svg', 'SVG', 'CANVAS', 'OBJECT', 'EMBED'])
  const FIELD_TYPES = new Set(['date', 'datetime-local', 'month', 'week', 'time', 'color', 'number', 'email', 'tel', 'url', 'password'])
  const clean = (s) => (s || '').replace(/\s+/g, ' ').trim()
  const cut = (s, n) => (s.length > n ? s.slice(0, n - 1) + '…' : s)
  const quote = (s) => '"' + s.replace(/\\/g, '\\\\').replace(/"/g, '\\"') + '"'
  /** Password fields Workbench filled from Chrome: masked to agents and in the picture, never copied. */
  const filled = new WeakSet()

  function roleOf(el) {
    const r = el.getAttribute('role')
    if (r) return r.split(/\s+/)[0].toLowerCase()
    const t = el.tagName
    if (t === 'A' && el.hasAttribute('href')) return 'link'
    if (t === 'BUTTON' || t === 'SUMMARY') return 'button'
    if (t === 'SELECT') return 'select'
    if (t === 'TEXTAREA') return 'textbox'
    if (t === 'INPUT') {
      const ty = (el.getAttribute('type') || 'text').toLowerCase()
      if (ty === 'hidden') return null
      if (ty === 'button' || ty === 'submit' || ty === 'reset' || ty === 'image') return 'button'
      if (ty === 'checkbox' || ty === 'radio' || ty === 'file') return ty
      if (ty === 'range') return 'slider'
      if (ty === 'search') return 'searchbox'
      if (FIELD_TYPES.has(ty)) return ty === 'password' ? 'textbox' : ty
      return 'textbox'
    }
    if (el.isContentEditable && !(el.parentElement && el.parentElement.isContentEditable)) return 'textbox'
    return null
  }

  function interactive(el, cs) {
    const r = roleOf(el)
    if (r && (ROLES.has(r) || FIELD_TYPES.has(r))) return r
    if (el.hasAttribute('onclick')) return 'clickable'
    // Framework click handlers are invisible from here: a pointer cursor that starts at this
    // element (not inherited from a clickable parent) is the best sign of one.
    if (cs.cursor === 'pointer' && el.parentElement && getComputedStyle(el.parentElement).cursor !== 'pointer') return 'clickable'
    return null
  }

  function nameOf(el, role) {
    let n = el.getAttribute('aria-label') || ''
    if (!n) {
      const ids = el.getAttribute('aria-labelledby')
      if (ids) n = ids.split(/\s+/).map((id) => el.ownerDocument.getElementById(id)?.innerText || '').join(' ')
    }
    if (!n && el.labels && el.labels.length) n = [...el.labels].map((l) => l.innerText).join(' ')
    if (!n && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')) {
      const ty = (el.getAttribute('type') || '').toLowerCase()
      if (ty === 'button' || ty === 'submit' || ty === 'reset') n = el.value || ty
      else if (ty === 'image') n = el.alt || ''
      else n = el.getAttribute('placeholder') || el.getAttribute('title') || el.getAttribute('name') || ''
    }
    if (!n && role !== 'textbox') n = el.innerText || ''
    if (!n) {
      const img = el.querySelector && el.querySelector('img[alt]')
      if (img) n = img.alt
    }
    if (!n) n = el.getAttribute('title') || ''
    return cut(clean(n), 100)
  }

  function hrefOf(el) {
    try {
      const u = new URL(el.href, location.href)
      if (u.origin === location.origin) return cut(u.pathname + u.search + u.hash, 120)
      return cut(u.href, 120)
    } catch {
      return ''
    }
  }

  function describe(el, role, id) {
    const name = nameOf(el, role)
    let s = '[' + id + ' ' + role + (name ? ' ' + quote(name) : '')
    const t = el.tagName
    if (role === 'link' && t === 'A') {
      const h = hrefOf(el)
      if (h) s += ' → ' + h
    }
    if (t === 'INPUT' || t === 'TEXTAREA') {
      const ty = (el.getAttribute('type') || '').toLowerCase()
      if (ty === 'checkbox' || ty === 'radio') {
        if (el.checked) s += ' checked'
      } else if (ty === 'file') {
        if (el.files && el.files.length) s += ' ' + el.files.length + ' file(s)'
      } else if (ty !== 'button' && ty !== 'submit' && ty !== 'reset' && ty !== 'image' && el.value) {
        s += ' = ' + (ty === 'password' || filled.has(el) ? '"••••"' : quote(cut(el.value.replace(/\s+/g, ' '), 200)))
      }
    } else if (t === 'SELECT') {
      const o = el.selectedOptions && el.selectedOptions[0]
      if (o) s += ' = ' + quote(cut(clean(o.text), 80))
      s += ' (' + el.options.length + ' options)'
    } else if (el.isContentEditable && role === 'textbox') {
      const v = clean(el.innerText)
      if (v) s += ' = ' + quote(cut(v, 200))
    }
    const checked = el.getAttribute('aria-checked')
    if (checked === 'true') s += ' checked'
    if (el.getAttribute('aria-selected') === 'true') s += ' selected'
    const exp = el.getAttribute('aria-expanded')
    if (exp === 'true') s += ' expanded'
    else if (exp === 'false') s += ' collapsed'
    if (el.disabled || el.getAttribute('aria-disabled') === 'true') s += ' disabled'
    return s + ']'
  }

  function snapshot(opts) {
    refs.clear()
    next = 1
    const out = []
    const MAX = 400000
    let size = 0
    const push = (s) => {
      out.push(s)
      size += s.length
    }
    const nl = () => push('\n')

    function children(el) {
      if (el.shadowRoot) return walk(el.shadowRoot)
      if (el.tagName === 'SLOT') {
        const assigned = el.assignedNodes({ flatten: true })
        if (assigned.length) {
          for (const n of assigned) walk(n)
          return
        }
      }
      for (const c of el.childNodes) walk(c)
    }

    function walk(node) {
      if (size > MAX) return
      if (node.nodeType === 3) {
        const t = node.data
        if (t.trim()) push(t.replace(/\s+/g, ' '))
        else if (t.length) push(' ')
        return
      }
      if (node.nodeType === 11) {
        for (const c of node.childNodes) walk(c)
        return
      }
      if (node.nodeType !== 1) return
      const el = node
      const tag = el.tagName
      if (SKIP.has(tag)) return
      if (el.getAttribute('aria-hidden') === 'true') return
      if (el.checkVisibility && !el.checkVisibility()) return
      const cs = getComputedStyle(el)
      if (cs.visibility === 'hidden' || cs.visibility === 'collapse') return
      if (tag === 'BR') return nl()
      if (tag === 'IFRAME' || tag === 'FRAME') {
        nl()
        push('[frame ' + quote(cut(clean(el.title || el.name || el.src || ''), 100)) + ': not read]')
        nl()
        return
      }
      if (tag === 'IMG') {
        if (opts.images && el.alt && clean(el.alt)) push('[image ' + quote(cut(clean(el.alt), 80)) + ']')
        return
      }
      const disp = cs.display
      const cell = disp === 'table-cell'
      const block = !cell && disp !== 'contents' && !disp.startsWith('inline')
      if (block) nl()
      if (/^H[1-6]$/.test(tag)) push('#'.repeat(+tag[1]) + ' ')
      else if (tag === 'LI' || disp === 'list-item') push('- ')
      const role = interactive(el, cs)
      if (role) {
        const id = 'e' + next++
        refs.set(id, el)
        push(describe(el, role, id))
        // A whole card that is one link or button: its text is read too, not only its label.
        const inner = tag === 'INPUT' || tag === 'SELECT' || tag === 'TEXTAREA' ? '' : el.innerText || ''
        if (inner.length > 150) {
          push(' ')
          children(el)
        }
      } else {
        children(el)
      }
      if (cell) push(' | ')
      if (block) nl()
    }

    let root = document.body || document.documentElement
    if (opts.selector) {
      const found = document.querySelector(opts.selector)
      if (!found) return { error: 'no element matches the selector ' + opts.selector }
      root = found
    }
    walk(root)
    const text = out
      .join('')
      .split('\n')
      .map((l) => l.replace(/[ \t]+/g, ' ').trim())
      .join('\n')
      .replace(/\n{3,}/g, '\n\n')
      .trim()
    return page(text, opts, next - 1)
  }

  function plainText(opts) {
    refs.clear()
    next = 1
    let root = document.body || document.documentElement
    if (opts.selector) {
      root = document.querySelector(opts.selector)
      if (!root) return { error: 'no element matches the selector ' + opts.selector }
    }
    const text = (root.innerText || '')
      .split('\n')
      .map((l) => l.replace(/[ \t]+/g, ' ').trim())
      .join('\n')
      .replace(/\n{3,}/g, '\n\n')
      .trim()
    return page(text, opts, 0)
  }

  /** The part of `text` from `offset`, at most `max` characters, ended at a line break when one is near. */
  function page(text, opts, count) {
    const offset = Math.max(0, Math.min(opts.offset || 0, text.length))
    const max = Math.max(500, opts.max || 12000)
    let end = Math.min(text.length, offset + max)
    if (end < text.length) {
      const br = text.lastIndexOf('\n', end)
      if (br > offset + max / 2) end = br + 1
    }
    const se = document.scrollingElement || document.documentElement
    return {
      text: text.slice(offset, end),
      offset,
      next: end < text.length ? end : null,
      total: text.length,
      refs: count,
      title: document.title,
      url: location.href,
      scrollY: Math.round(se.scrollTop),
      scrollHeight: Math.round(se.scrollHeight),
      viewportHeight: innerHeight,
    }
  }

  function contains(a, b) {
    while (b) {
      if (b === a) return true
      b = b.parentNode || b.host
    }
    return false
  }

  function label(el) {
    const id = el.id ? '#' + el.id : ''
    const cls = typeof el.className === 'string' && el.className.trim() ? '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.') : ''
    const text = cut(clean(el.innerText || ''), 40)
    return el.tagName.toLowerCase() + id + cls + (text ? ' ' + quote(text) : '')
  }

  /** Where to click element `ref`: scrolled into view, its centre, and what covers it. */
  function locate(ref) {
    const el = refs.get(ref)
    if (!el) return { error: 'unknown' }
    if (!el.isConnected) return { error: 'gone' }
    el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' })
    let r = el.getBoundingClientRect()
    if (!r.width && !r.height) {
      const rs = el.getClientRects()
      if (rs.length) r = rs[0]
    }
    const x = r.left + r.width / 2
    const y = r.top + r.height / 2
    let hit = el.ownerDocument.elementFromPoint(x, y)
    while (hit && hit.shadowRoot) {
      const inner = hit.shadowRoot.elementFromPoint(x, y)
      if (!inner || inner === hit) break
      hit = inner
    }
    const covered = hit && !contains(el, hit) && !contains(hit, el) ? label(hit) : null
    return { x, y, width: r.width, height: r.height, covered, tag: el.tagName.toLowerCase(), empty: !r.width && !r.height }
  }

  /** Focus element `ref` and select what it holds, so typed text replaces it. */
  function selectContents(ref) {
    const el = refs.get(ref)
    if (!el || !el.isConnected) return { error: 'gone' }
    el.focus()
    if (typeof el.select === 'function' && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')) {
      try {
        el.select()
      } catch {
        /* types without a selection (number, email) */
      }
      return { ok: true }
    }
    if (el.isContentEditable) {
      const range = document.createRange()
      range.selectNodeContents(el)
      const sel = getSelection()
      sel.removeAllRanges()
      sel.addRange(range)
    }
    return { ok: true }
  }

  /** Choose an option of the `<select>` `ref` by its value or its text. */
  function choose(ref, wanted) {
    const el = refs.get(ref)
    if (!el || !el.isConnected) return { error: 'gone' }
    if (el.tagName !== 'SELECT') return { error: 'not a select' }
    const w = clean(String(wanted)).toLowerCase()
    const opts = [...el.options]
    const o = opts.find((o) => o.value === wanted) || opts.find((o) => clean(o.text).toLowerCase() === w) || opts.find((o) => clean(o.text).toLowerCase().includes(w))
    if (!o) return { error: 'no option', options: opts.slice(0, 30).map((o) => clean(o.text)) }
    el.focus()
    el.value = o.value
    el.dispatchEvent(new Event('input', { bubbles: true }))
    el.dispatchEvent(new Event('change', { bubbles: true }))
    return { ok: true, chosen: clean(o.text) }
  }

  function hasText(text) {
    return (document.body?.innerText || '').toLowerCase().includes(String(text).toLowerCase())
  }

  function selection() {
    const a = deepActive()
    if (a && (filled.has(a) || (a.getAttribute('type') || '').toLowerCase() === 'password')) return ''
    if (a && (a.tagName === 'INPUT' || a.tagName === 'TEXTAREA') && typeof a.selectionStart === 'number') {
      try {
        return a.value.slice(a.selectionStart, a.selectionEnd)
      } catch {
        /* no selection API for this type */
      }
    }
    return String(getSelection() || '')
  }

  // ---------------------------------------------------------------- filling from Chrome
  // The values come as the argument of one call (Runtime.callFunctionOn) and go into the page's
  // fields only if the page is still at the origin they were chosen for.

  function deepActive() {
    let a = document.activeElement
    while (a && a.shadowRoot && a.shadowRoot.activeElement) a = a.shadowRoot.activeElement
    return a
  }

  /** Every input, select and textarea, open shadow roots included. */
  function formFields(root, out) {
    const w = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT)
    for (let n = w.currentNode; n; n = w.nextNode()) {
      if (n.tagName === 'INPUT' || n.tagName === 'SELECT' || n.tagName === 'TEXTAREA') out.push(n)
      if (n.shadowRoot) formFields(n.shadowRoot, out)
    }
    return out
  }

  function usable(el) {
    if (!el.isConnected || el.disabled || el.readOnly) return false
    const r = el.getBoundingClientRect()
    if (r.width < 2 || r.height < 2) return false
    const cs = getComputedStyle(el)
    return cs.visibility !== 'hidden' && cs.display !== 'none' && Number(cs.opacity) > 0.05
  }

  const typeOf = (el) => (el.getAttribute('type') || '').toLowerCase()
  const auto = (el) => (el.getAttribute('autocomplete') || '').toLowerCase()
  const TEXTY = new Set(['', 'text', 'email', 'tel', 'url', 'search', 'number'])
  function hint(el) {
    // A label's own words, not those of the field inside it (a select's options).
    const labels = el.labels ? [...el.labels].map((l) => [...l.childNodes].filter((n) => !n.contains(el)).map((n) => n.textContent).join(' ')).join(' ') : ''
    return [el.name, el.id, auto(el), el.getAttribute('placeholder'), el.getAttribute('aria-label'), labels].join(' ').toLowerCase()
  }

  function setValue(el, v) {
    el.focus()
    const proto = el.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : el.tagName === 'SELECT' ? HTMLSelectElement.prototype : HTMLInputElement.prototype
    Object.getOwnPropertyDescriptor(proto, 'value').set.call(el, v)
    el.dispatchEvent(new Event('input', { bubbles: true, composed: true }))
    el.dispatchEvent(new Event('change', { bubbles: true }))
  }

  /** The username and password fields of the page's login form (either may be missing: a
   * sign-in in two steps). The focused field wins. */
  function loginFields() {
    const all = formFields(document, []).filter((el) => el.tagName === 'INPUT' && usable(el))
    const active = deepActive()
    const pws = all.filter((el) => typeOf(el) === 'password')
    const pass =
      (pws.includes(active) && active) ||
      pws.find((el) => auto(el).includes('current-password')) ||
      pws.find((el) => !auto(el).includes('new-password')) ||
      pws[0] ||
      null
    const texts = all.filter((el) => TEXTY.has(typeOf(el)))
    if (active && texts.includes(active)) return { user: active, pass }
    const before = pass ? texts.filter((el) => (!pass.form || el.form === pass.form) && el.compareDocumentPosition(pass) & Node.DOCUMENT_POSITION_FOLLOWING) : texts
    const userish = /user|e-?mail|login|account|identifier|member|customer|phone/
    const user =
      before.find((el) => auto(el).split(/\s+/).includes('username')) ||
      [...before].reverse().find((el) => typeOf(el) === 'email' || userish.test(hint(el))) ||
      (pass ? before[before.length - 1] : null) ||
      null
    return { user, pass }
  }

  let guarded = false
  /** Copying, cutting or dragging a filled password out of the page does nothing. */
  function guard() {
    if (guarded) return
    guarded = true
    const stop = (e) => {
      const t = e.composedPath ? e.composedPath()[0] : e.target
      if (filled.has(t) || filled.has(deepActive())) e.preventDefault()
    }
    for (const ev of ['copy', 'cut', 'dragstart']) document.addEventListener(ev, stop, true)
  }

  function fillLogin(a) {
    if (location.origin !== a.origin) return { error: 'origin' }
    const { user, pass } = loginFields()
    const fillUser = user && a.username
    if (!fillUser && !pass) return { error: 'none' }
    if (fillUser) setValue(user, a.username)
    if (pass) {
      setValue(pass, a.password)
      filled.add(pass)
      pass.style.setProperty('-webkit-text-security', 'disc', 'important')
      guard()
    }
    const field = (el) => {
      const n = nameOf(el, 'textbox')
      return n ? 'the field ' + quote(n) : 'the ' + (typeOf(el) || 'text') + ' field'
    }
    return { user: fillUser ? field(user) : null, pass: pass ? field(pass) : null }
  }

  // autocomplete tokens, and the words of a field's name, id, placeholder and label, by the
  // address field they ask for.
  const AUTOCOMPLETE = {
    'given-name': 'givenName', 'additional-name': 'additionalName', 'family-name': 'familyName', name: 'name',
    email: 'email', tel: 'tel', 'tel-national': 'tel', organization: 'organization', 'street-address': 'street',
    'address-line1': 'line1', 'address-line2': 'line2', 'address-level2': 'city', 'address-level1': 'region',
    'postal-code': 'postalCode', country: 'country', 'country-name': 'countryName',
  }
  const GUESSES = [
    ['email', /e-?mail/],
    ['tel', /phone|mobile|telephone|\btel\b/],
    ['givenName', /first.?name|given.?name|fname|forename/],
    ['familyName', /last.?name|family.?name|surname|lname/],
    ['organization', /company|organi[sz]ation|business/],
    ['postalCode', /zip|postal|post.?code/],
    ['city', /city|town|locality|suburb/],
    ['region', /state|province|region|county/],
    ['country', /country/],
    ['line2', /address.?(line)?.?2|apartment|\bapt\b|suite|\bunit\b/],
    ['street', /address|street|\baddr/],
    ['name', /full.?name|your.?name|\bname\b/],
  ]
  const NOT_ADDRESS = /^(cc-|current-password|new-password|one-time-code|username|webauthn|bday|sex|url|photo|impp|language)/

  function addressKind(el) {
    const ty = typeOf(el)
    if (['password', 'hidden', 'checkbox', 'radio', 'file', 'submit', 'button', 'image', 'reset', 'range', 'color', 'date'].includes(ty)) return null
    const tokens = auto(el).split(/\s+/).filter((t) => t && !/^(section-|shipping$|billing$|home$|work$|mobile$|fax$|pager$)/.test(t))
    for (const t of tokens) {
      if (AUTOCOMPLETE[t]) return AUTOCOMPLETE[t]
      if (NOT_ADDRESS.test(t)) return null
    }
    if (ty === 'email') return 'email'
    if (ty === 'tel') return 'tel'
    const h = hint(el)
    for (const [k, re] of GUESSES) if (re.test(h)) return k
    return null
  }

  function pick(sel, wanted) {
    const ws = wanted.filter(Boolean).map((w) => clean(String(w)).toLowerCase())
    const o = [...sel.options].find((o) => ws.includes(o.value.toLowerCase()) || ws.includes(clean(o.text).toLowerCase()))
    if (!o) return false
    setValue(sel, o.value)
    return true
  }

  /** Fill the address fields of the focused field's form (or of the page): empty ones, and the
   * focused one. */
  function fillAddress(a) {
    if (location.origin !== a.origin) return { error: 'origin' }
    const f = a.fields
    let countryName = f.country || ''
    try {
      if (f.country) countryName = new Intl.DisplayNames(['en'], { type: 'region' }).of(f.country) || f.country
    } catch {
      /* not a region code */
    }
    const active = deepActive()
    const form = active && active.form
    const done = []
    for (const el of formFields(document, []).filter((el) => usable(el) && (!form || el.form === form))) {
      const k = addressKind(el)
      if (!k) continue
      if (el.tagName === 'SELECT') {
        const wanted = k === 'country' || k === 'countryName' ? [f.country, countryName] : [f[k]]
        if (pick(el, wanted)) done.push(k)
        continue
      }
      let v = k === 'country' || k === 'countryName' ? countryName : f[k]
      if (!v) continue
      if (el.value && el !== active) continue
      if (k === 'street' && el.tagName === 'INPUT') v = v.replace(/\n+/g, ', ')
      setValue(el, v)
      done.push(k)
    }
    if (active && active.isConnected && done.length) active.focus()
    return done.length ? { filled: done } : { error: 'none' }
  }

  globalThis.__wb = { snapshot, plainText, locate, selectContents, choose, hasText, selection, fillLogin, fillAddress }
  return true
})()
