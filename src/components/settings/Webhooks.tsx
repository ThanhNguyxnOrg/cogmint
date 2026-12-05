import { useCallback, useEffect, useState } from 'react'
import { Inbox, Plus, RefreshCw, Trash2, Webhook } from 'lucide-react'
import type { JobCapability, WebhookDelivery, WebhookSource } from '../../types/ipc'
import {
  deleteWebhookSource,
  listWebhookDeliveries,
  listWebhookSources,
  planJobFromDelivery,
  saveWebhookSource,
  setWebhookSourceEnabled,
  webhookPort,
} from '../../lib/tauri'
import { Btn } from '../ui/Primitives'
import { useWorkspaceStore } from '../../stores/useWorkspaceStore'
import { Linear } from './Linear'

type SourceDraft = WebhookSource & { secret: string; rotate: boolean }

function blankSource(): SourceDraft {
  return { name: '', secret: '', toleranceSecs: 300, enabled: true, rotate: false }
}

/**
 * Verified inbound webhooks: name a source, give it a secret, and any POST to
 * `http://127.0.0.1:7808/webhooks/<name>` is only stored when its Standard
 * Webhooks signature checks out and its delivery id has not been seen before.
 */
export function Webhooks() {
  const [sources, setSources] = useState<WebhookSource[]>([])
  const [deliveries, setDeliveries] = useState<WebhookDelivery[]>([])
  const [draft, setDraft] = useState<SourceDraft | null>(null)
  const [port, setPort] = useState<number | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const workspaces = useWorkspaceStore((state) => state.workspaces)
  const [workspaceId, setWorkspaceId] = useState('')
  const [capability, setCapability] = useState<JobCapability>('read')
  const [writers, setWriters] = useState(2)
  const [planning, setPlanning] = useState(false)
  const workspaceSelected = workspaces.some((w) => w.id === workspaceId && w.isGitRepo)
  const writerCountValid = capability === 'read' || (Number.isInteger(writers) && writers >= 1 && writers <= 8)

  const plan = async (delivery: WebhookDelivery) => {
    if (!workspaceSelected || planning || !writerCountValid) return
    setPlanning(true)
    try {
      await planJobFromDelivery(delivery.source, delivery.id, workspaceId, capability, capability === 'read' ? 0 : writers)
      setNotice('Plan saved in Settings → Jobs. Nothing was launched.')
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    } finally {
      setPlanning(false)
    }
  }

  const refresh = useCallback(async () => {
    try {
      setSources(await listWebhookSources())
      setDeliveries(await listWebhookDeliveries(20))
      setPort(await webhookPort())
    } catch {
      setSources([])
      setDeliveries([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const save = async () => {
    if (!draft) return
    const name = draft.name.trim()
    if (!name || !draft.secret) {
      setNotice('Name and secret are required.')
      return
    }
    const { rotate, ...source } = draft
    try {
      await saveWebhookSource({ ...source, name }, rotate)
      setDraft(null)
      setNotice('Source saved.')
      await refresh()
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    }
  }

  return (
    <div className="space-y-3">
      <Linear port={port} workspaces={workspaces} />
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Webhook className="size-3.5" /> Inbound webhooks — signed, deduplicated, local
        </span>
        <Btn variant="ghost" onClick={() => setDraft(blankSource())}>
          <Plus size={12} /> New source
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        The listener binds only to <span className="font-mono">127.0.0.1</span>. A generic webhook is stored when its{' '}
        <span className="font-mono">webhook-id/timestamp/signature</span> HMAC checks out and its
        delivery id is new for that source; it does not start a job automatically.
        Configured Slack, Telegram, and GitHub connectors start headless jobs for verified requests from allowlisted actors.
        Signing secrets and delivered text are stored in the local database.
      </p>
      <p role="status" className="font-mono text-[10px] text-fg-2">
        {port === null ? 'Listener unavailable' : `http://127.0.0.1:${port}/webhooks/<name>`}
      </p>

      {notice && <div className="font-mono text-[10px] text-fg-2">{notice}</div>}

      {sources.map((s) => (
        <div
          key={s.name}
          className="flex items-center gap-2 rounded-md border border-line bg-sunken/60 px-2.5 py-2"
        >
          <Webhook className="size-3 shrink-0 text-fg-3" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-[11px] font-medium text-fg">
              {s.name} {s.enabled ? '' : '(disabled)'}
            </div>
            <div className="truncate font-mono text-[10px] text-fg-2">
              secret •••••••• · tolerance {s.toleranceSecs}s · /webhooks/{s.name}
            </div>
          </div>
          <Btn variant="ghost" onClick={() => setDraft({ ...s, secret: '', rotate: true })}>Rotate secret</Btn>
          <Btn
            variant="ghost"
            onClick={async () => {
              try {
                await setWebhookSourceEnabled(s.name, !s.enabled)
                await refresh()
              } catch {
                setNotice('Could not update the source.')
              }
            }}
          >
            {s.enabled ? 'Disable' : 'Enable'}
          </Btn>
          <Btn
            variant="ghost"
            onClick={async () => {
              try {
                await deleteWebhookSource(s.name)
                await refresh()
              } catch {
                setNotice('Could not delete the source.')
              }
            }}
          >
            <Trash2 className="size-3" />
          </Btn>
        </div>
      ))}

      {sources.length === 0 && !draft && (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No sources yet. Add a source for a sender that supports Standard Webhooks.
        </div>
      )}

      {draft && (
        <div className="space-y-2.5 rounded-md border border-line bg-sunken/80 p-3">
          <div className="grid grid-cols-2 gap-2">
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Source name</span>
              <input
                value={draft.name}
                readOnly={draft.rotate}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                placeholder="generic"
                className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
              />
            </label>
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">
                Signing secret (HMAC-SHA256)
              </span>
              <input
                type="password"
                autoComplete="new-password"
                value={draft.secret}
                onChange={(e) => setDraft({ ...draft, secret: e.target.value })}
                placeholder="whsec_…"
                className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
              />
            </label>
          </div>
          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">
              Tolerance (seconds, clock skew)
            </span>
            <input
              type="number"
              min={1}
              max={300}
              value={draft.toleranceSecs}
              onChange={(e) =>
                setDraft({ ...draft, toleranceSecs: Number(e.target.value) || 300 })
              }
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            />
          </label>
          <div className="flex items-center gap-1.5">
            <Btn variant="primary" onClick={save}>
              Save source
            </Btn>
            <Btn variant="ghost" onClick={() => setDraft(null)}>
              Cancel
            </Btn>
          </div>
        </div>
      )}

      <div className="space-y-1.5 pt-1">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
            <Inbox className="size-3.5" /> Verified deliveries
          </span>
          <Btn variant="ghost" onClick={refresh}>
            <RefreshCw className="size-3" />
          </Btn>
        </div>
        {deliveries.length > 0 && (
          <div className="flex flex-wrap items-center gap-2 text-[10px]">
            <label>
              Workspace{' '}
              <select value={workspaceId} onChange={(e) => setWorkspaceId(e.target.value)}>
                <option value="">Select Git workspace</option>
                {workspaces.filter((w) => w.isGitRepo).map((w) => (
                  <option key={w.id} value={w.id}>{w.name} — {w.path}</option>
                ))}
              </select>
            </label>
            <label>
              Capability{' '}
              <select value={capability} onChange={(e) => setCapability(e.target.value as JobCapability)}>
                <option value="read">Read only</option>
                <option value="worktree">Worktree</option>
                <option value="push">Push (also requires !push)</option>
              </select>
            </label>
            {capability !== 'read' && (
              <label>
                Writers{' '}
                <input className="w-12" type="number" min={1} max={8} value={writers}
                  onChange={(e) => setWriters(Number(e.target.value))} />
              </label>
            )}
          </div>
        )}
        {deliveries.map((d) => (
          <div
            key={JSON.stringify([d.source, d.id])}
            className="flex items-start gap-2 rounded-md border border-line bg-sunken/60 px-2.5 py-1.5"
          >
            <span className="shrink-0 rounded bg-surface px-1.5 py-0.5 font-mono text-[9px] text-fg-2">
              {d.source}
            </span>
            <div className="min-w-0 flex-1">
              <div className="font-mono text-[10px] text-fg">{d.id}</div>
              <div className="truncate font-mono text-[10px] text-fg-2">{d.body}</div>
            </div>
            <Btn variant="ghost" disabled={!workspaceSelected || planning || !writerCountValid} onClick={() => void plan(d)}>
              Plan
            </Btn>
          </div>
        ))}
        {deliveries.length === 0 && (
          <div className="text-[10px] text-fg-2">Nothing verified yet.</div>
        )}
      </div>
    </div>
  )
}