import { fireEvent, render, screen } from '@testing-library/react'
import { expect, test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { Remote } from './Remote'

test('shows the local pairing token after redemption until it is dismissed', async () => {
  const list = vi.spyOn(tauri, 'listDevices').mockResolvedValue([])
  const start = vi.spyOn(tauri, 'startPairing').mockResolvedValue({
    code: 'ABCD2345', expiresAtMs: Date.now() + 120_000, scope: 'observer',
  })
  const redeem = vi.spyOn(tauri, 'redeemPairing').mockResolvedValue({
    token: 'test-token',
    device: { id: 'test', label: 'paired device', scope: 'observer', createdAt: 0, lastSeenAt: null, revoked: false },
  })
  try {
    render(<Remote />)
    expect(screen.getByText(/No remote listener or terminal control/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Start pairing' }))
    expect(await screen.findByText('ABCD2345')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Redeem on this machine (test)' }))
    expect(await screen.findByText('test-token')).toBeInTheDocument()
    expect(screen.queryByText('ABCD2345')).not.toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Dismiss token' }))
    expect(screen.queryByText('test-token')).not.toBeInTheDocument()
  } finally {
    list.mockRestore()
    start.mockRestore()
    redeem.mockRestore()
  }
})
