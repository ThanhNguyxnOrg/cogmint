import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { test, vi } from 'vitest'
import * as tauri from '../../lib/tauri'
import { Telegram } from './Telegram'

test('the test reply button sends the last update back telegram', async () => {
  vi.spyOn(tauri, 'getTelegramSettings').mockResolvedValue({
    botToken: '123456:ABC-DEF',
    secretToken: 'AlPhAbEt-123_',
    allowedChats: [123456789],
    enabled: true,
  })
  const reply = vi.spyOn(tauri, 'sendTestReply').mockResolvedValue(undefined)
  try {
    render(<Telegram />)
    fireEvent.click(screen.getByRole('button', { name: 'Send a test reply' }))
    await waitFor(() => expect(reply).toHaveBeenCalledWith('telegram'))
    expect(await screen.findByText(/Test reply sent/)).toBeInTheDocument()
  } finally {
    vi.restoreAllMocks()
  }
})