import { act, fireEvent, render, screen } from '@testing-library/react'
import { expect, test, vi } from 'vitest'
import * as linear from '../../lib/linear'
import * as tauri from '../../lib/tauri'
import { Linear } from './Linear'

test('configures a Linear assignment trigger without reading credentials back', async () => {
  const workspaces = [{
    id: 'w', projectId: 'p', name: 'Repo', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, shellProfile: null, trusted: false,
  }]
  const blank = { enabled: false, workspaceId: '', hasWebhookSecret: false, authMode: null, userId: null }
  const connected = { ...blank, authMode: 'apiKey', userId: 'test-user' } as const
  vi.spyOn(tauri, 'isTauriRuntime').mockReturnValue(true)
  vi.spyOn(linear, 'getLinearSettings').mockResolvedValue(blank)
  const verify = vi.spyOn(linear, 'connectLinearApiKey').mockResolvedValue(connected)
  const save = vi.spyOn(linear, 'saveLinearSettings').mockResolvedValue({
    ...connected, enabled: true, workspaceId: 'w', hasWebhookSecret: true,
  })
  try {
    await act(async () => { render(<Linear port={7808} workspaces={workspaces} />) })
    expect(screen.getByText('http://127.0.0.1:7808/linear/events')).toBeInTheDocument()
    expect(screen.getByText('http://localhost:7810/linear/oauth/callback')).toBeInTheDocument()
    expect(screen.getByRole('checkbox', { name: 'Enable Linear job intake' })).toBeDisabled()
    fireEvent.change(screen.getByLabelText('Connection method'), { target: { value: 'apiKey' } })
    fireEvent.change(screen.getByLabelText('Personal API key'), { target: { value: 'fake-api-key' } })
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Verify API key' })) })
    expect(await screen.findByText(/API key owner for assigned issues: test-user/)).toBeInTheDocument()
    expect(verify).toHaveBeenCalledWith('fake-api-key')
    expect(screen.queryByLabelText('Personal API key')).not.toBeInTheDocument()

    fireEvent.change(screen.getByLabelText('Webhook signing secret'), { target: { value: 'fake-signing-secret-for-test' } })
    fireEvent.change(screen.getByLabelText('Job workspace'), { target: { value: 'w' } })
    fireEvent.click(screen.getByRole('checkbox', { name: 'Enable Linear job intake' }))
    await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Save Linear settings' })) })
    expect(await screen.findByText('Linear webhook settings saved.')).toBeInTheDocument()
    expect(save).toHaveBeenCalledWith(true, 'w', 'fake-signing-secret-for-test')
    expect(screen.getByLabelText('Webhook signing secret')).toHaveValue('')
  } finally {
    vi.restoreAllMocks()
  }
})
