import { useRef, useState } from 'react'
import { sendTestReply } from '../../lib/tauri'
import type { ReplyConnector } from '../../types/ipc'
import { Btn } from '../ui/Primitives'

export function useTestReply(source: ReplyConnector) {
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)
  const revision = useRef(0)

  const clear = () => {
    revision.current += 1
    setNotice(null)
  }

  const send = async () => {
    const sentRevision = revision.current
    setBusy(true)
    setNotice(null)
    try {
      await sendTestReply(source)
      if (sentRevision === revision.current) {
        setNotice('Test reply sent. Check the conversation from the latest verified delivery.')
      }
    } catch (error) {
      if (sentRevision === revision.current) {
        setNotice(error && typeof error === 'object' && !(error instanceof Error) && 'message' in error
          ? String(error.message)
          : String(error))
      }
    } finally {
      setBusy(false)
    }
  }

  return { busy, notice, clear, send }
}

export function TestReplyButton({ reply, disabled }: { reply: ReturnType<typeof useTestReply>; disabled: boolean }) {
  return (
    <div className="space-y-1">
      <Btn variant="ghost" disabled={disabled || reply.busy} onClick={reply.send}>
        {reply.busy ? 'Sending…' : 'Send a test reply'}
      </Btn>
      <p className="text-[10px] text-fg-2">Uses saved settings and the latest verified delivery.</p>
      {reply.notice && <p role="status" className="text-[10px] text-fg-2">{reply.notice}</p>}
    </div>
  )
}
