import type { AttentionState, WorktreeInfo, WorktreeRecoveryReport } from './ipc'

export interface BootStatus {
  safeMode: boolean
  recentUncleanBoots: number
}

export interface ProjectRecord {
  id: string
  name: string
  rootPath: string
  isGitRepo: boolean
  createdAt: number
}

export interface WorkspaceRecord {
  id: string
  projectId: string
  name: string
  path: string
  branch: string | null
  isGitRepo: boolean
  isWorktree: boolean
  shellProfile: string | null
  trusted: boolean
  unavailable?: boolean
}

export interface TrustedWorkspaceRecord {
  canonicalPath: string
  displayPath: string
  trustedAt: number
}

export interface PaneJournalRecord {
  /** attention state at journal time (drives orphaned-vs-dormant on restore) */
  attentionState?: AttentionState
  id: string
  workspaceId: string
  harnessId: string
  title: string
  pinned: boolean
  resumeSessionId: string | null
  lastSummary: string | null
  customArgs: string[]
  /** Omitted to inherit, empty for the default OS shell. */
  shellProfile?: string
}

export interface PaneRuntimeState extends Omit<PaneJournalRecord, 'shellProfile'> {
  attentionState: AttentionState
  latestWords: string | null
  unread: boolean
  /** Runtime-only override for one-click interactive auth commands (e.g. `gh auth login`). */
  overrideProgram?: string | null
  shellProfile?: string | null
  /** "ask" | "auto" | "yolo" — autonomy for this launch (default: ask). */
  permissionMode?: 'ask' | 'auto' | 'yolo'
  skipDefaultArgs?: boolean
  automation?: boolean
}

export type SplitDirection = 'horizontal' | 'vertical'

export type SplitNode =
  | {
      type: 'leaf'
      id: string
      paneIds: string[]
      activePaneId: string | null
    }
  | {
      type: 'split'
      id: string
      direction: SplitDirection
      ratio: number
      first: SplitNode
      second: SplitNode
    }

export interface WorkspaceJournalSnapshot {
  bootStatus: BootStatus
  projects: ProjectRecord[]
  workspaces: WorkspaceRecord[]
  workspaceFileRoots?: WorkspaceFileRoot[]
  panes: PaneJournalRecord[]
  layouts: Record<string, string>
  missingPaths: string[]
}

export interface WorkspaceFileRoot {
  sourcePath: string
  projectId: string
  label: string
  settings: {
    defaultHarness: string | null
    worktreeBaseRef: string | null
  }
}

export interface WorkspaceFileImport {
  projects: ProjectRecord[]
  workspaces: WorkspaceRecord[]
  workspaceFileRoots: WorkspaceFileRoot[]
  firstWorkspaceId: string
}

export interface CreateWorktreeResponse {
  ok: boolean
  workspace: WorkspaceRecord | null
  worktree: WorktreeInfo | null
  recovery: WorktreeRecoveryReport | null
}
