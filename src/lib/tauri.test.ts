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

test.each([true, false])('auto-open shows the fallback editor in-app regardless of native permissions (%s)', async (permissionGranted) => {
  vi.stubGlobal('__TAURI_INTERNALS__', {})
  vi.mocked(isPermissionGranted).mockResolvedValue(permissionGranted)
  vi.mocked(requestPermission).mockResolvedValue(permissionGranted ? 'granted' : 'denied')
  const outcome = {
    fellBack: true, preferredMissing: true,
    used: { kind: 'vsCode', label: 'VS Code', command: '/usr/local/bin/code' },
  }
  vi.mocked(invoke).mockResolvedValueOnce(outcome)
  const notice = vi.fn()
  window.addEventListener(EDITOR_FALLBACK_NOTICE, notice, { once: true })
  try {
    expect(await openInEditorAuto({ kind: 'zed' }, '/repo/file')).toEqual(outcome)
    expect(notice).toHaveBeenCalledWith(expect.objectContaining({
      detail: 'Your preferred editor is unavailable. Opened in VS Code.',
    }))
    expect(isPermissionGranted).not.toHaveBeenCalled()
    expect(requestPermission).not.toHaveBeenCalled()
    expect(sendNotification).not.toHaveBeenCalled()
  } finally {
    window.removeEventListener(EDITOR_FALLBACK_NOTICE, notice)
  }
})
