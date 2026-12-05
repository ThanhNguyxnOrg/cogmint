import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import type { Automation } from '../../types/ipc'
import { Automations } from './Automations'

test('a paused automation with a customized agent remains editable but cannot be enabled', async () => {
  const automation: Automation = {
    id: 'a', name: 'Review', prompt: 'Old prompt', harnessId: 'claude', schedule: 'daily',
    minuteOfDay: 120, workspaceMode: 'existing', workspaceId: 'w', baseBranch: null,
    precheck: null, missedRunPolicy: 'skip', missedRunGraceMinutes: 0, enabled: false,
    nextRunAt: 0, lastRunAt: null, createdAt: 0, updatedAt: 0,
  }
  const list = vi.spyOn(tauri, 'listAutomations').mockResolvedValue([automation])
  const harnesses = vi.spyOn(tauri, 'listAutomationHarnesses').mockResolvedValue([])
  const save = vi.spyOn(tauri, 'saveAutomation').mockResolvedValue(automation)
  try {
    render(<Automations />)
    expect(await screen.findByRole('button', { name: 'Enable' })).toBeDisabled()
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }))
    fireEvent.change(screen.getByRole('textbox', { name: 'Prompt' }), { target: { value: 'New prompt' } })
    const saveButton = screen.getByRole('button', { name: 'Save automation' })
    expect(saveButton).toBeEnabled()
    fireEvent.click(saveButton)
    await waitFor(() => expect(save).toHaveBeenCalledWith(expect.objectContaining({
      id: 'a', prompt: 'New prompt', harnessId: 'claude', enabled: false,
    })))
    expect(await screen.findByText('Saved.')).toBeInTheDocument()
  } finally {
    list.mockRestore()
    harnesses.mockRestore()
    save.mockRestore()
  }
})
