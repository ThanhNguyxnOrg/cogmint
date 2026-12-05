import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { Quotas } from './Quotas'

test('saves a harness-scoped billing plan in the backend period format', async () => {
  const status = vi.spyOn(tauri, 'quotaStatus').mockResolvedValue([])
  const save = vi.spyOn(tauri, 'saveQuotaPlan').mockImplementation(async (plan) => plan)
  try {
    render(<Quotas summary={null} />)
    fireEvent.click(screen.getByRole('button', { name: 'New plan' }))
    fireEvent.change(screen.getByLabelText('Account label'), { target: { value: 'Local Codex' } })
    fireEvent.change(screen.getByLabelText('Metered harness'), { target: { value: 'codex' } })
    fireEvent.change(screen.getByLabelText('Window'), { target: { value: 'billing_period' } })
    fireEvent.change(screen.getByLabelText('Billing day (UTC)'), { target: { value: '31' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save plan' }))
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      account: 'Local Codex', harnessId: 'codex', period: { kind: 'billing_period', value: { day: 31 } },
    })))
    expect(await screen.findByText('Saved.')).toBeInTheDocument()
  } finally {
    status.mockRestore()
    save.mockRestore()
  }
})
