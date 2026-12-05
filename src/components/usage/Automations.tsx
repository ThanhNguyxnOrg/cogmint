import { useCallback, useEffect, useState } from 'react'
import { CalendarClock, Play, Plus, Trash2 } from 'lucide-react'
import type { Automation } from '../../types/ipc'
import { deleteAutomation, listAutomations, saveAutomation } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

const SCHEDULES: Array<{ value: string; label: string }> = [
  { value: 'hourly', label: 'Hourly' },
  { value: 'daily', label: 'Daily' },
  { value: 'weekdays', label: 'Weekdays' },
  { value: 'weekly', label: 'Weekly' },
]

function nextRun(a: Automation): string {
  if (!a.nextRunAt) return '—'
  try {
    return new Date(a.nextRunAt).toLocaleString()
  } catch {
    return '—'
  }
}

/**
 * Scheduled automations: prompts that run on a clock, each optionally in a
 * fresh worktree per run (Orca's automations, on cogmint's own spawn/queue/
 * firewall stack).
 */
export function Automations() {
  const [items, setItems] = useState<Automation[]>([])
  const [draft, setDraft] = useState<Automation | null>(null)
  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      setItems(await listAutomations())
    } catch {
      setItems([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const blank = (): Automation => ({
    id: '',
    name: '',
    prompt: '',
    harnessId: 'claude',
    schedule: 'daily',
    minuteOfDay: 120,
    workspaceMode: 'new_per_run',
    workspaceId: null,
    baseBranch: null,
    precheck: null,
    missedRunPolicy: 'run_once_within_grace',
    missedRunGraceMinutes: 60,
    enabled: true,
    nextRunAt: 0,
    lastRunAt: null,
    createdAt: 0,
    updatedAt: 0,
  })

  const save = async () => {
    if (!draft) return
    setBusy(true)
    try {
      await saveAutomation({
        id: draft.id || undefined,
        name: draft.name,
        prompt: draft.prompt,
        harnessId: draft.harnessId,
        schedule: draft.schedule,
        minuteOfDay: draft.minuteOfDay,
        workspaceMode: draft.workspaceMode,
        workspaceId: draft.workspaceId,
        baseBranch: draft.baseBranch,
        precheck: draft.precheck,
        missedRunPolicy: draft.missedRunPolicy,
        missedRunGraceMinutes: draft.missedRunGraceMinutes,
        enabled: draft.enabled,
      })
      setDraft(null)
      setNotice('Saved.')
      await refresh()
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <CalendarClock className="size-3.5" /> Automations — prompts that run on a clock
        </span>
        <Btn variant="ghost" onClick={() => setDraft(blank())}>
          <Plus size={12} /> New automation
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Nightly dependency bumps, weekly triage, flaky-test sweeps. Each run can land in a fresh
        worktree and carries a precheck command plus a missed-run policy, so a laptop that was
        closed does not silently skip a week.
      </p>

      {notice && <div className="text-[11px] text-fg-2">{notice}</div>}

      {items.length === 0 && !draft && (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No automations yet.
        </div>
      )}

      {items.map((a) => (
        <div
          key={a.id}
          className="flex items-center gap-2 rounded-md border border-line bg-sunken/60 px-2.5 py-2"
        >
          <CalendarClock className="size-3 shrink-0 text-fg-3" />
          <div className="min-w-0 flex-1">
            <div className="truncate text-[11px] font-medium text-fg">{a.name}</div>
            <div className="truncate text-[10px] text-fg-2">
              {typeof a.schedule === 'string' ? a.schedule : 'custom'} · {a.harnessId} ·{' '}
              {a.workspaceMode === 'new_per_run' ? 'fresh worktree per run' : 'existing workspace'}{' '}
              · next: {nextRun(a)}
            </div>
          </div>
          <Btn
            variant="ghost"
            onClick={async () => {
              await saveAutomation({ ...a, id: a.id, enabled: !a.enabled })
              await refresh()
            }}
          >
            {a.enabled ? 'Pause' : 'Enable'}
          </Btn>
          <Btn
            variant="ghost"
            onClick={async () => {
              await deleteAutomation(a.id)
              await refresh()
            }}
          >
            <Trash2 className="size-3" />
          </Btn>
        </div>
      ))}

      {draft && (
        <div className="space-y-2.5 rounded-md border border-line bg-sunken/80 p-3">
          <div className="flex items-center justify-between">
            <span className="text-[11px] font-semibold text-fg">
              {draft.id ? 'Edit automation' : 'New automation'}
            </span>
            <Play className="size-3 text-fg-3" />
          </div>

          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">Name</span>
            <input
              value={draft.name}
              onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              placeholder="Nightly deps"
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            />
          </label>

          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">Prompt</span>
            <textarea
              value={draft.prompt}
              onChange={(e) => setDraft({ ...draft, prompt: e.target.value })}
              rows={3}
              placeholder="Bump dependencies, run tests, open a PR if anything changed."
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            />
          </label>

          <div className="grid grid-cols-2 gap-2">
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Schedule</span>
              <select
                value={typeof draft.schedule === 'string' ? draft.schedule : 'custom'}
                onChange={(e) => setDraft({ ...draft, schedule: e.target.value })}
                className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
              >
                {SCHEDULES.map((s) => (
                  <option key={s.value} value={s.value}>
                    {s.label}
                  </option>
                ))}
              </select>
            </label>
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Harness</span>
              <input
                value={draft.harnessId}
                onChange={(e) => setDraft({ ...draft, harnessId: e.target.value })}
                className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
              />
            </label>
          </div>

          <div className="grid grid-cols-2 gap-2">
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Precheck command</span>
              <input
                value={draft.precheck ?? ''}
                onChange={(e) => setDraft({ ...draft, precheck: e.target.value || null })}
                placeholder="git status --porcelain"
                className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
              />
            </label>
            <label className="block space-y-1">
              <span className="text-[10px] uppercase tracking-wide text-fg-2">Missed run policy</span>
              <select
                value={draft.missedRunPolicy}
                onChange={(e) =>
                  setDraft({ ...draft, missedRunPolicy: e.target.value as Automation['missedRunPolicy'] })
                }
                className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
              >
                <option value="run_once_within_grace">Run once within grace</option>
                <option value="skip">Skip</option>
              </select>
            </label>
          </div>

          <label className="flex items-center gap-2 text-[11px] text-fg">
            <input
              type="checkbox"
              checked={draft.workspaceMode === 'new_per_run'}
              onChange={(e) =>
                setDraft({ ...draft, workspaceMode: e.target.checked ? 'new_per_run' : 'existing' })
              }
            />
            Fresh worktree per run
          </label>

          <div className="flex items-center gap-1.5">
            <Btn variant="primary" onClick={save} disabled={busy}>
              {busy ? 'Saving…' : 'Save automation'}
            </Btn>
            <Btn variant="ghost" onClick={() => setDraft(null)}>
              Cancel
            </Btn>
          </div>
        </div>
      )}
    </div>
  )
}