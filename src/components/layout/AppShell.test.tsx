import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Terminal } from '@xterm/xterm'
import { assert, vi } from 'vitest'
import { detectPlatform } from '../../lib/keybindings'
import * as tauri from '../../lib/tauri'
import { emptyPreset, usePresetsStore } from '../../stores/usePresetsStore'
import { useSettingsStore } from '../../stores/useSettingsStore'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { CreateWorktreeModal } from '../git/CreateWorktreeModal'
import { SettingsModal } from '../settings/SettingsModal'
import { AppShell } from './AppShell'

test('opens a workspace file and launches in the selected repository with its scoped defaults', { timeout: 15000 }, async () => {
  const sourcePath = '/projects/product.code-workspace'
  const projects = ['api', 'web'].map((id) => ({
    id, name: id, rootPath: `/projects/${id}`, isGitRepo: true, createdAt: 0,
  }))
  const workspaces = projects.map((project) => ({
    id: `${project.id}-root`, projectId: project.id, name: 'main', path: project.rootPath,
    branch: 'main', isGitRepo: true, isWorktree: false, shellProfile: null, trusted: true,
  }))
  const load = vi.spyOn(tauri, 'loadWorkspaceJournal').mockResolvedValue({
    bootStatus: { safeMode: false, recentUncleanBoots: 0 }, projects: [], workspaces: [],
    panes: [], layouts: {}, missingPaths: [],
  })
  vi.spyOn(tauri, 'listHarnesses').mockResolvedValue(['claude', 'codex'].map((id) => ({
    id, name: id, mono: id.slice(0, 2), command: id, defaultArgs: [],
    resumeStrategy: 'exactFlag', resumeFlag: '--resume', accentColor: '#D97757',
    isBuiltin: true, enabled: true, installed: true, resolvedPath: `/bin/${id}`,
  })))
  const workspaceFileRoots = projects.map((project, index) => ({
    sourcePath, projectId: project.id, label: project.id.toUpperCase(),
    settings: { defaultHarness: index === 0 ? 'claude' : 'codex', worktreeBaseRef: index === 0 ? null : 'develop' },
  }))
  vi.spyOn(tauri, 'pickWorkspaceFile').mockResolvedValue(sourcePath)
  const importFile = vi.spyOn(tauri, 'importWorkspaceFile').mockResolvedValue({
    projects, workspaces, workspaceFileRoots, firstWorkspaceId: workspaces[0].id,
  })
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  const worktree = vi.spyOn(tauri, 'createWorktree').mockResolvedValue({
    ok: false, worktree: null, workspace: null, recovery: null,
  })
  const renderShell = () => render(<AppShell createWorktreeModal={(props) => <CreateWorktreeModal {...props} />} />)
  const app = renderShell()
  await waitFor(() => expect(load).toHaveBeenCalled())
  fireEvent.click(screen.getByRole('button', { name: 'Open Workspace File' }))
  expect(await screen.findByRole('heading', { name: 'product' })).toBeInTheDocument()
  expect(importFile).toHaveBeenCalledWith(sourcePath)
  act(() => {
    const store = useWorkspaceStore.getState()
    store.addPane('web-root', {
      id: 'existing-pane', workspaceId: 'web-root', harnessId: 'codex', title: 'Existing pane',
      pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [],
      attentionState: 'hibernated', latestWords: null,
    })
    store.setActiveWorkspace('api-root')
  })
  const mac = detectPlatform() === 'macos'
  fireEvent.keyDown(window, { key: 'd', ctrlKey: !mac, metaKey: mac })
  expect(screen.getByRole('button', { name: 'Launch claude' })).toBeInTheDocument()
  fireEvent.change(screen.getByLabelText('Repository root'), { target: { value: 'web-root' } })
  fireEvent.click(screen.getByRole('button', { name: 'Launch codex' }))
  await waitFor(() => expect(spawn).toHaveBeenCalledWith(
    expect.objectContaining({ cwd: '/projects/web', program: 'codex' }), expect.any(Function),
  ))
  await waitFor(() => expect(useWorkspaceStore.getState().treesByWorkspaceId['web-root']).toMatchObject({
    type: 'split', direction: 'vertical',
  }))
  await waitFor(() => expect(screen.queryByRole('heading', { name: 'Launch CLI Harness' })).not.toBeInTheDocument())
  fireEvent.click(screen.getByRole('button', { name: 'New Git worktree in WEB' }))
  expect(screen.getByLabelText('Base Ref')).toHaveValue('develop')
  const worktreeRoot = screen.getByLabelText('Repository root')
  expect(worktreeRoot).toHaveValue('web')
  fireEvent.change(worktreeRoot, { target: { value: 'api' } })
  expect(screen.getByLabelText('Base Ref')).toHaveValue('main')
  fireEvent.change(screen.getByLabelText('Base Ref'), { target: { value: 'feature-base' } })
  fireEvent.change(worktreeRoot, { target: { value: 'web' } })
  expect(screen.getByLabelText('Base Ref')).toHaveValue('develop')
  fireEvent.change(screen.getByLabelText('Branch Name'), { target: { value: 'feature' } })
  const worktreeError = 'Restricted Mode: open and trust the Git worktree root (/projects) to allow Git operations.'
  worktree.mockRejectedValueOnce({ kind: 'invalidInput', message: worktreeError })
  fireEvent.click(screen.getByRole('button', { name: 'Create Worktree' }))
  await waitFor(() => expect(worktree).toHaveBeenCalledWith('web', expect.objectContaining({
    repoRoot: '/projects/web', baseRef: 'develop', branch: 'feature',
  })))
  expect(await screen.findByText(worktreeError)).toBeVisible()

  act(() => useWorkspaceStore.setState((state) => ({
    workspaces: state.workspaces.map((workspace) =>
      workspace.id === 'api-root' ? { ...workspace, trusted: false } : workspace),
  })))
  fireEvent.change(worktreeRoot, { target: { value: 'api' } })
  expect(screen.getByRole('button', { name: 'Create Worktree' })).toBeDisabled()
  fireEvent.click(screen.getByRole('button', { name: 'Trust Workspace' }))
  expect(screen.getByRole('dialog', { name: 'Do you trust this workspace?' })).toHaveTextContent('/projects/api')
  expect(worktree).toHaveBeenCalledTimes(1)

  app.unmount()
  useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
  load.mockResolvedValue({
    bootStatus: { safeMode: false, recentUncleanBoots: 0 },
    projects, workspaces, workspaceFileRoots, panes: [], layouts: {}, missingPaths: [],
  })
  renderShell()
  expect(await screen.findByRole('heading', { name: 'product' })).toBeInTheDocument()
})

test.each([true, false])('automation uses the normal policy and submits only when the terminal can accept a paste (%s)', async (ready) => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const source = {
    id: 'source', projectId: project.id, name: 'Source', path: '/repo/source',
    branch: 'feature', isGitRepo: true, isWorktree: true, trusted: true, shellProfile: null,
  }
  const second = { ...source, id: 'second', path: '/repo/second', name: 'Second' }
  vi.spyOn(tauri, 'loadWorkspaceJournal').mockResolvedValue({
    bootStatus: { safeMode: false, recentUncleanBoots: 0 }, projects: [project], workspaces: [source, second],
    panes: [], layouts: {}, missingPaths: [],
  })
  vi.spyOn(tauri, 'listHarnesses').mockResolvedValue([{
    id: 'claude', name: 'Claude Code', mono: 'CC', command: 'claude',
    defaultArgs: [], resumeStrategy: 'exactFlag', resumeFlag: '--resume', accentColor: '#D97757',
    isBuiltin: true, enabled: true, installed: true, resolvedPath: '/bin/claude',
  }])
  const automation = {
    id: 'schedule', name: 'Review', prompt: 'Check tests\nSummarize changes', harnessId: 'claude',
    schedule: 'hourly' as const, minuteOfDay: 0, workspaceMode: 'existing', workspaceId: source.id,
    baseBranch: null, precheck: 'never execute this', missedRunPolicy: 'skip' as const,
    missedRunGraceMinutes: 0, enabled: true, nextRunAt: 0, lastRunAt: null, createdAt: 0, updatedAt: 0,
  }
  vi.spyOn(tauri, 'claimDueAutomations').mockResolvedValueOnce({
    ready: ready ? [automation, { ...automation, id: 'second', workspaceId: second.id }] : [automation],
    skipped: ['Missing: source workspace is unavailable.'],
  }).mockResolvedValue({ ready: [], skipped: [] })
  const persist = vi.spyOn(tauri, 'saveWorkspaceLayout')
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  const write = vi.spyOn(tauri, 'writePty')
  render(<AppShell />)
  await waitFor(() => expect(spawn).toHaveBeenCalledTimes(ready ? 2 : 1))
  const [request, emit] = spawn.mock.calls[0]
  expect(request).toMatchObject({
    cwd: source.path, program: 'claude', args: [], permissionMode: 'ask', skipApprovalPolicy: false, automation: true,
  })
  expect(screen.getByRole('status')).toHaveTextContent('Missing: source workspace is unavailable.')
  expect(persist).toHaveBeenCalledWith(source.id, expect.any(String),
    [expect.objectContaining({ id: request.paneId, workspaceId: source.id })])
  if (!ready) {
    act(() => emit({ event: 'attention', data: { state: 'needs_attention', latestWords: 'Approve?' } }))
  }
  act(() => emit({ event: 'output', data: { data: '\x1b[?2004h' } }))
  if (ready) {
    await waitFor(() => expect(write).toHaveBeenCalledWith(request.paneId,
      '\x1b[200~Check tests\nSummarize changes\x1b[201~\r'))
    expect(write).toHaveBeenCalledTimes(1)
    expect(persist).toHaveBeenCalledWith(second.id, expect.any(String),
      [expect.objectContaining({ id: spawn.mock.calls[1][0].paneId, workspaceId: second.id })])
  } else {
    act(() => emit({ event: 'exit', data: { exitCode: 1 } }))
    expect(write).not.toHaveBeenCalled()
    expect(useWorkspaceStore.getState().queuedPrompts[request.paneId]?.[0].text).toBe('Check tests\nSummarize changes')
    fireEvent.click(screen.getByRole('button', { name: 'Retry agent' }))
    expect(spawn).toHaveBeenCalledTimes(2)
    expect(useWorkspaceStore.getState().queuedPrompts[request.paneId]?.[0].text).toBe('Check tests\nSummarize changes')
  }
})

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
  usePresetsStore.setState(usePresetsStore.getInitialState())
})

test.each([
  [true, '/repo-linked'],
  [false, '/repo-linked'],
  [true, '/repo-linked/subdir'],
  [false, '/repo-linked/subdir'],
] as const)('worktree creation uses the linked checkout trust and path (%s, %s)', async (trusted, rootPath) => {
  const project = { id: 'proj', name: 'Project', rootPath, isGitRepo: true, createdAt: 0 }
  const main = { id: 'main', projectId: project.id, name: 'Main', path: '/repo', branch: 'main',
    isGitRepo: true, isWorktree: false, shellProfile: null, trusted: !trusted }
  const linked = { ...main, id: 'linked', name: 'Linked', path: '/repo-linked', branch: 'feature', isWorktree: true, trusted }
  const store = useWorkspaceStore.getState()
  store.dismissTrustPrompt(main.id)
  store.addProjectWithWorkspaces(project, [main, linked])
  const create = vi.spyOn(tauri, 'createWorktree').mockResolvedValue({
    ok: false, workspace: null, worktree: null, recovery: null,
  })
  render(<AppShell createWorktreeModal={(props) => <CreateWorktreeModal {...props} />} />)
  expect(useWorkspaceStore.getState().activeWorkspaceId).toBe(main.id)
  fireEvent.click(screen.getByRole('button', { name: 'New Git worktree in Project' }))
  if (!trusted) {
    expect(screen.getByRole('dialog', { name: 'Do you trust this workspace?' })).toHaveTextContent(linked.path)
    expect(create).not.toHaveBeenCalled()
    return
  }
  fireEvent.change(screen.getByLabelText('Branch Name'), { target: { value: 'new-branch' } })
  fireEvent.change(screen.getByLabelText('Base Ref'), { target: { value: '' } })
  fireEvent.click(screen.getByRole('button', { name: 'Create Worktree' }))
  await waitFor(() => expect(create).toHaveBeenCalledWith(project.id, expect.objectContaining({
    repoRoot: linked.path, branch: 'new-branch', baseRef: null,
  })))
})

test.each(['Sign In', 'API / Auth'])('launcher %s uses its own workspace instead of the active restricted workspace', async (action) => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const active = { id: 'active', projectId: project.id, name: 'Active', path: '/repo', branch: null,
    isGitRepo: true, isWorktree: false, shellProfile: null, trusted: false }
  const target = { ...active, id: 'target', name: 'Target', path: '/target', isWorktree: true, trusted: true }
  const store = useWorkspaceStore.getState()
  store.dismissTrustPrompt(active.id)
  store.addProjectWithWorkspaces(project, [active, target])
  store.setHarnesses([{
    id: 'claude', name: 'Claude Code', mono: 'CC', command: 'claude', defaultArgs: [], resumeStrategy: 'exactFlag',
    resumeFlag: '--resume',
    accentColor: '#D97757', isBuiltin: true, enabled: true, installed: true, resolvedPath: '/bin/claude',
    auth: {
      status: 'unauthenticated', method: 'none', detail: null, loginCommand: ['claude', 'auth', 'login'],
      apiKeyEnv: null, baseUrlEnv: null, supportsOauth: true, authNotes: '',
    },
  }])
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  render(<AppShell settingsModal={(props) => <SettingsModal {...props} />} />)
  fireEvent.click(screen.getAllByTitle('Launch agent in workspace')[1])
  expect(useWorkspaceStore.getState().activeWorkspaceId).toBe(active.id)
  fireEvent.click(screen.getByRole('button', { name: action }))
  if (action === 'API / Auth') fireEvent.click(screen.getByRole('button', { name: 'Sign In in Terminal' }))
  await waitFor(() => expect(spawn).toHaveBeenCalledWith(expect.objectContaining({
    workspaceId: target.id, cwd: target.path, program: 'claude', args: ['auth', 'login'],
  }), expect.any(Function)))
  expect(screen.queryByRole('dialog', { name: 'Do you trust this workspace?' })).not.toBeInTheDocument()
})

test('switching to a restricted workspace prompts, then keyboard and palette launches require trust', async () => {
  const project = { id: 'trust-project', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const main = { id: 'main', projectId: project.id, name: 'Main repo', path: '/repo', branch: null,
    isGitRepo: true, isWorktree: false, shellProfile: null, trusted: true }
  const restricted = { ...main, id: 'unknown', name: 'Unknown folder', path: '/repo-unknown', trusted: false }
  useWorkspaceStore.getState().addProjectWithWorkspaces(project, [main, restricted])
  const trust = vi.spyOn(tauri, 'trustWorkspace').mockResolvedValue({ ...restricted, trusted: true })
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  render(<AppShell settingsModal={(props) => <SettingsModal {...props} />} />)

  fireEvent.click(screen.getByText(restricted.name))
  const prompt = await screen.findByRole('dialog', { name: 'Do you trust this workspace?' })
  expect(within(prompt).getByText(restricted.path)).toBeVisible()
  expect(prompt).toHaveTextContent('agent execution, terminals, plugin activation, and Git operations')
  const banner = screen.getByRole('region', { name: 'Workspace Restricted Mode' })
  fireEvent.click(within(prompt).getByRole('button', { name: 'Stay in Restricted Mode' }))
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  expect(banner).toBeVisible()
  expect(screen.getByTitle('Restricted Mode')).toBeVisible()

  fireEvent.click(within(banner).getByRole('button', { name: 'Manage Trust' }))
  expect(await screen.findByRole('heading', { name: 'Workspace Trust' })).toBeVisible()
  fireEvent.click(within(screen.getByRole('dialog', { name: 'Settings' })).getByRole('button', { name: /close/i }))

  fireEvent.click(screen.getByText(main.name, { selector: 'span.truncate' }))
  fireEvent.click(screen.getByText(restricted.name, { selector: 'span.truncate' }))
  expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  for (const key of ['t', 'd']) {
    fireEvent.keyDown(window, { key, ctrlKey: true })
    const blocked = screen.getByRole('dialog', { name: 'Do you trust this workspace?' })
    fireEvent.click(within(blocked).getByRole('button', { name: 'Stay in Restricted Mode' }))
  }
  fireEvent.keyDown(window, { key: 'k', ctrlKey: true })
  fireEvent.click(screen.getByText('Launch CLI harness in current workspace'))
  const reopened = screen.getByRole('dialog', { name: 'Do you trust this workspace?' })
  expect(spawn).not.toHaveBeenCalled()
  fireEvent.click(within(reopened).getByRole('button', { name: 'Trust Workspace' }))
  await waitFor(() => expect(banner).not.toBeInTheDocument())
  expect(trust).toHaveBeenCalledWith(restricted.id)
  expect(screen.getByRole('button', { name: 'Launch CLI Harness' })).toBeVisible()
  expect(spawn).not.toHaveBeenCalled()
})

test.each(['ready', 'not ready', 'keyboard-focused split'])('dictation respects the target pane (%s)', async (scenario) => {
  const pasteReady = scenario !== 'not ready'
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const workspace = {
    id: 'ws', projectId: project.id, name: 'Repo', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, shellProfile: null, trusted: true,
  }
  vi.spyOn(tauri, 'loadWorkspaceJournal').mockResolvedValue({
    bootStatus: { safeMode: false, recentUncleanBoots: 0 }, projects: [project], workspaces: [workspace],
    panes: [], layouts: {}, missingPaths: [],
  })
  vi.spyOn(tauri, 'listHarnesses').mockResolvedValue([{
    id: 'claude', name: 'Claude Code', mono: 'CC', command: 'claude',
    defaultArgs: [], resumeStrategy: 'bareRelaunch', resumeFlag: null, accentColor: '#D97757',
    isBuiltin: true, enabled: true, installed: true, resolvedPath: '/bin/claude',
  }])
  const start = vi.spyOn(tauri, 'startDictation').mockResolvedValue()
  const stop = vi.spyOn(tauri, 'stopDictation').mockResolvedValue('Review the changes.')
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  const write = vi.spyOn(tauri, 'writePty')
  const previous = useSettingsStore.getState().dictation
  const settings = { binaryPath: '/usr/bin/whisper-cli', modelPath: '/models/whisper.bin', language: 'en' }
  useSettingsStore.setState({ dictation: settings })
  try {
    render(<AppShell />)
    fireEvent.click(await screen.findByRole('button', { name: 'Launch CLI Harness' }))
    fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
    await waitFor(() => expect(spawn).toHaveBeenCalledTimes(1))
    const [request, emit] = spawn.mock.calls[0]
    if (pasteReady) act(() => emit({ event: 'output', data: { data: '\x1b[?2004h' } }))
    if (scenario === 'keyboard-focused split') {
      fireEvent.click(screen.getByTitle('Split right'))
      fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
      await waitFor(() => expect(new Set(spawn.mock.calls.map(([pane]) => pane.paneId)).size).toBe(2))
      const originalTerminal = document.querySelector<HTMLTextAreaElement>('textarea.xterm-helper-textarea')
      assert(originalTerminal)
      fireEvent.focus(originalTerminal)
      const { focusedLeafId, treesByWorkspaceId } = useWorkspaceStore.getState()
      const tree = treesByWorkspaceId[workspace.id]
      assert(tree?.type === 'split')
      expect(focusedLeafId).toBe(tree.first.id)
      return
    }

    fireEvent.click(screen.getByRole('button', { name: 'Search or run command' }))
    fireEvent.click(screen.getByRole('button', { name: /Start Dictation/ }))
    expect(await screen.findByText('Recording dictation…')).toBeInTheDocument()
    expect(start).toHaveBeenCalledExactlyOnceWith(settings)
    fireEvent.keyDown(window, { key: 'M', ctrlKey: true, shiftKey: true, repeat: true })
    expect(stop).not.toHaveBeenCalled()
    fireEvent.keyDown(window, { key: 'M', ctrlKey: true, shiftKey: true })

    if (pasteReady) {
      await waitFor(() => expect(write).toHaveBeenCalledExactlyOnceWith(
        request.paneId, '\x1b[200~Review the changes.\x1b[201~',
      ))
    } else {
      expect(await screen.findByRole('textbox', { name: 'Dictation transcript' })).toHaveValue('Review the changes.')
      expect(write).not.toHaveBeenCalled()
    }
    expect(stop).toHaveBeenCalledTimes(1)
  } finally {
    useSettingsStore.setState({ dictation: previous })
  }
})

test('shows and dismisses an in-app editor fallback notice', async () => {
  render(<AppShell />)
  act(() => window.dispatchEvent(new CustomEvent(tauri.EDITOR_FALLBACK_NOTICE, {
    detail: 'Your preferred editor is unavailable. Opened in VS Code.',
  })))
  const notice = await screen.findByRole('status')
  expect(notice).toHaveTextContent('Opened in VS Code.')
  fireEvent.click(within(notice).getByRole('button', { name: 'Dismiss' }))
  expect(screen.queryByRole('status')).not.toBeInTheDocument()
})

test('save and restore preserves the shell used to wake a pane', async () => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const workspace = {
    id: 'ws', projectId: project.id, name: 'Repo', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, trusted: true, shellProfile: 'pwsh',
  }
  const journal = {
    bootStatus: { safeMode: false, recentUncleanBoots: 0 },
    projects: [project], workspaces: [workspace], panes: [], layouts: {}, missingPaths: [],
  }
  const load = vi.spyOn(tauri, 'loadWorkspaceJournal').mockResolvedValue(journal)
  vi.spyOn(tauri, 'listWslDistros').mockResolvedValue(['Ubuntu'])
  vi.spyOn(tauri, 'listHarnesses').mockResolvedValue([{
    id: 'claude', name: 'Claude Code', mono: 'CC', command: 'claude',
    defaultArgs: [], resumeStrategy: 'exactFlag', resumeFlag: '--resume', accentColor: '#D97757',
    isBuiltin: true, enabled: true, installed: true, resolvedPath: '/bin/claude',
  }])
  const save = vi.spyOn(tauri, 'saveWorkspaceLayout')
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  const app = render(<AppShell />)
  fireEvent.click(await screen.findByRole('button', { name: 'Launch CLI Harness' }))
  fireEvent.change(screen.getByLabelText('Shell Profile'), { target: { value: 'wsl:Ubuntu' } })
  fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))
  await waitFor(() => expect(save).toHaveBeenCalledWith(workspace.id, expect.any(String), [
    expect.objectContaining({ shellProfile: 'wsl:Ubuntu' }),
  ]))
  const [, layout, panes] = save.mock.lastCall!
  app.unmount()
  useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
  load.mockResolvedValue({ ...journal, panes, layouts: { [workspace.id]: layout! } })
  spawn.mockClear()
  render(<AppShell />)
  fireEvent.click(await screen.findByRole('button', { name: 'Start Fresh' }))
  await waitFor(() => expect(spawn).toHaveBeenCalledWith(
    expect.objectContaining({ shellProfile: 'wsl:Ubuntu' }), expect.any(Function),
  ))
})

test.each([
  { id: 'codex', name: 'Codex', resumeFlag: 'resume', wsl: false, args: ['resume', 'native-session'] },
  { id: 'codex', name: 'Codex', resumeFlag: 'resume', wsl: true, args: [] },
  { id: 'gemini', name: 'Gemini', resumeFlag: '--resume', wsl: true, args: ['--resume', 'latest'] },
])('$name receives the resume arguments for its runtime (WSL: $wsl)', async ({ id, name, resumeFlag, wsl, args }) => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const workspace = {
    id: 'ws', projectId: project.id, name: 'Repo', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, trusted: true, shellProfile: null,
  }
  vi.spyOn(tauri, 'loadWorkspaceJournal').mockResolvedValue({
    bootStatus: { safeMode: false, recentUncleanBoots: 0 },
    projects: [project], workspaces: [workspace], panes: [], layouts: {}, missingPaths: [],
  })
  vi.spyOn(tauri, 'listWslDistros').mockResolvedValue(['Ubuntu'])
  vi.spyOn(tauri, 'listHarnesses').mockResolvedValue([{
    id, name, mono: name.slice(0, 2), command: id,
    defaultArgs: [], resumeStrategy: id === 'gemini' ? 'latestFlag' : 'exactFlag', resumeFlag, accentColor: '#D97757',
    isBuiltin: true, enabled: true, installed: true, resolvedPath: `/bin/${id}`,
  }])
  const resume = vi.spyOn(tauri, 'resolveResumeSession').mockResolvedValue('native-session')
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  render(<AppShell />)
  fireEvent.click(await screen.findByRole('button', { name: 'Launch CLI Harness' }))
  fireEvent.click(screen.getByRole('checkbox', { name: /Resume latest local session/ }))
  if (wsl) {
    fireEvent.change(screen.getByLabelText('Shell Profile'), { target: { value: 'wsl:Ubuntu' } })
    if (id === 'gemini') {
      expect(screen.getByRole('checkbox', { name: /Resume latest local session/ })).toBeChecked()
    } else {
      expect(screen.getByRole('checkbox', { name: /Resume latest is unavailable/ })).toBeDisabled()
    }
  }
  fireEvent.click(screen.getByRole('button', { name: `Launch ${name}` }))
  await waitFor(() => expect(spawn).toHaveBeenCalledWith(
    expect.objectContaining({ shellProfile: wsl ? 'wsl:Ubuntu' : null, args }),
    expect.any(Function),
  ))
  if (wsl) expect(resume).not.toHaveBeenCalled()
  else expect(resume).toHaveBeenCalledWith('codex', workspace.path)
})

test.each([true, false])('worktree preset only launches after successful creation (%s)', async (ok) => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const source = {
    id: 'source', projectId: project.id, name: 'Source', path: '/repo/source',
    branch: 'feature', isGitRepo: true, isWorktree: true, trusted: true, shellProfile: null,
  }
  const target = { ...source, id: 'target', path: '/repo/new', name: 'New worktree' }
  useWorkspaceStore.getState().addProjectWithWorkspaces(project, [source])
  useWorkspaceStore.setState({ harnesses: [{
    id: 'claude', name: 'Claude Code', mono: 'CC', command: 'claude',
    defaultArgs: [], resumeStrategy: 'exactFlag', resumeFlag: '--resume', accentColor: '#D97757',
    isBuiltin: true, enabled: true, installed: true, resolvedPath: '/bin/claude',
  }] })
  usePresetsStore.setState({
    presets: [{ ...emptyPreset(), id: 'p1', name: 'Deep review', harnessId: 'claude', worktreeMode: 'worktree' }],
    loaded: true,
  })
  const create = vi.spyOn(tauri, 'createWorktree').mockResolvedValue({
    ok,
    workspace: ok ? target : null,
    worktree: null,
    recovery: ok ? null : {
      branchExists: false, dirExists: false, registered: false, message: 'Worktree creation failed.',
    },
  })
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  render(<AppShell />)
  fireEvent.click(screen.getByRole('button', { name: 'Launch CLI Harness' }))
  fireEvent.change(screen.getByRole('combobox', { name: 'Preset' }), { target: { value: 'p1' } })
  fireEvent.click(screen.getByRole('button', { name: 'Launch Claude Code' }))

  expect(create).toHaveBeenCalledWith(project.id, {
    repoRoot: source.path, baseRef: 'HEAD', branch: expect.stringMatching(/^cogmint-preset-/),
  })
  if (ok) {
    await waitFor(() => expect(spawn).toHaveBeenCalledWith(
      expect.objectContaining({ cwd: target.path, harnessId: 'claude' }), expect.any(Function),
    ))
    expect(useWorkspaceStore.getState().activeWorkspaceId).toBe(target.id)
    expect(Object.values(useWorkspaceStore.getState().panesById)).toEqual([
      expect.objectContaining({ workspaceId: target.id }),
    ])
  } else {
    expect(await screen.findByRole('alert')).toHaveTextContent('Worktree creation failed.')
    expect(screen.getByRole('button', { name: 'Launch Claude Code' })).toBeEnabled()
    expect(spawn).not.toHaveBeenCalled()
    expect(useWorkspaceStore.getState().activeWorkspaceId).toBe(source.id)
  }
})

test('switching workspaces preserves the running PTY and its background output', async () => {
  const spawn = vi.spyOn(tauri, 'spawnPanePty')
  const open = vi.spyOn(Terminal.prototype, 'open')
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const workspaces = ['main', 'feature'].map((id) => ({
    id,
    name: id,
    path: `/repo/${id}`,
    branch: id,
    projectId: project.id,
    isGitRepo: true,
    isWorktree: true,
    trusted: true,
    shellProfile: null,
  }))
  const store = useWorkspaceStore.getState()
  store.addProjectWithWorkspaces(project, workspaces)
  store.addPane('main', {
    id: 'term',
    workspaceId: 'main',
    title: 'Shell',
    harnessId: 'shell',
    pinned: false,
    customArgs: [],
    resumeSessionId: null,
    lastSummary: null,
    latestWords: null,
    attentionState: 'idle',
  })
  await act(async () => { render(<AppShell />) })
  const input = screen.getByRole('textbox', { name: 'Terminal input' })
  const term = open.mock.contexts[0]
  assert.instanceOf(term, Terminal)
  expect(spawn).toHaveBeenCalledTimes(1)

  fireEvent.click(screen.getByText('feature'))
  expect(screen.getByRole('heading', { name: 'feature' })).toBeVisible()
  expect(screen.queryByRole('textbox', { name: 'Terminal input' })).not.toBeInTheDocument()
  spawn.mock.calls[0][1]({ event: 'output', data: { data: 'still running' } })
  fireEvent.click(screen.getByText('main'))

  expect(spawn).toHaveBeenCalledTimes(1)
  expect(screen.getByRole('textbox', { name: 'Terminal input' })).toBe(input)
  await waitFor(() =>
    expect(term.buffer.active.getLine(0)?.translateToString(true)).toBe('still running'),
  )
})

test('switching workspaces flushes the outgoing layout before the debounce expires', async () => {
  vi.useFakeTimers()
  try {
    const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
    const workspaces = ['main', 'feature'].map((id) => ({
      id, name: id, path: `/repo/${id}`, branch: id, projectId: project.id,
      isGitRepo: true, isWorktree: true, trusted: true, shellProfile: null,
    }))
    const store = useWorkspaceStore.getState()
    store.addProjectWithWorkspaces(project, workspaces)
    const save = vi.spyOn(tauri, 'saveWorkspaceLayout')
    render(<AppShell />)
    await act(async () => {
      store.addPane('main', {
        id: 'term', workspaceId: 'main', title: 'Shell', harnessId: 'shell',
        pinned: false, customArgs: [], resumeSessionId: null, lastSummary: null,
        latestWords: null, attentionState: 'idle',
      })
    })
    const tree = useWorkspaceStore.getState().treesByWorkspaceId.main
    expect(save).not.toHaveBeenCalled()

    fireEvent.click(screen.getByText('feature'))
    expect(screen.getByRole('heading', { name: 'feature' })).toBeVisible()
    expect(save).toHaveBeenCalledExactlyOnceWith('main', JSON.stringify(tree), [
      expect.objectContaining({ id: 'term', workspaceId: 'main' }),
    ])

    await act(async () => { await vi.advanceTimersByTimeAsync(400) })
    expect(save.mock.calls.map(([id]) => id)).toEqual(['main'])
  } finally {
    vi.useRealTimers()
  }
})

test.each([0, 400])('safe mode preserves the saved layout when switching after %i ms', async (delay) => {
  vi.useFakeTimers()
  try {
    const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
    const workspaces = ['main', 'feature'].map((id) => ({
      id, name: id, path: `/repo/${id}`, branch: id, projectId: project.id,
      isGitRepo: true, isWorktree: true, trusted: true, shellProfile: null,
    }))
    vi.spyOn(tauri, 'loadWorkspaceJournal').mockResolvedValue({
      bootStatus: { safeMode: true, recentUncleanBoots: 3 },
      projects: [project], workspaces, missingPaths: [],
      layouts: { main: JSON.stringify({ type: 'leaf', id: 'leaf', tabs: ['term'], activeTab: 'term' }) },
      panes: [{
        id: 'term', workspaceId: 'main', title: 'Shell', harnessId: 'shell',
        pinned: false, customArgs: [], resumeSessionId: null, lastSummary: null,
        attentionState: 'idle', shellProfile: '',
      }],
    })
    const save = vi.spyOn(tauri, 'saveWorkspaceLayout')
    await act(async () => { render(<AppShell />) })
    fireEvent.click(screen.getByText('main'))
    expect(screen.getByRole('heading', { name: 'main' })).toBeVisible()
    await act(async () => { await vi.advanceTimersByTimeAsync(delay) })
    fireEvent.click(screen.getByText('feature'))
    expect(screen.getByRole('heading', { name: 'feature' })).toBeVisible()
    expect(save).not.toHaveBeenCalled()
  } finally {
    vi.useRealTimers()
  }
})

test('a board card opens its workspace and reveals the selected terminal', () => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const workspaces = ['main', 'feature'].map((id) => ({
    id, name: id, path: `/repo/${id}`, branch: id, projectId: project.id,
    isGitRepo: true, isWorktree: true, trusted: true, shellProfile: null,
  }))
  const store = useWorkspaceStore.getState()
  store.addProjectWithWorkspaces(project, workspaces)
  store.addPane('feature', {
    id: 'agent', workspaceId: 'feature', title: 'Review agent', harnessId: 'claude',
    pinned: false, customArgs: [], resumeSessionId: null, lastSummary: null,
    latestWords: null, attentionState: 'idle',
  })
  store.setActiveWorkspace('main')
  render(<AppShell />)
  fireEvent.click(screen.getByRole('button', { name: 'Task Board' }))
  expect(screen.getByRole('heading', { name: 'Task Board' })).toBeVisible()
  expect(screen.queryByRole('textbox', { name: 'Terminal input' })).not.toBeInTheDocument()
  fireEvent.click(within(screen.getByRole('region', { name: 'Task Board' })).getByRole('button', { name: /Review agent/ }))
  expect(screen.queryByRole('heading', { name: 'Task Board' })).not.toBeInTheDocument()
  expect(useWorkspaceStore.getState().activeWorkspaceId).toBe('feature')
  expect(screen.getByRole('textbox', { name: 'Terminal input' })).toBeVisible()
})

test('view navigation, cost shortcut, and usage hotkey open their named destinations directly', () => {
  render(<AppShell usageView={({ onBack }) => <section aria-label="Usage dashboard"><button type="button" onClick={onBack}>Back to workspace</button></section>} />)
  const navigation = within(screen.getByRole('navigation', { name: 'Workstation views' }))
  fireEvent.click(navigation.getByRole('button', { name: 'Usage' }))
  expect(screen.getByRole('region', { name: 'Usage dashboard' })).toBeVisible()
  expect(navigation.getByRole('button', { name: 'Usage' })).toHaveAttribute('aria-current', 'page')
  fireEvent.click(navigation.getByRole('button', { name: 'Task Board' }))
  expect(screen.getByRole('heading', { name: 'Task Board' })).toBeVisible()
  fireEvent.click(screen.getByRole('button', { name: 'Open Usage & Cost Dashboard, $0.00 spent, 0 tokens' }))
  expect(screen.getByRole('region', { name: 'Usage dashboard' })).toBeVisible()
  fireEvent.click(screen.getByRole('button', { name: 'Back to workspace' }))
  expect(screen.getByRole('region', { name: 'Get started' })).toBeVisible()
  fireEvent.keyDown(window, { key: 'u', ctrlKey: true, shiftKey: true })
  expect(screen.getByRole('region', { name: 'Usage dashboard' })).toBeVisible()
  fireEvent.keyDown(window, { key: 'u', ctrlKey: true, shiftKey: true })
  expect(screen.getByRole('region', { name: 'Get started' })).toBeVisible()
})
