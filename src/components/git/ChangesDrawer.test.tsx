import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { vi } from 'vitest'
import * as tauriLib from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { PaneRuntimeState } from '../../types/workspace'
import { ChangesDrawer } from './ChangesDrawer'

vi.mock('../../lib/tauri', async (importOriginal) => {
  const actual = await importOriginal<typeof tauriLib>()
  return {
    ...actual,
    getGitStatus: vi.fn(),
    getFileDiff: vi.fn(),
    writePty: vi.fn().mockResolvedValue(undefined),
  }
})

test('restricted Git drawer does not load status and offers a trust action', () => {
  const status = vi.mocked(tauriLib.getGitStatus)
  status.mockClear()
  const onTrust = vi.fn()
  render(<ChangesDrawer workspace={{
    id: 'restricted', projectId: 'project', name: 'Repo', path: '/repo', branch: 'feature',
    isGitRepo: true, isWorktree: false, trusted: false, shellProfile: null,
  }} onTrust={onTrust} />)
  expect(screen.getByText('Restricted Mode')).toBeVisible()
  expect(screen.queryByRole('button', { name: /repo map/i })).not.toBeInTheDocument()
  expect(status).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Trust Workspace' }))
  expect(onTrust).toHaveBeenCalledOnce()
})

test('shows a Git trust error instead of reporting a clean worktree', async () => {
  const message = 'Restricted Mode: open and trust the Git worktree root (/repo) to allow Git operations.'
  vi.mocked(tauriLib.getGitStatus).mockRejectedValueOnce({ kind: 'invalidInput', message })
  render(<ChangesDrawer workspace={{
    id: 'nested', projectId: 'project', name: 'Nested folder', path: '/repo/nested', branch: 'main',
    isGitRepo: true, isWorktree: false, trusted: true, shellProfile: null,
  }} />)

  expect(await screen.findByRole('alert')).toHaveTextContent(message)
  expect(screen.queryByText('Working tree clean')).not.toBeInTheDocument()
})

test('line steering writes only to the active pane of the focused split', async () => {
  const workspace = {
    id: 'ws-split', projectId: 'project', name: 'main', path: '/repo', branch: 'main',
    isGitRepo: true, isWorktree: false, trusted: true, shellProfile: null,
  }
  const pane = (id: string) => ({ id, workspaceId: workspace.id, harnessId: 'claude', attentionState: 'working' }) as PaneRuntimeState
  const previous = useWorkspaceStore.getState()
  useWorkspaceStore.setState({
    treesByWorkspaceId: {
      [workspace.id]: {
        type: 'split', id: 'root', direction: 'horizontal', ratio: 0.5,
        first: { type: 'leaf', id: 'first', activePaneId: 'a', paneIds: ['a'] },
        second: { type: 'leaf', id: 'second', activePaneId: 'b', paneIds: ['b'] },
      },
    },
    focusedLeafId: 'second',
    panesById: { a: pane('a'), b: pane('b') },
    harnesses: [{
      id: 'claude', name: 'Claude', mono: 'CC', command: 'claude', defaultArgs: [],
      resumeStrategy: 'exactFlag', resumeFlag: '--resume', accentColor: '', isBuiltin: true, enabled: true,
      installed: true, resolvedPath: null,
    }],
  })
  vi.mocked(tauriLib.getGitStatus).mockResolvedValue({
    isGitRepo: true, branch: 'main', ahead: 0, behind: 0,
    changes: [
      { path: 'file.rs', status: 'M', staged: false, untracked: false },
      { path: 'other.rs', status: 'M', staged: true, untracked: false },
    ],
  })
  vi.mocked(tauriLib.getFileDiff).mockImplementation(async (_cwd, path) => ({
    path, isBinary: false, truncated: false,
    unifiedDiff: '@@ -0,0 +1 @@\n+new line',
  }))
  try {
    const view = render(<ChangesDrawer workspace={workspace} />)
    fireEvent.click(await screen.findByText('file.rs'))
    await screen.findByTitle('Line 1 — click to steer the agent here')
    act(() => useWorkspaceStore.setState({ panesById: { a: pane('a'), b: { ...pane('b'), harnessId: 'shell' } } }))
    expect(screen.queryByTitle(/click to steer/)).not.toBeInTheDocument()
    act(() => useWorkspaceStore.setState({ panesById: { a: pane('a'), b: { ...pane('b'), attentionState: 'hibernated' } } }))
    expect(screen.queryByTitle(/click to steer/)).not.toBeInTheDocument()
    act(() => useWorkspaceStore.setState({ panesById: { a: pane('a'), b: pane('b') } }))
    fireEvent.click(await screen.findByTitle('Line 1 — click to steer the agent here'))
    fireEvent.change(screen.getByPlaceholderText(/what should the agent change/i), {
      target: { value: 'Review this line' },
    })
    act(() => useWorkspaceStore.setState({ panesById: { a: pane('a'), b: { ...pane('b'), attentionState: 'needs_attention' } } }))
    expect(screen.getByText('Send')).toBeDisabled()
    fireEvent.keyDown(screen.getByPlaceholderText(/what should the agent change/i), { key: 'Enter' })
    expect(tauriLib.writePty).not.toHaveBeenCalled()
    expect(screen.getByPlaceholderText(/what should the agent change/i)).toHaveValue('Review this line')
    act(() => useWorkspaceStore.setState({ panesById: { a: pane('a'), b: pane('b') } }))
    fireEvent.click(screen.getByText('Send'))
    expect(tauriLib.writePty).toHaveBeenCalledExactlyOnceWith('b', 'file.rs:1 — Review this line\r')
    await waitFor(() => expect(screen.queryByRole('textbox', { name: /what should the agent/i })).not.toBeInTheDocument())
    fireEvent.click(screen.getByTitle('Line 1 — click to steer the agent here'))
    fireEvent.change(screen.getByPlaceholderText(/what should the agent change/i), { target: { value: 'unsent draft' } })
    fireEvent.click(screen.getByText('other.rs'))
    await screen.findByTitle('Line 1 — click to steer the agent here')
    expect(screen.queryByRole('textbox', { name: /what should the agent/i })).not.toBeInTheDocument()
    view.unmount()
  } finally {
    useWorkspaceStore.setState(previous)
  }
})

test('ChangesDrawer shows non-git empty state without calling git diff when workspace.isGitRepo is false', () => {
  const statusMock = vi.mocked(tauriLib.getGitStatus)
  statusMock.mockClear()

  render(
    <ChangesDrawer
      workspace={{
        id: 'ws-plain',
        projectId: 'proj-2',
        name: 'scratch-notes',
        path: '/tmp/notes',
        branch: null,
        isGitRepo: false,
        isWorktree: false,
        trusted: true,
        shellProfile: null,
      }}
    />,
  )

  expect(screen.getByText(/Not a Git repository/i)).toBeInTheDocument()
  expect(screen.queryByPlaceholderText(/Quick commit message/i)).not.toBeInTheDocument()
  expect(statusMock).not.toHaveBeenCalled()
})
