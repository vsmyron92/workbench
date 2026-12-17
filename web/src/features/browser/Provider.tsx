// The browser slice's provider: keeps the list of pages current from the server's events,
// closes a page when its panel is closed, and holds the dialogs of a page's key menu. Like every
// provider it wraps the app, so it renders its children.

import { useEffect, type ReactNode } from 'react'
import { onPanelClosed } from '@/shell/actions'
import { FillDialogs } from './FillMenu'
import { closeTab, installBrowserEvents } from './store'

export function BrowserProvider({ children }: { children?: ReactNode }) {
  useEffect(() => installBrowserEvents(), [])
  useEffect(
    () =>
      onPanelClosed('browser', (p) => {
        if (typeof p.params.tabId === 'string') void closeTab(p.params.tabId)
      }),
    [],
  )
  return (
    <>
      {children}
      <FillDialogs />
    </>
  )
}
