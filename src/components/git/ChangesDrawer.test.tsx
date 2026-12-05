import { fireEvent, render, screen } from '@testing-library/react'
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

test('line steering writes only to the active pane of the focused split', async () => {
  const workspace = {
    id: 'ws-split', projectId: 'project', name: 'main', path: '/repo', branch: 'main',
    isGitRepo: true, isWorktree: false, shellProfile: null,
  }
  const pane = (id: string) => ({ id, workspaceId: workspace.id }) as PaneRuntimeState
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
  })
  vi.mocked(tauriLib.getGitStatus).mockResolvedValue({
    isGitRepo: true, branch: 'main', ahead: 0, behind: 0,
    changes: [{ path: 'file.rs', status: 'M', staged: false, untracked: false }],
  })
  vi.mocked(tauriLib.getFileDiff).mockResolvedValue({
    path: 'file.rs', isBinary: false, truncated: false,
    unifiedDiff: '@@ -0,0 +1 @@\n+new line',
  })
  try {
    const view = render(<ChangesDrawer workspace={workspace} />)
    fireEvent.click(await screen.findByText('file.rs'))
    fireEvent.click(await screen.findByTitle('Line 1 — click to steer the agent here'))
    fireEvent.change(screen.getByPlaceholderText(/what should the agent change/i), {
      target: { value: 'Review this line' },
    })
    fireEvent.click(screen.getByText('Send'))
    expect(tauriLib.writePty).toHaveBeenCalledExactlyOnceWith('b', 'file.rs:1 — Review this line\n')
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
        shellProfile: null,
      }}
    />,
  )

  expect(screen.getByText(/Not a Git repository/i)).toBeInTheDocument()
  expect(screen.queryByPlaceholderText(/Quick commit message/i)).not.toBeInTheDocument()
  expect(statusMock).not.toHaveBeenCalled()
})
