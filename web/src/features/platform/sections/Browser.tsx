// Settings › Browser: Workbench's browser (`[browser]` of config.toml): whether it runs, and whose
// sign-ins its pages have: its own profile, or a copy of a profile of the Chrome on this machine.
// A change restarts the browser; its open pages open again by themselves.

import { useMemo, useState } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import { Power, RotateCcw, Save } from 'lucide-react'
import { toast, toastError } from '@/shell/actions'
import { Button, Checkbox, ErrorBox, Loading, Select } from '@/ui'
import { patchSettings, pk, reportApply, stopBrowser, useAutofillSummary, useBrowserStatus, useSettings } from '../api'
import { Group, Note, Page, Row, Segmented, useDraft } from '../common'

type Signins = 'own' | 'chrome'

type AgentFill = 'ask' | 'always' | 'never'

interface Draft {
  enabled: boolean
  signins: Signins
  profile: string
  autofill: boolean
  agents: AgentFill
}

const SIGNINS: { value: Signins; label: string }[] = [
  { value: 'own', label: 'Its own' },
  { value: 'chrome', label: 'Your Chrome’s' },
]

const AGENTS: { value: AgentFill; label: string }[] = [
  { value: 'ask', label: 'Ask me each time' },
  { value: 'always', label: 'Always' },
  { value: 'never', label: 'Never' },
]

const AGENT_HINTS: Record<AgentFill, string> = {
  ask: 'An agent’s request shows over the page: you choose the login or address, or refuse. The agent never sees a password.',
  always: 'Agents fill a login saved for the page’s own site, or an address, without asking. They never see a password, but they can sign in as you.',
  never: 'Only you fill pages from Chrome.',
}

export function BrowserSection() {
  const settings = useSettings()
  const status = useBrowserStatus()
  const qc = useQueryClient()
  const cfg = settings.data?.config.browser ?? null
  const s = status.data
  // One object per saved value: `useDraft` takes a new object for a new saved value.
  const ready = !!settings.data && !!s
  const enabled = cfg?.enabled !== false
  const signins: Signins = cfg?.signins ?? 'own'
  const profile = cfg?.chrome_profile ?? s?.chromeProfile ?? s?.profiles[0]?.dir ?? 'Default'
  const autofill = cfg?.autofill === true
  const agents: AgentFill = cfg?.agent_autofill ?? 'ask'
  const saved = useMemo<Draft | undefined>(
    () => (ready ? { enabled, signins, profile, autofill, agents } : undefined),
    [ready, enabled, signins, profile, autofill, agents],
  )
  const summary = useAutofillSummary(autofill)
  const { draft, setDraft, dirty, reset } = useDraft<Draft>(saved)
  const [busy, setBusy] = useState(false)

  const save = async () => {
    if (!draft) return
    setBusy(true)
    try {
      reportApply(
        await patchSettings(
          {
            browser: {
              enabled: draft.enabled ? null : false,
              signins: draft.signins,
              chrome_profile: draft.signins === 'chrome' || draft.autofill ? draft.profile : (cfg?.chrome_profile ?? null),
              autofill: draft.autofill ? true : null,
              agent_autofill: draft.agents === 'ask' ? null : draft.agents,
            },
          },
          settings.data?.hash,
        ),
        'Browser settings saved',
      )
      void qc.invalidateQueries({ queryKey: pk.browser })
    } catch (e) {
      toastError(e, 'Could not save')
    } finally {
      setBusy(false)
    }
  }

  const stop = async () => {
    try {
      await stopBrowser()
      toast('success', 'The browser stopped. It starts again when a page is opened.')
      void qc.invalidateQueries({ queryKey: pk.browser })
    } catch (e) {
      toastError(e, 'Could not stop the browser')
    }
  }

  const error = settings.error ?? status.error
  const chromeName = s?.profileSource ?? 'Chrome'
  return (
    <Page
      title="Browser"
      description="Workbench’s browser opens web pages as tabs beside your sessions. A Chrome on this machine draws them, so every site works, also those that refuse to be shown in a frame, on the phone too. Agents can open, read and use the same pages while you watch and take over."
      actions={
        <>
          <Button icon={RotateCcw} disabled={!dirty || busy} onClick={reset}>
            Revert
          </Button>
          <Button variant="primary" icon={Save} disabled={!dirty} loading={busy} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      {error ? (
        <div style={{ padding: 10 }}>
          <ErrorBox error={error} onRetry={() => void (settings.refetch(), status.refetch())} />
        </div>
      ) : !draft || !s ? (
        <Loading />
      ) : (
        <>
          {s.unsupported && <Note tone="warning">{s.unsupported}</Note>}
          {!s.unsupported && !s.browsers.length && (
            <Note tone="warning">No Chrome, Chromium, Brave or Edge is installed on this machine. Install one of them, then open a page again.</Note>
          )}
          <Group title="Browser">
            <Row label="Web pages" hint="Off: pages open in an app panel only, and agents have no browser.">
              <Checkbox checked={draft.enabled} onChange={(enabled) => setDraft({ ...draft, enabled })}>
                Open web pages in Workbench’s browser
              </Checkbox>
            </Row>
            <Row label="Program">
              <span className="wb-small wb-muted">
                {s.program ?? (s.browsers[0] ? `${s.browsers[0].name} (${s.browsers[0].program})` : 'none found')}
              </span>
            </Row>
          </Group>
          <Group title="Sign-ins">
            <Row
              label="Pages are signed in with"
              hint={
                draft.signins === 'chrome'
                  ? `Each time the browser starts, it takes a copy of the cookies and site data of a profile of ${chromeName} on this machine, so pages open signed in as you are there. Sign-ins made in Workbench’s browser are not kept. Agents use these sign-ins too: they can act with your accounts.`
                  : 'Workbench’s browser keeps a profile of its own: sign in to sites in it once, and they stay signed in. Nothing is taken from your own browser.'
              }
            >
              <Segmented value={draft.signins} onChange={(signins) => setDraft({ ...draft, signins })} options={SIGNINS} />
            </Row>
            {(draft.signins === 'chrome' || draft.autofill) && (
              <Row
                label="Chrome profile"
                hint={s.profiles.length ? 'Sign-ins and saved logins come from this profile.' : `${chromeName} has no profiles on this machine yet.`}
              >
                <Select aria-label="Chrome profile" value={draft.profile} onChange={(e) => setDraft({ ...draft, profile: e.target.value })}>
                  {s.profiles.map((p) => (
                    <option key={p.dir} value={p.dir}>
                      {p.name}
                      {p.signedIn ? ' (signed in)' : ''}
                    </option>
                  ))}
                </Select>
              </Row>
            )}
          </Group>
          <Group title="Fill in from Chrome">
            <Row
              label="Saved logins and addresses"
              hint={`The key button of a page fills in the passwords and addresses saved in a profile of ${chromeName} on this machine. Workbench reads them from the profile when you fill a form and puts them into the page itself: a password never shows in Workbench and never reaches an agent. Nothing is copied or written back.`}
            >
              <Checkbox checked={draft.autofill} onChange={(on) => setDraft({ ...draft, autofill: on })}>
                Fill pages with what your Chrome saved
              </Checkbox>
            </Row>
            {draft.autofill && (
              <Row label="Agents may fill them" hint={AGENT_HINTS[draft.agents]}>
                <Segmented value={draft.agents} onChange={(agents) => setDraft({ ...draft, agents })} options={AGENTS} />
              </Row>
            )}
            {autofill && (
              <Row label="Found">
                <span className="wb-small">
                  {summary.isLoading
                    ? 'Reading the profile…'
                    : summary.data?.error
                      ? ''
                      : summary.data
                        ? `${summary.data.logins ?? 0} saved ${summary.data.logins === 1 ? 'login' : 'logins'} and ${summary.data.addresses ?? 0} ${
                            summary.data.addresses === 1 ? 'address' : 'addresses'
                          } in the profile ${summary.data.profile ?? ''}${summary.data.readable ? '; passwords can be filled.' : '.'}`
                        : ''}
                </span>
              </Row>
            )}
            {autofill && summary.data?.error && <Note tone="warning">{summary.data.error}</Note>}
          </Group>
          <Group
            title="Now"
            actions={
              s.running && (
                <Button icon={Power} size="small" onClick={() => void stop()}>
                  Stop
                </Button>
              )
            }
          >
            <Row label="State">
              <span className="wb-small">
                {s.running
                  ? `${s.running.name} ${s.running.version} runs with ${s.running.tabs} ${s.running.tabs === 1 ? 'page' : 'pages'}, ${
                      s.running.signins === 'chrome' ? `signed in as the ${s.running.profile ?? 'Chrome'} profile` : 'with its own sign-ins'
                    }.`
                  : 'Not running. It starts when a page is opened and stops a few minutes after the last one is closed.'}
              </span>
            </Row>
            {s.running?.note && <Note tone="warning">{s.running.note}</Note>}
            {s.error && <Note tone="warning">{s.error}</Note>}
          </Group>
        </>
      )}
    </Page>
  )
}
