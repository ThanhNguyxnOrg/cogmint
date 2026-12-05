import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { GoogleConnectors } from './GoogleConnectors'

test('authorizes the chosen provider with its own polling settings and clears the secret', async () => {
  const oldWorkspaces = useWorkspaceStore.getState().workspaces
  useWorkspaceStore.setState({ workspaces: [{
    id: 'w', projectId: 'p', name: 'Repo', path: '/repo',
    branch: null, isGitRepo: true, isWorktree: false, shellProfile: null, trusted: false,
  }] })
  const settings = {
    workspaceId: 'w', intervalSecs: 300, query: '', labelId: 'INBOX', calendarId: 'primary', leadMinutes: 45,
  }
  const list = vi.spyOn(tauri, 'listGoogleConnectors').mockResolvedValue([])
  const connect = vi.spyOn(tauri, 'connectGoogle').mockImplementation(async () => {
    list.mockResolvedValue([{
      provider: 'calendar', settings, enabled: true, lastPolledAt: null, lastError: null, nextPollAt: 0,
    }])
  })
  const { unmount } = render(<GoogleConnectors />)
  try {
    await waitFor(() => expect(list).toHaveBeenCalled())
    fireEvent.click(screen.getByRole('button', { name: 'Connect Google Calendar' }))
    expect(screen.queryByLabelText('Gmail label ID (optional)')).not.toBeInTheDocument()
    fireEvent.change(screen.getByLabelText('Lead time (minutes)'), { target: { value: '45' } })
    fireEvent.change(screen.getByLabelText('Desktop OAuth client ID'), { target: { value: 'desktop-id' } })
    fireEvent.change(screen.getByLabelText('Desktop OAuth client secret'), { target: { value: 'desktop-secret' } })
    fireEvent.click(screen.getByRole('button', { name: 'Authorize in browser' }))
    expect(await screen.findByText('Google Calendar · Enabled')).toBeInTheDocument()
    expect(connect).toHaveBeenCalledWith('calendar', settings, 'desktop-id', 'desktop-secret')
    fireEvent.click(screen.getByRole('button', { name: 'Edit' }))
    expect(screen.getByLabelText('Lead time (minutes)')).toHaveValue(45)
    expect(screen.queryByLabelText('Desktop OAuth client secret')).not.toBeInTheDocument()
  } finally {
    unmount()
    vi.restoreAllMocks()
    useWorkspaceStore.setState({ workspaces: oldWorkspaces })
  }
})
