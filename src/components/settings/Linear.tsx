import { useEffect, useState } from 'react'
import {
  connectLinearApiKey,
  connectLinearOAuth,
  disconnectLinear,
  getLinearSettings,
  saveLinearSettings,
  type LinearSettings,
} from '../../lib/linear'
import { isTauriRuntime } from '../../lib/tauri'
import type { WorkspaceRecord } from '../../types/workspace'
import { Btn } from '../ui/Primitives'

const inputStyle = 'w-full rounded-md border border-line bg-raised px-2 py-1.5 text-[11px] text-fg'

export function Linear({ port, workspaces }: { port: number | null; workspaces: WorkspaceRecord[] }) {
  const [saved, setSaved] = useState<LinearSettings | null>(null)
  const [mode, setMode] = useState<'app' | 'apiKey'>('app')
  const [credential, setCredential] = useState('')
  const [secret, setSecret] = useState('')
  const [enabled, setEnabled] = useState(false)
  const [workspaceId, setWorkspaceId] = useState('')
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState('')
  const gitWorkspaces = workspaces.filter((workspace) => workspace.isGitRepo && !workspace.unavailable)

  useEffect(() => {
    if (!isTauriRuntime()) return
    let active = true
    void getLinearSettings().then((settings) => {
      if (!active) return
      setSaved(settings)
      setEnabled(settings.enabled)
      setWorkspaceId(settings.workspaceId)
    }).catch(() => {
      if (active) setNotice('Could not load Linear settings.')
    })
    return () => { active = false }
  }, [])

  const apply = async (action: () => Promise<LinearSettings>, success: string, pending = '') => {
    setBusy(true)
    setNotice(pending)
    try {
      const settings = await action()
      setSaved(settings)
      setEnabled(settings.enabled)
      setCredential('')
      setNotice(success)
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    } finally {
      setBusy(false)
    }
  }

  const canEnable = Boolean(saved?.authMode && (saved.hasWebhookSecret || secret.trim()) &&
    gitWorkspaces.some((workspace) => workspace.id === workspaceId))

  return (
    <section aria-label="Linear" className="space-y-2 rounded-lg border border-line bg-raised/50 p-3">
      <h3 className="text-[11px] font-semibold text-fg">Linear</h3>
      <p className="text-[10px] leading-relaxed text-fg-2">
        Assignment or delegation creates a Planned job in the selected workspace. It does not start an agent or modify the issue.
      </p>
      <p className="text-[10px] leading-relaxed text-fg-2">
        In Linear, enable <strong>Issues</strong> webhooks for your OAuth app, or have a workspace admin
        create an Issues webhook for API key setup. Enter your own public HTTPS URL in Linear.
        Configure your tunnel or reverse proxy to forward only <code>/linear/events</code> to{' '}
        <code>{port === null ? 'the local webhook listener (unavailable)' : `http://127.0.0.1:${port}/linear/events`}</code>.
        Use the webhook’s signing secret, not the OAuth client secret.
      </p>
      <fieldset disabled={busy || !saved} className="space-y-2 text-[11px] text-fg">
        {saved?.authMode ? (
          <div className="flex items-center justify-between gap-2">
            <span>
              {saved.authMode === 'app' ? 'OAuth app for delegated issues' : 'API key owner for assigned issues'}: {saved.userId}
            </span>
            <Btn variant="ghost" onClick={() => void apply(async () => {
              const settings = await disconnectLinear()
              setSecret('')
              return settings
            }, 'Linear disconnected on this machine.')}>Disconnect</Btn>
          </div>
        ) : (
          <>
            <label className="block">
              Connection method
              <select className={inputStyle} value={mode} onChange={(event) => {
                setMode(event.currentTarget.value === 'app' ? 'app' : 'apiKey')
                setCredential('')
              }}>
                <option value="app">OAuth app</option>
                <option value="apiKey">Personal API key</option>
              </select>
            </label>
            <p className="text-[10px] leading-relaxed text-fg-2">
              {mode === 'app' ? (
                <>Register <code>http://localhost:7809/linear/oauth/callback</code> as the OAuth app’s redirect URL.
                  Cogmint opens Linear in your browser; no client secret is needed.</>
              ) : 'Use a personal API key from the Linear user who should receive issues. Cogmint verifies the account once and does not store the key.'}
            </p>
            <label className="block">
              {mode === 'app' ? 'OAuth client ID' : 'Personal API key'}
              <input className={inputStyle} autoComplete="off" type={mode === 'app' ? 'text' : 'password'}
                value={credential} onChange={(event) => setCredential(event.currentTarget.value)} />
            </label>
            <Btn disabled={!credential.trim()} onClick={() => void apply(
              () => mode === 'app' ? connectLinearOAuth(credential.trim()) : connectLinearApiKey(credential.trim()),
              'Linear connected. Save your webhook settings to enable it.',
              mode === 'app' ? 'Finish authorizing Cogmint in your browser…' : 'Verifying the API key…',
            )}>{mode === 'app' ? 'Connect with Linear OAuth' : 'Verify API key'}</Btn>
          </>
        )}
        <label className="block">
          Webhook signing secret
          <input className={inputStyle} type="password" autoComplete="off"
            placeholder={saved?.hasWebhookSecret ? 'Stored; leave blank to keep' : undefined}
            value={secret} onChange={(event) => setSecret(event.currentTarget.value)} />
        </label>
        <label className="block">
          Job workspace
          <select className={inputStyle} value={workspaceId} onChange={(event) => setWorkspaceId(event.currentTarget.value)}>
            <option value="">Choose a Git workspace</option>
            {gitWorkspaces.map((workspace) => (
              <option key={workspace.id} value={workspace.id}>{workspace.name} — {workspace.path}</option>
            ))}
          </select>
        </label>
        <label className="flex items-center gap-2">
          <input type="checkbox" checked={enabled} disabled={!enabled && !canEnable}
            onChange={(event) => setEnabled(event.currentTarget.checked)} />
          Enable Linear job intake
        </label>
        <Btn disabled={enabled && !canEnable} onClick={() => void apply(async () => {
          const settings = await saveLinearSettings(enabled, workspaceId, secret.trim() || null)
          setSecret('')
          return settings
        }, 'Linear webhook settings saved.')}>Save Linear settings</Btn>
      </fieldset>
      {notice && <p role="status" className="text-[10px] text-fg-2">{notice}</p>}
    </section>
  )
}
