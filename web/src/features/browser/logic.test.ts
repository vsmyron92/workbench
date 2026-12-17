import { describe, expect, it } from 'vitest'
import {
  afterClose,
  agentChip,
  fillEntries,
  flingStep,
  flingVelocity,
  MOD,
  pagePoint,
  routeKey,
  shortUrl,
  sortTabs,
  tabTitle,
  tapKey,
  viewFor,
  wheelDelta,
} from './logic'
import type { BrowserTab } from './types'

const key = (over: Partial<KeyboardEvent>): KeyboardEvent =>
  ({ type: 'keydown', key: 'a', code: 'KeyA', keyCode: 65, altKey: false, ctrlKey: false, metaKey: false, shiftKey: false, location: 0, repeat: false, isComposing: false, ...over }) as KeyboardEvent

describe('pointer', () => {
  it('maps a client point onto the page, scaled and kept inside', () => {
    const rect = { left: 100, top: 50, width: 640, height: 400 }
    expect(pagePoint(420, 250, rect, { width: 1280, height: 800 })).toEqual({ x: 640, y: 400 })
    expect(pagePoint(0, 0, rect, { width: 1280, height: 800 })).toEqual({ x: 0, y: 0 })
    expect(pagePoint(5000, 5000, rect, { width: 1280, height: 800 })).toEqual({ x: 1279, y: 799 })
  })

  it('counts wheel lines and pages in pixels', () => {
    expect(wheelDelta({ deltaX: 0, deltaY: 3, deltaMode: 1 }, 800)).toEqual({ dx: 0, dy: 120 })
    expect(wheelDelta({ deltaX: 0, deltaY: 1, deltaMode: 2 }, 800)).toEqual({ dx: 0, dy: 800 })
    expect(wheelDelta({ deltaX: 5, deltaY: -7, deltaMode: 0 }, 800)).toEqual({ dx: 5, dy: -7 })
  })

  it('asks for a view the server accepts', () => {
    expect(viewFor(99.6, 50, 3, true)).toEqual({ width: 200, height: 150, dpr: 2, mobile: true })
    expect(viewFor(1024.4, 700.5, 1.25, false)).toEqual({ width: 1024, height: 701, dpr: 1.25, mobile: false })
    expect(viewFor(9999, 9999, 0.5, false)).toEqual({ width: 3840, height: 2400, dpr: 1, mobile: false })
  })
})

describe('keys', () => {
  it('sends printable keys with their text, and others raw', () => {
    const a = routeKey(key({}), false)
    expect(a).toMatchObject({ to: 'page', msg: { type: 'keyDown', key: 'a', text: 'a', keyCode: 65, modifiers: 0 } })
    const enter = routeKey(key({ key: 'Enter', code: 'Enter', keyCode: 13 }), false)
    expect(enter).toMatchObject({ to: 'page', msg: { type: 'keyDown', text: '\r', keyCode: 13 } })
    const left = routeKey(key({ key: 'ArrowLeft', code: 'ArrowLeft', keyCode: 0 }), false)
    expect(left).toMatchObject({ to: 'page', msg: { type: 'rawKeyDown', keyCode: 37 } })
    expect(left.to === 'page' && left.msg.text).toBeFalsy()
    const up = routeKey(key({ type: 'keyup' }), false)
    expect(up).toMatchObject({ to: 'page', msg: { type: 'keyUp' } })
    expect(up.to === 'page' && up.msg.text).toBeFalsy()
  })

  it('gives Ctrl combinations no text, with their modifiers', () => {
    const r = routeKey(key({ ctrlKey: true, shiftKey: true, key: 'K', code: 'KeyK', keyCode: 75 }), false)
    expect(r).toMatchObject({ to: 'page', msg: { type: 'rawKeyDown', modifiers: MOD.ctrl | MOD.shift } })
  })

  it('leaves input methods, phone keyboards and pastes to the text field', () => {
    expect(routeKey(key({ isComposing: true }), false).to).toBe('local')
    expect(routeKey(key({ keyCode: 229, key: 'Unidentified' }), false).to).toBe('local')
    expect(routeKey(key({ ctrlKey: true, key: 'v' }), false).to).toBe('local')
    expect(routeKey(key({ metaKey: true, key: 'v' }), true).to).toBe('local')
  })

  it('keeps the browser’s own shortcuts', () => {
    expect(routeKey(key({ ctrlKey: true, key: 'c' }), false)).toEqual({ to: 'command', command: 'copy' })
    expect(routeKey(key({ metaKey: true, key: 'x' }), true)).toEqual({ to: 'command', command: 'cut' })
    expect(routeKey(key({ ctrlKey: true, key: 'l' }), false)).toEqual({ to: 'command', command: 'url' })
    expect(routeKey(key({ key: 'F5', code: 'F5' }), false)).toEqual({ to: 'command', command: 'reload' })
    expect(routeKey(key({ altKey: true, key: 'ArrowLeft' }), false)).toEqual({ to: 'command', command: 'back' })
    expect(routeKey(key({ metaKey: true, key: '[' }), true)).toEqual({ to: 'command', command: 'back' })
    // Ctrl+C on a Mac is the page's (a terminal in the page, say).
    expect(routeKey(key({ ctrlKey: true, key: 'c' }), true).to).toBe('page')
  })

  it('sends ⌘ as Ctrl to a browser on Linux', () => {
    const r = routeKey(key({ metaKey: true, key: 'a' }), true, true)
    expect(r).toMatchObject({ to: 'page', msg: { modifiers: MOD.ctrl } })
    expect(routeKey(key({ metaKey: true, key: 'a' }), true, false)).toMatchObject({ to: 'page', msg: { modifiers: MOD.meta } })
  })

  it('taps a key down and up', () => {
    expect(tapKey('Backspace', 'Backspace')).toEqual([
      { t: 'key', type: 'rawKeyDown', key: 'Backspace', code: 'Backspace', keyCode: 8, modifiers: 0, location: 0, autoRepeat: false },
      { t: 'key', type: 'keyUp', key: 'Backspace', code: 'Backspace', keyCode: 8, modifiers: 0, location: 0, autoRepeat: false },
    ])
    expect(tapKey('Enter', 'Enter')[0]).toMatchObject({ type: 'keyDown', text: '\r', keyCode: 13 })
    expect(tapKey('x', 'KeyX', MOD.ctrl)[0]).toMatchObject({ keyCode: 88, modifiers: MOD.ctrl })
  })
})

describe('touch', () => {
  it('flings with the speed of the last 100 ms', () => {
    const samples = [
      { t: 0, x: 0, y: 0 },
      { t: 150, x: 0, y: -10 },
      { t: 200, x: 0, y: -60 },
      { t: 250, x: 0, y: -110 },
    ]
    expect(flingVelocity(samples, 250)).toEqual({ vx: 0, vy: -1 })
    expect(flingVelocity(samples, 600)).toEqual({ vx: 0, vy: 0 })
  })

  it('slows a fling down until it stops', () => {
    let v = 2
    let total = 0
    let frames = 0
    while (v && frames < 1000) {
      const s = flingStep(v, 16)
      total += s.d
      v = s.v
      frames++
    }
    expect(v).toBe(0)
    expect(frames).toBeLessThan(200)
    expect(total).toBeGreaterThan(400)
    expect(total).toBeLessThan(700)
  })
})

describe('naming', () => {
  const tab = (over: Partial<BrowserTab>): BrowserTab => ({
    id: 'b1',
    projectId: null,
    url: 'https://github.com/owner/repo',
    title: '',
    loading: false,
    canGoBack: false,
    canGoForward: false,
    openedBy: { kind: 'user' },
    createdAt: 1,
    agent: null,
    dialog: null,
    crashed: false,
    error: null,
    viewers: 0,
    ask: null,
    ...over,
  })

  it('names a page by its title, else its host', () => {
    expect(tabTitle(tab({ title: 'owner/repo: a thing' }))).toBe('owner/repo: a thing')
    expect(tabTitle(tab({}))).toBe('github.com')
    expect(tabTitle(tab({ title: 'github.com/owner/repo' }))).toBe('github.com')
    expect(tabTitle(tab({ url: 'about:blank' }))).toBe('New page')
  })

  it('shortens URLs for the address bar', () => {
    expect(shortUrl('https://example.com/')).toBe('example.com')
    expect(shortUrl('http://localhost:5173/a?b=1#c')).toBe('localhost:5173/a?b=1#c')
    expect(shortUrl('about:blank')).toBe('about:blank')
  })

  it('shows the agent that used a page lately', () => {
    const a = { terminalId: 't', title: 'Claude', action: 'clicked e12', at: 1000 }
    expect(agentChip(a, 5000)).toBe('Claude · clicked e12')
    expect(agentChip(a, 120_000)).toBeNull()
    expect(agentChip({ ...a, title: null }, 2000)).toBe('Agent · clicked e12')
  })

  it('lists this project’s pages first, newest first', () => {
    const list = [tab({ id: 'a', createdAt: 1, projectId: 'p' }), tab({ id: 'b', createdAt: 3, projectId: 'q' }), tab({ id: 'c', createdAt: 2, projectId: 'p' })]
    expect(sortTabs(list, 'p').map((t) => t.id)).toEqual(['c', 'a', 'b'])
  })
})

describe('a page that went away', () => {
  it('closes with its panel when someone closed it, and comes back otherwise', () => {
    expect(afterClose('closed', 0)).toMatchObject({ close: true, reopen: false })
    expect(afterClose('page', 0)).toMatchObject({ close: true })
    expect(afterClose('idle', 5)).toMatchObject({ close: false, reopen: true })
    expect(afterClose('stopped', 0)).toMatchObject({ reopen: true })
    expect(afterClose('exited', 0)).toMatchObject({ reopen: true })
    expect(afterClose('exited', 1)).toMatchObject({ reopen: false, message: 'The browser stopped.' })
    expect(afterClose(null, 0)).toMatchObject({ reopen: true })
    expect(afterClose(null, 3)).toMatchObject({ reopen: false })
  })
})

describe('the key menu', () => {
  const login = (id: string, username: string) => ({ id, username, realm: 'https://github.com/', site: 'github.com' })

  it('lists the logins of the site, the addresses, and a search when there are more', () => {
    const entries = fillEntries({
      enabled: true,
      site: 'github.com',
      logins: [login('p1', 'alice'), login('p2', '')],
      addresses: [{ id: 'g1', label: 'Alice Example, Main St 1' }],
      allLogins: 40,
    })
    expect(entries).toEqual([
      { kind: 'login', id: 'p1', label: 'alice' },
      { kind: 'login', id: 'p2', label: '(no username)' },
      'separator',
      { kind: 'address', id: 'g1', label: 'Alice Example, Main St 1' },
      'separator',
      { kind: 'search', label: 'Other saved logins…' },
      { kind: 'settings', label: 'Fill-in settings…' },
    ])
  })

  it('says when the site has no login, and offers no search of nothing', () => {
    expect(fillEntries({ enabled: true, site: 'example.com', logins: [], addresses: [], allLogins: 0 })).toEqual([
      { kind: 'note', label: 'No login saved for example.com' },
      'separator',
      { kind: 'settings', label: 'Fill-in settings…' },
    ])
  })

  it('shows what went wrong instead', () => {
    const entries = fillEntries({ enabled: true, error: 'the desktop keyring is locked: unlock it on the desktop, then fill again' })
    expect(entries[0]).toEqual({ kind: 'note', label: 'the desktop keyring is locked: unlock it on the desktop, then fill again' })
    expect(entries.some((e) => e !== 'separator' && e.kind === 'login')).toBe(false)
  })
})
