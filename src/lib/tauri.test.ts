import { waitFor } from '@testing-library/react'
import { afterEach, expect, test, vi } from 'vitest'
import { invoke } from '@tauri-apps/api/core'
import { isPermissionGranted, requestPermission, sendNotification } from '@tauri-apps/plugin-notification'
import { EDITOR_FALLBACK_NOTICE, openInEditorAuto } from './tauri'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))
vi.mock('@tauri-apps/plugin-notification', () => ({
  isPermissionGranted: vi.fn(async () => true),
  requestPermission: vi.fn(),
  sendNotification: vi.fn(),
}))

afterEach(() => {
  vi.clearAllMocks()
  vi.unstubAllGlobals()
})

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

test('auto-open emits an in-app notice when permission is denied', async () => {
  vi.stubGlobal('__TAURI_INTERNALS__', {})
  vi.mocked(isPermissionGranted).mockResolvedValueOnce(false)
  vi.mocked(requestPermission).mockResolvedValueOnce('denied')
  vi.mocked(invoke).mockResolvedValueOnce({ fellBack: true, used: { label: 'VS Code' } })
  const notice = vi.fn()
  window.addEventListener(EDITOR_FALLBACK_NOTICE, notice, { once: true })
  try {
    await openInEditorAuto({ kind: 'zed' }, '/repo/file')
    await waitFor(() => expect(notice).toHaveBeenCalledWith(expect.objectContaining({
      detail: 'Your preferred editor is unavailable. Opened in VS Code.',
    })))
    expect(sendNotification).not.toHaveBeenCalled()
  } finally {
    window.removeEventListener(EDITOR_FALLBACK_NOTICE, notice)
  }
})
