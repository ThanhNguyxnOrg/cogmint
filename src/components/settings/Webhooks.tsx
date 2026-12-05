import { useCallback, useEffect, useState } from 'react'
import { Inbox, ListChecks, Plus, RefreshCw, Trash2, Webhook } from 'lucide-react'
import type { WebhookDelivery, WebhookSource } from '../../types/ipc'
import {
  deleteWebhookSource,
  listWebhookDeliveries,
  listWebhookSources,
  saveWebhookSource,
  planJobFromDelivery,
} from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

function blankSource(): WebhookSource {
  return { name: '', secret: '', toleranceSecs: 300, enabled: true }
}

/**
 * Verified inbound webhooks: name a source, give it a secret, and any POST to
 * `http://127.0.0.1:7808/webhooks/<name>` is only stored when its Standard
 * Webhooks signature checks out and its delivery id has not been seen before.
 */
export function Webhooks() {
  const [sources, setSources] = useState<WebhookSource[]>([])
  const [deliveries, setDeliveries] = useState<WebhookDelivery[]>([])
  const [draft, setDraft] = useState<WebhookSource | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [repoPath, setRepoPath] = useState('')
  const [planCaps, setPlanCaps] = useState<Record<string, 'read' | 'worktree'>>({})

  const refresh = useCallback(async () => {
    try {
      setSources(await listWebhookSources())
      setDeliveries(await listWebhookDeliveries(20))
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
    await saveWebhookSource({ ...draft, name })
    setDraft(null)
    setNotice(`Saved. POST to http://127.0.0.1:7808/webhooks/${name}`)
    await refresh()
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Webhook className="size-3.5" /> Inbound webhooks — signed, deduplicated, local
        </span>
        <Btn variant="ghost" onClick={() => setDraft(blankSource())}>
          <Plus size={12} /> New source
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Each source is a signing secret on <span className="font-mono">127.0.0.1</span> only — nothing
        leaves the machine. A delivery is stored when its{' '}
        <span className="font-mono">webhook-id/timestamp/signature</span> HMAC checks out and its
        delivery id is new; a replay answers 409 and is dropped. Use a tunnel (smee, ngrok) if a
        provider must reach your laptop.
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
          <Btn
            variant="ghost"
            onClick={async () => {
              await saveWebhookSource({ ...s, enabled: !s.enabled })
              await refresh()
            }}
          >
            {s.enabled ? 'Disable' : 'Enable'}
          </Btn>
          <Btn
            variant="ghost"
            onClick={async () => {
              await deleteWebhookSource(s.name)
              await refresh()
            }}
          >
            <Trash2 className="size-3" />
          </Btn>
        </div>
      ))}

      {sources.length === 0 && !draft && (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No sources yet. Add one and point Sentry, Vercel or your CI at{' '}
          <span className="font-mono">http://127.0.0.1:7808/webhooks/{'<name>'}</span>.
        </div>
      )}

      {draft && (
        <div className="space-y-2.5 rounded-md border border-line bg-sunken/80 p-3">
          <div className="grid grid-cols-2 gap-2">
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Source name</span>
              <input
                value={draft.name}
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

      <label className="block space-y-1 pt-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">
              Repository for planned jobs
            </span>
            <input
              value={repoPath}
              onChange={(e) => setRepoPath(e.target.value)}
              placeholder="/absolute/path/to/repo"
              className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
            />
          </label>

          <div className="space-y-1.5 pt-1">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
            <Inbox className="size-3.5" /> Verified deliveries
          </span>
          <Btn variant="ghost" onClick={refresh}>
            <RefreshCw className="size-3" />
          </Btn>
        </div>
        {deliveries.map((d) => (
          <div
            key={d.id}
            className="flex items-start gap-2 rounded-md border border-line bg-sunken/60 px-2.5 py-1.5"
          >
            <span className="shrink-0 rounded bg-surface px-1.5 py-0.5 font-mono text-[9px] text-fg-2">
              {d.source}
            </span>
            <div className="min-w-0 flex-1">
              <div className="font-mono text-[10px] text-fg">{d.id}</div>
              <div className="truncate font-mono text-[10px] text-fg-2">{d.body}</div>
            </div>
            <select
              value={planCaps[d.id] ?? 'worktree'}
              onChange={(e) =>
                setPlanCaps({ ...planCaps, [d.id]: e.target.value as 'read' | 'worktree' })
              }
              className="shrink-0 rounded border border-line bg-surface px-1.5 py-0.5 text-[10px] text-fg"
            >
              <option value="worktree">worktree</option>
              <option value="read">read-only</option>
            </select>
            <Btn
              variant="ghost"
              onClick={async () => {
                try {
                  const job = await planJobFromDelivery(
                    d.id,
                    repoPath.trim(),
                    planCaps[d.id] ?? 'worktree',
                  )
                  setNotice('Planned ' + job.id + ' (' + job.plan.tasks.length + ' tasks)')
                  await refresh()
                } catch (e) {
                  setNotice(String(e))
                }
              }}
            >
              <ListChecks className="size-3" /> Plan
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