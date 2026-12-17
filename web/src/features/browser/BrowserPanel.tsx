// Desktop panel `browser` `{tabId?, url?, projectId?}`: a page of Workbench's browser with its
// toolbar (back, forward, reload, the URL bar, the agent that used it last). Closing the panel
// closes the page (index.ts's `onPanelClosed`). A panel whose page went away on its own (idle,
// a browser restart, a Workbench restart) opens its last URL again while it is shown; one an
// agent or the page closed closes too.

import { useEffect, useRef, useState } from 'react'
import { ArrowLeft, ArrowRight, Bot, ExternalLink, Globe, KeyRound, RotateCw, X } from 'lucide-react'
import type { PanelProps } from '@/shell/types'
import { openPanel, toastError } from '@/shell/actions'
import { Button, EmptyState, IconButton, Input, Spinner } from '@/ui'
import { afterClose, agentChip, isWebUrl, openedByText, shortUrl, tabTitle } from './logic'
import { openFillMenu } from './FillMenu'
import { PageView, type PageViewHandle } from './PageView'
import { SigninsBanner } from './SigninsBanner'
import { navigate, openTab, useBrowser, useTab } from './store'
import type { BrowserTab, NavAction } from './types'

export interface BrowserParams {
  tabId?: string
  url?: string
  projectId?: string | null
}

export function BrowserPanel({ id, params, setParams, setTitle, close, visible }: PanelProps<BrowserParams>) {
  const tab = useTab(params.tabId)
  const loaded = useBrowser((s) => s.loaded)
  const reason = useBrowser((s) => (params.tabId ? (s.closed[params.tabId] ?? null) : null))
  const [opening, setOpening] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const reopened = useRef(0)
  const view = useRef<PageViewHandle>(null)
  const urlInput = useRef<HTMLInputElement>(null)

  const open = (url: string) => {
    setOpening(true)
    setFailed(null)
    openTab(url, params.projectId ?? null)
      .then((t) => {
        if (params.tabId) setParams({ ...params, tabId: t.id, url: t.url })
        else {
          // A panel opened with a URL only (Open Web Page…, an app panel): it becomes the page's own
          // panel, `browser:<id>`, so an agent opening the same page finds it.
          openPanel({ kind: 'browser', id: `browser:${t.id}`, title: tabTitle(t), params: { tabId: t.id, url: t.url, projectId: t.projectId }, position: 'active' })
          close()
        }
      })
      .catch((e) => setFailed(e instanceof Error ? e.message : String(e)))
      .finally(() => setOpening(false))
  }

  // A panel with a URL and no page yet opens one.
  useEffect(() => {
    if (!params.tabId && params.url && visible && !opening && !failed) open(params.url)
  }, [params.tabId, params.url, visible]) // eslint-disable-line react-hooks/exhaustive-deps

  // The page went away.
  const gone = !!params.tabId && loaded && !tab
  const after = gone ? afterClose(reason, reopened.current) : null
  useEffect(() => {
    if (!after) return
    if (after.close) close()
    else if (after.reopen && visible && params.url && !opening && !failed) {
      reopened.current += 1
      open(params.url)
    }
  }, [gone, reason, visible]) // eslint-disable-line react-hooks/exhaustive-deps

  // The panel keeps the page's URL (to open it again) and its title.
  useEffect(() => {
    if (!tab) return
    setTitle(tabTitle(tab))
    if (isWebUrl(tab.url) && tab.url !== params.url) setParams({ ...params, url: tab.url })
  }, [tab?.title, tab?.url]) // eslint-disable-line react-hooks/exhaustive-deps

  const nav = (to: { url: string } | { action: NavAction }) => {
    if (!tab) return
    navigate(tab.id, to).catch((e) => toastError(e))
    if ('url' in to) view.current?.focus()
  }

  if (!params.tabId || gone) {
    const url = params.url
    if (failed)
      return (
        <EmptyState icon={Globe} title="The page did not open" action={url && <Button onClick={() => open(url)}>Try again</Button>}>
          {failed}
        </EmptyState>
      )
    if (opening || (after?.reopen && visible))
      return (
        <EmptyState icon={Globe} title={url ? `Opening ${shortUrl(url)}…` : 'Opening…'}>
          <Spinner />
        </EmptyState>
      )
    return (
      <EmptyState icon={Globe} title={after?.message ?? 'No page'} action={url && <Button onClick={() => open(url)}>Open it again</Button>}>
        {url ? shortUrl(url) : undefined}
      </EmptyState>
    )
  }

  return (
    <div className="wb-fill wb-browser-panel" data-panel={id}>
      <Toolbar tab={tab} nav={nav} urlInput={urlInput} />
      <SigninsBanner />
      <div className="wb-browser-body">
        <PageView ref={view} tabId={params.tabId} live={visible} onUrlKey={() => urlInput.current?.select()} />
      </div>
    </div>
  )
}

function Toolbar({ tab, nav, urlInput }: { tab: BrowserTab | null; nav: (to: { url: string } | { action: NavAction }) => void; urlInput: React.RefObject<HTMLInputElement | null> }) {
  const [editing, setEditing] = useState<string | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const chip = agentChip(tab?.agent ?? null, now)
  useEffect(() => {
    if (!tab?.agent) return
    const t = window.setInterval(() => setNow(Date.now()), 5000)
    setNow(Date.now())
    return () => window.clearInterval(t)
  }, [tab?.agent])
  const opener = tab ? openedByText(tab.openedBy) : null
  return (
    <div className="wb-toolbar wb-browser-bar">
      <IconButton icon={ArrowLeft} label="Back (Alt+←)" disabled={!tab?.canGoBack} onClick={() => nav({ action: 'back' })} />
      <IconButton icon={ArrowRight} label="Forward (Alt+→)" disabled={!tab?.canGoForward} onClick={() => nav({ action: 'forward' })} />
      {tab?.loading ? (
        <IconButton icon={X} label="Stop loading" onClick={() => nav({ action: 'stop' })} />
      ) : (
        <IconButton icon={RotateCw} label="Reload (F5)" onClick={() => nav({ action: 'reload' })} />
      )}
      <form
        className="wb-grow wb-row"
        onSubmit={(e) => {
          e.preventDefault()
          const url = (editing ?? '').trim()
          if (url) nav({ url })
          setEditing(null)
          urlInput.current?.blur()
        }}
      >
        <Input
          ref={urlInput}
          small
          className="wb-browser-url"
          aria-label="Address"
          spellCheck={false}
          placeholder="Search or type a URL"
          value={editing ?? (tab ? (tab.error && tab.url === 'about:blank' ? '' : shortUrl(tab.url)) : '')}
          onFocus={(e) => {
            setEditing(tab?.url ?? '')
            requestAnimationFrame(() => e.target.select())
          }}
          onBlur={() => setEditing(null)}
          onChange={(e) => setEditing(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Escape') {
              setEditing(null)
              e.currentTarget.blur()
            }
          }}
        />
      </form>
      {tab?.error && (
        <span className="wb-browser-chip danger" title={`Chrome could not load the page: ${tab.error}`}>
          {tab.error.replace(/^net::/, '')}
        </span>
      )}
      {chip && (
        <span className="wb-browser-chip accent" title="An agent session is using this page">
          <Bot size={12} />
          {chip}
        </span>
      )}
      {!chip && opener && (
        <span className="wb-browser-chip" title={opener}>
          {opener}
        </span>
      )}
      <IconButton
        icon={KeyRound}
        label="Fill in a saved login or address"
        disabled={!tab || !isWebUrl(tab.url)}
        onClick={(e) => tab && void openFillMenu(e.currentTarget, tab.id)}
      />
      <IconButton
        icon={ExternalLink}
        label="Open in your own browser"
        disabled={!tab || !isWebUrl(tab.url)}
        onClick={() => tab && window.open(tab.url, '_blank', 'noopener,noreferrer')}
      />
    </div>
  )
}
