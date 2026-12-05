import { useEffect, useState } from 'react'
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  KeyRound,
  LogIn,
  RefreshCw,
  Search,
  ShieldAlert,
  X,
} from 'lucide-react'
import type { HarnessSpec } from '../../types/ipc'
import { listHarnesses } from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { useSettingsStore } from '../../stores/useSettingsStore'
import { usePresetsStore } from '../../stores/usePresetsStore'
import { Btn, HarnessGlyph } from '../ui/Primitives'

export interface HarnessLaunchOptions {
  harness: HarnessSpec
  extraArgs: string[]
  shellProfile?: string | null
  resumeLatest: boolean
  instructions?: string
  presetName?: string | null
  worktreeMode: 'none' | 'worktree'
  permissionMode?: 'ask' | 'auto' | 'yolo'
}

interface LaunchHarnessModalProps {
  open: boolean
  workspaceShellProfile?: string | null
  workspaceDefaultHarness?: string | null
  workspacePicker?: {
    selectedId: string
    choices: { id: string; label: string }[]
    onSelect: (id: string) => void
  }
  onClose: () => void
  onLaunch: (opts: HarnessLaunchOptions) => void | Promise<void>
  onOpenAuthSettings?: (harnessId: string) => void
  onOpenManageHarnesses?: () => void
  onRunLoginCommand?: (harness: HarnessSpec) => void
}

function formatPresetArgs(args: string[]): string {
  return args.map((arg) => {
    if (arg && !/[\s'"]/.test(arg)) return arg
    return "'" + arg.replaceAll("'", "'\"'\"'") + "'"
  }).join(' ')
}

function parsePresetArgs(raw: string): string[] {
  const args: string[] = []
  let current: string | null = null
  let quote: '"' | "'" | null = null
  for (let i = 0; i < raw.length; i += 1) {
    const char = raw[i]
    if (quote) {
      if (char === quote) {
        quote = null
      } else if (quote === '"' && char === '\\' && raw[i + 1] === '"') {
        current += '"'
        i += 1
      } else {
        current += char
      }
    } else if (char === '"' || char === "'") {
      quote = char
      current ??= ''
    } else if (/\s/.test(char)) {
      if (current !== null) args.push(current)
      current = null
    } else {
      current = (current ?? '') + char
    }
  }
  if (quote) throw new Error('Close the quote in Extra CLI Args before launching.')
  if (current !== null) args.push(current)
  return args
}

export function LaunchHarnessModal({
  open,
  workspaceShellProfile,
  workspaceDefaultHarness,
  workspacePicker,
  onClose,
  onLaunch,
  onOpenAuthSettings,
  onOpenManageHarnesses,
  onRunLoginCommand,
}: LaunchHarnessModalProps) {
  const harnesses = useWorkspaceStore((s) => s.harnesses)
  const setHarnesses = useWorkspaceStore((s) => s.setHarnesses)
  const availableShells = useSettingsStore((s) => s.availableShells)
  const wslDistros = useSettingsStore((s) => s.wslDistros)
  const defaultShellId = useSettingsStore((s) => s.defaultShellId)
  const initialShellProfile = workspaceShellProfile ?? defaultShellId ?? ''

  const [query, setQuery] = useState('')
  const [selectedId, setSelectedId] = useState<string>('')
  const [showUnavailable, setShowUnavailable] = useState(false)
  const [rescanning, setRescanning] = useState(false)
  const [extraArgsRaw, setExtraArgsRaw] = useState('')
  const [shellProfile, setShellProfile] = useState(initialShellProfile)
  const [resumeLatest, setResumeLatest] = useState(false)
  const [permissionMode, setPermissionMode] = useState<'ask' | 'auto' | 'yolo'>('ask')
  const [presetId, setPresetId] = useState<string>('')
  const [launching, setLaunching] = useState(false)
  const [launchError, setLaunchError] = useState<string | null>(null)
  const { presets, loaded, loadError, refresh } = usePresetsStore()

  const activePreset = presetId ? presets.find((p) => p.id === presetId) ?? null : null
  const worktreeMode = activePreset?.worktreeMode === 'worktree' ? 'worktree' : 'none'
  const isWsl = shellProfile.startsWith('wsl:')

  useEffect(() => {
    if (open && !loaded) void refresh()
  }, [open, loaded, refresh])

  useEffect(() => {
    if (open) setPermissionMode('ask')
  }, [open])

  useEffect(() => {
    if (open) setShellProfile(initialShellProfile)
  }, [open, initialShellProfile, workspacePicker?.selectedId])

  useEffect(() => {
    if (open && workspacePicker) setSelectedId('')
  }, [open, workspacePicker?.selectedId])

  useEffect(() => {
    if (!open || !presetId) return
    if (!activePreset) setPresetId('')
    setExtraArgsRaw(activePreset ? formatPresetArgs(activePreset.customArgs) : '')
  }, [open, presetId, activePreset])

  if (!open) return null

  const matchesQuery = (h: HarnessSpec) =>
    h.enabled &&
    (h.name.toLowerCase().includes(query.toLowerCase()) ||
      h.command.toLowerCase().includes(query.toLowerCase()))

  const installedList = harnesses.filter((h) => h.installed && matchesQuery(h))
  const unavailableList = harnesses.filter((h) => !h.installed && matchesQuery(h))

  const visibleSelectable = showUnavailable
    ? [...installedList, ...unavailableList]
    : installedList.length > 0
      ? installedList
      : unavailableList

  const blockedByHostScan = (h: HarnessSpec) => h.isBuiltin && !isWsl && !h.installed
  const manualHarness =
    visibleSelectable.find((h) => h.id === selectedId) ??
    visibleSelectable.find((h) => h.id === workspaceDefaultHarness && !blockedByHostScan(h)) ??
    installedList[0] ??
    visibleSelectable[0] ??
    null
  const presetHarness = harnesses.find((h) => h.id === activePreset?.harnessId && h.enabled)
  const presetBlockedByScan = presetHarness !== undefined && blockedByHostScan(presetHarness)
  const activeHarness = presetId
    ? (presetBlockedByScan ? null : presetHarness ?? null)
    : manualHarness
  const resumeBlockedByWsl = isWsl && activeHarness?.id !== 'gemini'
  const canResumeLatest = worktreeMode === 'none' && !resumeBlockedByWsl

  const selectPreset = (id: string) => {
    setLaunchError(null)
    setPresetId(id)
    setQuery('')
    if (!id) setExtraArgsRaw('')
  }

  const selectHarness = (id: string) => {
    setLaunchError(null)
    if (presetId && id !== activePreset?.harnessId) selectPreset('')
    setSelectedId(id)
  }

  const close = () => {
    setLaunchError(null)
    onClose()
  }

  const handleRescan = async () => {
    setRescanning(true)
    setLaunchError(null)
    try {
      const updated = await listHarnesses()
      if (updated.length > 0) setHarnesses(updated)
    } finally {
      setRescanning(false)
    }
  }

  const submit = async () => {
    if (!activeHarness || launching) return
    if (blockedByHostScan(activeHarness)) {
      setLaunchError(
        `${activeHarness.name} is not installed on this machine according to the last scan — \`${activeHarness.command}\` was not found on PATH. If you installed it, choose Re-scan before launching again.`,
      )
      return
    }
    setLaunching(true)
    setLaunchError(null)
    try {
      await onLaunch({
        harness: activeHarness,
        extraArgs: activePreset ? parsePresetArgs(extraArgsRaw) : extraArgsRaw.trim().split(/\s+/).filter(Boolean),
        shellProfile: shellProfile || null,
        resumeLatest: canResumeLatest && resumeLatest,
        instructions: activePreset?.instructions || undefined,
        presetName: activePreset?.name ?? null,
        worktreeMode,
        permissionMode,
      })
      close()
    } catch (err) {
      setLaunchError(err instanceof Error ? err.message : String(err))
    } finally {
      setLaunching(false)
    }
  }

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-[2px]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !launching) close()
      }}
    >
      <div className="flex max-h-[90vh] w-full max-w-xl flex-col animate-modal-in overflow-hidden rounded-lg border border-line-strong bg-raised shadow-2xl">
        <div className="border-b border-line px-4 py-3">
          <div className="flex items-center justify-between">
            <div className="flex items-center gap-2">
              <h2 className="text-[13px] font-semibold text-fg">Launch CLI Harness</h2>
              <span className="rounded bg-done/15 px-1.5 py-0.5 font-mono text-[10px] text-done">
                {installedList.length} detected
              </span>
            </div>
            <div className="flex items-center gap-1">
              <button
                type="button"
                title="Re-scan installed CLIs"
                onClick={() => void handleRescan()}
                className="inline-flex items-center gap-1 rounded px-2 py-1 text-[10px] text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
              >
                <RefreshCw className={`size-3 ${rescanning ? 'animate-spin' : ''}`} />
                Re-scan
              </button>
              <button
                type="button"
                onClick={close}
                disabled={launching}
                className="rounded p-1 text-fg-3 hover:bg-white/[0.06] hover:text-fg cursor-pointer"
              >
                <X className="size-4" />
              </button>
            </div>
          </div>

          {workspacePicker && workspacePicker.choices.length > 1 && (
            <label className="mt-2 flex items-center gap-2 text-[11px] text-fg-2">
              Repository root
              <select
                className="min-w-0 flex-1 appearance-none rounded border border-line bg-sunken px-2 py-1 text-fg [color-scheme:dark]"
                value={workspacePicker.selectedId}
                disabled={launching}
                onChange={(event) => {
                  setLaunchError(null)
                  workspacePicker.onSelect(event.target.value)
                }}
              >
                {workspacePicker.choices.map(({ id, label }) => <option key={id} value={id}>{label}</option>)}
              </select>
            </label>
          )}
          {(presets.length > 0 || presetId) && (
            <div className="mt-2 flex items-center gap-2">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Preset</span>
              <select
                aria-label="Preset"
                value={presetId}
                onChange={(e) => selectPreset(e.target.value)}
                className="flex-1 rounded border border-line bg-surface px-2 py-1 text-[11px] text-fg"
              >
                <option value="">— none —</option>
                {presets.map((p) => (
                  <option key={p.id} value={p.id}>
                    {p.name}
                    {p.worktreeMode === 'worktree' ? '  [worktree]' : ''}
                  </option>
                ))}
              </select>
              {activePreset?.instructions && (
                <span
                  className="max-w-[160px] truncate text-[10px] text-fg-2"
                  title={
                    activePreset.harnessId === 'claude'
                      ? activePreset.instructions
                      : `${activePreset.instructions}\n\nSent before the first prompt only on harnesses with a verified flag (currently Claude Code).`
                  }
                >
                  +instructions
                  {activePreset.harnessId !== 'claude' && ' (not sent)'}
                </span>
              )}
            </div>
          )}
          {loadError && <p role="alert">Could not load presets: {loadError}</p>}
        </div>

        <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-4">
          <div className="relative">
            <Search className="pointer-events-none absolute top-2 left-2.5 size-3.5 text-fg-3" />
            <input
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="Filter detected harnesses..."
              className="w-full rounded-md border border-line bg-sunken py-1.5 pr-3 pl-8 text-[12px] text-fg placeholder:text-fg-3 focus:border-cobalt focus:outline-none"
            />
          </div>

          {installedList.length > 0 ? (
            <div className="space-y-1.5">
              <div className="text-[10px] font-semibold tracking-wider text-fg-3 uppercase">
                Installed on this machine
              </div>
              <div className="grid max-h-56 grid-cols-3 gap-2 overflow-y-auto">
                {installedList.map((h) => {
                  const selected = activeHarness?.id === h.id
                  return (
                    <button
                      key={h.id}
                      type="button"
                      title={h.resolvedPath ?? h.command}
                      onClick={() => selectHarness(h.id)}
                      onDoubleClick={submit}
                      className={`flex items-center gap-2.5 rounded-md border p-2.5 text-left transition-colors cursor-pointer ${
                        selected
                          ? 'border-cobalt bg-cobalt/12'
                          : 'border-line bg-sunken/80 hover:border-line-strong hover:bg-hover/60'
                      }`}
                    >
                      <HarnessGlyph harness={h} size={24} />
                      <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-1">
                          <span className="truncate text-[11px] font-medium text-fg">{h.name}</span>
                          {h.auth?.status === 'authenticated' ? (
                            <CheckCircle2
                              aria-label="Authenticated"
                              className="size-2.5 shrink-0 text-done"
                            />
                          ) : h.auth?.status === 'unauthenticated' ? (
                            <ShieldAlert
                              aria-label="Not signed in"
                              className="size-2.5 shrink-0 text-attn"
                            />
                          ) : (
                            <CheckCircle2 className="size-2.5 shrink-0 text-done" />
                          )}
                        </div>
                        <div className="truncate font-mono text-[10px] text-fg-3">{h.command}</div>
                      </div>
                    </button>
                  )
                })}
              </div>
            </div>
          ) : (
            <div className="rounded-md border border-dashed border-line-strong bg-sunken/70 p-4 text-center">
              <p className="text-[11px] font-medium text-fg">No supported AI CLIs detected on PATH</p>
              <p className="mt-1 text-[10px] text-fg-3">
                Install Claude Code, Codex, OpenCode, or Gemini CLI — or add a custom CLI in Settings.
              </p>
            </div>
          )}

          {unavailableList.length > 0 && (
            <div className="space-y-1.5">
              <button
                type="button"
                onClick={() => setShowUnavailable((v) => !v)}
                className="inline-flex items-center gap-1 text-[10px] font-medium text-fg-3 hover:text-fg-2 cursor-pointer"
              >
                {showUnavailable ? (
                  <ChevronDown className="size-3" />
                ) : (
                  <ChevronRight className="size-3" />
                )}
                Not installed ({unavailableList.length})
              </button>

              {showUnavailable && (
                <div className="grid max-h-40 grid-cols-3 gap-2 overflow-y-auto">
                  {unavailableList.map((h) => {
                    const selected = activeHarness?.id === h.id
                    return (
                      <button
                        key={h.id}
                        type="button"
                        onClick={() => selectHarness(h.id)}
                        className={`flex items-center gap-2 rounded-md border p-2 text-left opacity-55 transition-all hover:opacity-85 cursor-pointer ${
                          selected
                            ? 'border-cobalt bg-cobalt/10 opacity-100'
                            : 'border-line bg-sunken/50'
                        }`}
                      >
                        <HarnessGlyph harness={h} size={22} />
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-[11px] font-medium text-fg-2">{h.name}</div>
                          <div className="truncate font-mono text-[10px] text-fg-3">{h.command}</div>
                        </div>
                      </button>
                    )
                  })}
                </div>
              )}
            </div>
          )}

          {activeHarness?.auth && (
            <div
              className={`flex items-center justify-between gap-2 rounded-md border px-3 py-2 text-[11px] ${
                activeHarness.auth.status === 'authenticated'
                  ? 'border-done/25 bg-done/5 text-fg-2'
                  : 'border-attn/30 bg-attn/10 text-attn'
              }`}
            >
              <div className="flex min-w-0 items-center gap-2">
                {activeHarness.auth.status === 'authenticated' ? (
                  <CheckCircle2 className="size-3.5 shrink-0 text-done" />
                ) : (
                  <ShieldAlert className="size-3.5 shrink-0 text-attn" />
                )}
                <span className="truncate">
                  {activeHarness.auth.status === 'authenticated'
                    ? `Auth ready · ${activeHarness.auth.detail ?? 'Signed in'}`
                    : `${activeHarness.name} is not signed in yet`}
                </span>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                {activeHarness.auth.status !== 'authenticated' &&
                  activeHarness.auth.loginCommand.length > 0 &&
                  onRunLoginCommand && (
                    <button
                      type="button"
                      onClick={() => {
                        onRunLoginCommand(activeHarness)
                        onClose()
                      }}
                      className="inline-flex items-center gap-1 rounded bg-cobalt px-2 py-0.5 text-[10px] font-medium text-white hover:bg-cobalt-hover cursor-pointer"
                    >
                      <LogIn className="size-2.5" />
                      Sign In
                    </button>
                  )}
                {onOpenAuthSettings && (
                  <button
                    type="button"
                    onClick={() => {
                      onClose()
                      onOpenAuthSettings(activeHarness.id)
                    }}
                    className="inline-flex items-center gap-1 rounded border border-line-strong bg-raised px-2 py-0.5 text-[10px] font-medium text-fg-2 hover:text-fg cursor-pointer"
                  >
                    <KeyRound className="size-2.5" />
                    API / Auth
                  </button>
                )}
              </div>
            </div>
          )}

          <div className="grid grid-cols-2 gap-3">
            <label className="block space-y-1">
              <span className="text-[10px] font-medium text-fg-2">Shell Profile</span>
              <select
                value={shellProfile}
                onChange={(e) => {
                  setShellProfile(e.target.value)
                  setLaunchError(null)
                }}
                className="w-full rounded-md border border-line bg-sunken px-2 py-1.5 font-mono text-[11px] text-fg"
              >
                <option value="">Default OS Shell</option>
                {availableShells.map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.label}
                  </option>
                ))}
                {wslDistros.map((d) => (
                  <option key={`wsl:${d}`} value={`wsl:${d}`}>
                    WSL2: {d}
                  </option>
                ))}
              </select>
            </label>

            <label className="block space-y-1">
              <span className="text-[10px] font-medium text-fg-2">Extra CLI Args (optional)</span>
              <input
                value={extraArgsRaw}
                onChange={(e) => setExtraArgsRaw(e.target.value)}
                placeholder="e.g. --model opus"
                className="w-full rounded-md border border-line bg-sunken px-2.5 py-1.5 font-mono text-[11px] text-fg placeholder:text-fg-3"
              />
            </label>
          </div>

          <label className="flex items-center gap-2 text-[11px] text-fg-2 cursor-pointer">
            <input
              type="checkbox"
              checked={canResumeLatest && resumeLatest}
              disabled={!canResumeLatest}
              onChange={(e) => setResumeLatest(e.target.checked)}
              className="rounded border-line bg-sunken accent-cobalt"
            />
            {resumeBlockedByWsl ? 'Resume latest is unavailable for this harness in WSL; a new session will start.'
              : 'Resume latest local session in this directory if available'}
          </label>
          {presetId && !activeHarness && (
            <p role="alert" className="text-[11px] text-fg-2">
              This preset’s harness is unavailable. Choose another preset or clear the selection.
              {presetBlockedByScan && ' If you installed it, choose Re-scan to refresh the list.'}
            </p>
          )}
          {launchError && <p role="alert" className="text-[11px] text-fg-2">{launchError}</p>}

          <div className="space-y-1.5">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">Permission mode</span>
            <div className="flex gap-1.5">
              {(
                [
                  ['ask', 'Ask', 'every approval reaches you'],
                  ['auto', 'Auto', 'allow workspace edits; other actions may ask'],
                  ['yolo', 'Yolo', 'skip permission checks — you own the risk'],
                ] as const
              ).map(([value, label, hint]) => (
                <button
                  key={value}
                  type="button"
                  title={hint}
                  onClick={() => setPermissionMode(value)}
                  className={`flex-1 rounded-md border px-2 py-1.5 text-left cursor-pointer ${
                    permissionMode === value
                      ? 'border-cobalt bg-cobalt/10 text-fg'
                      : 'border-line bg-sunken text-fg-2 hover:text-fg'
                  }`}
                >
                  <div className="text-[11px] font-medium">{label}</div>
                  <div className="text-[9px] leading-tight opacity-80">{hint}</div>
                </button>
              ))}
            </div>
            <p className="text-[9px] leading-relaxed text-fg-3">
              Only verified CLI flags are injected (claude <code className="font-mono">--permission-mode</code>,
              codex <code className="font-mono">--ask-for-approval</code>, amp{' '}
              <code className="font-mono">--dangerously-allow-all</code>); unsupported harnesses stay on
              their own defaults. Flags you type yourself are stripped unless you pick Yolo.
            </p>
          </div>
        </div>

        <div className="flex items-center justify-between gap-2 border-t border-line px-4 py-3">
          {onOpenManageHarnesses ? (
            <button
              type="button"
              onClick={() => {
                onClose()
                onOpenManageHarnesses()
              }}
              className="text-[11px] font-medium text-cobalt hover:underline cursor-pointer"
            >
              + Add / Manage Custom CLIs
            </button>
          ) : (
            <span />
          )}
          <div className="flex items-center gap-2">
            <Btn variant="ghost" onClick={close} disabled={launching}>
              Cancel
            </Btn>
            <Btn variant="primary" onClick={() => void submit()} disabled={!activeHarness || launching}>
              Launch {activeHarness?.name ?? 'Harness'}
            </Btn>
          </div>
        </div>
      </div>
    </div>
  )
}
