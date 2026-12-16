import { describe, expect, it } from 'vitest'
import {
  accountHomeError,
  accountHomeNote,
  memoryDirError,
  scopeUiOpen,
  accountIdError,
  accountKind,
  accountName,
  apiKeyError,
  apiModels,
  apiServiceHint,
  apiServiceUrl,
  apiUrlError,
  API_BY_KIND,
  suggestApiId,
  contextError,
  parseContext,
  fallbackCandidates,
  formatUntil,
  hasLogin,
  LOCAL_BY_KIND,
  localUrlError,
  moveItem,
  suggestLocalId,
  usageTone,
  desktopNotifiesHere,
  formatCountdown,
  formatMs,
  hostEntryError,
  hostOf,
  inConfigDir,
  makeSecretRef,
  panelIdFor,
  prependCapped,
  projectPathError,
  publicUrlError,
  restartImpact,
  restartText,
  secretRefFields,
  signInText,
  signInExpiry,
  suggestAccountId,
  timeline,
  updateFraction,
  updatePhaseText,
} from './lib'
import type { ActivityEvent, McpCall } from './types'

describe('desktopNotifiesHere', () => {
  it('leaves notifying to the server on its own computer, unless its OS has no desktop notifications', () => {
    for (const host of ['localhost', '127.0.0.1', '[::1]']) expect(desktopNotifiesHere(host, null)).toBe(true)
    // A Windows server: the browser on its computer notifies instead.
    expect(desktopNotifiesHere('127.0.0.1', 'Desktop notifications are not supported on Windows yet')).toBe(false)
    // Phones and other computers never see the server's desktop.
    expect(desktopNotifiesHere('workbench.example.ts.net', null)).toBe(false)
  })
})

describe('panelIdFor', () => {
  it('follows the documented id conventions', () => {
    expect(panelIdFor('editor', { projectId: 'shop', path: 'src/main.rs', line: 3 })).toBe('editor:shop:src/main.rs')
    expect(panelIdFor('editor', { projectId: null, path: '/tmp/x.png' })).toBe('editor::/tmp/x.png')
    expect(panelIdFor('terminal', { terminalId: 't1' })).toBe('terminal:t1')
    expect(panelIdFor('browser', { tabId: 'b12', url: 'https://x.y/', projectId: 'shop' })).toBe('browser:b12')
    expect(panelIdFor('browser', { url: 'https://x.y/' })).toBe('browser:new:https://x.y/')
    expect(panelIdFor('diff', { projectId: 'p', path: 'a.rs', mode: 'working' })).toBe('diff:p:working::a.rs')
    expect(panelIdFor('diff', { projectId: 'p', path: 'a.rs', mode: 'commit', sha: 'abc' })).toBe('diff:p:commit:abc:a.rs')
    expect(panelIdFor('diff', { projectId: 'p', path: 'a.rs', mode: 'compare', base: 'main', head: 'dev' })).toBe(
      'diff:p:compare:main..dev:a.rs',
    )
    expect(panelIdFor('mr', { projectId: 'p', iid: 12 })).toBe('mr:p:12')
    expect(panelIdFor('pipeline', { projectId: 'p', pipelineId: 99 })).toBe('pipeline:p:99')
    expect(panelIdFor('job', { projectId: 'p', jobId: 5 })).toBe('job:p:5')
    expect(panelIdFor('confluence', { pageId: '229492', mode: 'view' })).toBe('confluence:229492')
    expect(panelIdFor('jira', { key: 'HB-1' })).toBe('jira:HB-1')
    expect(panelIdFor('app', { projectId: 'p', env: 'staging', url: 'https://x' })).toBe('app:p:staging')
    expect(panelIdFor('app', { projectId: 'p', url: 'https://x' })).toBe('app:p:https://x')
    expect(panelIdFor('settings', { section: 'remote' })).toBe('settings')
    expect(panelIdFor('gitlog', { projectId: 'p', path: 'x' })).toBe('gitlog:p')
    expect(panelIdFor('gitlab.issue', { projectId: 'p', iid: 3 })).toBe('gitlab.issue:p:3')
    expect(panelIdFor('pr', { projectId: 'p', number: 7 })).toBe('pr:p:7')
    expect(panelIdFor('gh.issue', { projectId: 'p', number: 8 })).toBe('gh.issue:p:8')
    expect(panelIdFor('gh.run', { projectId: 'p', runId: 42 })).toBe('gh.run:p:42')
    expect(panelIdFor('gh.job', { projectId: 'p', jobId: 43 })).toBe('gh.job:p:43')
    expect(panelIdFor('workspace.home', { scope: 'home' })).toBe('workspace.home')
    expect(panelIdFor('card', { scope: 'p', cardId: 'c1', step: 2 })).toBe('card:p:c1')
  })

  it('is stable for unknown kinds regardless of key order', () => {
    expect(panelIdFor('custom', { b: 1, a: 2 })).toBe(panelIdFor('custom', { a: 2, b: 1 }))
    expect(panelIdFor('custom', {})).toBe('custom')
  })
})

describe('formatting', () => {
  it('counts down', () => {
    expect(formatCountdown(600_000)).toBe('10:00')
    expect(formatCountdown(61_001)).toBe('1:02')
    expect(formatCountdown(-5)).toBe('0:00')
  })
  it('formats durations', () => {
    expect(formatMs(87)).toBe('87 ms')
    expect(formatMs(1234)).toBe('1.2 s')
    expect(formatMs(42_000)).toBe('42 s')
    expect(formatMs(125_000)).toBe('2 m 5 s')
  })
  it('names restart keys', () => {
    expect(restartText(['server.bind', 'server.tls'])).toBe('bind address and TLS certificate')
  })
})

describe('validation', () => {
  it('checks allowed host entries', () => {
    expect(hostEntryError('box.tailnet.ts.net')).toBeNull()
    expect(hostEntryError('192.168.1.5:7777')).toBeNull()
    expect(hostEntryError('https://box')).not.toBeNull()
    expect(hostEntryError('box/path')).not.toBeNull()
    expect(hostEntryError('  ')).not.toBeNull()
  })
  it('checks public URLs', () => {
    expect(publicUrlError('')).toBeNull()
    expect(publicUrlError('https://box.tailnet.ts.net')).toBeNull()
    expect(publicUrlError('ftp://x')).not.toBeNull()
    expect(publicUrlError('https://u:p@x')).not.toBeNull()
    expect(publicUrlError('nope')).not.toBeNull()
    expect(hostOf('https://box.ts.net:8443/x')).toBe('box.ts.net:8443')
  })
  it('checks project paths as the server OS reads them', () => {
    for (const os of ['linux', undefined, 'windows']) {
      expect(projectPathError('/srv/code', os)).toBeNull()
      expect(projectPathError('~/workspace', os)).toBeNull()
      expect(projectPathError('workspace', os)).not.toBeNull()
    }
    // Windows forms only for a Windows server.
    for (const p of ['D:\\code', 'C:/Users/me/src', '~\\src', '\\\\server\\share']) {
      expect(projectPathError(p, 'windows')).toBeNull()
    }
    expect(projectPathError('D:\\code', 'linux')).toBe('Use an absolute path or ~/…')
    expect(projectPathError('D:code', 'windows')).not.toBeNull()
    expect(projectPathError('code\\app', 'windows')).not.toBeNull()
  })
  it('suggests files in the config dir the server reports, with its separator', () => {
    expect(inConfigDir('~/.config/workbench', 'tls', 'cert.pem')).toBe('~/.config/workbench/tls/cert.pem')
    expect(inConfigDir('~\\AppData\\Roaming\\workbench', 'tls', 'key.pem')).toBe('~\\AppData\\Roaming\\workbench\\tls\\key.pem')
    expect(inConfigDir('/srv/wb/config/', 'tls', 'cert.pem')).toBe('/srv/wb/config/tls/cert.pem')
    expect(inConfigDir(undefined, 'tls', 'cert.pem')).toBe('~/.config/workbench/tls/cert.pem')
  })
})

describe('secret references', () => {
  it('round-trips through the editor fields', () => {
    for (const r of [
      { file: '~/.gitlab_token' },
      { env: 'GITLAB_TOKEN' },
      { keyring: 'workbench/gitlab' },
      { dotenv: { path: '.env', key: 'TOKEN' } },
      { command: ['pass', 'show', 'x'] },
    ]) {
      const f = secretRefFields(r)
      expect(makeSecretRef(f.source, f.location, f.key)).toEqual(r)
    }
  })
  it('rejects incomplete references', () => {
    expect(typeof makeSecretRef('env', 'not valid')).toBe('string')
    expect(typeof makeSecretRef('keyring', 'nosep')).toBe('string')
    expect(typeof makeSecretRef('dotenv', '.env', '')).toBe('string')
    expect(typeof makeSecretRef('file', '  ')).toBe('string')
  })
})

describe('activity', () => {
  const call = (id: number, at: number, extra: Partial<McpCall> = {}): McpCall => ({
    id,
    at,
    terminalId: null,
    projectId: null,
    session: null,
    tool: 'x',
    ok: true,
    mutating: false,
    ms: 1,
    summary: '',
    error: null,
    ...extra,
  })
  const event = (id: number, at: number, level: ActivityEvent['level'] = 'info'): ActivityEvent => ({
    id,
    at,
    kind: 'env',
    level,
    projectId: null,
    terminalId: null,
    title: '',
    message: '',
  })

  it('caps and dedupes prepends', () => {
    let list = [call(1, 1)]
    list = prependCapped(list, call(2, 2), 2)
    list = prependCapped(list, call(3, 3), 2)
    expect(list.map((c) => c.id)).toEqual([3, 2])
    expect(prependCapped(list, call(3, 4)).map((c) => c.id)).toEqual([3, 2])
  })

  it('merges and filters the timeline', () => {
    const calls = [call(3, 30, { mutating: true }), call(1, 10, { ok: false })]
    const events = [event(2, 20), event(4, 40, 'error')]
    const all = timeline(calls, events, { show: 'all', writesOnly: false, errorsOnly: false, since: 0 })
    expect(all.map((i) => i.at)).toEqual([40, 30, 20, 10])
    expect(timeline(calls, events, { show: 'all', writesOnly: true, errorsOnly: false, since: 0 }).map((i) => i.at)).toEqual([30])
    expect(timeline(calls, events, { show: 'all', writesOnly: false, errorsOnly: true, since: 0 }).map((i) => i.at)).toEqual([40, 10])
    expect(timeline(calls, events, { show: 'events', writesOnly: false, errorsOnly: false, since: 20 }).map((i) => i.at)).toEqual([40])
  })
})

describe('updates', () => {
  const mb = 1024 * 1024

  it('says what an update is doing', () => {
    expect(updatePhaseText('idle', null)).toBeNull()
    expect(updatePhaseText('checking', null)).toBe('Looking for a newer release…')
    expect(updatePhaseText('downloading', null, '0.6.0')).toBe('Downloading 0.6.0…')
    expect(updatePhaseText('downloading', { received: 0, total: 0 })).toBe('Downloading…')
    expect(updatePhaseText('downloading', { received: 12.34 * mb, total: 28 * mb }, '0.6.0')).toBe('Downloading 0.6.0: 12.3 of 28.0 MB')
    expect(updatePhaseText('verifying', null)).toContain('SHA-256')
    expect(updatePhaseText('installing', null)).toBe('Installing…')
    expect(updatePhaseText('restarting', null)).toBe('Restarting Workbench…')
  })

  it('measures only a download of a known size', () => {
    expect(updateFraction('downloading', { received: 7 * mb, total: 28 * mb })).toBe(0.25)
    expect(updateFraction('downloading', { received: 30 * mb, total: 28 * mb })).toBe(1)
    expect(updateFraction('downloading', { received: 5, total: 0 })).toBeNull()
    expect(updateFraction('downloading', null)).toBeNull()
    expect(updateFraction('installing', { received: 1, total: 2 })).toBeNull()
  })

  it('says what a restart stops', () => {
    const agent = { kind: 'agent' as const, working: false }
    const working = { kind: 'agent' as const, working: true }
    const shell = { kind: 'shell' as const, working: false }
    const run = { kind: 'run' as const, working: false }
    const command = { kind: 'command' as const, working: false }
    expect(restartImpact([], true)).toBe('Nothing is running in its terminals. Workbench is back in a few seconds.')
    expect(restartImpact([agent], true)).toBe('1 agent session will stop. Agent sessions resume after the restart.')
    expect(restartImpact([working, working, agent, shell, run, command], true)).toBe(
      '3 agent sessions, 1 shell and 2 runs will stop (2 agents are working right now). Agent sessions resume after the restart; shells start again under their last screen, without what ran in them; runs are not started again.',
    )
    expect(restartImpact([working], false)).toBe(
      '1 agent session will stop (1 agent is working right now). Agent sessions are not resumed (agents.restore_on_start is off) but stay in the history.',
    )
    expect(restartImpact([shell, shell], true)).toBe('2 shells will stop. Shells start again under their last screen, without what ran in them.')
    expect(restartImpact([agent, run], true)).toBe('1 agent session and 1 run will stop. Agent sessions resume after the restart; runs are not started again.')
  })
})

describe('accounts', () => {
  it('suggests a provider name from the kind and the label', () => {
    expect(suggestAccountId('claude', 'Work')).toBe('claude-work')
    expect(suggestAccountId('codex', '  Team A / 2 ')).toBe('codex-team-a-2')
    expect(suggestAccountId('kimi', '')).toBe('')
    expect(suggestAccountId('claude', '日本')).toBe('')
    expect(suggestAccountId('claude', 'x'.repeat(60))).toHaveLength(32)
    expect(accountIdError(suggestAccountId('claude', 'x'.repeat(60)), [])).toBeNull()
  })

  it('refuses names the server would, and the built-in ones', () => {
    expect(accountIdError('claude-work', [])).toBeNull()
    expect(accountIdError('', [])).toMatch(/Enter/)
    expect(accountIdError('Claude Work', [])).toMatch(/Lowercase/)
    expect(accountIdError('-x', [])).toMatch(/Lowercase/)
    expect(accountIdError('codex', [])).toMatch(/built-in/)
    expect(accountIdError('claude-work', ['claude-work'])).toMatch(/exists/)
  })

  it('wants a folder spelled as a path', () => {
    expect(accountHomeError('claude', '~/.claude-personal')).toBeNull()
    expect(accountHomeError('claude', '/home/me/.claude-x')).toBeNull()
    expect(accountHomeError('claude', 'C:\\Users\\me\\.claude-x')).toBeNull()
    expect(accountHomeError('claude', '')).toMatch(/Enter/)
    expect(accountHomeError('claude', '.claude-x')).toMatch(/absolute/)
    expect(accountHomeError('codex', '~/${secret:x}')).toMatch(/plain path/)
    // The place of another account, the default one included, is allowed.
    expect(accountHomeError('claude', '~/.claude/')).toBeNull()
  })

  it('says so when an account takes the place of another, and only then', () => {
    const others = [
      { id: 'claude-work', home: '~/.claude-work/' },
      { id: 'claude-ollama', home: '~/.claude-ollama', login: false },
    ]
    expect(accountHomeNote('claude', '~/.claude-personal', others)).toBeNull()
    expect(accountHomeNote('claude', '~/.claude-work', others)).toMatch(/“claude-work”/)
    expect(accountHomeNote('claude', '~/.claude/', others)).toMatch(/default account/)
    // No login in the place: nothing to say, either way.
    expect(accountHomeNote('claude', '~/.claude-ollama', others)).toBeNull()
    expect(accountHomeNote('claude', '~/.claude-work', others, false)).toBeNull()
    expect(accountHomeNote('claude', '~/.claude', others, false)).toBeNull()
  })

  it('takes a memory folder as a plain absolute path, or none', () => {
    expect(memoryDirError('')).toBeNull()
    expect(memoryDirError('~/shared-memory')).toBeNull()
    expect(memoryDirError('/srv/mem')).toBeNull()
    expect(memoryDirError('mem')).toMatch(/absolute/)
    expect(memoryDirError('~/${x}')).toMatch(/plain path/)
  })

  it('knows Gemini’s home holds .gemini and Aider’s is a keys file', () => {
    expect(accountHomeError('gemini', '~/.gemini-work')).toBeNull()
    expect(accountHomeNote('gemini', '~/', [])).toMatch(/default account/)
    expect(accountHomeError('aider', '~/.aider-work.env')).toBeNull()
    expect(accountHomeNote('aider', '~/.aider-work.env', [{ id: 'aider-a', home: '~/.aider-work.env' }])).toMatch(/keys file of “aider-a”/)
    expect(accountHomeError('aider', '~/keys/')).toMatch(/file/)
    expect(accountHomeError('aider', '')).toMatch(/\.env file/)
    expect(accountIdError('gemini', [])).toMatch(/built-in/)
    expect(accountIdError('aider', [])).toMatch(/built-in/)
    expect(accountKind('aider')?.suggest('work')).toBe('~/.aider-work.env')
    expect(accountKind('gemini')?.homeVar).toBe('GEMINI_CLI_HOME')
    expect(accountKind('custom')).toBeUndefined()
  })
})

describe('local models and fallback', () => {
  it('knows which servers each CLI can run on', () => {
    expect(LOCAL_BY_KIND.claude).toEqual(['ollama', 'lmstudio', 'anthropic'])
    expect(LOCAL_BY_KIND.codex).not.toContain('anthropic')
    expect(LOCAL_BY_KIND.gemini).toEqual([])
  })

  it('checks a server address', () => {
    expect(localUrlError('ollama', '')).toBeNull()
    expect(localUrlError('openai', '')).toMatch(/Enter/)
    expect(localUrlError('openai', 'http://gpu.lan:8080/v1')).toBeNull()
    expect(localUrlError('ollama', 'https://[::1]:11434')).toBeNull()
    expect(localUrlError('ollama', 'localhost:11434')).toMatch(/http/)
    expect(localUrlError('ollama', 'http://user:pw@host')).toMatch(/user name/)
    expect(localUrlError('ollama', 'ftp://host')).toMatch(/http/)
  })

  it('names a local account from its parts', () => {
    expect(suggestLocalId('claude', 'ollama', 'qwen3-coder:30b')).toBe('claude-ollama-qwen3-coder')
    expect(suggestLocalId('aider', 'lmstudio', '')).toBe('aider-lmstudio')
    expect(suggestLocalId('codex', 'openai', 'x'.repeat(60))).toHaveLength(32)
  })

  it('names accounts, and offers every other one to fall back to', () => {
    const providers = {
      'claude-work': { kind: 'claude', label: 'Work' },
      'claude-ollama': { kind: 'claude', label: 'Claude on Ollama' },
      'aider-off': { kind: 'aider', enabled: false },
      opencode: { label: 'OpenCode' },
    }
    expect(accountName('claude', providers)).toBe('Claude Code')
    expect(accountName('claude-work', providers)).toBe('Claude · Work')
    expect(accountName('claude-ollama', providers)).toBe('Claude on Ollama')
    expect(accountName('opencode', providers)).toBe('OpenCode')
    expect(accountName('ghost', providers)).toBe('ghost')
    const ids = fallbackCandidates('claude-work', providers).map((c) => c.id)
    expect(ids).toContain('claude')
    expect(ids).toContain('opencode')
    expect(ids).not.toContain('claude-work')
    expect(ids).not.toContain('aider-off')
  })

  it('moves items inside the list only', () => {
    expect(moveItem(['a', 'b', 'c'], 1, -1)).toEqual(['b', 'a', 'c'])
    expect(moveItem(['a', 'b', 'c'], 1, 1)).toEqual(['a', 'c', 'b'])
    const l = ['a', 'b']
    expect(moveItem(l, 0, -1)).toBe(l)
    expect(moveItem(l, 1, 1)).toBe(l)
  })

  it('says when a limit ends and how full a window is', () => {
    const now = new Date(2026, 9, 3, 14, 0).getTime()
    expect(formatUntil(new Date(2026, 9, 3, 15, 45).getTime(), now)).toMatch(/^3:45\s?PM$/i)
    expect(formatUntil(new Date(2026, 9, 5, 0, 0).getTime(), now)).toMatch(/12:00\s?AM$/i)
    expect(formatUntil(new Date(2026, 9, 20, 9, 0).getTime(), now)).toMatch(/20/)
    expect(usageTone(10)).toBe('ok')
    expect(usageTone(85)).toBe('warn')
    expect(usageTone(100)).toBe('full')
  })

  it('knows which CLIs have a login to sign in to', () => {
    for (const k of ['claude', 'codex', 'kimi', 'gemini']) expect(hasLogin(k), k).toBe(true)
    // Aider has API keys in a file; anything else is not one of the CLIs.
    for (const k of ['aider', 'custom', '', null, undefined]) expect(hasLogin(k), String(k)).toBe(false)
  })

  it('points out a login that is about to end', () => {
    const now = Date.UTC(2026, 10, 14, 12)
    const day = 86_400_000
    const at = (ms: number) => signInExpiry({ state: 'signedIn', expiresAt: now + ms }, now)
    // Far away, not told, or nothing to end: nothing to say.
    expect(at(30 * day)).toBeNull()
    expect(at(15 * day)).toBeNull()
    expect(signInExpiry({ state: 'signedIn' }, now)).toBeNull()
    expect(signInExpiry({ state: 'signedOut', expiresAt: now + day }, now)).toBeNull()
    expect(signInExpiry(undefined, now)).toBeNull()
    // Two weeks out is a warning, the last three days and a login that ended are alarms.
    expect(at(14 * day)).toMatchObject({ tone: 'warning', text: expect.stringContaining('ends in 14 days') })
    expect(at(10 * day - 1000)).toMatchObject({ tone: 'warning', text: expect.stringContaining('ends in 10 days') })
    expect(at(3 * day)).toMatchObject({ tone: 'danger' })
    expect(at(day / 2)?.text).toContain('within a day')
    expect(at(-day)).toMatchObject({ tone: 'danger', text: expect.stringContaining('Login ended') })
  })

  it('words a sign-in status', () => {
    expect(signInText({ state: 'signedIn', method: 'Claude subscription', plan: 'max' })).toBe('Signed in · Claude subscription · max')
    expect(signInText({ state: 'signedIn', method: 'API key' })).toBe('Signed in · API key')
    expect(signInText({ state: 'signedIn' })).toBe('Signed in')
    expect(signInText({ state: 'signedOut', method: 'API key' })).toBe('Signed out')
    // The CLI could not say: nothing is claimed either way.
    expect(signInText({ state: 'unknown' })).toBeNull()
    expect(signInText(undefined)).toBeNull()
  })
})

describe('context window', () => {
  it('reads sizes people write', () => {
    expect(parseContext('32768')).toBe(32768)
    expect(parseContext('32k')).toBe(32768)
    expect(parseContext(' 128 K ')).toBe(131072)
    expect(parseContext('1m')).toBe(1048576)
    expect(parseContext('131,072')).toBe(131072)
    expect(parseContext('')).toBeNull()
    expect(parseContext('big')).toBeNull()
  })

  it('accepts the server’s range only', () => {
    expect(contextError('')).toBeNull()
    expect(contextError('32k')).toBeNull()
    expect(contextError('1000')).toMatch(/Between/)
    expect(contextError('99m')).toMatch(/Between/)
    expect(contextError('lots')).toMatch(/number of tokens/)
  })
})

describe('hosted APIs', () => {
  it('knows which services each CLI can use', () => {
    expect(API_BY_KIND.claude).toContain('deepseek')
    expect(API_BY_KIND.claude).not.toContain('openai')
    expect(API_BY_KIND.codex).toEqual(['openai', 'deepseek', 'custom'])
    expect(API_BY_KIND.gemini).toEqual([])
  })

  it('wants https, except for this computer', () => {
    expect(apiUrlError('claude', 'deepseek', '')).toBeNull()
    expect(apiUrlError('claude', 'custom', '')).toMatch(/Enter/)
    expect(apiUrlError('claude', 'anthropic', '')).toBeNull()
    expect(apiUrlError('codex', 'custom', '')).toMatch(/Enter/)
    expect(apiUrlError('codex', 'openai', '')).toBeNull()
    expect(apiUrlError('aider', 'custom', '')).toMatch(/Enter/)
    expect(apiUrlError('claude', 'custom', 'https://gw.example.com/v1')).toBeNull()
    expect(apiUrlError('claude', 'custom', 'http://gw.example.com')).toMatch(/https:\/\/ only/)
    expect(apiUrlError('claude', 'custom', 'http://localhost:4000')).toBeNull()
    expect(apiUrlError('claude', 'custom', 'http://127.0.0.1:4000/x')).toBeNull()
    expect(apiUrlError('claude', 'custom', 'https://u:p@host')).toMatch(/user name/)
    expect(apiUrlError('claude', 'custom', 'gw.example.com')).toMatch(/https/)
  })

  it('uses the address and hint the CLI needs', () => {
    expect(apiServiceUrl('claude', 'deepseek')).toBe('https://api.deepseek.com/anthropic')
    expect(apiServiceUrl('codex', 'deepseek')).toBe('https://api.deepseek.com/')
    expect(apiServiceHint('codex', 'deepseek')).toMatch(/Responses/)
    expect(apiUrlError('codex', 'deepseek', '')).toBeNull()
    // The 1M window and the text-only model are named where the model is entered.
    const claude = apiModels('claude', 'deepseek')
    expect(claude.map((m) => m.id)).toContain('deepseek-flash[1m]')
    expect(claude.find((m) => m.id === 'deepseek-v4-pro')?.images).toBe(false)
    expect(claude.every((m) => m.context === 1_048_576)).toBe(true)
    expect(apiModels('codex', 'deepseek').map((m) => m.id)).toEqual(['deepseek-flash', 'deepseek-v4-pro'])
    expect(apiModels('aider', 'deepseek')).toEqual([])
  })

  it('wants a secret that exists', () => {
    expect(apiKeyError('', ['deepseek'])).toMatch(/Choose/)
    expect(apiKeyError('deepseek', ['deepseek'])).toBeNull()
    expect(apiKeyError('other', ['deepseek'])).toMatch(/not defined/)
  })

  it('names the account', () => {
    expect(suggestApiId('claude', 'deepseek', '')).toBe('claude-deepseek')
    expect(suggestApiId('claude', 'deepseek', 'Cheap')).toBe('claude-cheap')
    expect(suggestApiId('aider', 'openrouter', '')).toBe('aider-openrouter')
  })
})

describe('scopeUiOpen', () => {
  const repos = [
    { id: '.', name: 'shop', path: '', default: true, remote: null, gitlab: null, github: null },
    { id: 'web', name: 'web', path: 'web', default: false, remote: null, gitlab: null, github: null },
  ]

  it('puts the repository an agent names into the panel’s scope, and the id follows', () => {
    const r = scopeUiOpen('diff', { projectId: 'shop', repo: 'web', path: 'web/a.ts', mode: 'working' }, repos)
    expect(r).toEqual({ params: { projectId: 'shop::web', path: 'web/a.ts', mode: 'working' }, scoped: true })
    expect(panelIdFor('diff', r.params)).toBe('diff:shop::web:working::web/a.ts')
    expect(scopeUiOpen('gitlab.issue', { projectId: 'shop', repo: 'web', iid: 3 }, repos).params.projectId).toBe('shop::web')
  })

  it('leaves the default repository, other panels and a missing repo alone', () => {
    expect(scopeUiOpen('diff', { projectId: 'shop', repo: '.', path: 'a' }, repos)).toEqual({ params: { projectId: 'shop', path: 'a' }, scoped: false })
    expect(scopeUiOpen('diff', { projectId: 'shop', path: 'a' }, repos)).toEqual({ params: { projectId: 'shop', path: 'a' }, scoped: false })
    expect(scopeUiOpen('editor', { projectId: 'shop', repo: 'web', path: 'a' }, repos).params).toEqual({ projectId: 'shop', repo: 'web', path: 'a' })
    expect(scopeUiOpen('diff', { repo: 'web', path: 'a' }, repos).scoped).toBe(false)
  })
})
