import { useEffect, useRef } from 'react'
import { Play, RotateCcw } from 'lucide-react'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import { WebglAddon } from '@xterm/addon-webgl'
import { WebLinksAddon } from '@xterm/addon-web-links'
import type { HarnessSpec } from '../../types/ipc'
import type { PaneRuntimeState, WorkspaceRecord } from '../../types/workspace'
import {
  listHarnesses,
  notifyNative,
  openInEditor,
  resizePty,
  spawnPanePty,
  writePty,
} from '../../lib/tauri'
import { findFileLinks } from '../../lib/linkMatcher'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { useSettingsStore } from '../../stores/useSettingsStore'
import { Btn, HarnessGlyph } from '../ui/Primitives'

interface TerminalPaneProps {
  pane: PaneRuntimeState
  workspace: WorkspaceRecord
  harness?: HarnessSpec
}

function resolveLinkPath(workspacePath: string, linkPath: string): string {
  if (/^[A-Za-z]:[\\/]/.test(linkPath) || linkPath.startsWith('/')) {
    return linkPath
  }
  const sep = workspacePath.includes('\\') ? '\\' : '/'
  const cleanBase = workspacePath.replace(/[\\/]+$/, '')
  const cleanRel = linkPath.replace(/^\.[\\/]/, '')
  return `${cleanBase}${sep}${cleanRel}`
}

export function TerminalPane({ pane, workspace, harness }: TerminalPaneProps) {
  const containerRef = useRef<HTMLDivElement | null>(null)
  const termRef = useRef<Terminal | null>(null)
  const spawnedRef = useRef(false)
  const sendingPromptRef = useRef(false)
  const startFreshRef = useRef(false)

  const updatePaneAttention = useWorkspaceStore((s) => s.updatePaneAttention)
  const defaultShellId = useSettingsStore((s) => s.defaultShellId)

  const spawnInMountedTerminal = async (fresh: boolean) => {
    if (spawnedRef.current) return
    spawnedRef.current = true
    updatePaneAttention(pane.id, 'working', pane.latestWords)

    const baseArgs = pane.skipDefaultArgs ? [] : (harness?.defaultArgs ?? [])
    const args: string[] = [...baseArgs, ...pane.customArgs]
    let resumeArgIndex: number | undefined
    if (!fresh && !pane.skipDefaultArgs && pane.resumeSessionId && harness) {
      const flag = harness.id === 'claude' ? '--resume'
        : harness.id === 'codex' ? 'resume'
        : harness.id === 'opencode' ? '-s'
        : undefined
      if (flag) {
        resumeArgIndex = args.length
        args.push(flag, pane.resumeSessionId)
      } else if (harness.id === 'gemini') {
        args.push('--resume', 'latest')
      }
    }

    const cols = termRef.current?.cols ?? 100
    const rows = termRef.current?.rows ?? 30

    try {
      const fallback = await spawnPanePty(
        {
          paneId: pane.id,
          cwd: workspace.path,
          cols,
          rows,
          harnessId: harness?.id ?? pane.harnessId,
          program: pane.overrideProgram ?? harness?.command ?? null,
          args,
          resumeArgIndex,
          shellProfile: workspace.shellProfile ?? defaultShellId,
        },
        (evt) => {
          if (evt.event === 'output') {
            termRef.current?.write(evt.data.data)
          } else if (evt.event === 'attention') {
            updatePaneAttention(pane.id, evt.data.state, evt.data.latestWords)
            // Prompt queue: the moment the agent goes idle, flush the next queued prompt.
            if ((evt.data.state === 'idle' || evt.data.state === 'done') && !sendingPromptRef.current) {
              const prompt = useWorkspaceStore.getState().queuedPrompts[pane.id]?.[0]
              if (prompt) {
                sendingPromptRef.current = true
                void writePty(pane.id, `${prompt.text}\n`).then(() => {
                  const state = useWorkspaceStore.getState()
                  state.dequeuePrompt(pane.id, prompt.id)
                  const current = state.panesById[pane.id]?.attentionState
                  if (spawnedRef.current && (current === 'idle' || current === 'done')) {
                    updatePaneAttention(pane.id, 'working', null)
                  }
                }).catch(() => {
                  // Leave it queued for the next idle notification.
                }).finally(() => {
                  sendingPromptRef.current = false
                })
              }
            }
            if (
              typeof document !== 'undefined' &&
              !document.hasFocus() &&
              (evt.data.state === 'needs_attention' || evt.data.state === 'failed')
            ) {
              void notifyNative(
                `${pane.title} (${workspace.branch ?? workspace.name})`,
                evt.data.latestWords ?? `Agent ${evt.data.state.replace('_', ' ')}`,
              )
            }
          } else if (evt.event === 'exit') {
            spawnedRef.current = false
            const next = evt.data.exitCode === 0 || evt.data.exitCode === null ? 'done' : 'failed'
            updatePaneAttention(pane.id, next)
            // If an interactive sign-in pane exited cleanly, refresh harness auth badges automatically
            if (pane.skipDefaultArgs && (evt.data.exitCode === 0 || evt.data.exitCode === null)) {
              void listHarnesses().then((updated) => {
                if (updated.length > 0) useWorkspaceStore.getState().setHarnesses(updated)
              })
            }
          }
        },
      )
      if (fallback) {
        const state = useWorkspaceStore.getState()
        if (state.panesById[pane.id]?.resumeSessionId === fallback.discardedSessionId) {
          state.updatePaneResumeSession(pane.id, fallback.replacementSessionId)
        }
      }
    } catch (err) {
      spawnedRef.current = false
      const msg = err instanceof Error ? err.message : String(err)
      termRef.current?.writeln(`\r\n\x1b[31m[COGMINT] Failed to launch harness: ${msg}\x1b[0m`)
      updatePaneAttention(pane.id, 'failed', msg)
    }
  }

  const requestWake = (fresh: boolean) => {
    startFreshRef.current = fresh
    // Transition out of hibernated first so xterm mounts before spawnPanePty runs (zero lost output)
    updatePaneAttention(pane.id, 'idle', pane.latestWords)
  }

  useEffect(() => {
    // Lazy / dormant restore: NEVER spawn PTY while pane is hibernated
    if (pane.attentionState === 'hibernated') return
    const el = containerRef.current
    if (!el) return

    const term = new Terminal({
      cursorBlink: true,
      fontFamily: '"Geist Mono", "JetBrains Mono", ui-monospace, monospace',
      fontSize: 12,
      lineHeight: 1.4,
      theme: {
        background: '#090C12',
        foreground: '#F1F5F9',
        cursor: '#2F6FFF',
        selectionBackground: 'rgba(47, 111, 255, 0.35)',
      },
    })

    const fit = new FitAddon()
    term.loadAddon(fit)
    term.loadAddon(new WebLinksAddon())
    term.open(el)

    // WebGL with graceful fallback to default Canvas renderer
    try {
      const webgl = new WebglAddon()
      webgl.onContextLoss(() => webgl.dispose())
      term.loadAddon(webgl)
    } catch {
      // Canvas renderer remains active
    }

    term.registerLinkProvider({
      provideLinks: (lineNumber, cb) => {
        const line = term.buffer.active.getLine(lineNumber - 1)?.translateToString() ?? ''
        const matches = findFileLinks(line)
        cb(
          matches.map((m) => ({
            text: m.raw,
            range: {
              start: { x: m.startIndex + 1, y: lineNumber },
              end: { x: m.endIndex, y: lineNumber },
            },
            activate: (event, _text) => {
              if (!event.metaKey && !event.ctrlKey) return
              const preset = useSettingsStore.getState().editorPreset
              const resolved = resolveLinkPath(workspace.path, m.path)
              void openInEditor(preset, resolved, m.line, m.col)
            },
          })),
        )
      },
    })

    let lastCols = 0
    let lastRows = 0
    let rafId: number | null = null

    const safeFitAndResize = () => {
      // Skip hidden/collapsed tabs so we never send bogus 1x1 resize events to ConPTY/TUI
      if (el.clientWidth < 16 || el.clientHeight < 16) return
      fit.fit()
      if (term.cols !== lastCols || term.rows !== lastRows) {
        lastCols = term.cols
        lastRows = term.rows
        void resizePty(pane.id, term.cols, term.rows)
      } else {
        // A revealed WebGL canvas needs a repaint even when fit() leaves the grid unchanged.
        term.refresh(0, term.rows - 1)
      }
    }

    if (el.clientWidth >= 16 && el.clientHeight >= 16) {
      fit.fit()
      lastCols = term.cols
      lastRows = term.rows
    }
    termRef.current = term

    const onDataDisp = term.onData((data) => {
      void writePty(pane.id, data)
    })

    const ro =
      typeof ResizeObserver !== 'undefined'
        ? new ResizeObserver(() => {
            if (rafId !== null) cancelAnimationFrame(rafId)
            rafId = requestAnimationFrame(() => {
              rafId = null
              safeFitAndResize()
            })
          })
        : null
    ro?.observe(el)

    void spawnInMountedTerminal(startFreshRef.current)

    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId)
      onDataDisp.dispose()
      ro?.disconnect()
      term.dispose()
      termRef.current = null
      // Do NOT kill PTY on view unmount — explicit pane close / app exit owns PTY termination
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pane.id, pane.attentionState === 'hibernated'])

  if (pane.attentionState === 'hibernated') {
    return (
      <div
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault()
            requestWake(false)
          }
        }}
        className="flex h-full w-full flex-col items-center justify-center bg-sunken p-6 text-center focus:outline-none"
      >
        <div className="w-full max-w-sm rounded-lg border border-line-strong bg-raised p-5">
          <div className="flex items-center justify-center gap-2">
            <HarnessGlyph harness={harness} size={22} />
            <span className="text-[13px] font-semibold text-fg">{pane.title}</span>
            <span className="rounded bg-white/[0.04] px-1.5 py-0.5 font-mono text-[10px] text-fg-3">
              Hibernated
            </span>
          </div>

          {pane.lastSummary && (
            <p className="mt-3 rounded border border-line bg-sunken px-3 py-2 font-mono text-[11px] text-fg-2">
              {pane.lastSummary}
            </p>
          )}

          {pane.resumeSessionId && (
            <p className="mt-2 font-mono text-[10px] text-fg-3">
              Session: {pane.resumeSessionId}
            </p>
          )}

          <div className="mt-4 flex items-center justify-center gap-2">
            <Btn variant="primary" onClick={() => requestWake(false)}>
              <Play className="size-3" />
              Resume Session
            </Btn>
            <Btn variant="secondary" onClick={() => requestWake(true)}>
              <RotateCcw className="size-3" />
              Start Fresh
            </Btn>
          </div>
        </div>
      </div>
    )
  }

  return <div ref={containerRef} className="h-full w-full bg-sunken p-1" />
}
