import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { listSessionEvents } from '../../lib/tauri'
import { expect, test, vi } from 'vitest'

vi.mock('../../lib/tauri', () => ({
  listSessionEvents: vi.fn(async () => [
    {
      harnessId: 'claude',
      sessionId: 'sess-abcdef123',
      eventKey: 'toolu_01',
      kind: 'tool',
      name: 'Edit',
      detail: '/repo/src/main.rs',
      timestampMs: 0,
    },
  ]),
  listSessionAttribution: vi.fn(async () => []),
  isTauriRuntime: () => false,
}))

test('SessionEvidence renders events loaded from local logs', async () => {
  const { SessionEvidence } = await import('./SessionEvidence')
  render(<SessionEvidence />)
  await waitFor(() => expect(screen.getByText('/repo/src/main.rs')).toBeTruthy())
  expect(screen.getByText('Edit')).toBeTruthy()
})

test('Refresh requests a log rescan but typing a filter only queries the cache', async () => {
  const { SessionEvidence } = await import('./SessionEvidence')
  render(<SessionEvidence />)
  await waitFor(() => expect(screen.getByText('Edit')).toBeTruthy())
  vi.mocked(listSessionEvents).mockClear()

  fireEvent.change(screen.getByPlaceholderText('Filter by session id…'), {
    target: { value: 'sess-abcdef123' },
  })
  expect(listSessionEvents).toHaveBeenLastCalledWith('sess-abcdef123', 200, false)

  fireEvent.click(screen.getAllByRole('button', { name: 'Refresh' })[0])
  await waitFor(() =>
    expect(listSessionEvents).toHaveBeenLastCalledWith('sess-abcdef123', 200, true),
  )
})