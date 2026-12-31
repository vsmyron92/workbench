// 'workspace.home' panel: the cards of a scope (the project, Home, the Sandbox, or all of them)
// as a grid of tiles, pinned ones first and the rest by category, with search and
// the archive; or that scope's trash.

import { useEffect, useRef, useState, type DragEvent, type ReactNode } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Archive, LayoutGrid, Pin, Plus, RotateCcw, Search, Trash2, X } from 'lucide-react'
import { useProjects } from '@/api/queries'
import type { PanelProps } from '@/shell/types'
import { useUi } from '@/state/store'
import { Button, EmptyState, ErrorBox, IconButton, Loading, StatusDot, showMenu } from '@/ui'
import { type WorkspaceCard, useCards, useScopes, useTrash } from './api'
import { cardMenu, dragHasPayload, dropOnCard, openCard, resetSandbox } from './actions'
import { ALL, categoryLabel, groupCards, HOME, isProjectless, relativeDay, SANDBOX, statusTone, visibleCards } from './logic'
import { CardThumb, CategoryIcon, KindIcon } from './parts'
import { useWsPrefs, useWsUi } from './store'
import { TrashView } from './TrashView'

export interface HomeParams {
  scope?: string
  view?: 'trash'
}

const plural = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`

// ---------------------------------------------------------------- tile

export function CardTile({ card, showScope }: { card: WorkspaceCard; showScope?: boolean }) {
  const qc = useQueryClient()
  const [dropping, setDropping] = useState(false)
  const kinds = [...new Set(card.steps.map((s) => s.kind))].slice(0, 4)
  const open = () => openCard(card.scope, card.id, card.title)
  const accept = (e: DragEvent) => {
    if (!dragHasPayload(e.dataTransfer)) return
    e.preventDefault()
    e.dataTransfer.dropEffect = 'copy'
    setDropping(true)
  }
  const cls = ['ws-tile', card.pinned && 'pinned', card.archived && 'archived', dropping && 'drop'].filter(Boolean).join(' ')
  return (
    <div
      className={cls}
      role="button"
      tabIndex={0}
      title={card.description || card.title}
      onClick={open}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget || (e.key !== 'Enter' && e.key !== ' ')) return
        e.preventDefault()
        open()
      }}
      onContextMenu={(e) => showMenu(e, cardMenu(qc, card))}
      onDragEnter={accept}
      onDragOver={accept}
      onDragLeave={(e) => {
        // Moving onto a child of the tile is not leaving it.
        if (!e.currentTarget.contains(e.relatedTarget as Node | null)) setDropping(false)
      }}
      onDrop={(e) => {
        e.preventDefault()
        setDropping(false)
        void dropOnCard(qc, card, e.dataTransfer)
      }}
    >
      <CardThumb card={card} className="ws-tile-thumb" />
      <div className="ws-tile-body">
        <div className="ws-tile-chips">
          <span className="ws-chip">
            <CategoryIcon category={card.category} size={11} />
            {categoryLabel(card.category)}
          </span>
          {card.pinned && (
            <span className="ws-chip accent">
              <Pin size={10} />
              pinned
            </span>
          )}
          {card.origin === 'repo' && (
            <span className="ws-chip" title="From the project's own workspace/workspace.json">
              repo
            </span>
          )}
          <span className="spacer" />
          <StatusDot tone={card.archived ? 'muted' : statusTone(card.status)} title={card.archived ? 'archived' : card.status} />
        </div>
        <div className="ws-tile-title">{card.title}</div>
        {card.description && <div className="ws-tile-desc">{card.description}</div>}
        <div className="ws-tile-foot">
          {kinds.length > 0 && (
            <span className="ws-tile-kinds">
              {kinds.map((k) => (
                <KindIcon key={k} kind={k} size={12} />
              ))}
            </span>
          )}
          <span>{plural(card.steps.length, 'step')}</span>
          {card.touchedAt > 0 && (
            <>
              <span>·</span>
              <span title={new Date(card.touchedAt).toLocaleString()}>{relativeDay(card.touchedAt)}</span>
            </>
          )}
          {showScope && (
            <>
              <span>·</span>
              <span className="wb-ellipsis">{card.scopeName}</span>
            </>
          )}
        </div>
      </div>
    </div>
  )
}

function TileSection({ icon, title, cards, showScope }: { icon: ReactNode; title: string; cards: WorkspaceCard[]; showScope: boolean }) {
  return (
    <section className="ws-section">
      <div className="ws-section-head">
        {icon}
        <span className="ws-section-title">{title}</span>
        <span className="ws-section-count">{cards.length}</span>
      </div>
      <div className="ws-grid">
        {cards.map((c) => (
          <CardTile key={`${c.scope}:${c.id}`} card={c} showScope={showScope} />
        ))}
      </div>
    </section>
  )
}

// ---------------------------------------------------------------- panel

/** Whether `/` pressed with this focus and target should go to the panel's search box. */
function slashIsOurs(e: KeyboardEvent, panel: HTMLElement | null): boolean {
  if (e.key !== '/' || e.ctrlKey || e.metaKey || e.altKey || e.defaultPrevented || !panel) return false
  // Focus elsewhere in the window (another panel, a tool window) is not ours; nothing
  // focused, or focus on something that holds this panel, is.
  const focused = document.activeElement
  if (focused && focused !== document.body && !panel.contains(focused) && !focused.contains(panel)) return false
  const target = e.target instanceof HTMLElement ? e.target : null
  if (!target) return true
  if (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName)) return false
  return !target.closest('.xterm, .monaco-editor')
}

export function HomePanel({ params, setParams, setTitle, active }: PanelProps<HomeParams>) {
  const qc = useQueryClient()
  const projectId = useUi((s) => s.projectId)
  const scope = params.scope || projectId || HOME
  const inTrash = params.view === 'trash'
  const { data, error, isLoading, refetch } = useCards(scope)
  const { data: trash } = useTrash(scope)
  const { data: projects } = useProjects()
  const { data: scopeList } = useScopes()
  const showArchived = useWsPrefs((s) => s.showArchived)
  const setShowArchived = useWsPrefs((s) => s.setShowArchived)
  const [query, setQuery] = useState('')
  const panelRef = useRef<HTMLDivElement>(null)
  const searchRef = useRef<HTMLInputElement>(null)

  useEffect(() => {
    setTitle('Workspace')
    // Once, on mount.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  useEffect(() => {
    if (!active) return
    const onKey = (e: KeyboardEvent) => {
      if (!slashIsOurs(e, panelRef.current)) return
      e.preventDefault()
      searchRef.current?.focus()
      searchRef.current?.select()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [active])

  // The scope switcher: this project, the project shown if it is another one, Home, the Sandbox, All.
  const nameOf = (id: string) => projects?.find((p) => p.id === id)?.name ?? id
  const scopes: { id: string; label: string }[] = []
  if (projectId) scopes.push({ id: projectId, label: nameOf(projectId) })
  if (scope !== projectId && !isProjectless(scope) && scope !== ALL) scopes.push({ id: scope, label: nameOf(scope) })
  scopes.push({ id: HOME, label: 'Home' }, { id: SANDBOX, label: 'Sandbox' }, { id: ALL, label: 'All' })

  const cards = data?.cards ?? []
  const searching = query.trim() !== ''
  const visible = visibleCards(cards, query, showArchived)
  const { pinned, groups } = groupCards(visible, searching || showArchived)
  const archivedCount = cards.filter((c) => c.archived).length
  const activeCount = cards.filter((c) => !c.archived && c.status === 'active').length
  const categoryCount = new Set(cards.map((c) => c.category || 'other')).size
  const trashCount = trash?.items.length ?? 0
  const showScope = scope === ALL
  const newCard = () => useWsUi.getState().openNewCard(scope === ALL ? projectId ?? HOME : scope)

  // A project without cards of its own: Home's (the examples, cards tied to no project) are one click away.
  const homeCards = !isProjectless(scope) && scope !== ALL ? (scopeList?.find((s) => s.id === HOME)?.active ?? 0) : 0

  let body: ReactNode
  if (inTrash) {
    body = <TrashView scope={scope} query={query} />
  } else if (error) {
    body = <ErrorBox error={error} onRetry={() => void refetch()} />
  } else if (isLoading) {
    body = <Loading label="Loading cards…" />
  } else {
    body = (
      <>
        <div className="ws-home-sub">
          <b>{activeCount.toLocaleString()}</b> active · <b>{cards.length.toLocaleString()}</b> {cards.length === 1 ? 'card' : 'cards'} ·{' '}
          <b>{categoryCount.toLocaleString()}</b> {categoryCount === 1 ? 'category' : 'categories'}
          {searching && (
            <span>
              {' '}
              · {plural(visible.length, 'match', 'matches')} for “{query.trim()}”, archive included
            </span>
          )}
        </div>
        {data?.warnings.map((w, i) => (
          <div key={i} className="ws-warning">
            {w}
          </div>
        ))}
        {visible.length === 0 ? (
          searching ? (
            <EmptyState icon={Search} title="No cards match">
              The search looks through titles, descriptions, categories and ids, archived cards included.
            </EmptyState>
          ) : cards.length ? (
            <EmptyState
              icon={Archive}
              title="Every card here is archived"
              action={
                <Button size="small" icon={Archive} onClick={() => setShowArchived(true)}>
                  Show the archive
                </Button>
              }
            />
          ) : (
            <EmptyState
              icon={LayoutGrid}
              title="No cards yet"
              action={
                <>
                  <Button size="small" variant="primary" icon={Plus} onClick={newCard}>
                    New card
                  </Button>
                  {homeCards > 0 && (
                    <Button size="small" icon={LayoutGrid} onClick={() => setParams({ ...params, scope: HOME })}>
                      Show Home’s {plural(homeCards, 'card')}
                    </Button>
                  )}
                </>
              }
            >
              Cards collect deliverables: reports, documents, image sets, 3D comparisons. Agents add them with the workspace_create_card tool, and files
              dropped from the project tree onto a card become its steps.
            </EmptyState>
          )
        ) : (
          <>
            {pinned.length > 0 && <TileSection icon={<Pin size={13} />} title="Pinned" cards={pinned} showScope={showScope} />}
            {groups.map((g) => (
              <TileSection
                key={g.key}
                icon={g.key === '__date' ? <Archive size={13} /> : <CategoryIcon category={g.key} size={13} />}
                title={g.label}
                cards={g.cards}
                showScope={showScope}
              />
            ))}
          </>
        )}
      </>
    )
  }

  return (
    <div className="wb-fill ws-home" ref={panelRef}>
      <div className="ws-home-bar">
        <span className="ws-home-title">
          <LayoutGrid size={16} />
          Workspace
        </span>
        <div className="ws-seg" role="tablist" aria-label="Scope">
          {scopes.map((s) => (
            <button
              key={s.id}
              type="button"
              role="tab"
              aria-selected={s.id === scope}
              className={s.id === scope ? 'active' : undefined}
              onClick={() => setParams({ ...params, scope: s.id })}
            >
              {s.label}
            </button>
          ))}
        </div>
        <label className="ws-search">
          <Search size={14} />
          <input
            ref={searchRef}
            value={query}
            placeholder={inTrash ? 'Search the trash (press /)' : 'Search cards (press /)'}
            aria-label={inTrash ? 'Search the trash' : 'Search cards'}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key !== 'Escape') return
              setQuery('')
              e.currentTarget.blur()
            }}
          />
          {query && (
            <IconButton
              icon={X}
              size="small"
              label="Clear the search"
              onClick={() => {
                setQuery('')
                searchRef.current?.focus()
              }}
            />
          )}
        </label>
        <span className="spacer" />
        {!inTrash && (
          <Button
            size="small"
            variant={showArchived ? 'primary' : 'default'}
            icon={Archive}
            aria-pressed={showArchived}
            title="Archived cards: archived by hand, or not touched for 7 days (pinned cards stay). Click to show or hide them."
            onClick={() => setShowArchived(!showArchived)}
          >
            Archive{archivedCount ? ` (${archivedCount.toLocaleString()})` : ''}
          </Button>
        )}
        <Button size="small" icon={inTrash ? LayoutGrid : Trash2} onClick={() => setParams({ ...params, view: inTrash ? undefined : 'trash' })}>
          {inTrash ? 'Cards' : `Trash${trashCount ? ` (${trashCount.toLocaleString()})` : ''}`}
        </Button>
        {scope === SANDBOX && !inTrash && (
          <Button size="small" icon={RotateCcw} onClick={() => void resetSandbox(qc)} title="Move every card to the trash and bring the guide card back">
            Reset
          </Button>
        )}
        <Button size="small" variant="primary" icon={Plus} onClick={newCard}>
          New card
        </Button>
      </div>
      <div className="wb-scroll ws-home-scroll">
        <div className="ws-home-inner">{body}</div>
      </div>
    </div>
  )
}

export default HomePanel
