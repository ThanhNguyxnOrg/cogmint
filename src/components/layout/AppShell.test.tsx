import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react'
import { Terminal } from '@xterm/xterm'
import { assert, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { emptyPreset, usePresetsStore } from '../../stores/usePresetsStore'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { AppShell } from './AppShell'

afterEach(() => {
  cleanup()
  vi.restoreAllMocks()
  useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
  usePresetsStore.setState(usePresetsStore.getInitialState())
})

test.each([true, false])('worktree preset only launches after successful creation (%s)', async (ok) => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const source = {
    id: 'source', projectId: project.id, name: 'Source', path: '/repo/source',
    branch: 'feature', isGitRepo: true, isWorktree: true, shellProfile: null,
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
  render(<AppShell />)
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

test('a board card opens its workspace and reveals the selected terminal', () => {
  const project = { id: 'proj', name: 'Project', rootPath: '/repo', isGitRepo: true, createdAt: 0 }
  const workspaces = ['main', 'feature'].map((id) => ({
    id, name: id, path: `/repo/${id}`, branch: id, projectId: project.id,
    isGitRepo: true, isWorktree: true, shellProfile: null,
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
  fireEvent.click(screen.getByRole('button', { name: '$0.00' }))
  expect(screen.getByRole('heading', { name: 'Task Board' })).toBeVisible()
  expect(screen.queryByRole('textbox', { name: 'Terminal input' })).not.toBeInTheDocument()
  fireEvent.click(within(screen.getByRole('region', { name: 'Task Board' })).getByRole('button', { name: /Review agent/ }))
  expect(screen.queryByRole('heading', { name: 'Task Board' })).not.toBeInTheDocument()
  expect(useWorkspaceStore.getState().activeWorkspaceId).toBe('feature')
  expect(screen.getByRole('textbox', { name: 'Terminal input' })).toBeVisible()
})
