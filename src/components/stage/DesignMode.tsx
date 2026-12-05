import { useEffect, useRef, useState } from 'react'
import { Crosshair, Globe, RotateCw } from 'lucide-react'
import {
  buildDesignPrompt, closeDesignPreview, diffElements, openDesignPreview, placeDesignPreview,
  updateDesignPreview, usesStructuralSelector, type ElementSnapshot,
} from '../../lib/designMode'
import { isTauriRuntime } from '../../lib/tauri'
import { pasteIntoPane } from '../../lib/terminalPaste'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { PaneRuntimeState } from '../../types/workspace'
import { Btn } from '../ui/Primitives'

const fieldStyle = 'min-h-8 rounded-md border border-line bg-sunken px-2 text-xs text-fg [color-scheme:dark]'
const errorMessage = (error: unknown) => error instanceof Error ? error.message : String(error)

function canPaste(pane: PaneRuntimeState | undefined, workspaceId: string | null) {
  return pane?.workspaceId === workspaceId && !pane.overrideProgram
    && (pane.attentionState === 'idle' || pane.attentionState === 'working' || pane.attentionState === 'needs_attention')
}

function getBounds(element: HTMLElement) {
  const { x, y, width, height } = element.getBoundingClientRect()
  return { x, y, width, height }
}

export function DesignMode({ visible, workspaceId, onPaste }: {
  visible: boolean
  workspaceId: string | null
  onPaste: (paneId: string) => void
}) {
  const panesById = useWorkspaceStore((state) => state.panesById)
  const panes = Object.values(panesById).filter((pane) => canPaste(pane, workspaceId))
  const [url, setUrl] = useState('http://localhost:5173')
  const [preview, setPreview] = useState<{ url: string } | null>(null)
  const [readyId, setReadyId] = useState<string | null>(null)
  const [baseline, setBaseline] = useState<ElementSnapshot | null>(null)
  const [comparison, setComparison] = useState<{ element: ElementSnapshot; source: 'picked' | 'resolved' } | null>(null)
  const [picking, setPicking] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [target, setTarget] = useState('')
  const [instruction, setInstruction] = useState('')
  const anchor = useRef<HTMLDivElement>(null)
  const previewQueue = useRef<Promise<void>>(Promise.resolve())
  const native = isTauriRuntime()
  const paneId = panes.some((pane) => pane.id === target) ? target : panes[0]?.id

  useEffect(() => {
    const element = anchor.current
    if (!preview || !element) return
    const id = crypto.randomUUID()
    let disposed = false
    const opening = previewQueue.current.then(async () => {
      if (disposed) return
      await openDesignPreview(id, preview.url, getBounds(element))
      if (!disposed) setReadyId(id)
    }).catch((err) => {
      if (!disposed) {
        setError(errorMessage(err))
        setPreview(null)
      }
    })
    return () => {
      disposed = true
      previewQueue.current = opening.then(() => closeDesignPreview(id)).catch(console.warn)
    }
  }, [preview])

  useEffect(() => {
    const element = anchor.current
    if (!readyId || !element) return
    let active = true
    const place = () => {
      void placeDesignPreview(readyId, visible ? getBounds(element) : null).catch((err) => {
        if (active) setError(errorMessage(err))
      })
    }
    place()
    const observer = new ResizeObserver(place)
    observer.observe(element)
    window.addEventListener('resize', place)
    return () => {
      active = false
      observer.disconnect()
      window.removeEventListener('resize', place)
    }
  }, [readyId, visible])

  useEffect(() => {
    if (!picking || !readyId) return
    let active = true
    let timer: ReturnType<typeof setTimeout>
    const poll = async () => {
      try {
        const result = await updateDesignPreview(readyId, { kind: 'read' })
        if (!active) return
        if (result.status === 'picking') {
          timer = setTimeout(() => void poll(), 175)
          return
        }
        if (result.status === 'selected') {
          if (baseline) setComparison({ element: result.element, source: 'picked' })
          else setBaseline(result.element)
        } else if (result.status === 'missing') {
          setError('Could not build a unique selector. Try another element.')
        }
      } catch (err) {
        if (active) setError(errorMessage(err))
      }
      if (active) setPicking(false)
    }
    void poll()
    return () => {
      active = false
      clearTimeout(timer)
    }
  }, [baseline, picking, readyId])

  const run = async (action: () => Promise<void>) => {
    setError(null)
    setBusy(true)
    try {
      await action()
    } catch (err) {
      setError(errorMessage(err))
    } finally {
      setBusy(false)
    }
  }

  const load = (next: { url: string } | null) => {
    setError(null)
    setBaseline(null)
    setComparison(null)
    setPicking(false)
    setReadyId(null)
    setPreview(next)
  }

  const changes = baseline && comparison ? diffElements(baseline, comparison.element) : null
  const lowConfidence = baseline && comparison?.source === 'resolved' && usesStructuralSelector(baseline.selector)
  const togglePicking = () => {
    if (!readyId || busy) return
    void run(async () => {
      const result = await updateDesignPreview(readyId, { kind: picking ? 'cancel' : 'start' })
      setPicking(result.status === 'picking')
    })
  }
  const paste = (followUp: boolean) => void run(async () => {
    if (!baseline || !paneId || !canPaste(useWorkspaceStore.getState().panesById[paneId], workspaceId)) {
      throw new Error('Choose a running agent pane in this workspace.')
    }
    const prompt = buildDesignPrompt(baseline, instruction, followUp ? comparison?.element : undefined)
    const pasted = await pasteIntoPane(paneId, prompt)
    if (!pasted) throw new Error('Open an agent input prompt that supports bracketed paste, then try again.')
    setInstruction('')
    onPaste(paneId)
  })

  return (
    <section aria-label="Design Mode" className="flex min-h-0 min-w-0 flex-1 flex-col bg-canvas" onKeyDown={(event) => {
      if (event.key !== 'Escape' || !picking) return
      event.preventDefault()
      event.stopPropagation()
      togglePicking()
    }}>
      <form className="flex flex-wrap items-center gap-2 border-b border-line bg-rail p-2" onSubmit={(event) => {
        event.preventDefault()
        if (native && url.trim()) load({ url: url.trim() })
      }}>
        <Globe className="size-4 text-mint" aria-hidden="true" />
        <input aria-label="Preview URL" type="url" value={url} onChange={(event) => setUrl(event.target.value)}
          className={`${fieldStyle} min-w-32 flex-1 font-mono`} required />
        <Btn type="submit" disabled={!native || busy || (preview !== null && !readyId)}>Load</Btn>
        <Btn disabled={!readyId || busy || picking} onClick={() => readyId && void run(async () => {
          await updateDesignPreview(readyId, { kind: 'reload' })
          setComparison(null)
        })}><RotateCw className="size-3" /> Reload</Btn>
        <Btn variant="ghost" disabled={!preview || busy} onClick={() => load(null)}>Close preview</Btn>
      </form>
      <div className="flex min-h-0 flex-1">
        <div ref={anchor} className="flex min-w-0 flex-1 items-center justify-center bg-sunken p-4 text-center text-xs text-fg-2">
          {!native ? 'Design Mode requires the Cogmint desktop app.' : !preview
            ? 'Load a running localhost or private LAN web app to pick an element.'
            : !readyId ? 'Opening preview…' : null}
        </div>
        <aside className="w-[min(42%,22rem)] shrink-0 space-y-3 overflow-y-auto border-l border-line bg-rail p-3 text-xs">
          <h2 className="text-sm font-semibold">Design Mode</h2>
          <p className="text-fg-2">Pick an element, describe a change, then verify it after your agent edits the page.</p>
          <div className="flex flex-wrap gap-1.5">
            <Btn variant="primary" disabled={!readyId || busy} onClick={togglePicking}>
              <Crosshair className="size-3" /> {picking ? 'Cancel pick' : baseline ? 'Pick again' : 'Pick element'}
            </Btn>
            {baseline && (
              <>
                <Btn disabled={!readyId || busy || picking} onClick={() => readyId && void run(async () => {
                  setComparison(null)
                  const result = await updateDesignPreview(readyId, { kind: 'verify', selector: baseline.selector })
                  if (result.status !== 'selected' || result.element.tag !== baseline.tag || result.element.url !== baseline.url) {
                    throw new Error('The original element was not found on this page. Use Pick again to compare a replacement.')
                  }
                  setComparison({ element: result.element, source: 'resolved' })
                })}>Verify changes</Btn>
                <Btn variant="ghost" disabled={busy || picking} onClick={() => {
                  setBaseline(null)
                  setComparison(null)
                  setError(null)
                }}>Clear baseline</Btn>
              </>
            )}
          </div>
          {picking && <p role="status" className="text-mint">Hover and click the element in the preview. Esc cancels.</p>}
          {error && <p role="alert" className="break-words text-fail">{error}</p>}
          {baseline && (
            <>
              <div className="space-y-1 rounded-md border border-line bg-sunken p-2">
                <h3 className="font-semibold">Baseline</h3>
                <code className="block break-all text-mint">{baseline.selector}</code>
                <p className="break-words text-fg-2">{baseline.text || `<${baseline.tag}>`}</p>
                <p className="font-mono text-fg-3">{baseline.box.width} × {baseline.box.height} px</p>
                <details>
                  <summary className="cursor-pointer text-fg-2">Captured context</summary>
                  <pre className="mt-1 max-h-48 overflow-auto whitespace-pre-wrap break-all text-fg-2">
                    {JSON.stringify(baseline, null, 2)}
                  </pre>
                </details>
              </div>
              <label className="block space-y-1">
                <span>Agent pane</span>
                <select className={`${fieldStyle} block w-full`} value={paneId ?? ''} onChange={(event) => setTarget(event.target.value)}>
                  {!panes.length && <option value="">No running agents in this workspace</option>}
                  {panes.map((pane) => <option key={pane.id} value={pane.id}>{pane.title}</option>)}
                </select>
              </label>
              <label className="block space-y-1">
                <span>{comparison ? 'Follow-up instruction (optional)' : 'Design instruction'}</span>
                <textarea rows={3} value={instruction} maxLength={2000} onChange={(event) => setInstruction(event.target.value)}
                  className={`${fieldStyle} block w-full py-1.5`} placeholder="Make this button easier to read." />
              </label>
              {!comparison && <Btn disabled={busy || picking || !paneId || !instruction.trim()} onClick={() => paste(false)}>Paste prompt into agent</Btn>}
              {changes && (
                <div className="space-y-2 border-t border-line pt-2">
                  <h3 className="font-semibold">Verification diff</h3>
                  {lowConfidence && (
                    <p role="status" className="text-attn">
                      Low-confidence match: this selector relies on DOM structure and may now point to a different element. Use Pick again to confirm.
                    </p>
                  )}
                  {changes.length ? (
                    <dl className="space-y-2 break-all font-mono">
                      {changes.map(({ field, before, after }) => (
                        <div key={field}>
                          <dt className="font-semibold">{field}</dt>
                          <dd className="text-fail">− {before || '(empty)'}</dd>
                          <dd className="text-mint">+ {after || '(empty)'}</dd>
                        </div>
                      ))}
                    </dl>
                  ) : <p className="text-fg-2">No changes in captured styles, bounds, or text.</p>}
                  <Btn disabled={busy || picking || !paneId || Boolean(lowConfidence)} onClick={() => paste(true)}>Paste diff into agent</Btn>
                </div>
              )}
              <p className="text-fg-3">Review and submit pasted prompts in the agent pane.</p>
            </>
          )}
        </aside>
      </div>
    </section>
  )
}
