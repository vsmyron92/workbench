// A page of Workbench's browser, drawn live: the server's screencast pictures on a canvas, and the
// mouse, wheel, keys, pasted text and fingers sent back over the page's socket
// (`/api/browser/tabs/{id}/ws`, see server/src/browser/routes.rs). Used by the desktop panel and
// the phone's Web tab. The socket is open only while the view is `live` (its tab is visible): a
// page nobody looks at is not drawn.

import { forwardRef, useCallback, useEffect, useImperativeHandle, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react'
import { MessageSquareWarning, RotateCw } from 'lucide-react'
import { CLOSE_SESSION_ENDED, wsUrl } from '@/api/client'
import { getHealth } from '@/api/health'
import { toast } from '@/shell/actions'
import { Button, Input, Spinner } from '@/ui'
import { AskCard } from './FillMenu'
import { buttonName, flingStep, flingVelocity, MOD, modifiers, pagePoint, routeKey, TAP_SLOP, tapKey, viewFor, wheelDelta, type KeyMsg } from './logic'
import { upsertTab, useTab } from './store'
import type { BrowserTab, NavAction } from './types'

export interface PageViewHandle {
  /** Give the page the keyboard (desktop) or open the phone's keyboard. */
  focus: () => void
  blur: () => void
  nav: (action: NavAction) => void
  sendKeys: (msgs: KeyMsg[]) => void
}

interface Props {
  tabId: string
  /** Draw the page (its tab is visible). */
  live: boolean
  /** A phone: a mobile viewport, fingers scroll and tap. */
  mobile?: boolean
  /** The keyboard went to or left the page. */
  onFocusChange?: (focused: boolean) => void
  /** Ctrl+L: the URL bar is the parent's. */
  onUrlKey?: () => void
}

const isMac = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent)
/** The browser runs on Linux: ⌘'s shortcuts are Ctrl's there. */
const swapMeta = () => isMac && getHealth()?.os !== 'macos'

/** Whether this browser window is shown (a hidden one, a locked phone, draws no pages). */
function useDocumentVisible(): boolean {
  const [v, setV] = useState(() => document.visibilityState === 'visible')
  useEffect(() => {
    const on = () => setV(document.visibilityState === 'visible')
    document.addEventListener('visibilitychange', on)
    return () => document.removeEventListener('visibilitychange', on)
  }, [])
  return v
}

export const PageView = forwardRef<PageViewHandle, Props>(function PageView({ tabId, live: shown, mobile = false, onFocusChange, onUrlKey }, ref) {
  const live = useDocumentVisible() && shown
  const tab = useTab(tabId)
  const stage = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const keys = useRef<HTMLTextAreaElement>(null)
  const sock = useRef<WebSocket | null>(null)
  /** The page's view in CSS px, as the last picture had it. */
  const size = useRef({ width: 0, height: 0 })
  const lastView = useRef<string>('')
  const [drawn, setDrawn] = useState(false)
  const [connected, setConnected] = useState(false)
  const [focused, setFocused] = useState(false)

  const send = useCallback((m: object) => {
    const ws = sock.current
    if (ws && ws.readyState === WebSocket.OPEN) ws.send(JSON.stringify(m))
  }, [])

  const sendView = useCallback(
    (force = false) => {
      const el = stage.current
      if (!el) return
      const r = el.getBoundingClientRect()
      if (r.width < 10 || r.height < 10) return
      const v = viewFor(r.width, r.height, window.devicePixelRatio || 1, mobile)
      const key = JSON.stringify(v)
      if (!force && key === lastView.current) return
      lastView.current = key
      send({ t: 'view', ...v })
    },
    [mobile, send],
  )

  // ------------------------------------------------------------ the socket and its pictures
  useEffect(() => {
    if (!live) return
    let stopped = false
    let retry = 0
    let timer: number | undefined
    let decoding = false
    let pending: Blob | null = null

    const draw = async () => {
      decoding = true
      while (pending && !stopped) {
        const blob = pending
        pending = null
        const c = canvas.current
        if (!c) break
        try {
          const img = await decode(blob)
          if (stopped) break
          if (c.width !== img.width || c.height !== img.height) {
            c.width = img.width
            c.height = img.height
          }
          c.getContext('2d')?.drawImage(img, 0, 0)
          if ('close' in img) img.close()
          setDrawn(true)
        } catch {
          /* a picture that does not decode: the next one will */
        }
      }
      decoding = false
    }

    const connect = () => {
      const ws = new WebSocket(wsUrl(`/api/browser/tabs/${encodeURIComponent(tabId)}/ws`))
      ws.binaryType = 'blob'
      sock.current = ws
      ws.onopen = () => {
        retry = 0
        setConnected(true)
        sendView(true)
      }
      ws.onmessage = (ev) => {
        if (typeof ev.data !== 'string') {
          pending = ev.data as Blob
          if (!decoding) void draw()
          return
        }
        let m: { t?: string; tab?: BrowserTab; width?: number; height?: number; text?: string; message?: string }
        try {
          m = JSON.parse(ev.data)
        } catch {
          return
        }
        if (m.t === 'state' && m.tab) upsertTab(m.tab)
        else if (m.t === 'frame' && m.width && m.height) {
          size.current = { width: m.width, height: m.height }
          const c = canvas.current
          if (c) {
            c.style.width = `${m.width}px`
            c.style.height = `${m.height}px`
          }
        } else if (m.t === 'clipboard' && typeof m.text === 'string') {
          if (m.text) void navigator.clipboard?.writeText(m.text).catch(() => toast('warning', 'This browser did not allow copying'))
        } else if (m.t === 'error' && m.message) toast('error', m.message)
      }
      ws.onclose = (ev) => {
        if (sock.current === ws) sock.current = null
        setConnected(false)
        if (stopped || ev.code === CLOSE_SESSION_ENDED) return
        // The page is gone (the store learns why from `browser.closed`), or the network blinked.
        retry += 1
        timer = window.setTimeout(connect, Math.min(500 * 2 ** retry, 8000))
      }
    }
    connect()
    return () => {
      stopped = true
      window.clearTimeout(timer)
      const ws = sock.current
      sock.current = null
      ws?.close()
      lastView.current = ''
      setConnected(false)
      setDrawn(false)
    }
  }, [live, tabId, sendView])

  // The page's view follows the size of the box it is drawn in.
  useEffect(() => {
    const el = stage.current
    if (!el || !live) return
    let t: number | undefined
    const ro = new ResizeObserver(() => {
      window.clearTimeout(t)
      t = window.setTimeout(() => sendView(), 120)
    })
    ro.observe(el)
    return () => {
      ro.disconnect()
      window.clearTimeout(t)
    }
  }, [live, sendView])

  // ------------------------------------------------------------ input
  const at = useCallback((clientX: number, clientY: number) => {
    const c = canvas.current!
    const r = c.getBoundingClientRect()
    const v = size.current.width ? size.current : { width: r.width, height: r.height }
    return pagePoint(clientX, clientY, r, v)
  }, [])

  // Moves and wheel turns go at most once a frame.
  const moveQueued = useRef<object | null>(null)
  const wheelQueued = useRef<{ x: number; y: number; dx: number; dy: number; modifiers: number } | null>(null)
  const raf = useRef(0)
  const flush = useCallback(() => {
    raf.current = 0
    if (moveQueued.current) send(moveQueued.current)
    moveQueued.current = null
    const w = wheelQueued.current
    wheelQueued.current = null
    if (w && (w.dx || w.dy)) send({ t: 'mouse', type: 'mouseWheel', x: w.x, y: w.y, deltaX: w.dx, deltaY: w.dy, modifiers: w.modifiers })
  }, [send])
  const schedule = useCallback(() => {
    if (!raf.current) raf.current = requestAnimationFrame(flush)
  }, [flush])
  const wheel = useCallback(
    (x: number, y: number, dx: number, dy: number, mods = 0) => {
      const w = wheelQueued.current
      wheelQueued.current = w ? { ...w, dx: w.dx + dx, dy: w.dy + dy } : { x, y, dx, dy, modifiers: mods }
      schedule()
    },
    [schedule],
  )
  useEffect(() => () => cancelAnimationFrame(raf.current), [])

  const focusKeys = useCallback(() => keys.current?.focus({ preventScroll: true }), [])

  // A finger: tap to click, drag to scroll, fling to keep scrolling.
  const touch = useRef<{ id: number; x0: number; y0: number; x: number; y: number; scrolling: boolean; samples: { t: number; x: number; y: number }[] } | null>(null)
  const fling = useRef(0)
  const stopFling = () => {
    cancelAnimationFrame(fling.current)
    fling.current = 0
  }

  const onPointerDown = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!connected) return
    stopFling()
    if (e.pointerType === 'touch') {
      if (touch.current) return // a second finger: not a pinch here
      touch.current = { id: e.pointerId, x0: e.clientX, y0: e.clientY, x: e.clientX, y: e.clientY, scrolling: false, samples: [{ t: e.timeStamp, x: e.clientX, y: e.clientY }] }
      e.currentTarget.setPointerCapture(e.pointerId)
      return
    }
    e.preventDefault()
    focusKeys()
    e.currentTarget.setPointerCapture(e.pointerId)
    const p = at(e.clientX, e.clientY)
    const mods = modifiers(e)
    send({ t: 'mouse', type: 'mouseMoved', ...p, buttons: 0, modifiers: mods })
    send({ t: 'mouse', type: 'mousePressed', ...p, button: buttonName(e.button), buttons: e.buttons, clickCount: Math.max(1, e.detail || 1), modifiers: mods })
  }

  const onPointerMove = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (!connected) return
    if (e.pointerType === 'touch') {
      const t = touch.current
      if (!t || t.id !== e.pointerId) return
      const dx = e.clientX - t.x
      const dy = e.clientY - t.y
      if (!t.scrolling && Math.hypot(e.clientX - t.x0, e.clientY - t.y0) > TAP_SLOP) t.scrolling = true
      t.x = e.clientX
      t.y = e.clientY
      t.samples.push({ t: e.timeStamp, x: e.clientX, y: e.clientY })
      if (t.samples.length > 12) t.samples.shift()
      if (t.scrolling) {
        const p = at(t.x0, t.y0)
        const k = scale()
        wheel(p.x, p.y, -dx * k.x, -dy * k.y)
      }
      return
    }
    moveQueued.current = { t: 'mouse', type: 'mouseMoved', ...at(e.clientX, e.clientY), buttons: e.buttons, modifiers: modifiers(e) }
    schedule()
  }

  const scale = () => {
    const r = canvas.current?.getBoundingClientRect()
    const v = size.current
    return r && r.width && v.width ? { x: v.width / r.width, y: v.height / r.height } : { x: 1, y: 1 }
  }

  const onPointerUp = (e: React.PointerEvent<HTMLCanvasElement>) => {
    if (e.pointerType === 'touch') {
      const t = touch.current
      if (!t || t.id !== e.pointerId) return
      touch.current = null
      if (e.type === 'pointercancel') return
      const p = at(t.x0, t.y0)
      if (!t.scrolling) {
        send({ t: 'mouse', type: 'mouseMoved', ...p, buttons: 0 })
        send({ t: 'mouse', type: 'mousePressed', ...p, button: 'left', buttons: 1, clickCount: 1 })
        send({ t: 'mouse', type: 'mouseReleased', ...p, button: 'left', buttons: 0, clickCount: 1 })
        return
      }
      let { vx, vy } = flingVelocity(t.samples, e.timeStamp)
      if (Math.hypot(vx, vy) < 0.3) return
      const k = scale()
      let last = performance.now()
      const step = (now: number) => {
        const dt = Math.min(now - last, 40)
        last = now
        const sx = flingStep(vx, dt)
        const sy = flingStep(vy, dt)
        vx = sx.v
        vy = sy.v
        wheel(p.x, p.y, -sx.d * k.x, -sy.d * k.y)
        fling.current = vx || vy ? requestAnimationFrame(step) : 0
      }
      fling.current = requestAnimationFrame(step)
      return
    }
    if (!connected) return
    const p = at(e.clientX, e.clientY)
    send({ t: 'mouse', type: 'mouseReleased', ...p, button: buttonName(e.button), buttons: e.buttons, clickCount: Math.max(1, e.detail || 1), modifiers: modifiers(e) })
  }

  // The wheel: a non-passive listener, so the panel itself does not scroll. A finger on the page
  // while the phone's keyboard is up keeps it up (the touch would move the focus away).
  useEffect(() => {
    const c = canvas.current
    if (!c) return
    const onWheel = (e: WheelEvent) => {
      e.preventDefault()
      const { dx, dy } = wheelDelta(e, size.current.height)
      const p = at(e.clientX, e.clientY)
      wheel(p.x, p.y, dx, dy, modifiers(e))
    }
    const keep = (e: Event) => {
      if (document.activeElement === keys.current) e.preventDefault()
    }
    c.addEventListener('wheel', onWheel, { passive: false })
    c.addEventListener('touchstart', keep, { passive: false })
    return () => {
      c.removeEventListener('wheel', onWheel)
      c.removeEventListener('touchstart', keep)
    }
  }, [at, wheel])
  useEffect(() => () => stopFling(), [])

  // Keys: a hidden text field has the focus, so a phone's keyboard and input methods work too.
  const down = useRef(new Set<string>())
  const nav = useCallback((action: NavAction) => send({ t: 'nav', action }), [send])
  const onKey = (e: ReactKeyboardEvent<HTMLTextAreaElement>) => {
    const r = routeKey(e.nativeEvent, isMac, swapMeta())
    if (r.to === 'local') return
    e.preventDefault()
    e.stopPropagation()
    if (r.to === 'command') {
      if (r.command === 'copy' || r.command === 'cut') {
        // The page's selection comes back as `clipboard`; a cut then deletes it in the page.
        send({ t: 'copy' })
        if (r.command === 'cut') sendKeys(tapKey('x', 'KeyX', getHealth()?.os === 'macos' ? MOD.meta : MOD.ctrl))
      } else if (r.command === 'url') onUrlKey?.()
      else nav(r.command)
      return
    }
    if (r.msg.type === 'keyUp') {
      if (!down.current.delete(r.msg.code || r.msg.key)) return
    } else down.current.add(r.msg.code || r.msg.key)
    send(r.msg)
  }
  const sendKeys = useCallback((msgs: KeyMsg[]) => msgs.forEach((m) => send(m)), [send])

  /** Text from a phone's keyboard, an input method, or a paste. */
  const sendText = (text: string) => {
    if (text) send({ t: 'text', text: text.replace(/\r\n/g, '\n') })
  }

  useImperativeHandle(
    ref,
    () => ({
      focus: () => focusKeys(),
      blur: () => keys.current?.blur(),
      nav,
      sendKeys,
    }),
    [focusKeys, nav, sendKeys],
  )

  const setFocus = (f: boolean) => {
    setFocused(f)
    onFocusChange?.(f)
    if (!f) {
      // Keys held when the focus left are let go, so none stays pressed in the page.
      for (const code of down.current) send({ t: 'key', type: 'keyUp', key: code, code, keyCode: 0, modifiers: 0, location: 0, autoRepeat: false })
      down.current.clear()
    }
  }

  return (
    <div className={`wb-browser-stage${focused ? ' focused' : ''}${mobile ? ' mobile' : ''}`} ref={stage}>
      <canvas
        ref={canvas}
        className="wb-browser-canvas"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onContextMenu={(e) => e.preventDefault()}
        // The hidden field keeps the keyboard: a click does not take the focus to the page's box.
        onMouseDown={(e) => e.preventDefault()}
        aria-label={tab ? `Web page: ${tab.title || tab.url}` : 'Web page'}
        role="img"
      />
      <textarea
        ref={keys}
        className="wb-browser-keys"
        aria-label="Keyboard input for the web page"
        autoCapitalize="off"
        autoComplete="off"
        autoCorrect="off"
        spellCheck={false}
        tabIndex={-1}
        onKeyDown={onKey}
        onKeyUp={onKey}
        onFocus={() => setFocus(true)}
        onBlur={() => setFocus(false)}
        onBeforeInput={(e) => {
          const ne = e.nativeEvent as InputEvent
          if (ne.isComposing) return
          if (ne.inputType === 'deleteContentBackward') {
            e.preventDefault()
            sendKeys(tapKey('Backspace', 'Backspace'))
          } else if (ne.inputType === 'insertLineBreak' || ne.inputType === 'insertParagraph') {
            e.preventDefault()
            sendKeys(tapKey('Enter', 'Enter'))
          } else if (ne.inputType === 'insertText' && ne.data) {
            e.preventDefault()
            sendText(ne.data)
          }
        }}
        onCompositionEnd={(e) => {
          sendText(e.data)
          e.currentTarget.value = ''
        }}
        onInput={(e) => {
          // What an input method or a keyboard put here without `beforeinput`.
          const el = e.currentTarget
          if ((e.nativeEvent as InputEvent).isComposing) return
          if (el.value) {
            sendText(el.value)
            el.value = ''
          }
        }}
        onPaste={(e) => {
          e.preventDefault()
          sendText(e.clipboardData.getData('text/plain'))
        }}
      />
      {tab?.loading && <div className="wb-browser-loadbar" aria-hidden />}
      {live && !drawn && (
        <div className="wb-browser-veil">
          <Spinner size={18} />
          <span>{connected ? 'Drawing the page…' : 'Connecting to the page…'}</span>
        </div>
      )}
      {tab?.crashed && (
        <div className="wb-browser-veil solid">
          <MessageSquareWarning size={22} />
          <span>The page crashed.</span>
          <Button icon={RotateCw} onClick={() => nav('reload')}>
            Reload
          </Button>
        </div>
      )}
      {tab?.dialog && <DialogCard tab={tab} answer={(accept, text) => send({ t: 'dialog', accept, text })} />}
      {tab?.ask && !tab.dialog && <AskCard key={tab.ask.id} tab={tab} />}
    </div>
  )
})

/** An alert, confirm or prompt the page opened: the page waits until it is answered. */
function DialogCard({ tab, answer }: { tab: BrowserTab; answer: (accept: boolean, text?: string) => void }) {
  const d = tab.dialog!
  const [text, setText] = useState(d.defaultPrompt)
  const host = (() => {
    try {
      return new URL(tab.url).host
    } catch {
      return 'The page'
    }
  })()
  const leaving = d.kind === 'beforeunload'
  return (
    <div className="wb-browser-veil dim">
      <form
        className="wb-browser-dialog"
        role="alertdialog"
        aria-label={`${host} says`}
        onSubmit={(e) => {
          e.preventDefault()
          answer(true, d.kind === 'prompt' ? text : undefined)
        }}
      >
        <div className="wb-small wb-muted">{leaving ? `${host} asks whether to leave` : `${host} says`}</div>
        <div className="wb-browser-dialog-text">{d.message || (leaving ? 'Changes you made may not be saved.' : '')}</div>
        {d.kind === 'prompt' && <Input autoFocus value={text} onChange={(e) => setText(e.target.value)} />}
        <div className="wb-row" style={{ justifyContent: 'flex-end' }}>
          {d.kind !== 'alert' && (
            <Button type="button" onClick={() => answer(false)}>
              {leaving ? 'Stay' : 'Cancel'}
            </Button>
          )}
          <Button variant="primary" type="submit" autoFocus={d.kind !== 'prompt'}>
            {leaving ? 'Leave' : 'OK'}
          </Button>
        </div>
      </form>
    </div>
  )
}

async function decode(blob: Blob): Promise<ImageBitmap | HTMLImageElement> {
  if (typeof createImageBitmap === 'function') return createImageBitmap(blob)
  const url = URL.createObjectURL(blob)
  try {
    const img = new Image()
    img.src = url
    await img.decode()
    return img
  } finally {
    URL.revokeObjectURL(url)
  }
}
