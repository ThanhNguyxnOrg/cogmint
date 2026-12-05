import { waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { sendNotification } from '@tauri-apps/plugin-notification'
import { openInEditorAuto } from './tauri'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/plugin-notification', () => ({
  isPermissionGranted: vi.fn(async () => true),
  sendNotification: vi.fn(),
}))

afterEach(() => vi.unstubAllGlobals())

test('auto-open notifies the user which editor was used for fallback', async () => {
  vi.stubGlobal('__TAURI_INTERNALS__', {})
  const outcome = {
    fellBack: true, preferredMissing: true,
    used: { kind: 'vsCode', label: 'VS Code', command: '/usr/local/bin/code' },
  }
  vi.mocked(invoke).mockResolvedValueOnce(outcome)
  expect(await openInEditorAuto({ kind: 'zed' }, '/repo/file')).toEqual(outcome)
  await waitFor(() => expect(sendNotification).toHaveBeenCalledWith({
    title: 'Opened in another editor',
    body: 'Your preferred editor is unavailable. Opened in VS Code.',
  }))
})
