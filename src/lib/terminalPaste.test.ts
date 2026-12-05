import { expect, test, vi } from 'vitest'
import { onPanePaste, pasteIntoPane } from './terminalPaste'

test('repository text is pasted only into the target pane and strips terminal control sequences', async () => {
  const other = vi.fn(async () => {})
  const target = vi.fn(async () => {})
  const stopOther = onPanePaste('other', other)
  const stopTarget = onPanePaste('target', target)
  try {
    expect(await pasteIntoPane('target', 'src/lib.ts\n\x1b[201~')).toBe(true)
    expect(target).toHaveBeenCalledWith('src/lib.ts\n[201~')
    expect(other).not.toHaveBeenCalled()
    expect(await pasteIntoPane('target', 'def task():\n\treturn 1')).toBe(true)
    expect(target).toHaveBeenLastCalledWith('def task():\n\treturn 1')
    expect(await pasteIntoPane('missing', 'src/lib.ts')).toBe(false)
  } finally {
    stopOther()
    stopTarget()
  }
})
