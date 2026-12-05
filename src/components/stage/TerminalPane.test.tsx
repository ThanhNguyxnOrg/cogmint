import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { StrictMode } from 'react'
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

function PaneWrapper({ trusted = true, onTrust }: { trusted?: boolean; onTrust?: () => void }) {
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
        trusted,
        shellProfile: null,
      }}
      onTrust={onTrust}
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
          resumeFlag: '--resume',
      }}
    />
  )
}

function seedHibernatedPane(attentionState: 'hibernated' | 'orphaned' = 'hibernated', resumeSessionId: string | null = 'sess-xyz') {
  useWorkspaceStore.setState({
    panesById: {
      'pane-h1': {
        id: 'pane-h1',
        workspaceId: 'ws-1',
        harnessId: 'claude',
        title: 'Claude Code',
        pinned: false,
        resumeSessionId,
        lastSummary: 'Refactored auth',
        customArgs: ['--model', 'opus'],
        attentionState,
        latestWords: 'Refactored auth',
        unread: false,
        shellProfile: 'wsl:Ubuntu',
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
    workspaceId: 'ws-1',
    program: 'claude',
    shellProfile: 'wsl:Ubuntu',
    args: ['--model', 'opus', '--resume', 'sess-xyz'],
    resumeArgIndex: 2,
  })
})

test('Restricted Mode blocks restoring or waking a terminal and offers a trust action', () => {
  const spawn = vi.mocked(tauriLib.spawnPanePty)
  spawn.mockClear()
  const onTrust = vi.fn()
  seedHibernatedPane('orphaned')
  render(<PaneWrapper trusted={false} onTrust={onTrust} />)
  expect(screen.getByText('Restricted Mode')).toBeVisible()
  expect(screen.queryByRole('button', { name: /resume interrupted session/i })).not.toBeInTheDocument()
  fireEvent.click(screen.getByRole('button', { name: 'Trust Workspace' }))
  act(() => useWorkspaceStore.getState().updatePaneAttention('pane-h1', 'idle'))
  expect(onTrust).toHaveBeenCalledOnce()
  expect(spawn).not.toHaveBeenCalled()
})

test('an awake trusted pane spawns only once when React replays effects', async () => {
  const spawn = vi.mocked(tauriLib.spawnPanePty)
  spawn.mockClear()
  seedHibernatedPane()
  useWorkspaceStore.getState().updatePaneAttention('pane-h1', 'idle')
  await act(async () => { render(<StrictMode><PaneWrapper /></StrictMode>) })
  expect(spawn).toHaveBeenCalledOnce()
})

test('orphaned pane waits for explicit resume and retains the session ID', async () => {
  const spawnMock = vi.mocked(tauriLib.spawnPanePty)
  spawnMock.mockClear()
  seedHibernatedPane('orphaned')
  render(<PaneWrapper />)

  expect(spawnMock).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Resume interrupted session' }))

  await waitFor(() => expect(spawnMock).toHaveBeenCalledTimes(1))
  expect(spawnMock.mock.calls[0]?.[0].args).toContain('sess-xyz')
})

test('a dormant pane without a session ID only offers to start fresh', async () => {
  const spawnMock = vi.mocked(tauriLib.spawnPanePty)
  spawnMock.mockClear()
  seedHibernatedPane('hibernated', null)
  render(<PaneWrapper />)

  expect(screen.queryByRole('button', { name: /Resume/i })).not.toBeInTheDocument()
  expect(spawnMock).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Start Fresh' }))

  await waitFor(() => expect(spawnMock).toHaveBeenCalledTimes(1))
  expect(spawnMock.mock.calls[0]?.[0].args).toEqual(['--model', 'opus'])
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

test('idle notifications do not automatically send queued prompts', async () => {
  seedHibernatedPane()
  const store = useWorkspaceStore.getState()
  store.clearPromptQueue('pane-h1')
  store.enqueuePrompt('pane-h1', 'first')
  store.enqueuePrompt('pane-h1', 'second')
  const spawn = vi.mocked(tauriLib.spawnPanePty)
  const write = vi.mocked(tauriLib.writePty)
  write.mockClear()
  const queue = () => useWorkspaceStore.getState().queuedPrompts['pane-h1'].map((prompt) => prompt.text)
  render(<PaneWrapper />)
  fireEvent.click(screen.getByRole('button', { name: /Resume Session/i }))
  await act(async () => {})
  const onEvent = spawn.mock.calls.at(-1)![1]
  const idle = () => onEvent({ event: 'attention', data: { state: 'idle', latestWords: null } })
  act(() => { idle(); idle() })
  expect(write).not.toHaveBeenCalled()
  expect(queue()).toEqual(['first', 'second'])
  store.clearPromptQueue('pane-h1')
})
