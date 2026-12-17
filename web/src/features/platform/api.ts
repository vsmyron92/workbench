// Queries and mutations for the platform slice's REST routes.

import { useQuery, useQueryClient } from '@tanstack/react-query'
import { api } from '@/api/client'
import { useEvent } from '@/api/events'
import type { TerminalInfo } from '@/api/types'
import { toast } from '@/shell/actions'
import { prependCapped, restartText } from './lib'
import type {
  ActivityEvent,
  ActivityFeed,
  ApplyResult,
  AutofillSummary,
  BrowserStatus,
  GlobalConfig,
  LocalModels,
  McpCall,
  McpOverview,
  ProjectSettings,
  PushInfo,
  RawConfig,
  RemoteInfo,
  SecretsInfo,
  SettingsInfo,
  SignInInfo,
  UpdateStatus,
  UsageInfo,
} from './types'

/** Every platform query lives under ['platform', …] so `settings.changed` can refresh them all. */
export const pk = {
  all: ['platform'] as const,
  settings: ['platform', 'settings'] as const,
  raw: ['platform', 'raw'] as const,
  secrets: ['platform', 'secrets'] as const,
  project: (id: string) => ['platform', 'project', id] as const,
  remote: ['platform', 'remote'] as const,
  mcp: (projectId: string | null) => ['platform', 'mcp', projectId ?? ''] as const,
  activity: ['platform-activity'] as const,
  push: ['platform', 'push'] as const,
  update: ['platform', 'update'] as const,
  usage: ['platform', 'usage'] as const,
  signin: ['platform', 'signin'] as const,
  browser: ['platform', 'browser'] as const,
}

/** Which agent accounts are at their usage limit, and how full their windows are; `agent.usage` keeps it live. */
export function useAccountUsage() {
  const qc = useQueryClient()
  useEvent('agent.usage', () => void qc.invalidateQueries({ queryKey: pk.usage }))
  return useQuery({ queryKey: pk.usage, queryFn: () => api.get<UsageInfo>('/api/agents/usage'), staleTime: 30_000, refetchInterval: 60_000 })
}

/** Say an account is at its limit until `until` (ms), or usable again (`null`). */
export function setAccountLimit(provider: string, until: number | null) {
  return api.put<unknown>(`/api/agents/usage/${encodeURIComponent(provider)}`, { limitedUntil: until })
}

/**
 * Whether each account's CLI is signed in, as it last said (the server reuses an answer for a few seconds).
 * A sign-in terminal that ends asks again at once, so the status turns when the login is done.
 */
export function useSignIns() {
  const qc = useQueryClient()
  // `terminal.exited` carries the terminal's record when its process ends (not `terminal.updated`).
  useEvent<TerminalInfo>('terminal.exited', (ev) => {
    if (ev.data?.meta?.signIn === true) void refreshSignIns(qc)
  })
  return useQuery({ queryKey: pk.signin, queryFn: () => api.get<SignInInfo>('/api/agents/signin'), staleTime: 20_000, refetchOnWindowFocus: true })
}

/** Ask every CLI again now, past the server's short memory. */
export async function refreshSignIns(qc: ReturnType<typeof useQueryClient>) {
  qc.setQueryData(pk.signin, await api.get<SignInInfo>('/api/agents/signin?refresh=1'))
}

/** Run the CLI's login for an account in a terminal (one that is already open is returned as it is). */
export function startSignIn(provider: string) {
  return api.post<TerminalInfo>(`/api/agents/signin/${encodeURIComponent(provider)}`, {})
}

/** What a model server of your own serves (or why it does not answer). */
export function probeLocalModels(server: string, url: string) {
  return api.post<LocalModels>('/api/agents/local-models', { server, url })
}

/** The running version, the latest release and an install's progress; `platform.update` keeps it live. */
export function useUpdate() {
  const qc = useQueryClient()
  useEvent<UpdateStatus>('platform.update', (ev) => qc.setQueryData(pk.update, ev.data))
  return useQuery({ queryKey: pk.update, queryFn: () => api.get<UpdateStatus>('/api/platform/update'), staleTime: 60_000 })
}

/** The VAPID key and the devices with push; `push.changed` keeps it fresh on every device. */
export function usePushInfo() {
  const qc = useQueryClient()
  useEvent('push.changed', () => void qc.invalidateQueries({ queryKey: pk.push }))
  return useQuery({ queryKey: pk.push, queryFn: () => api.get<PushInfo>('/api/push'), staleTime: 60_000 })
}

/** Workbench's browser: what is installed, whose sign-ins it has, whether it runs. */
export function useBrowserStatus() {
  const qc = useQueryClient()
  useEvent('browser.closed', () => void qc.invalidateQueries({ queryKey: pk.browser }))
  return useQuery({ queryKey: pk.browser, queryFn: () => api.get<BrowserStatus>('/api/browser'), refetchInterval: 15_000 })
}

/** Filling pages from Chrome: how many logins and addresses the profile has, and whether its
 * passwords can be read here. Asked only while it is on. */
export function useAutofillSummary(on: boolean) {
  return useQuery({ queryKey: [...pk.browser, 'autofill'], queryFn: () => api.get<AutofillSummary>('/api/browser/autofill'), enabled: on, staleTime: 30_000 })
}

export async function stopBrowser() {
  await api.post('/api/browser/stop')
}

export function useSettings() {
  return useQuery({ queryKey: pk.settings, queryFn: () => api.get<SettingsInfo>('/api/settings') })
}

export function useRawConfig() {
  return useQuery({ queryKey: pk.raw, queryFn: () => api.get<RawConfig>('/api/settings/raw'), staleTime: Infinity })
}

export function useSecrets() {
  return useQuery({ queryKey: pk.secrets, queryFn: () => api.get<SecretsInfo>('/api/settings/secrets') })
}

export function useProjectSettings(projectId: string | null) {
  return useQuery({
    queryKey: pk.project(projectId ?? ''),
    queryFn: () => api.get<ProjectSettings>(`/api/settings/projects/${encodeURIComponent(projectId ?? '')}`),
    enabled: !!projectId,
    staleTime: Infinity,
  })
}

export function useRemote(opts: { refetchInterval?: number } = {}) {
  return useQuery({
    queryKey: pk.remote,
    queryFn: () => api.get<RemoteInfo>('/api/platform/remote'),
    staleTime: 60_000,
    refetchInterval: opts.refetchInterval,
  })
}

export function useMcpOverview(projectId: string | null) {
  return useQuery({
    queryKey: pk.mcp(projectId),
    queryFn: () => api.get<McpOverview>('/api/platform/mcp-servers', { projectId }),
  })
}

/**
 * Recent MCP tool calls and notable events, kept live from `mcp.call` and
 * `platform.activity` events (the server keeps the last 500 of each).
 */
export function useActivityFeed() {
  const qc = useQueryClient()
  const q = useQuery({
    queryKey: pk.activity,
    queryFn: () => api.get<ActivityFeed>('/api/platform/activity'),
    staleTime: Infinity,
  })
  useEvent<McpCall>('mcp.call', (ev) =>
    qc.setQueryData<ActivityFeed>(pk.activity, (old) => (old ? { ...old, calls: prependCapped(old.calls, ev.data) } : old)),
  )
  useEvent<ActivityEvent>('platform.activity', (ev) =>
    qc.setQueryData<ActivityFeed>(pk.activity, (old) => (old ? { ...old, events: prependCapped(old.events, ev.data) } : old)),
  )
  useEvent('resync', () => qc.invalidateQueries({ queryKey: pk.activity }))
  return q
}

/** Toast what a save did (restart needed, warnings). */
export function reportApply(r: ApplyResult, what = 'Settings saved') {
  if (r.restartRequired.length) {
    toast('warning', `${what}. Restart Workbench to apply the new ${restartText(r.restartRequired)}.`, { timeout: 9000 })
  } else {
    toast('success', what)
  }
  if (r.warnings.length) {
    toast('warning', r.warnings.length === 1 ? r.warnings[0] : `${r.warnings.length} warnings`, {
      detail: r.warnings.length > 1 ? r.warnings.slice(0, 4).join('\n') : undefined,
      timeout: 9000,
    })
  }
}

type Patch = Partial<{ [K in keyof GlobalConfig]: GlobalConfig[K] | Partial<NonNullable<GlobalConfig[K]>> | null }>

/** Structured config change (keeps comments in config.toml). */
export async function patchSettings(patch: Patch, baseHash?: string): Promise<ApplyResult> {
  return api.patch<ApplyResult>('/api/settings', { patch, baseHash })
}
