// Phone tab "Web": the pages of Workbench's browser on a phone. One page fills the screen under
// an address row (back, forward, the URL, reload, the pages button); the pages button lists
// every page to switch to or close, and opens new ones. A tap clicks, a drag scrolls, the
// keyboard button types into the page.

import { useEffect, useRef, useState } from 'react'
import { ArrowLeft, ArrowRight, Bot, Globe, Keyboard, KeyboardOff, KeyRound, Plus, RotateCw, X } from 'lucide-react'
import { useProjects } from '@/api/queries'
import { toastError } from '@/shell/actions'
import { Button, EmptyState, Input } from '@/ui'
import { agentChip, hostOf, openedByText, PHONE_KEYS, shortUrl, sortTabs, tabTitle, tapKey } from './logic'
import { openFillMenu } from './FillMenu'
import { PageView, type PageViewHandle } from './PageView'
import { SigninsBanner } from './SigninsBanner'
import { closeTab, navigate, openTab, useBrowser } from './store'
import type { BrowserTab, NavAction } from './types'

export function MobileBrowser({ projectId }: { projectId: string | null }) {
  const tabs = useBrowser((s) => s.tabs)
  const loaded = useBrowser((s) => s.loaded)
  const chosen = useBrowser((s) => s.mobileTab)
  const setChosen = useBrowser((s) => s.setMobileTab)
  const [listing, setListing] = useState(false)
  const [typing, setTyping] = useState(false)
  const view = useRef<PageViewHandle>(null)
  const sorted = sortTabs(tabs, projectId)
  const tab = tabs.find((t) => t.id === chosen) ?? sorted[0] ?? null

  const open = async (url: string) => {
    try {
      const t = await openTab(url, projectId)
      setChosen(t.id)
      setListing(false)
    } catch (e) {
      toastError(e, 'Could not open the page')
    }
  }

  if (!loaded) return null
  if (!tab)
    return (
      <div className="wb-fill wb-browser-mobile">
        <EmptyState icon={Globe} title="No web pages are open">
          Pages that you or your agents open in Workbench’s browser show here. Every site works, also those that refuse to be framed.
        </EmptyState>
        <NewPage onOpen={(u) => void open(u)} autoFocus={false} />
      </div>
    )

  const nav = (to: { url: string } | { action: NavAction }) => navigate(tab.id, to).catch((e) => toastError(e))

  return (
    <div className="wb-fill wb-browser-mobile">
      <AddressRow tab={tab} count={tabs.length} nav={nav} onList={() => setListing(true)} />
      <SigninsBanner />
      <div className="wb-browser-body">
        <PageView ref={view} key={tab.id} tabId={tab.id} live mobile onFocusChange={setTyping} />
        {!typing && !listing && (
          <button className="wb-browser-kbd" aria-label="Type into the page" onClick={() => view.current?.focus()}>
            <Keyboard size={20} />
          </button>
        )}
      </div>
      {typing && (
        // Keys a phone's keyboard lacks. Pressing them keeps the keyboard up.
        <div className="wb-browser-keyrow" onPointerDown={(e) => e.preventDefault()} onMouseDown={(e) => e.preventDefault()}>
          <button onClick={(e) => void openFillMenu(e.currentTarget, tab.id)} aria-label="Fill in a saved login or address">
            <KeyRound size={16} />
          </button>
          {PHONE_KEYS.map((k) => (
            <button key={k.key} onClick={() => view.current?.sendKeys(tapKey(k.key, k.code))} aria-label={k.key}>
              {k.label}
            </button>
          ))}
          <button onClick={() => view.current?.blur()} aria-label="Hide the keyboard">
            <KeyboardOff size={16} />
          </button>
        </div>
      )}
      {listing && (
        <PageList
          tabs={sorted}
          current={tab.id}
          projectId={projectId}
          onPick={(id) => {
            setChosen(id)
            setListing(false)
          }}
          onClose={() => setListing(false)}
          onOpen={(u) => void open(u)}
        />
      )}
    </div>
  )
}

function AddressRow({ tab, count, nav, onList }: { tab: BrowserTab; count: number; nav: (to: { url: string } | { action: NavAction }) => void; onList: () => void }) {
  const [editing, setEditing] = useState<string | null>(null)
  return (
    <div className="wb-browser-mbar">
      {editing === null && (
        <>
          <button className="wb-btn" aria-label="Back" disabled={!tab.canGoBack} onClick={() => nav({ action: 'back' })}>
            <ArrowLeft size={18} />
          </button>
          <button className="wb-btn" aria-label="Forward" disabled={!tab.canGoForward} onClick={() => nav({ action: 'forward' })}>
            <ArrowRight size={18} />
          </button>
        </>
      )}
      <form
        className="wb-grow wb-row"
        onSubmit={(e) => {
          e.preventDefault()
          const url = (editing ?? '').trim()
          if (url) nav({ url })
          setEditing(null)
          ;(document.activeElement as HTMLElement | null)?.blur()
        }}
      >
        <Input
          className="wb-browser-url"
          aria-label="Address"
          inputMode="url"
          enterKeyHint="go"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          value={editing ?? shortUrl(tab.url)}
          onFocus={(e) => {
            setEditing(tab.url)
            requestAnimationFrame(() => e.target.select())
          }}
          onBlur={() => setEditing(null)}
          onChange={(e) => setEditing(e.target.value)}
        />
      </form>
      {editing === null && (
        <>
          <button className="wb-btn" aria-label={tab.loading ? 'Stop loading' : 'Reload'} onClick={() => nav({ action: tab.loading ? 'stop' : 'reload' })}>
            {tab.loading ? <X size={18} /> : <RotateCw size={17} />}
          </button>
          <button className="wb-btn wb-browser-count" aria-label={`${count} open pages`} onClick={onList}>
            <span>{count}</span>
          </button>
        </>
      )}
    </div>
  )
}

function PageList({
  tabs,
  current,
  projectId,
  onPick,
  onClose,
  onOpen,
}: {
  tabs: BrowserTab[]
  current: string
  projectId: string | null
  onPick: (id: string) => void
  onClose: () => void
  onOpen: (url: string) => void
}) {
  const [now] = useState(() => Date.now())
  const { data: projects } = useProjects()
  const projectName = (id: string) => projects?.find((p) => p.id === id)?.name ?? id
  return (
    <div className="wb-browser-sheet" role="dialog" aria-label="Open pages">
      <div className="wb-browser-sheet-head">
        <b className="wb-grow">Pages</b>
        <button className="wb-btn" aria-label="Back to the page" onClick={onClose}>
          <X size={18} />
        </button>
      </div>
      <NewPage onOpen={onOpen} autoFocus={false} />
      <div className="wb-scroll wb-grow">
        {tabs.map((t) => {
          const chip = agentChip(t.agent, now, 5 * 60_000)
          const by = openedByText(t.openedBy)
          return (
            <div key={t.id} className={`wb-browser-mrow${t.id === current ? ' current' : ''}`}>
              <button className="wb-browser-mrow-main" onClick={() => onPick(t.id)}>
                <Globe size={16} className="wb-muted" />
                <span className="wb-grow" style={{ minWidth: 0 }}>
                  <span className="wb-ellipsis" style={{ display: 'block' }}>
                    {tabTitle(t)}
                  </span>
                  <span className="wb-xs wb-muted wb-ellipsis" style={{ display: 'block' }}>
                    {hostOf(t.url)}
                    {t.projectId && t.projectId !== projectId ? ` · ${projectName(t.projectId)}` : ''}
                  </span>
                  {(chip || by) && (
                    <span className="wb-xs wb-ellipsis wb-browser-mrow-by">
                      {chip && <Bot size={11} />}
                      {chip ?? by}
                    </span>
                  )}
                </span>
              </button>
              <button className="wb-btn" aria-label={`Close ${tabTitle(t)}`} onClick={() => void closeTab(t.id)}>
                <X size={16} />
              </button>
            </div>
          )
        })}
      </div>
    </div>
  )
}

function NewPage({ onOpen, autoFocus }: { onOpen: (url: string) => void; autoFocus: boolean }) {
  const [url, setUrl] = useState('')
  const input = useRef<HTMLInputElement>(null)
  useEffect(() => {
    if (autoFocus) input.current?.focus()
  }, [autoFocus])
  return (
    <form
      className="wb-row wb-browser-new"
      onSubmit={(e) => {
        e.preventDefault()
        if (url.trim()) onOpen(url.trim())
        setUrl('')
      }}
    >
      <Input
        ref={input}
        className="wb-grow"
        aria-label="Web address to open"
        placeholder="Open a page: example.com"
        inputMode="url"
        enterKeyHint="go"
        autoCapitalize="off"
        autoCorrect="off"
        spellCheck={false}
        value={url}
        onChange={(e) => setUrl(e.target.value)}
      />
      <Button icon={Plus} type="submit" disabled={!url.trim()}>
        Open
      </Button>
    </form>
  )
}
