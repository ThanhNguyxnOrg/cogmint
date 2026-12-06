import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react'
import {
  BellRing,
  ChartColumnBig,
  Columns3,
  Crosshair,
  LayoutDashboard,
  Mic,
  PanelLeft,
  PanelRight,
  Search,
  Settings,
  ShieldAlert,
} from 'lucide-react'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import {
  DEFAULT_LEFT_RAIL_WIDTH,
  DEFAULT_RIGHT_DRAWER_WIDTH,
  useSettingsStore,
} from '../../stores/useSettingsStore'
import type { HarnessSpec } from '../../types/ipc'
import type { SplitDirection } from '../../types/workspace'
import type { UsageSummary } from '../../types/usage'
import {
  claimDueAutomations,
  createWorktree,
  deleteProject,
  detectShells,
  EDITOR_FALLBACK_NOTICE,
  getUsageSummary,
  importWorkspaceFile,
  killPty,
  listHarnesses,
  listWslDistros,
  loadWorkspaceJournal,
  markBootClean,
  pickDirectoryDialog,
  pickWorkspaceFile,
  registerProject,
  resolveResumeSession,
  saveWorkspaceLayout,
  unwatchWorkspace,
  watchWorkspace,
} from '../../lib/tauri'
import type { SettingsTabId } from '../settings/SettingsModal'
import { isModKey } from '../../lib/keybindings'
import { firstLeafId } from '../../lib/splitTree'
import { setAutomationPrompt } from '../../lib/automationPrompt'
import { Btn, Kbd, LogoMark } from '../ui/Primitives'
import { ResizeHandle } from '../ui/ResizeHandle'
import { AttentionRail } from '../rail/AttentionRail'
import { SplitStage } from '../stage/SplitStage'
import { DesignMode } from '../stage/DesignMode'
import { LaunchHarnessModal, type HarnessLaunchOptions } from '../stage/LaunchHarnessModal'
import { StatusBar } from './StatusBar'
import { CommandPalette, type PaletteCommand } from './CommandPalette'
import { TaskBoard } from '../board/TaskBoard'
import { WorkspaceTrustBanner } from './WorkspaceTrustBanner'
import { WorkspaceTrustModal } from './WorkspaceTrustModal'
import { useDictation } from './useDictation'

interface AppShellProps {
  rightDrawer?: (props: { width: number; onTrust: () => void }) => ReactNode
  usageView?: (props: { summary: UsageSummary | null; onReload: () => void; onBack: () => void }) => ReactNode
  settingsModal?: (props: {
    open: boolean
    initialTab: SettingsTabId
    initialHarnessId: string | null
    onClose: () => void
    onRunLoginCommand: (harness: HarnessSpec) => void
  }) => ReactNode
  createWorktreeModal?: (props: {
    sourceWorkspaceId: string | null
    onClose: () => void
    onTrust: (workspaceId: string) => void
  }) => ReactNode
}

function persistWorkspaceLayout(workspaceId: string) {
  const { panesById, treesByWorkspaceId } = useWorkspaceStore.getState()
  const tree = treesByWorkspaceId[workspaceId]
  const panes = Object.values(panesById)
    .filter((p) => p.workspaceId === workspaceId)
    .map((p) => ({
      id: p.id,
      workspaceId: p.workspaceId,
      harnessId: p.harnessId,
      title: p.title,
      pinned: p.pinned,
      resumeSessionId: p.resumeSessionId,
      lastSummary: p.lastSummary,
      customArgs: p.customArgs,
      shellProfile: p.shellProfile === null ? '' : p.shellProfile,
      attentionState: p.attentionState,
    }))
  return saveWorkspaceLayout(workspaceId, tree ? JSON.stringify(tree) : null, panes)
}

export function AppShell({
  rightDrawer,
  usageView,
  settingsModal,
  createWorktreeModal,
}: AppShellProps) {
  const safeMode = useWorkspaceStore((s) => s.safeMode)
  const projects = useWorkspaceStore((s) => s.projects)
  const workspaces = useWorkspaceStore((s) => s.workspaces)
  const workspaceFileRoots = useWorkspaceStore((s) => s.workspaceFileRoots)
  const activeWorkspaceId = useWorkspaceStore((s) => s.activeWorkspaceId)
  const panesById = useWorkspaceStore((s) => s.panesById)

  const setHarnesses = useWorkspaceStore((s) => s.setHarnesses)
  const restoreFromJournal = useWorkspaceStore((s) => s.restoreFromJournal)
  const addProjectWithWorkspaces = useWorkspaceStore((s) => s.addProjectWithWorkspaces)
  const applyWorkspaceFileImport = useWorkspaceStore((s) => s.applyWorkspaceFileImport)
  const removeProject = useWorkspaceStore((s) => s.removeProject)
  const addPane = useWorkspaceStore((s) => s.addPane)
  const addWorkspace = useWorkspaceStore((s) => s.addWorkspace)
  const jumpToNextAttention = useWorkspaceStore((s) => s.jumpToNextAttention)
  const setActiveWorkspace = useWorkspaceStore((s) => s.setActiveWorkspace)
  const dismissTrustPrompt = useWorkspaceStore((s) => s.dismissTrustPrompt)

  const setAvailableShells = useSettingsStore((s) => s.setAvailableShells)
  const setWslDistros = useSettingsStore((s) => s.setWslDistros)
  const leftRailWidth = useSettingsStore((s) => s.leftRailWidth)
  const rightDrawerWidth = useSettingsStore((s) => s.rightDrawerWidth)
  const setLeftRailWidth = useSettingsStore((s) => s.setLeftRailWidth)
  const setRightDrawerWidth = useSettingsStore((s) => s.setRightDrawerWidth)

  const [view, setView] = useState<'workspace' | 'usage' | 'board' | 'design'>('workspace')
  const [designOpened, setDesignOpened] = useState(false)
  const openDesign = () => {
    setDesignOpened(true)
    setView('design')
  }
  const [leftRailOpen, setLeftRailOpen] = useState(true)
  const [drawerOpen, setDrawerOpen] = useState(() => typeof window === 'undefined' || window.innerWidth >= 1100)
  const [viewportWidth, setViewportWidth] = useState(() =>
    typeof window !== 'undefined' ? window.innerWidth : 1440,
  )
  const [paletteOpen, setPaletteOpen] = useState(false)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [settingsTab, setSettingsTab] = useState<SettingsTabId>('auth')
  const [settingsHarnessId, setSettingsHarnessId] = useState<string | null>(null)
  const [settingsWorkspaceId, setSettingsWorkspaceId] = useState<string | null>(null)
  const [worktreeSourceId, setWorktreeSourceId] = useState<string | null>(null)
  const [trustPromptId, setTrustPromptId] = useState<string | null>(null)
  const lastOpenedWorkspaceId = useRef<string | null>(null)
  const [launchContext, setLaunchContext] = useState<{
    workspaceId: string
    splitDirection?: SplitDirection
    leafId?: string
  } | null>(null)
  const [usageSummary, setUsageSummary] = useState<UsageSummary | null>(null)
  const [journalReady, setJournalReady] = useState(false)
  const restoringJournal = useRef(false)
  const unloadedWorkspaceIds = useRef(new Set<string>())
  const [automationNotice, setAutomationNotice] = useState<string[]>([])
  const [editorNotice, setEditorNotice] = useState<string | null>(null)
  const [importError, setImportError] = useState<string | null>(null)
  const importingWorkspaceFile = useRef(false)
  const dictation = useDictation(view === 'workspace' && !settingsOpen && launchContext === null && worktreeSourceId === null && trustPromptId === null)
  const toggleDictation = dictation.toggle

  useEffect(() => {
    const onNotice = (event: Event) => setEditorNotice((event as CustomEvent<string>).detail)
    window.addEventListener(EDITOR_FALLBACK_NOTICE, onNotice)
    return () => window.removeEventListener(EDITOR_FALLBACK_NOTICE, onNotice)
  }, [])

  const reloadUsage = useCallback(async () => {
    try {
      const summary = await getUsageSummary(30)
      setUsageSummary(summary)
    } catch {
      // Ignore usage load failures in headless environments
    }
  }, [])

  // Initial bootstrap: harnesses, shells, WSL distros, SQLite journal, and usage
  useEffect(() => {
    let active = true
    void (async () => {
      const [harnesses, shells, distros, journal] = await Promise.all([
        listHarnesses(),
        detectShells(),
        listWslDistros(),
        loadWorkspaceJournal(),
      ])
      if (!active) return
      if (harnesses.length > 0) setHarnesses(harnesses)
      setAvailableShells(shells)
      setWslDistros(distros)
      if (journal) {
        unloadedWorkspaceIds.current = new Set(journal.bootStatus.safeMode ? journal.workspaces.map((ws) => ws.id) : [])
        restoringJournal.current = true
        try {
          restoreFromJournal(journal)
        } finally {
          restoringJournal.current = false
        }
      }
      setJournalReady(Boolean(journal))
      void reloadUsage()
    })()
    const cleanTimer = setTimeout(() => {
      void markBootClean()
    }, 2000)
    return () => {
      active = false
      clearTimeout(cleanTimer)
    }
  }, [reloadUsage, restoreFromJournal, setAvailableShells, setHarnesses, setWslDistros])

  // Watch active workspace directory for Git changes and unwatch on switch
  const activeWorkspace = workspaces.find((w) => w.id === activeWorkspaceId) ?? null
  const trustPrompt = workspaces.find((w) => w.id === trustPromptId && !w.trusted) ?? null
  useEffect(() => {
    const id = activeWorkspace?.id ?? null
    if (id === lastOpenedWorkspaceId.current) return
    lastOpenedWorkspaceId.current = id
    const dismissed = id && useWorkspaceStore.getState().dismissedTrustPromptWorkspaceIds[id]
    setTrustPromptId(activeWorkspace && !activeWorkspace.trusted && !activeWorkspace.unavailable && !dismissed ? id : null)
  }, [activeWorkspace])

  const requestLaunch = useCallback((context: NonNullable<typeof launchContext>) => {
    const workspace = useWorkspaceStore.getState().workspaces.find((w) => w.id === context.workspaceId)
    if (!workspace || workspace.unavailable) return
    if (!workspace.trusted) {
      setLaunchContext(null)
      setTrustPromptId(workspace.id)
      return
    }
    setLaunchContext(context)
  }, [])
  useEffect(() => {
    if (!activeWorkspace || activeWorkspace.unavailable) return
    const wsId = activeWorkspace.id
    void watchWorkspace(wsId, activeWorkspace.path)
    return () => {
      void unwatchWorkspace(wsId)
    }
  }, [activeWorkspace])

  // Debounce layout updates, but flush a pending save when leaving the workspace.
  useEffect(() => {
    const pending = new Map<string, ReturnType<typeof setTimeout>>()
    const cancel = (id: string) => {
      clearTimeout(pending.get(id))
      return pending.delete(id)
    }
    const flush = (id: string) => {
      if (!cancel(id) || unloadedWorkspaceIds.current.has(id)) return
      if (useWorkspaceStore.getState().workspaces.some((ws) => ws.id === id)) {
        void persistWorkspaceLayout(id)
      }
    }
    const unsubscribe = useWorkspaceStore.subscribe((state, previous) => {
      if (restoringJournal.current) {
        for (const id of pending.keys()) cancel(id)
        return
      }

      const dirty = new Set<string>()
      if (state.treesByWorkspaceId !== previous.treesByWorkspaceId) {
        for (const ws of state.workspaces) {
          if (state.treesByWorkspaceId[ws.id] !== previous.treesByWorkspaceId[ws.id]) dirty.add(ws.id)
        }
      }
      if (state.panesById !== previous.panesById) {
        for (const id of new Set([...Object.keys(state.panesById), ...Object.keys(previous.panesById)])) {
          const pane = state.panesById[id]
          const oldPane = previous.panesById[id]
          if (pane !== oldPane) dirty.add((pane ?? oldPane).workspaceId)
        }
      }
      for (const id of dirty) {
        if (unloadedWorkspaceIds.current.has(id) || !state.workspaces.some((ws) => ws.id === id)) continue
        cancel(id)
        pending.set(id, setTimeout(() => flush(id), 400))
      }
      const outgoing = previous.activeWorkspaceId
      if (outgoing && outgoing !== state.activeWorkspaceId) flush(outgoing)
    })
    return () => {
      unsubscribe()
      for (const id of pending.keys()) cancel(id)
    }
  }, [])

  // Refresh local usage data whenever the user opens the Usage & Cost dashboard
  useEffect(() => {
    if (view === 'usage') {
      void reloadUsage()
    }
  }, [view, reloadUsage])

  // Track window resize so sidebars adapt cleanly to any screen ratio / split-screen width
  useEffect(() => {
    const onResize = () => setViewportWidth(window.innerWidth)
    window.addEventListener('resize', onResize)
    return () => window.removeEventListener('resize', onResize)
  }, [])

  // 3-OS global keyboard shortcuts (capture phase so xterm focus does not swallow app shortcuts)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (!isModKey(e) || trustPrompt) return
      const key = e.key.toLowerCase()
      if (e.shiftKey && !e.altKey && key === 'm') {
        e.preventDefault()
        e.stopPropagation()
        if (!e.repeat) {
          setPaletteOpen(false)
          void toggleDictation()
        }
      } else if (key === 'k') {
        e.preventDefault()
        setPaletteOpen((v) => !v)
      } else if (key === 't' && activeWorkspaceId) {
        e.preventDefault()
        requestLaunch({ workspaceId: activeWorkspaceId })
      } else if (key === 'd' && activeWorkspaceId) {
        e.preventDefault()
        requestLaunch({
          workspaceId: activeWorkspaceId,
          splitDirection: e.shiftKey ? 'horizontal' : 'vertical',
        })
      } else if (e.shiftKey && key === 'a') {
        e.preventDefault()
        setView('workspace')
        jumpToNextAttention()
      } else if (e.shiftKey && key === 'b') {
        e.preventDefault()
        setDrawerOpen((v) => !v)
      } else if (!e.shiftKey && key === 'b') {
        e.preventDefault()
        setLeftRailOpen((v) => !v)
      } else if (!e.shiftKey && key === 'w' && activeWorkspaceId) {
        const state = useWorkspaceStore.getState()
        const tree = state.treesByWorkspaceId[activeWorkspaceId]
        const findActiveInLeaf = (
          node: typeof tree,
          leafId: string | null,
        ): string | null => {
          if (!node) return null
          if (node.type === 'leaf') {
            return !leafId || node.id === leafId ? node.activePaneId : null
          }
          return findActiveInLeaf(node.first, leafId) ?? findActiveInLeaf(node.second, leafId)
        }
        const activePaneId = findActiveInLeaf(tree, state.focusedLeafId)
        const activePane = activePaneId ? state.panesById[activePaneId] : null
        if (activePane && !activePane.pinned) {
          e.preventDefault()
          void killPty(activePane.id)
          state.closePane(activePane.id)
        }
      } else if (e.shiftKey && key === 'u') {
        e.preventDefault()
        setView((v) => v === 'usage' ? 'workspace' : 'usage')
      } else if (key === ',') {
        e.preventDefault()
        setSettingsOpen(true)
      }
    }
    window.addEventListener('keydown', onKeyDown, true)
    return () => window.removeEventListener('keydown', onKeyDown, true)
  }, [activeWorkspaceId, jumpToNextAttention, requestLaunch, trustPrompt, toggleDictation])

  const handleAddProject = async () => {
    const dir = await pickDirectoryDialog()
    if (!dir) return
    const [proj, wts] = await registerProject(dir)
    addProjectWithWorkspaces(proj, wts)
    if (wts[0]) {
      setActiveWorkspace(wts[0].id)
      setView('workspace')
    }
  }

  const handleOpenWorkspaceFile = async () => {
    if (importingWorkspaceFile.current) return
    importingWorkspaceFile.current = true
    setImportError(null)
    try {
      const path = await pickWorkspaceFile()
      if (!path) return
      applyWorkspaceFileImport(await importWorkspaceFile(path))
      setView('workspace')
    } catch (error) {
      setImportError(error && typeof error === 'object' && 'message' in error
        ? String(error.message) : String(error))
    } finally {
      importingWorkspaceFile.current = false
    }
  }

  const handleRemoveProject = async (projectId: string) => {
    await deleteProject(projectId)
    removeProject(projectId)
  }

  const openSettings = (tab: SettingsTabId = 'auth', harnessId: string | null = null, workspaceId: string | null = null) => {
    setSettingsTab(tab)
    setSettingsHarnessId(harnessId)
    setSettingsWorkspaceId(workspaceId)
    setSettingsOpen(true)
  }

  const handleRunLoginCommand = (harness: HarnessSpec, workspaceId?: string | null) => {
    const state = useWorkspaceStore.getState()
    const targetId = workspaceId ?? state.activeWorkspaceId ?? state.workspaces[0]?.id
    const targetWs = state.workspaces.find((workspace) => workspace.id === targetId)
    const loginCmd = harness.auth?.loginCommand ?? []
    if (!targetWs || targetWs.unavailable || loginCmd.length === 0) return
    if (!targetWs.trusted) {
      setLaunchContext(null)
      setTrustPromptId(targetWs.id)
      return
    }
    const [program, ...args] = loginCmd
    const paneId = `auth-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`
    const tree = state.treesByWorkspaceId[targetWs.id]
    addPane(targetWs.id, {
      id: paneId,
      workspaceId: targetWs.id,
      harnessId: harness.id,
      title: `Sign in: ${harness.name}`,
      pinned: false,
      resumeSessionId: null,
      lastSummary: null,
      customArgs: args,
      overrideProgram: program,
      skipDefaultArgs: true,
      attentionState: 'idle',
      latestWords: null,
    }, undefined, tree && targetWs.id !== state.activeWorkspaceId ? firstLeafId(tree) : undefined)
    setView('workspace')
  }

  const launchHarness = useCallback(async (
    opts: HarnessLaunchOptions,
    context: { workspaceId: string; splitDirection?: SplitDirection; leafId?: string },
    automationPrompt?: string,
  ) => {
    let ws = useWorkspaceStore.getState().workspaces.find((w) => w.id === context.workspaceId)
    if (!ws || ws.unavailable) throw new Error('Source workspace is unavailable.')
    if (!ws.trusted) {
      if (automationPrompt !== undefined) throw new Error('Source workspace is in Restricted Mode.')
      requestLaunch(context)
      return
    }

    const newWorktree = opts.worktreeMode === 'worktree'
    if (newWorktree) {
      if (!ws.isGitRepo || ws.unavailable) {
        throw new Error('This preset needs a fresh worktree. Open it from an available Git workspace.')
      }
      const result = await createWorktree(ws.projectId, {
        repoRoot: ws.path,
        branch: `cogmint-preset-${crypto.randomUUID()}`,
        baseRef: (automationPrompt === undefined
          ? useWorkspaceStore.getState().workspaceFileRoots
            .find((root) => root.projectId === ws?.projectId)?.settings.worktreeBaseRef
          : null) || 'HEAD',
      })
      if (!result.ok || !result.workspace) {
        throw new Error(result.recovery?.message ?? 'Could not create the preset worktree.')
      }
      ws = result.workspace
      addWorkspace(ws)
    }

    let resumeId: string | null = null
    const effectiveShell = opts.shellProfile === undefined
      ? ws.shellProfile ?? useSettingsStore.getState().defaultShellId
      : opts.shellProfile
    if (opts.resumeLatest) {
      if (opts.harness.id === 'gemini') {
        resumeId = 'latest'
      } else if (!effectiveShell?.startsWith('wsl:')) {
        resumeId = await resolveResumeSession(opts.harness.id, ws.path)
        if (opts.harness.id === 'codex' && resumeId === null) {
          window.alert('No Codex session was found in this directory. Starting a new session.')
        }
      }
    }

    // Preset instructions are injected through the harness' own flag. Only
    // Claude Code has a VERIFIED flag for this (--append-system-prompt, checked
    // in the shipped binary) — other harnesses keep them visible in the UI but
    // unsent, which the launch badge now says explicitly.
    let extraArgs = opts.extraArgs
    const instructions = opts.instructions?.trim()
    if (instructions) {
      if (opts.harness.id === 'claude') {
        extraArgs = [...extraArgs, '--append-system-prompt', instructions]
      }
    }

    const targetId = ws.id
    if (!useWorkspaceStore.getState().workspaces.find((w) => w.id === targetId)?.trusted) {
      if (automationPrompt !== undefined) throw new Error('Target workspace is in Restricted Mode.')
      requestLaunch({ ...context, workspaceId: targetId })
      return
    }
    const paneId = `pane-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`
    if (automationPrompt !== undefined) setAutomationPrompt(paneId, automationPrompt)
    const tree = useWorkspaceStore.getState().treesByWorkspaceId[ws.id]
    addPane(
      ws.id,
      {
        id: paneId,
        workspaceId: ws.id,
        harnessId: opts.harness.id,
        title: opts.presetName
          ? `★ ${opts.presetName} · ${opts.harness.name}`
          : opts.harness.name,
        pinned: false,
        resumeSessionId: resumeId,
        lastSummary: null,
        customArgs: extraArgs,
        shellProfile: opts.shellProfile,
        automation: automationPrompt !== undefined,
        permissionMode: opts.permissionMode ?? 'ask',
        attentionState: 'idle',
        latestWords: null,
      },
      newWorktree ? undefined : context.splitDirection,
      newWorktree ? undefined : context.leafId ?? (tree && (
        automationPrompt !== undefined || useWorkspaceStore.getState().activeWorkspaceId !== ws.id
      ) ? firstLeafId(tree) : undefined),
    )
    setView('workspace')
    if (automationPrompt !== undefined) await persistWorkspaceLayout(ws.id)
  }, [addPane, addWorkspace, requestLaunch])

  const handleLaunchHarness = async (opts: HarnessLaunchOptions) => {
    if (launchContext) await launchHarness(opts, launchContext)
  }

  useEffect(() => {
    if (!journalReady || safeMode) return
    let active = true
    let polling = false
    const poll = async () => {
      if (polling) return
      polling = true
      try {
        const { ready, skipped } = await claimDueAutomations()
        if (!active) return
        const issues = [...skipped]
        for (const automation of ready) {
          if (!active) break
          const harness = useWorkspaceStore.getState().harnesses.find(
            (h) => h.id === automation.harnessId && h.isBuiltin && h.enabled && h.installed && h.command,
          )
          if (!harness || !automation.workspaceId) {
            issues.push(`${automation.name}: agent or workspace is unavailable.`)
            continue
          }
          try {
            await launchHarness({
              harness, extraArgs: [], resumeLatest: false,
              presetName: automation.name,
              worktreeMode: automation.workspaceMode === 'new_per_run' ? 'worktree' : 'none',
            }, { workspaceId: automation.workspaceId }, automation.prompt)
          } catch (err) {
            console.warn(`Could not launch automation ${automation.id}`, err)
            issues.push(`${automation.name}: could not start or save the scheduled pane.`)
          }
        }
        if (active && issues.length) setAutomationNotice(issues)
      } catch (err) {
        console.warn('Could not check scheduled automations', err)
      } finally {
        polling = false
      }
    }
    void poll()
    const timer = setInterval(() => void poll(), 15_000)
    return () => {
      active = false
      clearInterval(timer)
    }
  }, [journalReady, launchHarness, safeMode])

  const attentionCount = Object.values(panesById).filter(
    (p) => p.attentionState === 'needs_attention' || p.attentionState === 'failed',
  ).length

  // Keep live terminals and their output channels mounted when their workspace is hidden.
  const liveWorkspaceIds = new Set(
    Object.values(panesById)
      .filter((p) => p.attentionState !== 'hibernated' && p.attentionState !== 'orphaned')
      .map((p) => p.workspaceId),
  )
  const stageWorkspaces = activeWorkspace
    ? workspaces.filter((ws) => ws.id === activeWorkspaceId || liveWorkspaceIds.has(ws.id))
    : [null]

  const activeProject = projects.find((p) => p.id === activeWorkspace?.projectId)
  const launchWorkspace = workspaces.find((ws) => ws.id === launchContext?.workspaceId)
  const launchRoot = workspaceFileRoots.find((root) => root.projectId === launchWorkspace?.projectId)
  const launchRootChoices = launchRoot ? workspaceFileRoots
    .filter((root) => root.sourcePath === launchRoot.sourcePath)
    .flatMap((root) => {
      const project = projects.find((p) => p.id === root.projectId)
      const ws = workspaces.find((w) => w.projectId === root.projectId && w.path === project?.rootPath)
      return ws && !ws.unavailable ? [{ id: ws.id, label: root.label }] : []
    }) : []
  if (launchWorkspace && launchRoot && !launchRootChoices.some((choice) => choice.id === launchWorkspace.id)) {
    launchRootChoices.unshift({ id: launchWorkspace.id, label: `${launchRoot.label} — ${launchWorkspace.name}` })
  }
  const todayStr = new Date().toISOString().slice(0, 10)
  const todaySpend = usageSummary?.byDay.find((d) => d.date === todayStr)?.costUsd ?? 0
  const todayTokens =
    (usageSummary?.totalInputTokens ?? 0) +
    (usageSummary?.totalOutputTokens ?? 0) +
    (usageSummary?.totalCacheReadTokens ?? 0)

  const paletteCommands: PaletteCommand[] = [
    {
      id: 'open-workspace-file',
      label: 'Open Workspace File',
      run: () => void handleOpenWorkspaceFile(),
    },
    {
      id: 'jump-attn',
      label: 'Jump to next pane needing attention',
      shortcut: '⌘⇧A',
      run: () => {
        setView('workspace')
        jumpToNextAttention()
      },
    },
    ...(activeWorkspaceId
      ? [
          {
            id: 'launch-harness',
            label: 'Launch CLI harness in current workspace',
            shortcut: '⌘T',
            run: () => requestLaunch({ workspaceId: activeWorkspaceId }),
          },
        ]
      : []),
    {
      id: 'toggle-usage',
      label: 'Toggle Usage & Cost Dashboard',
      shortcut: '⌘⇧U',
      run: () => setView((v) => v === 'usage' ? 'workspace' : 'usage'),
    },
    ...(dictation.phase === 'idle' || dictation.phase === 'recording' ? [{
      id: 'toggle-dictation',
      label: dictation.phase === 'recording' ? 'Stop Dictation' : 'Start Dictation',
      hint: 'Local microphone transcription',
      shortcut: '⌘⇧M',
      run: () => { void dictation.toggle() },
    }] : []),
    {
      id: 'dictation-settings',
      label: 'Open Dictation Settings',
      run: () => openSettings('dictation'),
    },
    {
      id: 'open-board',
      label: 'Open Task Board',
      run: () => setView('board'),
    },
    { id: 'open-design', label: 'Open Design Mode', run: openDesign },
    {
      id: 'toggle-drawer',
      label: 'Toggle Files & Git Changes Drawer',
      shortcut: '⌘⇧B',
      run: () => setDrawerOpen((v) => !v),
    },
    {
      id: 'open-settings',
      label: 'Open Settings',
      shortcut: '⌘,',
      run: () => setSettingsOpen(true),
    },
    {
      id: 'open-plugins',
      label: 'Open Plugins',
      run: () => openSettings('plugins'),
    },
    ...workspaces.map((ws) => ({
      id: `ws-${ws.id}`,
      label: `Switch to ${ws.branch ?? ws.name}`,
      hint: ws.path,
      run: () => {
        setView('workspace')
        setActiveWorkspace(ws.id)
      },
    })),
  ]

  // Dynamically clamp sidebar widths so center terminal always retains usable space at any aspect ratio
  const maxLeftForViewport = Math.max(180, Math.floor(viewportWidth * 0.34))
  const effectiveLeftWidth = Math.min(leftRailWidth, maxLeftForViewport)
  const remainingAfterLeft =
    viewportWidth - (leftRailOpen ? effectiveLeftWidth : 0) - 320
  const maxRightForViewport = Math.max(220, Math.min(680, Math.floor(remainingAfterLeft)))
  const effectiveRightWidth = Math.min(rightDrawerWidth, maxRightForViewport)
  const drawerOverlay = viewportWidth < 1100
  const displayedRightWidth = drawerOverlay ? Math.min(rightDrawerWidth, viewportWidth - 32) : effectiveRightWidth

  return (
    <main
      aria-label="COGMINT Workstation"
      className="flex h-screen w-screen flex-col overflow-hidden bg-canvas text-fg"
    >
      <header className="flex min-h-14 shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-2 border-b border-line bg-rail px-4 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <button
            type="button"
            title="Toggle Workspaces Sidebar (Ctrl+B)"
            onClick={() => setLeftRailOpen((v) => !v)}
            aria-pressed={leftRailOpen}
            className={`shell-icon-button ${
              leftRailOpen
                ? 'bg-white/[0.07] text-fg'
                : 'text-fg-3 hover:bg-white/[0.05] hover:text-fg'
            }`}
          >
            <PanelLeft className="size-3.5" />
          </button>
          <div className="flex shrink-0 items-center gap-2">
            <LogoMark size={24} />
            <span className="text-[12px] font-semibold tracking-[0.14em] text-fg">COGMINT</span>
          </div>
          {safeMode && (
            <span className="inline-flex shrink-0 items-center gap-1 rounded bg-attn/15 px-1.5 py-0.5 text-[10px] text-attn">
              <ShieldAlert className="size-3" /> Safe Mode
            </span>
          )}
        </div>

        <nav aria-label="Workstation views" className="order-last flex w-full items-center justify-center gap-1 lg:order-none lg:w-auto">
          {([
            ['workspace', 'Workspace', LayoutDashboard],
            ['board', 'Task Board', Columns3],
            ['design', 'Design Mode', Crosshair],
            ['usage', 'Usage', ChartColumnBig],
          ] as const).map(([id, label, Icon]) => (
            <button key={id} type="button" className="shell-nav-button" aria-current={view === id ? 'page' : undefined} onClick={() => id === 'design' ? openDesign() : setView(id)}>
              <Icon className="size-3.5" />{label}
            </button>
          ))}
        </nav>

        <div className="flex shrink-0 items-center gap-1.5">
        <button
          type="button"
          aria-label="Search or run command"
          onClick={() => setPaletteOpen(true)}
          className="inline-flex h-8 items-center gap-3 rounded-lg border border-line bg-sunken px-2.5 text-[11px] text-fg-3 transition-colors hover:border-line-strong hover:text-fg-2 cursor-pointer"
        >
          <span className="inline-flex items-center gap-1.5">
            <Search className="size-3" />
            <span className="hidden xl:inline">Search commands</span>
          </span>
          <Kbd keys="⌘K" className="hidden lg:inline-flex" />
        </button>

          <button
            type="button"
            onClick={() => {
              setView('workspace')
              jumpToNextAttention()
            }}
            title="Jump to next pane needing attention"
            className={`inline-flex h-8 items-center gap-1.5 rounded-lg px-2.5 text-[11px] font-medium transition-colors cursor-pointer ${
              attentionCount > 0
                ? 'bg-attn/15 text-attn ring-1 ring-attn/30 hover:bg-attn/20'
                : 'text-fg-3 hover:bg-white/[0.05] hover:text-fg-2'
            }`}
          >
            <BellRing className="size-3" />
            <span>
              {attentionCount}
              <span className="hidden sm:inline"> Attention</span>
            </span>
          </button>

          <button
            type="button"
            title="Toggle Files & Diff Drawer"
            onClick={() => setDrawerOpen((v) => !v)}
            aria-pressed={drawerOpen}
            className={`shell-icon-button ${
              drawerOpen ? 'bg-white/[0.07] text-fg' : 'text-fg-3 hover:bg-white/[0.05] hover:text-fg'
            }`}
          >
            <PanelRight className="size-3.5" />
          </button>

          <button
            type="button"
            title="Settings & Auth (Ctrl+,)"
            onClick={() => openSettings('auth')}
            className="shell-icon-button"
          >
            <Settings className="size-3.5" />
          </button>
        </div>
      </header>

      {activeWorkspace && !activeWorkspace.trusted && (
        <WorkspaceTrustBanner
          onTrust={() => setTrustPromptId(activeWorkspace.id)}
          onManage={() => openSettings('workspace-trust')}
        />
      )}

      {dictation.phase !== 'idle' && (
        <div className="flex items-center gap-2 border-b border-line px-3 py-2 text-xs">
          <span role="status" className="inline-flex items-center gap-2">
            <Mic className={`size-4 ${dictation.phase === 'recording' ? 'text-attn' : 'text-fg-3'}`} aria-hidden="true" />
            {dictation.phase === 'recording' ? 'Recording dictation…'
              : dictation.phase === 'starting' ? 'Starting microphone…'
                : dictation.phase === 'cancelling' ? 'Discarding recording…' : 'Transcribing locally…'}
          </span>
          {dictation.phase === 'recording' && (
            <>
              <Btn variant="ghost" onClick={() => void dictation.finish(false)}>Stop Dictation</Btn>
              <Btn variant="ghost" onClick={() => void dictation.finish(true)}>Discard</Btn>
            </>
          )}
        </div>
      )}
      {dictation.notice && (
        <div className="flex items-start justify-between gap-2 border-b border-line px-3 py-2 text-xs">
          <div className="min-w-0 flex-1">
            <p role="status">{dictation.notice.message}</p>
            {dictation.notice.transcript && (
              <textarea
                aria-label="Dictation transcript"
                value={dictation.notice.transcript}
                readOnly
                rows={2}
                className="mt-1 w-full rounded border border-line bg-sunken p-1"
              />
            )}
          </div>
          <Btn variant="ghost" onClick={dictation.dismiss}>Dismiss</Btn>
        </div>
      )}
      {automationNotice.length > 0 && (
        <div role="status" className="flex items-center justify-between gap-2 border-b border-line px-3 py-2 text-xs">
          <span>Scheduled automation issues: {automationNotice.join(' ')}</span>
          <Btn variant="ghost" onClick={() => setAutomationNotice([])}>Dismiss</Btn>
        </div>
      )}
      {editorNotice && (
        <div role="status" className="flex items-center justify-between gap-2 border-b border-line px-3 py-2 text-xs">
          <span>{editorNotice}</span>
          <Btn variant="ghost" onClick={() => setEditorNotice(null)}>Dismiss</Btn>
        </div>
      )}
      {importError && (
        <div role="alert" className="flex items-center justify-between gap-2 border-b border-line px-3 py-2 text-xs">
          <span>Could not open workspace: {importError}</span>
          <Btn variant="ghost" onClick={() => setImportError(null)}>Dismiss</Btn>
        </div>
      )}

      {/* Main 3-Column Body */}
      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        {leftRailOpen && (
          <>
            <AttentionRail
              width={effectiveLeftWidth}
              onAddProject={() => void handleAddProject()}
              onOpenWorkspaceFile={() => void handleOpenWorkspaceFile()}
              onRemoveProject={(projectId) => void handleRemoveProject(projectId)}
              onCreateWorktree={(projectId) => {
                const project = projects.find((p) => p.id === projectId)
                if (!project) return
                const candidates = workspaces.filter((w) => w.projectId === projectId && w.isGitRepo)
                const windowsPath = /^[a-z]:[\\/]|^\\\\/i.test(project.rootPath)
                const directoryKey = (path: string) => {
                  const normalized = windowsPath ? path.replaceAll('\\', '/').toLowerCase() : path
                  return normalized.replace(/\/+$/, '') + '/'
                }
                const root = directoryKey(project.rootPath)
                const source = candidates
                  .map((workspace) => ({ workspace, key: directoryKey(workspace.path) }))
                  .filter(({ key }) => root.startsWith(key))
                  .sort((a, b) => b.key.length - a.key.length)[0]?.workspace
                  ?? candidates.find((w) => w.id === activeWorkspaceId)
                  ?? candidates.find((w) => !w.isWorktree)
                if (source && !source.trusted) setTrustPromptId(source.id)
                else if (source && !source.unavailable) setWorktreeSourceId(source.id)
              }}
              onLaunchAgent={(workspaceId) => requestLaunch({ workspaceId })}
            />
            <ResizeHandle
              orientation="vertical"
              ariaLabel="Resize workspaces sidebar"
              onDragDelta={(delta) => setLeftRailWidth(effectiveLeftWidth + delta)}
              onReset={() => setLeftRailWidth(DEFAULT_LEFT_RAIL_WIDTH)}
            />
          </>
        )}

        {stageWorkspaces.map((ws) => (
          <div
            key={ws?.id ?? 'no-workspace'}
            hidden={view !== 'workspace' || ws?.id !== activeWorkspace?.id}
            className="flex min-h-0 min-w-0 flex-1"
          >
            <SplitStage
              workspace={ws}
              projectName={activeProject?.name}
              onAddProject={() => void handleAddProject()}
              onTrust={(workspaceId) => setTrustPromptId(workspaceId)}
              onOpenDesign={openDesign}
              onLaunchAgent={(workspaceId, splitDirection, leafId) =>
                requestLaunch({ workspaceId, splitDirection, leafId })
              }
            />
          </div>
        ))}

        {designOpened && (
          <div hidden={view !== 'design'} className="flex min-h-0 min-w-0 flex-1">
            <DesignMode
              visible={view === 'design' && !paletteOpen && !settingsOpen && !launchContext && !worktreeSourceId && !trustPrompt}
              workspaceId={activeWorkspaceId}
              onPaste={(paneId) => {
                setView('workspace')
                useWorkspaceStore.getState().focusPane(paneId)
              }}
            />
          </div>
        )}

        {view === 'board' && (
          <TaskBoard onOpenPane={(paneId) => {
            useWorkspaceStore.getState().focusPane(paneId)
            setView('workspace')
          }} />
        )}

        {view === 'usage' &&
          usageView?.({
            summary: usageSummary,
            onReload: () => void reloadUsage(),
            onBack: () => setView('workspace'),
          })}

        {view === 'workspace' && activeWorkspace && drawerOpen && rightDrawer && (
          <div className={`flex min-h-0 shrink-0 ${drawerOverlay ? 'absolute inset-y-0 right-0 z-20 shadow-2xl shadow-black/50' : ''}`}>
            <ResizeHandle
              orientation="vertical"
              ariaLabel="Resize Git changes drawer"
              onDragDelta={(delta) => setRightDrawerWidth(displayedRightWidth - delta)}
              onReset={() => setRightDrawerWidth(DEFAULT_RIGHT_DRAWER_WIDTH)}
            />
            {rightDrawer({ width: displayedRightWidth, onTrust: () => setTrustPromptId(activeWorkspace.id) })}
          </div>
        )}
      </div>

      <StatusBar
        todaySpendUsd={todaySpend}
        todayTokens={todayTokens}
        onOpenUsage={() => setView('usage')}
      />

      <LaunchHarnessModal
        open={launchWorkspace?.trusted === true && !launchWorkspace.unavailable}
        workspaceShellProfile={launchWorkspace?.shellProfile}
        workspaceDefaultHarness={launchRoot?.settings.defaultHarness}
        workspacePicker={launchWorkspace && launchRoot ? {
          selectedId: launchWorkspace.id,
          choices: launchRootChoices,
          onSelect: (workspaceId) => requestLaunch({ workspaceId, splitDirection: launchContext?.splitDirection }),
        } : undefined}
        onClose={() => setLaunchContext(null)}
        onLaunch={handleLaunchHarness}
        onOpenAuthSettings={(harnessId) => openSettings('auth', harnessId, launchContext?.workspaceId)}
        onOpenManageHarnesses={() => openSettings('harnesses')}
        onRunLoginCommand={(harness) => {
          if (launchContext) handleRunLoginCommand(harness, launchContext.workspaceId)
        }}
      />

      <CommandPalette
        open={paletteOpen}
        commands={paletteCommands}
        onClose={() => setPaletteOpen(false)}
      />

      {settingsModal?.({
        open: settingsOpen,
        initialTab: settingsTab,
        initialHarnessId: settingsHarnessId,
        onClose: () => {
          setSettingsOpen(false)
          setSettingsWorkspaceId(null)
        },
        onRunLoginCommand: (harness) => handleRunLoginCommand(harness, settingsWorkspaceId),
      })}
      {createWorktreeModal?.({
        sourceWorkspaceId: worktreeSourceId,
        onClose: () => setWorktreeSourceId(null),
        onTrust: setTrustPromptId,
      })}
      {trustPrompt && (
        <WorkspaceTrustModal
          key={trustPrompt.id}
          workspace={trustPrompt}
          onDismiss={() => {
            dismissTrustPrompt(trustPrompt.id)
            setTrustPromptId(null)
          }}
          onTrusted={() => setTrustPromptId(null)}
        />
      )}
    </main>
  )
}
