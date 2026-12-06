import { vi } from 'vitest'
import { hasAutomationPrompt, setAutomationPrompt } from '../lib/automationPrompt'
import * as ipc from '../lib/tauri'
import type { WorkspaceRecord } from '../types/workspace'
import { useWorkspaceStore } from './useWorkspaceStore'

beforeEach(() => {
  useWorkspaceStore.setState({
    safeMode: false,
    projects: [],
    workspaces: [],
    trustedWorkspaces: [],
    dismissedTrustPromptWorkspaceIds: {},
    harnesses: [],
    activeWorkspaceId: null,
    focusedLeafId: null,
    treesByWorkspaceId: {},
    panesById: {},
    queuedPrompts: {},
  })
})

afterEach(() => vi.restoreAllMocks())

const trustWorkspace = {
  id: 'trust-ws', projectId: 'trust-project', name: 'Repo', path: '/repo',
  branch: null, isGitRepo: true, isWorktree: false, shellProfile: null,
}

test('defaults missing backend trust to restricted and dismisses only the requested workspace', () => {
  const store = useWorkspaceStore.getState()
  store.addWorkspace(trustWorkspace as WorkspaceRecord)
  store.dismissTrustPrompt(trustWorkspace.id)
  expect(useWorkspaceStore.getState().workspaces[0].trusted).toBe(false)
  expect(useWorkspaceStore.getState().dismissedTrustPromptWorkspaceIds).toEqual({ 'trust-ws': true })
  expect(useWorkspaceStore.getInitialState().dismissedTrustPromptWorkspaceIds).toEqual({})
})

test.each(['workspace', 'path'] as const)('revoking by %s updates aliases and stops panes without losing layout', async (method) => {
  const store = useWorkspaceStore.getState()
  const workspace = { ...trustWorkspace, trusted: false }
  const alias = { ...workspace, id: 'alias', path: '/alias' }
  store.addWorkspace(workspace)
  store.addWorkspace(alias)
  const grant = { canonicalPath: workspace.path, displayPath: alias.path, trustedAt: 1 }
  vi.spyOn(ipc, 'trustWorkspace').mockResolvedValue({ ...workspace, trusted: true })
  const listWorkspaces = vi.spyOn(ipc, 'listWorkspaces').mockResolvedValue([
    { ...workspace, trusted: true }, { ...alias, trusted: true },
  ])
  const listGrants = vi.spyOn(ipc, 'listTrustedWorkspaces').mockResolvedValue([grant])
  await store.trustWorkspace(workspace.id)
  expect(useWorkspaceStore.getState().workspaces.every((w) => w.trusted)).toBe(true)
  expect(useWorkspaceStore.getState().trustedWorkspaces).toEqual([grant])
  store.addPane(alias.id, {
    id: 'live', workspaceId: alias.id, harnessId: 'claude', title: 'Agent', pinned: true,
    resumeSessionId: 'resume-me', lastSummary: 'Summary', customArgs: [], latestWords: 'Summary', attentionState: 'working',
  })
  const layout = useWorkspaceStore.getState().treesByWorkspaceId
  store.enqueuePrompt('live', 'Already queued')
  setAutomationPrompt('live', 'Pending automation')
  listWorkspaces.mockResolvedValue([workspace, alias])
  listGrants.mockResolvedValue([])
  if (method === 'workspace') {
    const revoke = vi.spyOn(ipc, 'revokeWorkspaceTrust').mockResolvedValue(workspace)
    await store.revokeWorkspaceTrust(workspace.id)
    expect(revoke).toHaveBeenCalledWith(workspace.id)
  } else {
    const revoke = vi.spyOn(ipc, 'revokeTrustedPath').mockResolvedValue(undefined)
    await store.revokeTrustedPath(grant.canonicalPath)
    expect(revoke).toHaveBeenCalledWith(grant.canonicalPath)
  }
  const state = useWorkspaceStore.getState()
  expect(state.workspaces.every((w) => !w.trusted)).toBe(true)
  expect(state.trustedWorkspaces).toEqual([])
  expect(state.treesByWorkspaceId).toBe(layout)
  expect(state.panesById.live).toMatchObject({ attentionState: 'hibernated', pinned: true, resumeSessionId: 'resume-me' })
  expect(state.queuedPrompts.live.map((prompt) => prompt.text)).toEqual(['Already queued', 'Pending automation'])
  expect(hasAutomationPrompt('live')).toBe(false)
})

test('adds a login pane to its destination workspace instead of the focused workspace', () => {
  const store = useWorkspaceStore.getState()
  const pane = {
    id: 'agent', workspaceId: 'web', harnessId: 'codex', title: 'Codex',
    pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [],
    attentionState: 'idle' as const, latestWords: null,
  }
  store.addPane('web', pane)
  store.addPane('api', { ...pane, id: 'api-agent', workspaceId: 'api' })
  store.addPane('web', { ...pane, id: 'login', overrideProgram: 'gh', skipDefaultArgs: true })
  const state = useWorkspaceStore.getState()
  expect(state.activeWorkspaceId).toBe('web')
  expect(state.treesByWorkspaceId.web).toMatchObject({
    type: 'leaf', paneIds: ['agent', 'login'], activePaneId: 'login',
  })
  expect(state.treesByWorkspaceId.api).toMatchObject({ paneIds: ['api-agent'] })
})

test('test_restore_marks_missing_worktree_as_unavailable_without_throwing', () => {
  useWorkspaceStore.getState().restoreFromJournal({
    bootStatus: { safeMode: false, recentUncleanBoots: 0 },
    projects: [
      { id: 'proj-1', name: 'cogmint', rootPath: '/repos/cogmint', isGitRepo: true, createdAt: 1 },
    ],
    workspaces: [
      {
        id: 'ws-missing',
        projectId: 'proj-1',
        name: 'feat/deleted',
        path: '/repos/deleted-wt',
        branch: 'feat/deleted',
        isGitRepo: true,
        isWorktree: true,
        trusted: true,
        shellProfile: null,
      },
    ],
    panes: [
      {
        id: 'p-1',
        workspaceId: 'ws-missing',
        harnessId: 'claude',
        title: 'Claude Code',
        pinned: false,
        resumeSessionId: 'sess-1',
        lastSummary: 'Done editing',
        customArgs: [],
      },
    ],
    layouts: {},
    missingPaths: ['/repos/deleted-wt'],
  })

  const state = useWorkspaceStore.getState()
  expect(state.workspaces[0]?.unavailable).toBe(true)
  expect(state.panesById['p-1']?.attentionState).toBe('hibernated')
})

test('jumpToNextAttention focuses highest-priority needs_attention or failed pane and marks it read', () => {
  const store = useWorkspaceStore.getState()
  store.addProjectWithWorkspaces(
    { id: 'proj-1', name: 'cogmint', rootPath: '/repos/cogmint', isGitRepo: true, createdAt: 1 },
    [
      {
        id: 'ws-1',
        projectId: 'proj-1',
        name: 'main',
        path: '/repos/cogmint',
        branch: 'main',
        isGitRepo: true,
        isWorktree: false,
        trusted: true,
        shellProfile: null,
      },
    ],
  )
  store.addPane('ws-1', {
    id: 'p-work',
    workspaceId: 'ws-1',
    harnessId: 'codex',
    title: 'Codex',
    pinned: false,
    resumeSessionId: null,
    lastSummary: null,
    customArgs: [],
    attentionState: 'working',
    latestWords: 'Running tests',
  })
  store.addPane(
    'ws-1',
    {
      id: 'p-attn',
      workspaceId: 'ws-1',
      harnessId: 'claude',
      title: 'Claude Code',
      pinned: false,
      resumeSessionId: null,
      lastSummary: null,
      customArgs: [],
      attentionState: 'needs_attention',
      latestWords: 'Allow Bash? [y/N]',
    },
    'vertical',
  )
  store.focusPane('p-work')
  store.updatePaneAttention('p-attn', 'needs_attention', 'Allow Bash? [y/N]')

  const jumped = useWorkspaceStore.getState().jumpToNextAttention()
  expect(jumped).toBe('p-attn')
  expect(useWorkspaceStore.getState().panesById['p-attn']?.unread).toBe(false)
})

test('test_safe_mode_skips_auto_restoring_panes_and_layouts', () => {
  useWorkspaceStore.getState().restoreFromJournal({
    bootStatus: { safeMode: true, recentUncleanBoots: 2 },
    projects: [
      { id: 'proj-1', name: 'cogmint', rootPath: '/repos/cogmint', isGitRepo: true, createdAt: 1 },
    ],
    workspaces: [
      {
        id: 'ws-1',
        projectId: 'proj-1',
        name: 'main',
        path: '/repos/cogmint',
        branch: 'main',
        isGitRepo: true,
        isWorktree: false,
        trusted: true,
        shellProfile: null,
      },
    ],
    panes: [
      {
        id: 'p-1',
        workspaceId: 'ws-1',
        harnessId: 'claude',
        title: 'Claude Code',
        pinned: false,
        resumeSessionId: null,
        lastSummary: null,
        customArgs: [],
      },
    ],
    layouts: { 'ws-1': '{"type":"leaf","id":"l1","paneIds":["p-1"],"activePaneId":"p-1"}' },
    missingPaths: [],
  })

  const state = useWorkspaceStore.getState()
  expect(state.safeMode).toBe(true)
  expect(state.activeWorkspaceId).toBeNull()
  expect(Object.keys(state.panesById)).toHaveLength(0)
  expect(Object.keys(state.treesByWorkspaceId)).toHaveLength(0)
})

test('restore marks mid-flight panes orphaned, intentionally-closed ones dormant', () => {
  const snapshot = {
    bootStatus: { safeMode: false, recentUncleanBoots: 1 },
    projects: [],
    workspaces: [
      { id: 'w1', projectId: 'p', name: 'repo', path: '/repo', branch: 'feat/x', isGitRepo: true, isWorktree: false, trusted: true, shellProfile: null, createdAt: 0 },
    ],
    panes: [
      { id: 'a', workspaceId: 'w1', harnessId: 'claude', title: 'A', pinned: false, resumeSessionId: 's1', lastSummary: null, customArgs: [], attentionState: 'working' },
      { id: 'b', workspaceId: 'w1', harnessId: 'claude', title: 'B', pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [], attentionState: 'idle', shellProfile: '' },
      { id: 'c', workspaceId: 'w1', harnessId: 'claude', title: 'C', pinned: false, resumeSessionId: null, lastSummary: null, customArgs: [], attentionState: 'working' },
    ],
    layouts: {},
    missingPaths: [],
  }
  useWorkspaceStore.getState().restoreFromJournal(snapshot as never)
  const panes = useWorkspaceStore.getState().panesById
  expect(panes.a.attentionState).toBe('orphaned')
  expect(panes.b.attentionState).toBe('hibernated')
  expect(panes.c.attentionState).toBe('hibernated')
  expect(panes.a.shellProfile).toBeUndefined()
  expect(panes.b.shellProfile).toBeNull()
})

test('prompt queue: trims prompts and removes exact IDs after the queue shifts', () => {
  const store = useWorkspaceStore.getState()
  store.enqueuePrompt('pane-q', '  run the tests  ')
  store.enqueuePrompt('pane-q', '')
  store.enqueuePrompt('pane-q', 'then update the changelog')
  const queued = () => useWorkspaceStore.getState().queuedPrompts['pane-q']
  expect(queued().map((prompt) => prompt.text)).toEqual([
    'run the tests',
    'then update the changelog',
  ])
  const [first, second] = queued()
  store.enqueuePrompt('pane-q', second.text)
  store.dequeuePrompt('pane-q', first.id)
  expect(queued().map((prompt) => prompt.text)).toEqual([second.text, second.text])
  store.dequeuePrompt('pane-q', first.id)
  expect(queued()).toHaveLength(2)
  store.dequeuePrompt('pane-q', second.id)
  expect(queued()).toHaveLength(1)
  expect(queued()[0].id).not.toBe(second.id)
  store.clearPromptQueue('pane-q')
  expect(queued()).toEqual([])
})
