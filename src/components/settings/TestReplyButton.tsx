import { useState } from 'react'
import { sendTestReply } from '../../lib/tauri'
import type { ReplyConnector } from '../../types/ipc'
import { Btn } from '../ui/Primitives'

export function TestReplyButton({ source, disabled }: { source: ReplyConnector; disabled: boolean }) {
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)

  const send = async () => {
    setBusy(true)
    setNotice(null)
    try {
      await sendTestReply(source)
      setNotice('Test reply sent. Check the conversation from the latest verified delivery.')
    } catch (error) {
      setNotice(error && typeof error === 'object' && 'message' in error ? String(error.message) : String(error))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-1">
      <Btn variant="ghost" disabled={disabled || busy} onClick={send}>
        {busy ? 'Sending…' : 'Send a test reply'}
      </Btn>
      <p className="text-[10px] text-fg-2">Uses saved settings and the latest verified delivery.</p>
      {notice && <p role="status" className="text-[10px] text-fg-2">{notice}</p>}
    </div>
  )
}
