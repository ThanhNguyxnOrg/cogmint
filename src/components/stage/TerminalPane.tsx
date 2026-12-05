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
  openInEditorAuto,
  resizePty,
  spawnPanePty,
  writePty,
} from '../../lib/tauri'
import { findFileLinks } from '../../lib/linkMatcher'
import { automationPromptInput, hasAutomationPrompt, takeAutomationPrompt } from '../../lib/automationPrompt'
import { onPanePaste } from '../../lib/terminalPaste'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { useSettingsStore } from '../../stores/useSettingsStore'
import { Btn, HarnessGlyph } from '../ui/Primitives'
import { RestrictedWorkspaceNotice } from '../layout/WorkspaceTrustBanner'

interface TerminalPaneProps {
  pane: PaneRuntimeState
  workspace: WorkspaceRecord
  harness?: HarnessSpec
  onTrust?: () => void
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

export function TerminalPane({ pane, workspace, harness, onTrust }: TerminalPaneProps) {
  const containerRef = useRef<HTMLDivElement | null>(null)
  const termRef = useRef<Terminal | null>(null)
  const spawnedRef = useRef(false)
  const startFreshRef = useRef(false)

  const updatePaneAttention = useWorkspaceStore((s) => s.updatePaneAttention)
  const defaultShellId = useSettingsStore((s) => s.defaultShellId)
  const isTrusted = () => (
    useWorkspaceStore.getState().workspaces.find((w) => w.id === workspace.id)?.trusted ?? workspace.trusted
  )

  const deferAutomationPrompt = () => {
    const prompt = takeAutomationPrompt(pane.id)
    if (prompt !== undefined) useWorkspaceStore.getState().enqueuePrompt(pane.id, prompt)
  }

  const spawnInMountedTerminal = async (fresh: boolean) => {
    if (spawnedRef.current || !isTrusted()) return
    spawnedRef.current = true
    updatePaneAttention(pane.id, 'working', pane.latestWords)

    const baseArgs = pane.skipDefaultArgs ? [] : (harness?.defaultArgs ?? [])
    const args: string[] = [...baseArgs, ...pane.customArgs]
    let resumeArgIndex: number | undefined
    if (!fresh && !pane.skipDefaultArgs && !pane.overrideProgram && harness?.resumeFlag) {
      const target = harness.id === 'gemini' && pane.resumeSessionId ? 'latest' : pane.resumeSessionId
      if (target) {
        const delimiter = args.indexOf('--')
        resumeArgIndex = delimiter < 0 ? args.length : delimiter
        args.splice(resumeArgIndex, 0, harness.resumeFlag, target)
      }
    }

    const cols = termRef.current?.cols ?? 100
    const rows = termRef.current?.rows ?? 30
    const terminal = termRef.current
    const isCurrentTerminal = () => terminal === termRef.current && isTrusted()
    let spawnComplete = false
    const submitAutomation = () => {
      if (!spawnComplete || !spawnedRef.current || !isCurrentTerminal()
        || !terminal?.modes?.bracketedPasteMode) return
      const state = useWorkspaceStore.getState().panesById[pane.id]?.attentionState
      if (state !== 'working' && state !== 'idle') return
      const prompt = takeAutomationPrompt(pane.id)
      if (prompt === undefined) return
      void writePty(pane.id, automationPromptInput(prompt)).catch(() => {
        useWorkspaceStore.getState().enqueuePrompt(pane.id, prompt)
      })
    }

    try {
      const fallback = await spawnPanePty(
        {
          paneId: pane.id,
          workspaceId: workspace.id,
          cwd: workspace.path,
          automation: pane.automation,
          permissionMode: pane.permissionMode ?? 'ask',
          cols,
          rows,
          harnessId: harness?.id ?? pane.harnessId,
          program: pane.overrideProgram ?? harness?.command ?? null,
          args,
          resumeArgIndex,
          skipApprovalPolicy: pane.skipDefaultArgs || Boolean(pane.overrideProgram),
          shellProfile: pane.shellProfile === undefined
            ? workspace.shellProfile ?? defaultShellId
            : pane.shellProfile,
        },
        (evt) => {
          if (!isCurrentTerminal()) return
          if (evt.event === 'output') {
            if (hasAutomationPrompt(pane.id)) {
              terminal?.write(evt.data.data, submitAutomation)
            } else {
              termRef.current?.write(evt.data.data)
            }
          } else if (evt.event === 'attention') {
            updatePaneAttention(pane.id, evt.data.state, evt.data.latestWords)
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
            deferAutomationPrompt()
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
      if (!isCurrentTerminal()) return
      spawnComplete = true
      submitAutomation()
      if (hasAutomationPrompt(pane.id)) window.setTimeout(() => {
        if (useWorkspaceStore.getState().panesById[pane.id]) deferAutomationPrompt()
        else takeAutomationPrompt(pane.id)
      }, 30_000)
      if (fallback) {
        const state = useWorkspaceStore.getState()
        if (state.panesById[pane.id]?.resumeSessionId === fallback.discardedSessionId) {
          state.updatePaneResumeSession(pane.id, fallback.replacementSessionId)
        }
      }
    } catch (err) {
      if (!isCurrentTerminal()) return
      spawnedRef.current = false
      deferAutomationPrompt()
      const msg = err instanceof Error ? err.message : String(err)
      termRef.current?.writeln(`\r\n\x1b[31m[COGMINT] Failed to launch harness: ${msg}\x1b[0m`)
      updatePaneAttention(pane.id, 'failed', msg)
    }
  }

  const requestWake = (fresh: boolean) => {
    if (!isTrusted()) {
      onTrust?.()
      return
    }
    startFreshRef.current = fresh
    // Transition out of hibernated first so xterm mounts before spawnPanePty runs (zero lost output)
    updatePaneAttention(pane.id, 'idle', pane.latestWords)
  }

  const isOrphaned = pane.attentionState === 'orphaned'
  const isAsleep = pane.attentionState === 'hibernated' || isOrphaned

  useEffect(() => {
    if (isAsleep || !workspace.trusted) return
    const el = containerRef.current
    if (!el) return

    const term = new Terminal({
      cursorBlink: true,
      fontFamily: '"Geist Mono", "JetBrains Mono", ui-monospace, monospace',
      fontSize: 12,
      lineHeight: 1.4,
      theme: {
        background: '#0D1113',
        foreground: '#EDF2EF',
        cursor: '#83D9B5',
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
              void openInEditorAuto(preset, resolved, m.line, m.col)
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

    let capturePasteWrite: ((write: Promise<void>) => void) | undefined
    const onDataDisp = term.onData((data) => {
      if (!isTrusted()) return
      const write = writePty(pane.id, data)
      if (capturePasteWrite) capturePasteWrite(write)
      else void write
    })
    const unsubscribePaste = onPanePaste(pane.id, (text) => {
      if (!isTrusted() || !spawnedRef.current || !term.modes.bracketedPasteMode) return
      let write: Promise<void> | undefined
      capturePasteWrite = (pending) => { write = pending }
      try {
        term.paste(text)
      } finally {
        capturePasteWrite = undefined
      }
      return write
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

    queueMicrotask(() => {
      if (termRef.current === term) void spawnInMountedTerminal(startFreshRef.current)
    })

    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId)
      onDataDisp.dispose()
      unsubscribePaste()
      ro?.disconnect()
      term.dispose()
      termRef.current = null
      spawnedRef.current = false
      // Do NOT kill PTY on view unmount — explicit pane close / app exit owns PTY termination
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pane.id, isAsleep, workspace.trusted])

  if (!workspace.trusted) {
    return (
      <RestrictedWorkspaceNotice onTrust={onTrust}>
        This pane is saved. Trust the workspace to start or resume its terminal.
      </RestrictedWorkspaceNotice>
    )
  }

  if (isAsleep) {
    return (
      <div
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === 'Enter') {
            e.preventDefault()
            requestWake(!pane.resumeSessionId)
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

          {isOrphaned && (
            <p className="mt-3 rounded-md border border-attn/40 bg-attn/10 px-2.5 py-2 text-[11px] leading-relaxed text-attn">
              This session was interrupted (the app closed mid-flight). Its worktree and branch
              still exist — resume it, don&apos;t start over.
            </p>
          )}

          <div className="mt-4 flex items-center justify-center gap-2">
            {pane.resumeSessionId && (
              <Btn variant="primary" onClick={() => requestWake(false)}>
                <Play className="size-3" />
                {isOrphaned ? 'Resume interrupted session' : 'Resume Session'}
              </Btn>
            )}
            <Btn variant={pane.resumeSessionId ? 'secondary' : 'primary'} onClick={() => requestWake(true)}>
              <RotateCcw className="size-3" />
              Start Fresh
            </Btn>
          </div>
        </div>
      </div>
    )
  }

  return (
    <div className="relative h-full w-full">
      <div ref={containerRef} className="h-full w-full bg-sunken p-1" />
      {pane.automation && pane.attentionState === 'failed' && (
        <div className="absolute right-3 top-3 rounded border border-line bg-raised p-2 text-xs">
          <p className="mb-2">Unsent prompts stay in the queue. Retry the agent, then choose Send next.</p>
          <Btn variant="primary" onClick={() => void spawnInMountedTerminal(true)}>Retry agent</Btn>
        </div>
      )}
    </div>
  )
}
