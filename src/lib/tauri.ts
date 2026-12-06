import { Channel, invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open as openDialog } from '@tauri-apps/plugin-dialog'
import {
  isPermissionGranted,
  requestPermission,
  sendNotification,
} from '@tauri-apps/plugin-notification'
import type {
  DiscordSettings,
  GitHubSettings,
  RecurringTemplateOffer,
  RecurringTemplateSettings,
  ReplyConnector,
  SlackSettings,
  TelegramSettings,

  DeviceScope,
  DeviceView,
  PairingTicket,
  RedeemedDevice,
  RemotePromptDraft,

  AcpAgentView,
  McpToolSpec,
  SessionAttribution,
  LooseEndRecord,
  SessionEventRecord,
  ApprovalEventRecord,
  Automation,
  GoogleConnectorSettings,
  GoogleConnectorView,
  GoogleProvider,
  WebhookDelivery,
  WebhookSource,
  JobCapability,
  JobRecord,
  JobStatusName,
  ApprovalPolicyView,
  NativeApprovalPolicy,
  CreateWorktreeRequest,
  CustomHarnessRecord,
  EditorPreset,
  FileDiffResult,
  GitStatusSummary,
  HarnessAuthProfileSummary,
  HarnessSpec,
  MergePreview,
  PtyStreamEvent,
  ResumeFallback,
  SaveHarnessAuthProfileRequest,
  SessionPresetRecord,
  ShellProfile,
  SpawnPtyRequest,
} from '../types/ipc'
import type {
  CreateWorktreeResponse,
  PaneJournalRecord,
  ProjectRecord,
  TrustedWorkspaceRecord,
  WorkspaceFileImport,
  WorkspaceJournalSnapshot,
  WorkspaceRecord,
} from '../types/workspace'
import type { ModelPrice, QuotaPlan, QuotaRow, UsageSummary } from '../types/usage'

export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window
}

export interface DictationSettings {
  binaryPath: string
  modelPath: string
  language: string
}

export async function startDictation(settings: DictationSettings): Promise<void> {
  if (!isTauriRuntime()) throw new Error('Dictation requires the COGMINT desktop app.')
  await invoke('start_dictation', { settings })
}

export function stopDictation(): Promise<string> {
  return invoke<string>('stop_dictation')
}

export async function cancelDictation(): Promise<void> {
  await invoke('cancel_dictation')
}

export async function pickDictationFile(kind: 'binary' | 'model'): Promise<string | null> {
  if (!isTauriRuntime()) return null
  const picked = await openDialog({
    multiple: false,
    title: kind === 'binary' ? 'Choose whisper-cli' : 'Choose a Whisper model',
    filters: kind === 'model' ? [{ name: 'Whisper model', extensions: ['bin'] }] : undefined,
  })
  return typeof picked === 'string' ? picked : null
}

export async function spawnPanePty(
  request: SpawnPtyRequest,
  onMessage: (event: PtyStreamEvent) => void,
): Promise<ResumeFallback | null> {
  if (!isTauriRuntime()) return null
  const onEvent = new Channel<PtyStreamEvent>()
  onEvent.onmessage = onMessage
  return invoke<ResumeFallback | null>('spawn_pane_pty', { request, onEvent })
}

export async function writePty(paneId: string, data: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('write_pty', { paneId, data })
}

export async function resizePty(paneId: string, cols: number, rows: number): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('resize_pty', { paneId, cols, rows })
}

export async function killPty(paneId: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('kill_pty', { paneId })
}

export async function detectShells(): Promise<ShellProfile[]> {
  if (!isTauriRuntime()) return []
  return invoke<ShellProfile[]>('detect_shells')
}

export async function listWslDistros(): Promise<string[]> {
  if (!isTauriRuntime()) return []
  return invoke<string[]>('list_wsl_distros')
}

export async function listHarnesses(): Promise<HarnessSpec[]> {
  if (!isTauriRuntime()) return []
  return invoke<HarnessSpec[]>('list_harnesses')
}

export async function upsertCustomHarness(record: CustomHarnessRecord): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('upsert_custom_harness', { record })
}

export async function deleteCustomHarness(id: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('delete_custom_harness', { id })
}

export async function listSessionPresets(): Promise<SessionPresetRecord[]> {
  if (!isTauriRuntime()) return []
  return invoke<SessionPresetRecord[]>('list_session_presets')
}

export async function upsertSessionPreset(
  preset: SessionPresetRecord,
): Promise<SessionPresetRecord> {
  if (!isTauriRuntime()) return preset
  return invoke<SessionPresetRecord>('upsert_session_preset', { preset })
}

export async function deleteSessionPreset(id: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('delete_session_preset', { id })
}

export async function resolveResumeSession(
  harnessId: string,
  cwd: string,
): Promise<string | null> {
  if (!isTauriRuntime()) return null
  return invoke<string | null>('resolve_resume_session', { harnessId, cwd })
}

export async function listHarnessAuthProfiles(): Promise<HarnessAuthProfileSummary[]> {
  if (!isTauriRuntime()) return []
  return invoke<HarnessAuthProfileSummary[]>('list_harness_auth_profiles')
}

export async function saveHarnessAuthProfile(
  request: SaveHarnessAuthProfileRequest,
): Promise<HarnessAuthProfileSummary | null> {
  if (!isTauriRuntime()) return null
  return invoke<HarnessAuthProfileSummary>('save_harness_auth_profile', { request })
}

export async function clearHarnessAuthProfile(harnessId: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('clear_harness_auth_profile', { harnessId })
}

export async function detectAmbientKey(harnessId: string): Promise<string | null> {
  if (!isTauriRuntime()) return null
  return invoke<string | null>('detect_ambient_key', { harnessId })
}

export async function registerProject(
  rootPath: string,
): Promise<[ProjectRecord, WorkspaceRecord[]]> {
  return invoke<[ProjectRecord, WorkspaceRecord[]]>('register_project', { rootPath })
}

export async function listWorkspaces(): Promise<WorkspaceRecord[]> {
  if (!isTauriRuntime()) return []
  return invoke<WorkspaceRecord[]>('list_workspaces')
}

export async function listTrustedWorkspaces(): Promise<TrustedWorkspaceRecord[]> {
  if (!isTauriRuntime()) return []
  return invoke<TrustedWorkspaceRecord[]>('list_trusted_workspaces')
}

export async function trustWorkspace(workspaceId: string): Promise<WorkspaceRecord> {
  return invoke<WorkspaceRecord>('trust_workspace', { workspaceId })
}

export async function revokeWorkspaceTrust(workspaceId: string): Promise<WorkspaceRecord> {
  return invoke<WorkspaceRecord>('revoke_workspace_trust', { workspaceId })
}

export async function revokeTrustedPath(canonicalPath: string): Promise<void> {
  await invoke('revoke_trusted_path', { canonicalPath })
}

export async function deleteProject(projectId: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('delete_project', { projectId })
}

export async function pickDirectoryDialog(): Promise<string | null> {
  if (!isTauriRuntime()) return null
  const picked = await openDialog({ directory: true, multiple: false })
  return typeof picked === 'string' ? picked : null
}

export async function pickWorkspaceFile(): Promise<string | null> {
  if (!isTauriRuntime()) return null
  const picked = await openDialog({
    multiple: false,
    filters: [{ name: 'VS Code Workspace', extensions: ['code-workspace'] }],
  })
  return typeof picked === 'string' ? picked : null
}

export async function importWorkspaceFile(filePath: string): Promise<WorkspaceFileImport> {
  return invoke<WorkspaceFileImport>('import_workspace_file', { filePath })
}

export async function createWorktree(
  projectId: string,
  request: CreateWorktreeRequest,
): Promise<CreateWorktreeResponse> {
  return invoke<CreateWorktreeResponse>('create_worktree', { projectId, request })
}

export async function removeWorktree(
  workspaceId: string,
  repoRoot: string,
  worktreePath: string,
  force = false,
): Promise<void> {
  await invoke('remove_worktree', { workspaceId, repoRoot, worktreePath, force })
}

export async function watchWorkspace(workspaceId: string, path: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('watch_workspace', { workspaceId, path })
}

export async function unwatchWorkspace(workspaceId: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('unwatch_workspace', { workspaceId })
}

export async function onWorkspaceDirty(
  cb: (workspaceId: string) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) return () => {}
  return listen<string>('workspace:dirty', (event) => cb(event.payload))
}

export async function saveWorkspaceLayout(
  workspaceId: string,
  treeJson: string | null,
  panes: PaneJournalRecord[],
): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('save_workspace_layout', { workspaceId, treeJson, panes })
}

export async function loadWorkspaceJournal(): Promise<WorkspaceJournalSnapshot | null> {
  if (!isTauriRuntime()) return null
  return invoke<WorkspaceJournalSnapshot>('load_workspace_journal')
}

export async function markBootClean(): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('mark_boot_clean')
}

export async function getGitStatus(dir: string): Promise<GitStatusSummary> {
  if (!isTauriRuntime()) {
    return { isGitRepo: false, branch: null, ahead: 0, behind: 0, changes: [] }
  }
  return invoke<GitStatusSummary>('get_git_status', { dir })
}

export async function generateRepoMap(path: string, budgetTokens = 2000): Promise<string> {
  return invoke<string>('generate_repo_map', { path, budgetTokens })
}

export async function getFileDiff(
  dir: string,
  relPath: string,
  staged: boolean,
): Promise<FileDiffResult> {
  return invoke<FileDiffResult>('get_file_diff', { dir, relPath, staged })
}

export async function stageFiles(dir: string, paths: string[]): Promise<void> {
  await invoke('stage_files', { dir, paths })
}

export async function unstageFiles(dir: string, paths: string[]): Promise<void> {
  await invoke('unstage_files', { dir, paths })
}

export async function commitChanges(dir: string, message: string): Promise<string> {
  return invoke<string>('commit_changes', { dir, message })
}

export async function getMergePreview(dir: string, baseBranch: string): Promise<MergePreview> {
  return invoke<MergePreview>('get_merge_preview', { dir, baseBranch })
}

export async function openInEditor(
  preset: EditorPreset,
  path: string,
  line?: number,
  col?: number,
): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('open_in_editor', { preset, path, line: line ?? null, col: col ?? null })
}

/** What the machine can actually open with, and what an auto open used. */
export interface InstalledEditor {
  kind: string
  label: string
  command: string
}

export interface OpenOutcome {
  used: InstalledEditor
  /** True when we fell back because the preferred editor is missing. */
  fellBack: boolean
  preferredMissing: boolean
}

export async function detectEditors(): Promise<InstalledEditor[]> {
  if (!isTauriRuntime()) return []
  return invoke<InstalledEditor[]>('detect_editors')
}

export const EDITOR_FALLBACK_NOTICE = 'cogmint:editor-fallback-notice'

/** Open with the preferred editor when installed, otherwise the first one that is.
 *  The outcome names what it used, so the UI can say so instead of clicking into a void. */
export async function openInEditorAuto(
  preset: EditorPreset,
  path: string,
  line?: number,
  col?: number,
): Promise<OpenOutcome | null> {
  if (!isTauriRuntime()) return null
  const outcome = await invoke<OpenOutcome | null>('open_in_editor_auto', {
    preset,
    path,
    line: line ?? null,
    col: col ?? null,
  })
  if (outcome?.fellBack) {
    const message = `Your preferred editor is unavailable. Opened in ${outcome.used.label}.`
    window.dispatchEvent(new CustomEvent(EDITOR_FALLBACK_NOTICE, { detail: message }))
  }
  return outcome
}

export async function getUsageSummary(days = 30): Promise<UsageSummary> {
  if (!isTauriRuntime()) {
    return {
      totalCostUsd: 0,
      monthToDateUsd: 0,
      totalInputTokens: 0,
      totalOutputTokens: 0,
      totalCacheReadTokens: 0,
      totalCacheWriteTokens: 0,
      byHarness: [],
      byModel: [],
      byDay: [],
      pricingUpdatedAt: new Date().toISOString(),
    }
  }
  return invoke<UsageSummary>('get_usage_summary', { days })
}

export async function listPricing(): Promise<ModelPrice[]> {
  if (!isTauriRuntime()) return []
  return invoke<ModelPrice[]>('list_pricing')
}

export async function refreshPricing(url: string): Promise<string> {
  return invoke<string>('refresh_pricing', { url })
}

export async function setPricingOverride(record: ModelPrice): Promise<void> {
  await invoke('set_pricing_override', { record })
}

export async function notifyNative(title: string, body: string): Promise<void> {
  if (!isTauriRuntime()) return
  let granted = await isPermissionGranted()
  if (!granted) {
    const res = await requestPermission()
    granted = res === 'granted'
  }
  if (granted) {
    sendNotification({ title, body })
  }
}

export async function listSessionEvents(
  sessionId?: string,
  limit = 100,
  rescan = false,
): Promise<SessionEventRecord[]> {
  if (!isTauriRuntime()) return []
  return invoke<SessionEventRecord[]>('list_session_events', {
    sessionId: sessionId ?? null,
    limit,
    rescan,
  })
}

export async function listSessionAttribution(days = 30): Promise<SessionAttribution[]> {
  if (!isTauriRuntime()) return []
  return invoke<SessionAttribution[]>('list_session_attribution', { days })
}

export async function listAcpAgents(): Promise<AcpAgentView[]> {
  if (!isTauriRuntime()) return []
  return invoke<AcpAgentView[]>('list_acp_agents')
}
export async function listMcpTools(): Promise<McpToolSpec[]> {
  if (!isTauriRuntime()) return []
  return invoke<McpToolSpec[]>('list_mcp_tools')
}

export async function listLooseEnds(): Promise<LooseEndRecord[]> {
  if (!isTauriRuntime()) return []
  return invoke<LooseEndRecord[]>('list_loose_ends')
}

export async function resolveLooseEnd(id: number, status: string): Promise<void> {
  if (!isTauriRuntime()) return
  await invoke('resolve_loose_end', { id, status })
}

export interface LooseEndScan {
  sessionId: string | null
  added: number
  looseEnds: LooseEndRecord[]
}

export async function scanLooseEnds(harnessId: string, cwd: string): Promise<LooseEndScan | null> {
  if (!isTauriRuntime()) return null
  return invoke<LooseEndScan>('scan_loose_ends', { harnessId, cwd })
}

export async function saveApprovalPolicy(policy: NativeApprovalPolicy): Promise<ApprovalPolicyView> {
  return invoke<ApprovalPolicyView>('save_approval_policy', { request: policy })
}

export async function loadApprovalPolicies(): Promise<ApprovalPolicyView[]> {
  if (!isTauriRuntime()) return []
  return invoke<ApprovalPolicyView[]>('load_approval_policies')
}

export async function listApprovalEvents(limit = 100): Promise<ApprovalEventRecord[]> {
  if (!isTauriRuntime()) return []
  return invoke<ApprovalEventRecord[]>('list_approval_events', { limit })
}

export async function listAutomations(): Promise<Automation[]> {
  if (!isTauriRuntime()) return []
  return invoke<Automation[]>('list_automations')
}

export async function saveAutomation(req: {
  id?: string
  name: string
  prompt: string
  harnessId: string
  schedule: Automation['schedule']
  minuteOfDay?: number
  workspaceMode?: string
  workspaceId?: string | null
  baseBranch?: string | null
  precheck?: string | null
  missedRunPolicy?: string
  missedRunGraceMinutes?: number
  enabled?: boolean
}): Promise<Automation> {
  return invoke<Automation>('save_automation', { req })
}

export async function deleteAutomation(id: string): Promise<void> {
  await invoke('delete_automation', { id })
}

export async function listAutomationHarnesses(): Promise<string[]> {
  if (!isTauriRuntime()) return []
  return invoke<string[]>('list_automation_harnesses')
}

export async function claimDueAutomations(): Promise<{ ready: Automation[]; skipped: string[] }> {
  if (!isTauriRuntime()) return { ready: [], skipped: [] }
  return invoke('claim_due_automations')
}

export async function listGoogleConnectors(): Promise<GoogleConnectorView[]> {
  if (!isTauriRuntime()) return []
  return invoke('list_google_connectors')
}

export async function connectGoogle(provider: GoogleProvider, settings: GoogleConnectorSettings, clientId: string, clientSecret: string): Promise<void> {
  await invoke('connect_google', { provider, settings, clientId, clientSecret })
}

export async function saveGoogleConnector(provider: GoogleProvider, settings: GoogleConnectorSettings, enabled: boolean): Promise<void> {
  await invoke('save_google_connector', { provider, settings, enabled })
}

export async function disconnectGoogle(provider: GoogleProvider): Promise<void> {
  await invoke('disconnect_google', { provider })
}

export async function listWebhookSources(): Promise<WebhookSource[]> {
  if (!isTauriRuntime()) return []
  return invoke('list_webhook_sources')
}

export async function saveWebhookSource(source: WebhookSource & { secret: string }, rotate: boolean): Promise<void> {
  await invoke('save_webhook_source', { source, rotate })
}

export async function setWebhookSourceEnabled(name: string, enabled: boolean): Promise<void> {
  await invoke('set_webhook_source_enabled', { name, enabled })
}

export async function deleteWebhookSource(name: string): Promise<void> {
  await invoke('delete_webhook_source', { name })
}

export async function listWebhookDeliveries(limit = 50): Promise<WebhookDelivery[]> {
  if (!isTauriRuntime()) return []
  return invoke('list_webhook_deliveries', { limit })
}

export async function webhookPort(): Promise<number | null> {
  if (!isTauriRuntime()) return null
  return invoke('webhook_port')
}

export async function planJobFromDelivery(source: string, deliveryId: string, workspaceId: string, capability: JobCapability, writers?: number): Promise<JobRecord> {
  return invoke('plan_job_from_delivery', { source, deliveryId, workspaceId, capability, writers })
}

export async function listJobs(): Promise<(JobRecord & { canReply: boolean })[]> {
  if (!isTauriRuntime()) return []
  return invoke('list_jobs')
}

export async function setJobStatus(id: string, status: JobStatusName, summary?: string): Promise<{ replySent: boolean; checkWarning: string | null }> {
  return invoke('set_job_status', { id, status, summary })
}

export async function resendJobReply(id: string): Promise<boolean> {
  return invoke('resend_job_reply', { id })
}

export async function deleteJob(id: string): Promise<void> {
  await invoke('delete_job', { id })
}

export async function quotaStatus(): Promise<QuotaRow[]> {
  if (!isTauriRuntime()) return []
  return invoke('quota_status')
}

export async function saveQuotaPlan(plan: QuotaPlan): Promise<QuotaPlan> {
  return invoke('save_quota_plan', { plan })
}

export async function deleteQuotaPlan(id: string): Promise<void> {
  await invoke('delete_quota_plan', { id })
}

export async function startPairing(scope: DeviceScope): Promise<PairingTicket> {
  return invoke<PairingTicket>('start_pairing', { scope })
}

export async function redeemPairing(code: string, label: string): Promise<RedeemedDevice> {
  return invoke<RedeemedDevice>('redeem_pairing', { code, label })
}

export async function listDevices(): Promise<DeviceView[]> {
  if (!isTauriRuntime()) return []
  return invoke<DeviceView[]>('list_devices')
}

export async function revokeDevice(id: string): Promise<void> {
  await invoke('revoke_device', { id })
}

export async function deleteDevice(id: string): Promise<void> {
  await invoke('delete_device', { id })
}

export async function pairingTtlSecs(): Promise<number> {
  if (!isTauriRuntime()) return 120
  return invoke<number>('pairing_ttl_secs')
}

export async function phoneListenerUrl(): Promise<string | null> {
  if (!isTauriRuntime()) return null
  return invoke<string | null>('phone_listener_url')
}

export async function startPhoneListener(address: string, port: number): Promise<string> {
  return invoke<string>('start_phone_listener', { address, port })
}

export async function stopPhoneListener(): Promise<void> {
  await invoke('stop_phone_listener')
}

export async function draftBridgeEnabled(): Promise<boolean> {
  if (!isTauriRuntime()) return false
  return invoke<boolean>('draft_bridge_enabled')
}

export async function setDraftBridgeEnabled(enabled: boolean): Promise<void> {
  await invoke('set_draft_bridge_enabled', { enabled })
}

export async function listPromptDrafts(): Promise<RemotePromptDraft[]> {
  if (!isTauriRuntime()) return []
  return invoke<RemotePromptDraft[]>('list_prompt_drafts')
}

export async function sendDraftReply(id: string): Promise<void> {
  await invoke('send_draft_reply', { id })
}

export async function dismissPromptDraft(id: string): Promise<void> {
  await invoke('dismiss_prompt_draft', { id })
}

export async function getSlackSettings(): Promise<SlackSettings> {
  if (!isTauriRuntime()) {
    return {
      signingSecret: '',
      botToken: '',
      botUserId: '',
      allowedChannels: [],
      command: 'cogmint',
      mentions: true,
      channelMessages: false,
      slashCommands: true,
      enabled: false,
    }
  }
  return invoke<SlackSettings>('get_slack_settings')
}

export async function saveSlackSettings(settings: SlackSettings): Promise<void> {
  await invoke('save_slack_settings', { settings })
}

export async function getTelegramSettings(): Promise<TelegramSettings> {
  if (!isTauriRuntime()) {
    return { botToken: '', secretToken: '', allowedChats: [], enabled: false }
  }
  return invoke<TelegramSettings>('get_telegram_settings')
}

export async function saveTelegramSettings(settings: TelegramSettings): Promise<void> {
  await invoke('save_telegram_settings', { settings })
}

export async function getDiscordSettings(): Promise<DiscordSettings> {
  if (!isTauriRuntime()) {
    return {
      publicKey: '',
      allowedChannels: [],
      command: 'cogmint',
      slashCommands: true,
      messageComponents: true,
      enabled: false,
    }
  }
  return invoke<DiscordSettings>('get_discord_settings')
}

export async function saveDiscordSettings(settings: DiscordSettings): Promise<DiscordSettings> {
  return invoke('save_discord_settings', { settings })
}


export async function getGitHubSettings(): Promise<GitHubSettings> {
  if (!isTauriRuntime()) {
    return {
      webhookSecret: '',
      token: '',
      appId: '',
      appPrivateKeyConfigured: false,
      botLogin: '',
      allowedRepos: [],
      command: '/cogmint',
      issueAssigned: true,
      issueCommand: true,
      pullRequestReview: true,
      enabled: false,
    }
  }
  return invoke<GitHubSettings>('get_github_settings')
}

export async function saveGitHubSettings(settings: GitHubSettings & { appPrivateKey?: string }): Promise<void> {
  await invoke('save_github_settings', { settings })
}

export async function listRecurringTemplates(connector: ReplyConnector = 'github'): Promise<RecurringTemplateOffer[]> {
  if (!isTauriRuntime()) return []
  return invoke('list_recurring_templates', { connector })
}

export async function saveRecurringTemplate(settings: RecurringTemplateSettings): Promise<void> {
  await invoke('save_recurring_template', { settings })
}

export async function sendTestReply(source: ReplyConnector, summary?: string): Promise<void> {
  await invoke('send_test_reply', { source, summary: summary ?? null })
}
