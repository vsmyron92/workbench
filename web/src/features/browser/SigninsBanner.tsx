// Over a page, until whose sign-ins the browser has is chosen (`[browser] signins` unset): offer
// the sign-ins of the Chrome on this machine, or keep the browser's own profile. The answer is
// saved in config.toml, so every device stops asking; Settings › Browser changes it later.

import { useState } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { KeyRound } from 'lucide-react'
import { api } from '@/api/client'
import { useEvent } from '@/api/events'
import { toastError } from '@/shell/actions'
import { Button } from '@/ui'
import type { BrowserStatus } from './types'

const KEY = ['browser', 'status'] as const

export function SigninsBanner() {
  const qc = useQueryClient()
  const q = useQuery({ queryKey: KEY, queryFn: () => api.get<BrowserStatus>('/api/browser'), staleTime: 60_000 })
  useEvent('settings.changed', () => void qc.invalidateQueries({ queryKey: KEY }))
  const [busy, setBusy] = useState(false)
  const s = q.data
  if (!s || s.signins !== null || !s.profiles.length) return null
  const profile = s.profiles.find((p) => p.dir === s.chromeProfile) ?? s.profiles[0]
  const choose = async (signins: 'own' | 'chrome') => {
    setBusy(true)
    try {
      await api.patch('/api/settings', { patch: { browser: { signins, chrome_profile: signins === 'chrome' ? profile.dir : null } } })
      await qc.invalidateQueries({ queryKey: KEY })
    } catch (e) {
      toastError(e, 'Could not save')
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="wb-browser-banner" role="note">
      <KeyRound size={14} className="wb-muted" />
      <span className="wb-grow">
        Open pages signed in as in {s.profileSource ?? 'Chrome'} (profile “{profile.name}”)? The browser then gets a copy of that profile’s cookies at each
        start, and agents act with those accounts too.
      </span>
      <Button size="small" variant="primary" disabled={busy} onClick={() => void choose('chrome')}>
        Use Chrome’s sign-ins
      </Button>
      <Button size="small" disabled={busy} onClick={() => void choose('own')}>
        Keep its own
      </Button>
    </div>
  )
}
