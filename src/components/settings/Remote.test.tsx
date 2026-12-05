import { act, fireEvent, render, screen, within } from '@testing-library/react'
import { expect, test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { onPanePaste } from '../../lib/terminalPaste'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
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
    expect(screen.getByText(/Observer devices can read the phone page/)).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Start pairing' }))
    expect(await screen.findByText('ABCD2345')).toBeInTheDocument()
    fireEvent.click(screen.getByRole('button', { name: 'Redeem on this machine' }))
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

test('starts and stops the phone listener with a loopback bind address', async () => {
  const url = 'http://[::1]:7810/phone'
  const status = vi.spyOn(tauri, 'phoneListenerUrl').mockResolvedValue(null)
  const start = vi.spyOn(tauri, 'startPhoneListener').mockResolvedValue(url)
  const stop = vi.spyOn(tauri, 'stopPhoneListener').mockResolvedValue(undefined)
  try {
    render(<Remote />)
    const startButton = screen.getByRole('button', { name: 'Start phone listener' })
    expect(startButton).toBeDisabled()
    await act(async () => {})
    const bind = screen.getByRole('combobox', { name: 'Loopback IP address' })
    expect(bind).toHaveValue('127.0.0.1')
    expect(within(bind).getAllByRole('option').map((option) => option.getAttribute('value'))).toEqual(['127.0.0.1', '::1'])
    fireEvent.change(bind, { target: { value: '::1' } })
    fireEvent.click(startButton)
    expect(await screen.findByText(url)).toBeInTheDocument()
    expect(start).toHaveBeenCalledExactlyOnceWith('::1', 7810)
    expect(bind).toBeDisabled()
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Stop phone listener' })))
    expect(stop).toHaveBeenCalledTimes(1)
    expect(screen.queryByText(url)).not.toBeInTheDocument()
  } finally {
    status.mockRestore()
    start.mockRestore()
    stop.mockRestore()
  }
})

test('a queued terminal key reaches the local reply command only after Send', async () => {
  const draft = { id: 'reply-1', paneId: 'reply-pane', deviceLabel: 'Phone', text: 'Enter', replyKey: 'enter' as const }
  const list = vi.spyOn(tauri, 'listPromptDrafts').mockResolvedValue([draft])
  const send = vi.spyOn(tauri, 'sendDraftReply').mockResolvedValue(undefined)
  const dismiss = vi.spyOn(tauri, 'dismissPromptDraft').mockResolvedValue(undefined)
  useWorkspaceStore.getState().addPane('ws-1', {
    id: draft.paneId, workspaceId: 'ws-1', harnessId: 'claude', title: 'Claude',
    pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [],
    attentionState: 'needs_attention', latestWords: null,
  })
  try {
    render(<Remote />)
    await screen.findByText('Terminal key: Enter')
    expect(send).not.toHaveBeenCalled()
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Send' })))
    expect(send).toHaveBeenCalledExactlyOnceWith(draft.id)
    expect(dismiss).toHaveBeenCalledExactlyOnceWith(draft.id)
  } finally {
    useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
    list.mockRestore()
    send.mockRestore()
    dismiss.mockRestore()
  }
})

test('a draft is held during an approval and reaches local paste only after Send', async () => {
  const draft = { id: 'draft-1', paneId: 'pane-1', deviceLabel: 'Paired client', text: 'Review this diff.' }
  const list = vi.spyOn(tauri, 'listPromptDrafts').mockResolvedValue([draft])
  const dismiss = vi.spyOn(tauri, 'dismissPromptDraft').mockResolvedValue(undefined)
  let confirmWrite!: () => void
  const paste = vi.fn(() => new Promise<void>((resolve) => { confirmWrite = resolve }))
  const stop = onPanePaste(draft.paneId, paste)
  useWorkspaceStore.getState().addPane('ws-1', {
    id: draft.paneId, workspaceId: 'ws-1', harnessId: 'claude', title: 'Claude',
    pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [],
    attentionState: 'needs_attention', latestWords: null,
  })
  try {
    render(<Remote />)
    expect(await screen.findByText(draft.text)).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Start MCP draft bridge' })).toBeInTheDocument()
    const send = screen.getByRole('button', { name: 'Send' })
    expect(send).toBeDisabled()
    fireEvent.click(send)
    expect(paste).not.toHaveBeenCalled()
    act(() => useWorkspaceStore.getState().updatePaneAttention(draft.paneId, 'idle', null))
    expect(send).toBeEnabled()
    expect(paste).not.toHaveBeenCalled()
    await act(async () => fireEvent.click(send))
    expect(paste).toHaveBeenCalledExactlyOnceWith(draft.text)
    expect(dismiss).not.toHaveBeenCalled()
    await act(async () => confirmWrite())
    expect(dismiss).toHaveBeenCalledWith(draft.id)
    expect(screen.queryByText(draft.text)).not.toBeInTheDocument()
  } finally {
    stop()
    list.mockRestore()
    dismiss.mockRestore()
    useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
  }
})

test.each([
  { failedWrite: true, status: /Delivery is uncertain/ },
  { failedWrite: false, status: /Already pasted/ },
])('a draft cannot be sent twice if delivery or cleanup fails: $failedWrite', async ({ failedWrite, status }) => {
  const draft = { id: `draft-${failedWrite}`, paneId: 'pane-1', deviceLabel: 'Paired client', text: 'Review this diff.' }
  const list = vi.spyOn(tauri, 'listPromptDrafts').mockResolvedValue([draft])
  const dismiss = vi.spyOn(tauri, 'dismissPromptDraft').mockResolvedValue(undefined)
  if (!failedWrite) dismiss.mockRejectedValueOnce(new Error('cleanup failed'))
  const paste = vi.fn(async () => {
    if (failedWrite) throw new Error('write failed')
  })
  const stop = onPanePaste(draft.paneId, paste)
  useWorkspaceStore.getState().addPane('ws-1', {
    id: draft.paneId, workspaceId: 'ws-1', harnessId: 'claude', title: 'Claude',
    pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [],
    attentionState: 'idle', latestWords: null,
  })
  try {
    const view = render(<Remote />)
    await screen.findByText(draft.text)
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Send' })))
    expect(dismiss).toHaveBeenCalledTimes(failedWrite ? 0 : 1)
    expect(screen.getByText(status)).toBeInTheDocument()
    view.unmount()
    render(<Remote />)
    await screen.findByText(draft.text)
    const send = screen.getByRole('button', { name: 'Send' })
    expect(send).toBeDisabled()
    fireEvent.click(send)
    expect(paste).toHaveBeenCalledExactlyOnceWith(draft.text)
    // Dismiss can be retried independently of delivery.
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Dismiss' })))
    expect(screen.queryByText(draft.text)).not.toBeInTheDocument()
  } finally {
    stop()
    list.mockRestore()
    dismiss.mockRestore()
    useWorkspaceStore.setState(useWorkspaceStore.getInitialState())
  }
})
