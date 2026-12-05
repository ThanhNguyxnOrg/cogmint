import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { expect, test, vi } from 'vitest'

vi.mock('../../lib/tauri', () => ({
  scanLooseEnds: vi.fn(async () => ({ sessionId: 's1', added: 0, looseEnds: [] })),
  listLooseEnds: vi.fn(async () => [
    {
      id: 1,
      harnessId: 'claude',
      sessionId: 'sess-1',
      worktreePath: '/wt/a',
      text: 'write the retry test',
      status: 'open',
      createdAt: 0,
      resolvedAt: null,
    },
  ]),
  resolveLooseEnd: vi.fn(async () => {}),
  isTauriRuntime: () => false,
}))

test('LooseEnds lists open items and blocks-removal notice', async () => {
  const { LooseEnds } = await import('./LooseEnds')
  render(<LooseEnds />)
  await waitFor(() => expect(screen.getByText('write the retry test')).toBeTruthy())
  expect(screen.getByText(/deleting its worktree is refused/)).toBeTruthy()
  expect(screen.getByText('/wt/a')).toBeInTheDocument()
})

test('scan button reports the result and refreshes the list', async () => {
  const scan = vi.mocked(await import('../../lib/tauri')).scanLooseEnds
  const list = vi.mocked(await import('../../lib/tauri')).listLooseEnds
  list.mockResolvedValue([
    { id: 7, harnessId: 'claude', sessionId: 's1', worktreePath: '/wt', text: 'add tests', status: 'open', createdAt: 0, resolvedAt: null },
    { id: 8, harnessId: 'claude', sessionId: 's1', worktreePath: '/wt', text: 'update docs', status: 'open', createdAt: 0, resolvedAt: null },
  ])
  const { LooseEnds } = await import('./LooseEnds')
  scan.mockResolvedValueOnce({ sessionId: 's1', added: 2, looseEnds: [] })
  scan.mockResolvedValueOnce({ sessionId: null, added: 0, looseEnds: [] })
  render(<LooseEnds workspacePath="/wt" />)
  fireEvent.click(screen.getByRole('button', { name: 'Rescan' }))
  await waitFor(() => expect(screen.getByText('Found 2 loose end(s) in the latest sessions.')).toBeTruthy())
  expect(scan).toHaveBeenCalledWith('claude', '/wt')
  expect(scan).toHaveBeenCalledWith('codex', '/wt')
})
