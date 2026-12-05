import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { vi } from 'vitest'
import * as tauriLib from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { TerminalPane } from './TerminalPane'

vi.mock('../../lib/tauri', async (importOriginal) => {
  const actual = await importOriginal<typeof tauriLib>()
  return {
    ...actual,
    spawnPanePty: vi.fn().mockResolvedValue(null),
    killPty: vi.fn().mockResolvedValue(undefined),
    writePty: vi.fn().mockResolvedValue(undefined),
    resizePty: vi.fn().mockResolvedValue(undefined),
  }
})

function PaneWrapper() {
  const pane = useWorkspaceStore((s) => s.panesById['pane-h1'])!
  return (
    <TerminalPane
      pane={pane}
      workspace={{
        id: 'ws-1',
        projectId: 'proj-1',
        name: 'main',
        path: '/repos/cogmint',
        branch: 'main',
        isGitRepo: true,
        isWorktree: false,
        shellProfile: null,
      }}
      harness={{
        id: 'claude',
        name: 'Claude Code',
        mono: 'CC',
        command: 'claude',
        defaultArgs: [],
        resumeStrategy: 'exactFlag',
        accentColor: '#D97757',
        isBuiltin: true,
        enabled: true,
        installed: true,
        resolvedPath: '/usr/local/bin/claude',
      }}
    />
  )
}

function seedHibernatedPane() {
  useWorkspaceStore.setState({
    panesById: {
      'pane-h1': {
        id: 'pane-h1',
        workspaceId: 'ws-1',
        harnessId: 'claude',
        title: 'Claude Code',
        pinned: false,
        resumeSessionId: 'sess-xyz',
        lastSummary: 'Refactored auth',
        customArgs: ['--model', 'opus'],
        attentionState: 'hibernated',
        latestWords: 'Refactored auth',
        unread: false,
      },
    },
  })
}

test('hibernated pane renders resume prompt without spawning PTY until activated', async () => {
  const spawnMock = vi.mocked(tauriLib.spawnPanePty)
  spawnMock.mockClear()
  seedHibernatedPane()
  render(<PaneWrapper />)

  expect(screen.getByText('Refactored auth')).toBeInTheDocument()
  expect(spawnMock).not.toHaveBeenCalled()

  fireEvent.click(screen.getByRole('button', { name: /Resume Session/i }))

  await waitFor(() => {
    expect(spawnMock).toHaveBeenCalledTimes(1)
  })
  expect(spawnMock.mock.calls[0]?.[0]).toMatchObject({
    paneId: 'pane-h1',
    program: 'claude',
    args: ['--model', 'opus', '--resume', 'sess-xyz'],
    resumeArgIndex: 2,
  })
})

test.each(['new-session', null])('stores fallback session ID %s instead of the discarded ID', async (replacementSessionId) => {
  seedHibernatedPane()
  vi.mocked(tauriLib.spawnPanePty).mockResolvedValueOnce({
    discardedSessionId: 'sess-xyz',
    replacementSessionId,
  })
  render(<PaneWrapper />)
  fireEvent.click(screen.getByRole('button', { name: /Resume Session/i }))

  await waitFor(() => {
    expect(useWorkspaceStore.getState().panesById['pane-h1'].resumeSessionId).toBe(replacementSessionId)
  })
})

test('retains a queued prompt on write failure and removes it after a successful retry', async () => {
  seedHibernatedPane()
  const store = useWorkspaceStore.getState()
  store.clearPromptQueue('pane-h1')
  store.enqueuePrompt('pane-h1', 'first')
  store.enqueuePrompt('pane-h1', 'second')
  const spawn = vi.mocked(tauriLib.spawnPanePty)
  const write = vi.mocked(tauriLib.writePty)
  write.mockClear()
  let fail!: (reason: Error) => void
  write.mockImplementationOnce(() => new Promise((_, reject) => { fail = reject }))
  const queue = () => useWorkspaceStore.getState().queuedPrompts['pane-h1'].map((prompt) => prompt.text)
  render(<PaneWrapper />)
  fireEvent.click(screen.getByRole('button', { name: /Resume Session/i }))
  const onEvent = spawn.mock.calls.at(-1)![1]
  const idle = () => onEvent({ event: 'attention', data: { state: 'idle', latestWords: null } })
  act(() => { idle(); idle() })
  expect(write).toHaveBeenCalledExactlyOnceWith('pane-h1', 'first\n')
  expect(queue()).toEqual(['first', 'second'])
  await act(async () => fail(new Error('PTY closed')))
  expect(queue()).toEqual(['first', 'second'])
  await act(async () => idle())
  expect(write).toHaveBeenCalledTimes(2)
  expect(queue()).toEqual(['second'])
})
