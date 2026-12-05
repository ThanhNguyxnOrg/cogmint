import { fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { updateDesignPreview } from '../../lib/designMode'
import { DesignMode } from './DesignMode'

vi.mock('../../lib/tauri', () => ({ isTauriRuntime: () => true }))
vi.mock('../../lib/designMode', async (importOriginal) => ({
  ...await importOriginal<typeof import('../../lib/designMode')>(),
  openDesignPreview: vi.fn().mockResolvedValue(undefined),
  placeDesignPreview: vi.fn().mockResolvedValue(undefined),
  closeDesignPreview: vi.fn().mockResolvedValue(undefined),
  updateDesignPreview: vi.fn(async (_id, action) => ({
    status: action.kind === 'cancel' ? 'idle' : 'picking',
  })),
}))

afterEach(() => vi.unstubAllGlobals())

test('Escape cancels the webview picker while focus is in the panel', async () => {
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    disconnect() {}
  })
  render(<DesignMode visible workspaceId={null} onPaste={vi.fn()} />)
  fireEvent.click(screen.getByRole('button', { name: 'Load' }))
  await waitFor(() => expect(screen.getByRole('button', { name: 'Pick element' })).toBeEnabled())
  fireEvent.click(screen.getByRole('button', { name: 'Pick element' }))
  expect(await screen.findByRole('status')).toHaveTextContent('Esc cancels')

  const url = screen.getByRole('textbox', { name: 'Preview URL' })
  url.focus()
  fireEvent.keyDown(url, { key: 'Escape' })
  expect(updateDesignPreview).toHaveBeenCalledWith(expect.any(String), { kind: 'cancel' })
  await waitFor(() => expect(screen.getByRole('button', { name: 'Pick element' })).toBeEnabled())
})
