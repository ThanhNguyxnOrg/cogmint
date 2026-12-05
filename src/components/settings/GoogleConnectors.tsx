import { useCallback, useEffect, useState } from 'react'
import { CalendarDays, Mail, RefreshCw } from 'lucide-react'
import { connectGoogle, disconnectGoogle, listGoogleConnectors, saveGoogleConnector } from '../../lib/tauri'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import type { GoogleConnectorSettings, GoogleConnectorView, GoogleProvider } from '../../types/ipc'
import { Btn } from '../ui/Primitives'

const providers = [
  { id: 'gmail', label: 'Gmail', Icon: Mail },
  { id: 'calendar', label: 'Google Calendar', Icon: CalendarDays },
] as const
const defaults: GoogleConnectorSettings = {
  workspaceId: '',
  intervalSecs: 300,
  query: '',
  labelId: 'INBOX',
  calendarId: 'primary',
  leadMinutes: 30,
}
const inputClass = 'w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg'

function message(error: unknown) {
  return error && typeof error === 'object' && 'message' in error ? String(error.message) : String(error)
}

export function GoogleConnectors() {
  const workspaces = useWorkspaceStore((state) => state.workspaces)
  const gitWorkspaces = workspaces.filter((workspace) => workspace.isGitRepo)
  const [connectors, setConnectors] = useState<GoogleConnectorView[]>([])
  const [draft, setDraft] = useState<{ provider: GoogleProvider; settings: GoogleConnectorSettings } | null>(null)
  const [clientId, setClientId] = useState('')
  const [clientSecret, setClientSecret] = useState('')
  const [notice, setNotice] = useState('')
  const [busy, setBusy] = useState(false)
  const [confirmDisconnect, setConfirmDisconnect] = useState<GoogleProvider | null>(null)

  const refresh = useCallback(async () => {
    try {
      setConnectors(await listGoogleConnectors())
    } catch (error) {
      setNotice(message(error))
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  function closeDraft() {
    setDraft(null)
    setClientId('')
    setClientSecret('')
  }

  async function mutate(action: () => Promise<void>, success: string, pending = '') {
    setBusy(true)
    setNotice(pending)
    try {
      await action()
      closeDraft()
      setConfirmDisconnect(null)
      setNotice(success)
      await refresh()
    } catch (error) {
      setNotice(message(error))
    } finally {
      setBusy(false)
    }
  }

  const existing = connectors.find((connector) => connector.provider === draft?.provider)
  const hasWorkspace = gitWorkspaces.some((workspace) => workspace.id === draft?.settings.workspaceId)
  function field<K extends keyof GoogleConnectorSettings>(name: K, value: GoogleConnectorSettings[K]) {
    setDraft((current) => current && { ...current, settings: { ...current.settings, [name]: value } })
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="text-[11px] font-semibold text-fg">Read-only Google polling</span>
        <Btn variant="ghost" disabled={busy} onClick={() => void refresh()}><RefreshCw size={12} /> Refresh status</Btn>
      </div>
      <p className="text-[10px] leading-relaxed text-fg-2">
        Create a Desktop app OAuth client in Google Cloud and enable Gmail API or Google Calendar API.
        Credentials are stored in the local database. Polling while cogmint is open creates read-only plans
        in Settings → Jobs; it does not start agents or send replies.
      </p>
      {notice && <p role="status" className="text-[11px] text-fg-2">{notice}</p>}
      {providers.map(({ id, label, Icon }) => {
        const connector = connectors.find((item) => item.provider === id)
        return (
          <div key={id} className="space-y-1 rounded-md border border-line bg-sunken/60 px-2.5 py-2">
            <div className="flex flex-wrap items-center gap-2">
              <Icon className="size-3 shrink-0 text-fg-3" />
              <span className="min-w-0 flex-1 text-[11px] font-medium text-fg">
                {label} · {connector ? (connector.enabled ? 'Enabled' : 'Paused') : 'Not connected'}
              </span>
              <Btn variant="ghost" disabled={busy} onClick={() => {
                closeDraft()
                setConfirmDisconnect(null)
                setDraft({ provider: id, settings: connector?.settings ?? { ...defaults, workspaceId: gitWorkspaces[0]?.id ?? '' } })
              }}>{connector ? 'Edit' : `Connect ${label}`}</Btn>
              {connector && (
                <>
                  <Btn variant="ghost" disabled={busy} onClick={() => void mutate(
                    () => saveGoogleConnector(id, connector.settings, !connector.enabled),
                    connector.enabled ? 'Polling paused.' : 'Polling resumed.',
                  )}>{connector.enabled ? 'Pause' : 'Resume'}</Btn>
                  <Btn variant="ghost" disabled={busy} onClick={() => {
                    closeDraft()
                    setConfirmDisconnect(id)
                  }}>Disconnect</Btn>
                </>
              )}
            </div>
            {connector && <p className="pl-5 text-[10px] text-fg-2">
              Last successful poll: {connector.lastPolledAt === null ? 'Never' : new Date(connector.lastPolledAt * 1000).toLocaleString()}
              {connector.enabled && connector.nextPollAt > 0 && ` · Next: ${new Date(connector.nextPollAt * 1000).toLocaleString()}`}
            </p>}
            {connector?.lastError && <p className="pl-5 text-[10px] text-fail">{connector.lastError}</p>}
            {confirmDisconnect === id && <div className="flex flex-wrap items-center gap-2 text-[10px] text-fg-2">
              Remove local credentials and polling history? Existing jobs will remain.
              <Btn variant="danger" disabled={busy} onClick={() => void mutate(() => disconnectGoogle(id), `${label} disconnected.`)}>
                Confirm disconnect
              </Btn>
              <Btn variant="ghost" disabled={busy} onClick={() => setConfirmDisconnect(null)}>Cancel</Btn>
            </div>}
          </div>
        )
      })}
      {draft && (
        <form className="rounded-md border border-line bg-sunken/80 p-3" onSubmit={(event) => {
          event.preventDefault()
          if (busy || !hasWorkspace) return
          if (existing) {
            void mutate(() => saveGoogleConnector(draft.provider, draft.settings, existing.enabled), 'Connector saved.')
          } else {
            void mutate(() => connectGoogle(draft.provider, draft.settings, clientId, clientSecret),
              'Connected. Polling will start shortly.', 'Complete Google authorization in your browser.')
          }
        }}>
          <fieldset disabled={busy} className="space-y-2.5">
            <div className="text-[11px] font-semibold text-fg">{providers.find(({ id }) => id === draft.provider)?.label} settings</div>
            <div className="grid grid-cols-2 gap-2 text-[10px] text-fg-2">
              <label>Workspace
                <select required value={draft.settings.workspaceId} onChange={(e) => field('workspaceId', e.target.value)}
                  className={`${inputClass} appearance-none scheme-dark`}>
                  <option value="">Choose a Git workspace</option>
                  {gitWorkspaces.map((workspace) => <option key={workspace.id} value={workspace.id}>{workspace.name}</option>)}
                </select>
              </label>
              <label>Poll every (seconds)
                <input required className={inputClass} type="number" min={60} max={3600}
                  value={draft.settings.intervalSecs || ''} onChange={(e) => field('intervalSecs', Number(e.target.value))} />
              </label>
              {draft.provider === 'gmail' ? <>
                <label>Gmail search query (optional)
                  <input className={inputClass} value={draft.settings.query} onChange={(e) => field('query', e.target.value)} placeholder="is:unread from:alerts@example.com" />
                </label>
                <label>Gmail label ID (optional)
                  <input className={inputClass} value={draft.settings.labelId} onChange={(e) => field('labelId', e.target.value)} placeholder="INBOX" />
                </label>
              </> : <>
                <label>Calendar ID
                  <input required className={inputClass} value={draft.settings.calendarId} onChange={(e) => field('calendarId', e.target.value)} />
                </label>
                <label>Lead time (minutes)
                  <input required className={inputClass} type="number" min={Math.max(1, Math.ceil(draft.settings.intervalSecs / 60))} max={1440}
                    value={draft.settings.leadMinutes || ''} onChange={(e) => field('leadMinutes', Number(e.target.value))} />
                </label>
              </>}
              {!existing && <>
                <label>Desktop OAuth client ID
                  <input required className={inputClass} autoComplete="off" value={clientId} onChange={(e) => setClientId(e.target.value)} />
                </label>
                <label>Desktop OAuth client secret
                  <input required className={inputClass} type="password" autoComplete="new-password" value={clientSecret} onChange={(e) => setClientSecret(e.target.value)} />
                </label>
              </>}
            </div>
            <Btn variant="primary" type="submit" disabled={!hasWorkspace}>{existing ? 'Save settings' : 'Authorize in browser'}</Btn>
            <Btn variant="ghost" onClick={closeDraft}>Cancel</Btn>
          </fieldset>
        </form>
      )}
    </div>
  )
}
