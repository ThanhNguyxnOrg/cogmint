import { act, fireEvent, render, screen, within } from '@testing-library/react'
import { QRCodeSVG } from 'qrcode.react'
import { expect, test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { onPanePaste } from '../../lib/terminalPaste'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { Remote } from './Remote'

async function renderRemote() {
  const view = render(<Remote />)
  await act(async () => {})
  return view
}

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
    await renderRemote()
    expect(screen.getByText(/Observer devices can read the phone page/)).toBeInTheDocument()
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Start pairing' })))
    expect(await screen.findByText('ABCD2345')).toBeInTheDocument()
    expect(screen.queryByRole('img', { name: 'Companion pairing QR code' })).not.toBeInTheDocument()
    expect(screen.getByText(/Set and save a companion address/)).toBeInTheDocument()
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Redeem on this machine' })))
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

test('saves a companion address and renders a fresh QR with a countdown and fragment-only code', async () => {
  const key = 'cogmint:companionAddress'
  const list = vi.spyOn(tauri, 'listDevices').mockResolvedValue([])
  vi.useFakeTimers()
  const start = vi.spyOn(tauri, 'startPairing')
    .mockImplementationOnce(async () => ({ code: 'ABCD2345', expiresAtMs: Date.now() + 2_000, scope: 'observer' }))
    .mockImplementationOnce(async () => ({ code: 'EFGH6789', expiresAtMs: Date.now() + 120_000, scope: 'observer' }))
  try {
    const view = await renderRemote()
    fireEvent.change(screen.getByLabelText('Companion address'), { target: { value: 'https://host.tailnet.ts.net/phone/' } })
    fireEvent.click(screen.getByRole('button', { name: 'Save address' }))
    view.unmount()
    await renderRemote()
    expect(screen.getByLabelText('Companion address')).toHaveValue('https://host.tailnet.ts.net')
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Start pairing' })))
    const qr = () => screen.getByRole('img', { name: 'Companion pairing QR code' })
    const expected = render(<QRCodeSVG value="https://host.tailnet.ts.net/phone#pair=ABCD2345" size={160} marginSize={4} />)
    expect(qr().querySelector('path:last-child')).toHaveAttribute(
      'd', expected.container.querySelector('path:last-child')?.getAttribute('d'),
    )
    const previousQr = qr().innerHTML
    expect(screen.getByText('Expires in 0:02')).toBeInTheDocument()
    act(() => vi.advanceTimersByTime(1_000))
    expect(screen.getByText('Expires in 0:01')).toBeInTheDocument()
    act(() => vi.advanceTimersByTime(1_000))
    expect(screen.getByText(/Pairing code expired/)).toBeInTheDocument()
    expect(screen.queryByRole('img', { name: 'Companion pairing QR code' })).not.toBeInTheDocument()
    expect(screen.queryByText('ABCD2345')).not.toBeInTheDocument()

    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Regenerate code' })))
    expect(start).toHaveBeenCalledTimes(2)
    expect(screen.getByText('EFGH6789')).toBeInTheDocument()
    expect(screen.getByText('Expires in 2:00')).toBeInTheDocument()
    expect(qr().innerHTML).not.toBe(previousQr)
    expect(window.localStorage.getItem(key)).toBe('https://host.tailnet.ts.net')
  } finally {
    vi.useRealTimers()
    list.mockRestore()
    start.mockRestore()
    window.localStorage.removeItem(key)
  }
})

test('requires HTTPS Tailscale Serve for phones and warns that loopback is local only', async () => {
  const key = 'cogmint:companionAddress'
  const list = vi.spyOn(tauri, 'listDevices').mockResolvedValue([])
  const start = vi.spyOn(tauri, 'startPairing').mockResolvedValue({
    code: 'ABCD2345', expiresAtMs: Date.now() + 120_000, scope: 'observer',
  })
  try {
    await renderRemote()
    const input = screen.getByLabelText('Companion address')
    const save = screen.getByRole('button', { name: 'Save address' })
    fireEvent.change(input, { target: { value: 'http://example.org' } })
    expect(save).toBeDisabled()
    expect(screen.getByText(/Use an HTTPS .ts.net address from/)).toBeInTheDocument()
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Start pairing' })))
    expect(await screen.findByText('ABCD2345')).toBeInTheDocument()
    expect(screen.queryByRole('img', { name: 'Companion pairing QR code' })).not.toBeInTheDocument()

    expect(window.localStorage.getItem(key)).toBeNull()
    fireEvent.change(input, { target: { value: 'http://192.168.1.2' } })
    expect(save).toBeDisabled()
    expect(screen.getByText(/Use an HTTPS .ts.net address from/)).toBeInTheDocument()
    fireEvent.change(input, { target: { value: 'http://100.64.0.1' } })
    expect(save).toBeDisabled()
    fireEvent.change(input, { target: { value: 'http://localhost:7810' } })
    expect(save).toBeDisabled()
    expect(input).toHaveAttribute('aria-invalid', 'true')
    expect(screen.getByText(/Use an HTTPS .ts.net address from/)).toHaveTextContent('127.0.0.1 or [::1]')
    fireEvent.change(input, { target: { value: 'http://127.0.0.1:7810' } })
    expect(save).toBeEnabled()
    expect(screen.getByText(/Only this computer can reach the loopback address/)).toBeInTheDocument()
    fireEvent.change(input, { target: { value: 'https://host.tailnet.ts.net' } })
    expect(save).toBeEnabled()
    expect(screen.queryByText(/Only this computer can reach the loopback address/)).not.toBeInTheDocument()
    fireEvent.click(save)
    expect(screen.getByRole('img', { name: 'Companion pairing QR code' })).toBeInTheDocument()
    fireEvent.change(input, { target: { value: 'https://another.example.org' } })
    expect(save).toBeDisabled()
    expect(screen.queryByRole('img', { name: 'Companion pairing QR code' })).not.toBeInTheDocument()
    fireEvent.change(input, { target: { value: 'http://[fe80::1]' } })
    expect(save).toBeDisabled()
    expect(input).toHaveAttribute('aria-invalid', 'true')
    expect(screen.getByText(/Use an HTTPS .ts.net address from/)).toBeInTheDocument()
    expect(window.localStorage.getItem(key)).toBe('https://host.tailnet.ts.net')
  } finally {
    list.mockRestore()
    start.mockRestore()
    window.localStorage.removeItem(key)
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
    await renderRemote()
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
    act(() => useWorkspaceStore.setState(useWorkspaceStore.getInitialState()))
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
    const view = await renderRemote()
    await screen.findByText(draft.text)
    await act(async () => fireEvent.click(screen.getByRole('button', { name: 'Send' })))
    expect(dismiss).toHaveBeenCalledTimes(failedWrite ? 0 : 1)
    expect(screen.getByText(status)).toBeInTheDocument()
    view.unmount()
    await renderRemote()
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
    act(() => useWorkspaceStore.setState(useWorkspaceStore.getInitialState()))
  }
})
