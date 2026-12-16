// Feature slice: browser. Owned by the browser slice: see docs/ARCHITECTURE.md ("Browser").
// Web pages in Workbench's own browser (a headless Chrome on the server's machine), drawn live in
// a panel or the phone's Web tab: every site works, also those that refuse to be framed, and
// agents read and use the same pages (MCP `browser_*`) while the user watches and takes over.

import { lazy } from 'react'
import { Globe } from 'lucide-react'
import { unsupportedReason } from '@/api/health'
import { openPanel, promptDialog, toastError } from '@/shell/actions'
import type { FeatureModule } from '@/shell/types'
import { tabTitle } from './logic'
import { BrowserProvider } from './Provider'
import { openTab, useBrowser } from './store'
import './browser.css'

const BrowserPanel = lazy(() => import('./BrowserPanel').then((m) => ({ default: m.BrowserPanel })))
const MobileBrowser = lazy(() => import('./MobileBrowser').then((m) => ({ default: m.MobileBrowser })))

const available = () => unsupportedReason('browser') === null

/** Open `url` in a new page and show it. */
async function openWebPage(url: string, projectId: string | null) {
  try {
    const t = await openTab(url, projectId)
    openPanel({ kind: 'browser', id: `browser:${t.id}`, title: tabTitle(t), params: { tabId: t.id, url: t.url, projectId: t.projectId } })
  } catch (e) {
    toastError(e, 'Could not open the page')
  }
}

const feature: FeatureModule = {
  id: 'browser',
  panels: {
    // A page of Workbench's browser: `{tabId?, url?, projectId?}` (url alone opens a page).
    browser: { component: BrowserPanel, icon: Globe },
  },
  commands: (ctx) => {
    if (!available()) return []
    const tabs = useBrowser.getState().tabs
    return [
      {
        id: 'browser.open',
        title: 'Open Web Page…',
        group: 'Browser',
        icon: Globe,
        keywords: ['browser', 'url', 'web', 'site', 'chrome', 'tab'],
        run: async () => {
          const url = await promptDialog({ title: 'Open Web Page', label: 'Address', placeholder: 'https://example.com', initial: '' })
          if (url?.trim()) await openWebPage(url.trim(), ctx.projectId)
        },
      },
      ...tabs.slice(0, 20).map((t) => ({
        id: `browser.show.${t.id}`,
        title: `Show Web Page: ${tabTitle(t)}`,
        group: 'Browser',
        icon: Globe,
        keywords: ['browser', t.url],
        run: () => {
          openPanel({ kind: 'browser', id: `browser:${t.id}`, title: tabTitle(t), params: { tabId: t.id, url: t.url, projectId: t.projectId } })
        },
      })),
    ]
  },
  mobileTabs: [
    {
      id: 'web',
      title: 'Web',
      icon: Globe,
      order: 55,
      component: MobileBrowser,
      when: () => available(),
      // "Open" on an agent's page (ui.open), a page from the command palette: shown in the Web tab.
      openPanel: (p) => {
        if (p.kind !== 'browser') return false
        const { tabId, url, projectId } = p.params
        if (typeof tabId === 'string') useBrowser.getState().setMobileTab(tabId)
        else if (typeof url === 'string')
          void openTab(url, typeof projectId === 'string' ? projectId : null)
            .then((t) => useBrowser.getState().setMobileTab(t.id))
            .catch((e) => toastError(e, 'Could not open the page'))
        else return false
        return true
      },
    },
  ],
  providers: [BrowserProvider],
}

export default feature
