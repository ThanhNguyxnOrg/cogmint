import { useCallback, useEffect, useRef, useState } from 'react'
import { pasteIntoPane } from '../../lib/terminalPaste'
import { cancelDictation, startDictation, stopDictation } from '../../lib/tauri'
import { useSettingsStore } from '../../stores/useSettingsStore'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { SplitNode } from '../../types/workspace'

type Phase = 'idle' | 'starting' | 'recording' | 'transcribing' | 'cancelling'

interface Session {
  paneId: string
  phase: Exclude<Phase, 'idle'>
  timer?: number
}

function focusedPaneId(): string | null {
  const { activeWorkspaceId, focusedLeafId, treesByWorkspaceId } = useWorkspaceStore.getState()
  if (!activeWorkspaceId || !focusedLeafId) return null
  const find = (node: SplitNode | null): string | null => {
    if (!node) return null
    if (node.type === 'leaf') return node.id === focusedLeafId ? node.activePaneId : null
    return find(node.first) ?? find(node.second)
  }
  return find(treesByWorkspaceId[activeWorkspaceId] ?? null)
}

function messageFor(error: unknown): string {
  if (typeof error === 'string') return error
  if (error && typeof error === 'object' && 'message' in error && typeof error.message === 'string') {
    return error.message
  }
  return 'Dictation failed.'
}

export function useDictation(canStart: boolean) {
  const session = useRef<Session | null>(null)
  const [phase, setPhase] = useState<Phase>('idle')
  const [notice, setNotice] = useState<{ message: string; transcript?: string } | null>(null)

  useEffect(() => () => {
    const current = session.current
    session.current = null
    if (current?.phase === 'recording') {
      window.clearTimeout(current.timer)
      void cancelDictation().catch(() => {})
    }
  }, [])

  const finish = useCallback(async (cancel: boolean) => {
    const current = session.current
    if (current?.phase !== 'recording') return
    window.clearTimeout(current.timer)
    current.phase = cancel ? 'cancelling' : 'transcribing'
    setPhase(current.phase)
    try {
      if (cancel) {
        await cancelDictation()
        return
      }
      const transcript = await stopDictation()
      if (session.current !== current) return
      if (!transcript) {
        setNotice({ message: 'No speech was recognized.' })
        return
      }
      try {
        if (focusedPaneId() === current.paneId && await pasteIntoPane(current.paneId, transcript)) return
      } catch {
        // Keep the transcript if the pane could not accept it.
      }
      if (session.current === current) {
        setNotice({ message: 'The original pane could not accept dictation. Copy the transcript below.', transcript })
      }
    } catch (error) {
      if (session.current === current) setNotice({ message: messageFor(error) })
    } finally {
      if (session.current === current) {
        session.current = null
        setPhase('idle')
      }
    }
  }, [])

  const toggle = useCallback(async () => {
    if (session.current) {
      await finish(false)
      return
    }
    if (!canStart) return
    const paneId = focusedPaneId()
    if (!paneId) {
      setNotice({ message: 'Focus a terminal pane before starting dictation.' })
      return
    }
    const current: Session = { paneId, phase: 'starting' }
    session.current = current
    setNotice(null)
    setPhase('starting')
    const { binaryPath, modelPath, language } = useSettingsStore.getState().dictation
    try {
      await startDictation({ binaryPath: binaryPath.trim(), modelPath: modelPath.trim(), language: language.trim().toLowerCase() || 'auto' })
      if (session.current !== current) {
        await cancelDictation()
        return
      }
      current.phase = 'recording'
      current.timer = window.setTimeout(() => void finish(false), 60_000)
      setPhase('recording')
    } catch (error) {
      if (session.current === current) {
        session.current = null
        setPhase('idle')
        setNotice({ message: messageFor(error) })
      }
    }
  }, [canStart, finish])

  return { phase, notice, toggle, finish, dismiss: () => setNotice(null) }
}
