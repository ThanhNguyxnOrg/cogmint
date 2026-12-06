export type AttentionState =
  | 'working'
  | 'needs_attention'
  | 'idle'
  | 'done'
  | 'failed'
  | 'hibernated'
  | 'orphaned'

export type PtyStreamEvent =
  | { event: 'output'; data: { data: string } }
  | { event: 'exit'; data: { exitCode: number | null } }
  | { event: 'attention'; data: { state: AttentionState; latestWords: string | null } }

export interface SpawnPtyRequest {
  paneId: string
  workspaceId: string
  cwd: string
  automation?: boolean
  cols: number
  rows: number
  harnessId?: string | null
  program?: string | null
  args?: string[]
  resumeArgIndex?: number
  skipApprovalPolicy?: boolean
  env?: Record<string, string>
  shellProfile?: string | null
  /** "ask" | "auto" | "yolo" — autonomy for this launch (default: ask). */
  permissionMode?: 'ask' | 'auto' | 'yolo'
}

export interface ResumeFallback {
  discardedSessionId: string
  replacementSessionId: string | null
}

export interface ShellProfile {
  id: string
  label: string
  program: string
  args: string[]
  isWsl: boolean
}

export type ResumeStrategy = 'exactFlag' | 'latestFlag' | 'bareRelaunch'

export type AuthStatus = 'authenticated' | 'unauthenticated' | 'unknown'
export type AuthMethod = 'cogmint_profile' | 'env_var' | 'oauth_file' | 'none'

export interface HarnessAuthInfo {
  status: AuthStatus
  method: AuthMethod
  detail: string | null
  loginCommand: string[]
  apiKeyEnv: string | null
  baseUrlEnv: string | null
  supportsOauth: boolean
  authNotes: string
}

export interface HarnessAuthProfileSummary {
  harnessId: string
  hasApiKey: boolean
  apiKeyPreview: string | null
  baseUrl: string | null
  extraEnv: Record<string, string>
  useCustomEnv: boolean
  envMode: 'inject' | 'strip'
}

export interface SaveHarnessAuthProfileRequest {
  harnessId: string
  apiKey?: string | null
  clearApiKey?: boolean
  baseUrl?: string | null
  extraEnv: Record<string, string>
  useCustomEnv: boolean
  /** "inject" | "strip" — strip removes the harness' own credential vars from the child env. */
  envMode?: 'inject' | 'strip'
}

export interface HarnessSpec {
  id: string
  name: string
  mono: string
  command: string
  defaultArgs: string[]
  resumeStrategy: ResumeStrategy
  accentColor: string
  isBuiltin: boolean
  enabled: boolean
  installed: boolean
  resolvedPath: string | null
  iconId?: string | null
  auth?: HarnessAuthInfo
  /** Verified resume flag from the shipped binary (null when unsupported). */
  resumeFlag: string | null
}

export interface CustomHarnessRecord {
  id: string
  name: string
  command: string
  defaultArgs: string[]
  accentColor: string
  enabled: boolean
  iconId?: string | null
}

/** A reusable launch recipe (JetBrains-Air-style preset). */
export interface SessionPresetRecord {
  id: string
  name: string
  harnessId: string
  customArgs: string[]
  instructions: string
  /** "none" | "worktree" */
  worktreeMode: string
  accentColor: string
  createdAt: number
  updatedAt: number
}

export type EditorPreset =
  | { kind: 'vsCode' }
  | { kind: 'cursor' }
  | { kind: 'zed' }
  | { kind: 'custom'; template: string }

export interface FileChangeEntry {
  path: string
  status: string
  staged: boolean
  untracked: boolean
}

export interface GitStatusSummary {
  isGitRepo: boolean
  branch: string | null
  ahead: number
  behind: number
  changes: FileChangeEntry[]
}

export interface FileDiffResult {
  path: string
  isBinary: boolean
  truncated: boolean
  unifiedDiff: string
}

export interface MergePreview {
  baseBranch: string
  ahead: number
  behind: number
  hasConflicts: boolean
  conflictingFiles: string[]
}

export interface WorktreeInfo {
  path: string
  branch: string | null
  headSha: string | null
  isMain: boolean
  isPrunable: boolean
}

export interface WorktreeRecoveryReport {
  branchExists: boolean
  dirExists: boolean
  registered: boolean
  message: string
}

export interface CreateWorktreeRequest {
  repoRoot: string
  branch: string
  baseRef?: string | null
  targetDir?: string | null
}

/** One observable thing an agent did in a session (from local logs). */
export interface SessionEventRecord {
  harnessId: string
  sessionId: string
  eventKey: string
  /** "tool" | "file" | "prompt" | "exit" */
  kind: string
  name: string
  detail: string
  timestampMs: number
}

/** One session's real cost + the tools it used (derived, never a second DB). */
export interface SessionAttribution {
  harnessId: string
  sessionId: string
  costUsd: number
  inputTokens: number
  outputTokens: number
  messageCount: number
  tools: string[]
  firstSeenMs: number
  lastSeenMs: number
}

export interface AcpAgentView {
  id: string
  name: string
  command: string
  defaultArgs: string[]
  /** Ships an ACP adapter (vs spawn-only). */
  nativeAcp: boolean
  installed: boolean
}
export interface McpToolSpec {
  id: string
  description: string
  /** "read" | "write" — read-only tools never need consent. */
  access: 'read' | 'write'
}

/** One "left undone" item parsed from an agent final message. */
export interface LooseEndRecord {
  id: number
  harnessId: string
  sessionId: string
  worktreePath: string
  text: string
  /** "open" | "acknowledged" | "force_dismissed" */
  status: string
  createdAt: number
  resolvedAt: number | null
}

/** Per-harness approval policy (backend defaults when never saved). */
export interface ApprovalPolicyView {
  harnessId: string
  policy: NativeApprovalPolicy
  updatedAt: number
}

export type NativeApprovalPolicy =
  | { kind: 'claude'; allow: string[]; deny: string[] }
  | { kind: 'codex'; enabled: boolean; approval: 'on-request' | 'never'; sandbox: 'read-only' | 'workspace-write' }

/** One audit-log entry. */
export interface ApprovalEventRecord {
  id: number
  paneId: string
  harnessId: string
  promptPreview: string
  action: string
  createdAt: number
}

export interface Automation {
  id: string
  name: string
  prompt: string
  harnessId: string
  schedule: 'hourly' | 'daily' | 'weekdays' | 'weekly'
  minuteOfDay: number
  workspaceMode: string
  workspaceId: string | null
  baseBranch: string | null
  precheck: string | null
  missedRunPolicy: 'run_once_within_grace' | 'skip'
  missedRunGraceMinutes: number
  enabled: boolean
  nextRunAt: number
  lastRunAt: number | null
  createdAt: number
  updatedAt: number
}

export type GoogleProvider = 'gmail' | 'calendar'

export interface GoogleConnectorSettings {
  workspaceId: string
  intervalSecs: number
  query: string
  labelId: string
  calendarId: string
  leadMinutes: number
}

export interface GoogleConnectorView {
  provider: GoogleProvider
  settings: GoogleConnectorSettings
  enabled: boolean
  lastPolledAt: number | null
  nextPollAt: number
  lastError: string | null
}

export interface WebhookSource {
  name: string
  toleranceSecs: number
  enabled: boolean
}

export interface WebhookDelivery {
  id: string
  source: string
  timestamp: number
  body: string
  receivedAt: number
}

export type JobCapability = 'read' | 'worktree' | 'push'
export type JobStatusName = 'planned' | 'running' | 'review' | 'integrated' | 'failed' | 'cancelled'

export interface JobRecord {
  id: string
  intent: { source: string; text: string; repoPath: string; replyTo: string | null }
  plan: {
    tasks: Array<{
      id: string
      role: 'reviewer' | 'writer' | 'integrator'
      prompt: string
      worktreePath: string | null
      branch: string | null
    }>
    mayPush: boolean
  }
  status: JobStatusName
  replyStatus: 'expired' | 'sent' | 'rejected' | 'unconfirmed' | null
  replySummary: string | null
  createdAt: number
  updatedAt: number
  headless?: {
    harness: 'claude' | 'codex'
    result: string | null
    error: string | null
    replyError: string | null
    steps: Array<{
      taskId: string
      status: 'running' | 'succeeded' | 'failed' | 'timed_out' | 'cancelled'
      worktreePath: string | null
      stdout: string
      stderr: string
      error: string | null
    }>
  }
}

export type DeviceScope = 'observer' | 'control'

export interface RemotePromptDraft {
  id: string
  paneId: string
  deviceLabel: string
  text: string
  replyKey?: 'y' | 'n' | 'enter' | 'esc' | 'ctrl_c'
}

export interface DeviceView {
  id: string
  label: string
  scope: DeviceScope
  createdAt: number
  lastSeenAt: number | null
  revoked: boolean
}

export interface PairingTicket {
  code: string
  scope: DeviceScope
  expiresAtMs: number
}

export interface RedeemedDevice {
  device: DeviceView
  token: string
}

export interface SlackSettings {
  signingSecret: string
  botToken: string
  botUserId: string
  allowedChannels: string[]
  command: string
  mentions: boolean
  channelMessages: boolean
  slashCommands: boolean
  enabled: boolean
}

export interface TelegramSettings {
  botToken: string
  secretToken: string
  allowedChats: number[]
  enabled: boolean
}

export type RecurringCadence = 'daily' | 'weekdays' | 'weekly'

export interface RecurringTemplateSettings {
  templateId: string
  connector?: ReplyConnector
  repo: string
  workspaceId: string
  cadence: RecurringCadence
  minuteOfDay: number
  enabled: boolean
}

export interface RecurringTemplateOffer {
  id: string
  name: string
  description: string
  skill: string
  triggers: string[]
  defaultCadence: RecurringCadence
  defaultMinuteOfDay: number
  settings: RecurringTemplateSettings | null
}

export interface DiscordSettings {
  publicKey: string
  allowedChannels: string[]
  command: string
  slashCommands: boolean
  messageComponents: boolean
  enabled: boolean
}

export interface GitHubSettings {
  webhookSecret: string
  appId: string
  appPrivateKeyConfigured: boolean
  token?: string
  botLogin: string
  allowedRepos: string[]
  command: string
  issueAssigned: boolean
  issueCommand: boolean
  pullRequestReview: boolean
  enabled: boolean
}

export type ReplyConnector = 'slack' | 'telegram' | 'github' | 'discord'
