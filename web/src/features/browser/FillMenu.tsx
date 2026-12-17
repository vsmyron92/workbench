// A page's key button: fill a login or address saved in the user's Chrome into the page. The
// menu lists the logins saved for the page's site and the addresses (names only); the server
// decrypts the password and puts it into the page itself, so it never reaches this client. Also
// the card an agent's request to fill shows over the page (`AskCard`), and the dialogs the menu
// opens: turning filling on, and searching every saved login.

import { useEffect, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Bot, KeyRound, MapPin, Search, Settings } from 'lucide-react'
import { create } from 'zustand'
import { api } from '@/api/client'
import { openSettings, toast, toastError } from '@/shell/actions'
import { Button, Input, Modal, showMenuAt, Spinner, type MenuEntry } from '@/ui'
import { fillEntries } from './logic'
import { fillPage, getFillMenu, searchLogins, type FillBody } from './store'
import type { BrowserTab, SavedLogin } from './types'

type Dialog = { kind: 'off'; tabId: string } | { kind: 'search'; tabId: string; site: string; origin: string | null }

const useFillDialog = create<{ open: Dialog | null }>(() => ({ open: null }))

async function fill(tabId: string, body: FillBody) {
  try {
    const r = await fillPage(tabId, body)
    if (r.message) toast('success', r.message)
  } catch (e) {
    toastError(e, 'Nothing was filled')
  }
}

/** Open the key menu of page `tabId` under `anchor`. */
export async function openFillMenu(anchor: HTMLElement, tabId: string) {
  let menu
  try {
    menu = await getFillMenu(tabId)
  } catch (e) {
    toastError(e, 'Could not read the saved logins')
    return
  }
  if (!menu.enabled) {
    useFillDialog.setState({ open: { kind: 'off', tabId } })
    return
  }
  const origin = menu.origin ?? null
  const items: MenuEntry[] = fillEntries(menu).map((e): MenuEntry => {
    if (e === 'separator') return 'separator'
    switch (e.kind) {
      case 'login':
        return { label: e.label, icon: KeyRound, run: () => void fill(tabId, { login: e.id, origin }) }
      case 'address':
        return { label: e.label, icon: MapPin, run: () => void fill(tabId, { address: e.id, origin }) }
      case 'search':
        return { label: e.label, icon: Search, run: () => useFillDialog.setState({ open: { kind: 'search', tabId, site: menu.site ?? '', origin } }) }
      case 'settings':
        return { label: e.label, icon: Settings, run: () => openSettings('browser') }
      default:
        return { label: e.label, disabled: true, run: () => {} }
    }
  })
  showMenuAt(anchor, items)
}

/** The dialogs the key menu opens. Mounted once (BrowserProvider). */
export function FillDialogs() {
  const open = useFillDialog((s) => s.open)
  const close = () => useFillDialog.setState({ open: null })
  if (!open) return null
  return open.kind === 'off' ? <TurnOn onClose={close} /> : <OtherLogins dialog={open} onClose={close} />
}

function TurnOn({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient()
  const [busy, setBusy] = useState(false)
  const turnOn = async () => {
    setBusy(true)
    try {
      await api.patch('/api/settings', { patch: { browser: { autofill: true } } })
      void qc.invalidateQueries({ queryKey: ['browser'] })
      void qc.invalidateQueries({ queryKey: ['platform'] })
      toast('success', 'Filling from Chrome is on: choose the key again to fill this page.')
      onClose()
    } catch (e) {
      toastError(e, 'Could not turn it on')
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal
      title="Fill in from your Chrome"
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Not now</Button>
          <Button variant="primary" icon={KeyRound} loading={busy} onClick={() => void turnOn()}>
            Turn on
          </Button>
        </>
      }
    >
      <p>
        Workbench can fill the passwords and addresses saved in your Chrome profile into its pages. It reads them from the profile when you fill a
        form and puts them into the page itself: a password never shows here, and never reaches an agent.
      </p>
      <p className="wb-muted">Agents can ask to fill one too, and you allow each time. Settings › Browser changes that and the profile.</p>
    </Modal>
  )
}

function OtherLogins({ dialog, onClose }: { dialog: Extract<Dialog, { kind: 'search' }>; onClose: () => void }) {
  const [q, setQ] = useState('')
  const [list, setList] = useState<SavedLogin[] | null>(null)
  useEffect(() => {
    let live = true
    const t = window.setTimeout(() => {
      searchLogins(q)
        .then((l) => live && setList(l))
        .catch((e) => {
          if (live) setList([])
          toastError(e, 'Could not search the saved logins')
        })
    }, 200)
    return () => {
      live = false
      window.clearTimeout(t)
    }
  }, [q])
  return (
    <Modal title="Fill in another saved login" onClose={onClose}>
      <p className="wb-small wb-muted">
        For a sign-in shared by several sites. The login you choose is filled into {dialog.site || 'this page'}, not into the site it was saved for.
      </p>
      <Input autoFocus placeholder="Site or username" aria-label="Search saved logins" value={q} onChange={(e) => setQ(e.target.value)} />
      <div className="wb-browser-logins">
        {list === null ? (
          <Spinner />
        ) : list.length === 0 ? (
          <div className="wb-small wb-muted">No saved login matches.</div>
        ) : (
          list.map((l) => (
            <button
              key={l.id}
              className="wb-browser-login"
              onClick={() => {
                onClose()
                void fill(dialog.tabId, { login: l.id, origin: dialog.origin })
              }}
            >
              <KeyRound size={14} />
              <span className="wb-grow">{l.username || '(no username)'}</span>
              <span className="wb-muted wb-small">{l.site}</span>
            </button>
          ))
        )}
      </div>
    </Modal>
  )
}

/** An agent's request to fill the page, over it: the user allows it and chooses which one. */
export function AskCard({ tab }: { tab: BrowserTab }) {
  const a = tab.ask!
  const [choice, setChoice] = useState(a.choices[0]?.id ?? '')
  const [busy, setBusy] = useState(false)
  const who = a.agent || 'An agent'
  const answer = async (deny: boolean) => {
    setBusy(true)
    try {
      await fillPage(tab.id, deny ? { ask: a.id, deny: true } : a.kind === 'login' ? { ask: a.id, login: choice } : { ask: a.id, address: choice })
    } catch (e) {
      toastError(e, 'Nothing was filled')
    } finally {
      setBusy(false)
    }
  }
  const Icon = a.kind === 'login' ? KeyRound : MapPin
  return (
    <div className="wb-browser-veil dim">
      <form
        className="wb-browser-dialog"
        role="alertdialog"
        aria-label={`${who} asks to fill the page`}
        onSubmit={(e) => {
          e.preventDefault()
          void answer(false)
        }}
      >
        <div className="wb-small wb-muted wb-row">
          <Bot size={13} />
          {who}
        </div>
        <div className="wb-browser-dialog-text">
          {a.kind === 'login'
            ? `asks to sign in to ${a.site} with a password saved in your Chrome.`
            : `asks to fill the form on ${a.site} with an address saved in your Chrome.`}
        </div>
        <div className="wb-browser-choices" role="radiogroup">
          {a.choices.map((c) => (
            <label key={c.id} className="wb-browser-choice">
              <input type="radio" name={`ask-${a.id}`} checked={choice === c.id} onChange={() => setChoice(c.id)} />
              <Icon size={14} />
              <span>{c.label}</span>
            </label>
          ))}
        </div>
        <div className="wb-small wb-muted">
          {a.kind === 'login' ? 'The agent never sees the password.' : 'The agent can read what is filled into the form.'}
        </div>
        <div className="wb-row" style={{ justifyContent: 'flex-end' }}>
          <Button type="button" disabled={busy} onClick={() => void answer(true)}>
            Don’t fill
          </Button>
          <Button variant="primary" type="submit" autoFocus loading={busy} disabled={!choice}>
            Fill
          </Button>
        </div>
      </form>
    </div>
  )
}
