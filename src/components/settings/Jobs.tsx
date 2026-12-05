import { useCallback, useEffect, useState } from 'react'
import { GitBranch, ListChecks, Play, Trash2 } from 'lucide-react'
import type { JobRecord, JobStatusName } from '../../types/ipc'
import { deleteJob, executeJob, listJobs, setJobStatus } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

const NEXT: Partial<Record<JobStatusName, { to: JobStatusName; label: string }[]>> = {
  planned: [{ to: 'running', label: 'Run' }],
  running: [{ to: 'review', label: 'To review' }],
  review: [{ to: 'integrated', label: 'Integrate' }],
}

const ROLE_LABEL: Record<string, string> = {
  reviewer: 'review (read-only)',
  writer: 'writer (worktree)',
  integrator: 'integrate',
}

/**
 * Jobs: a verified delivery (or an automation) turned into a reviewable plan —
 * one read-only reviewer, one worktree per writer, exactly one integrator.
 * Execution of the tasks is the runner's job; this is the board a human
 * approves from.
 */
export function Jobs() {
  const [jobs, setJobs] = useState<JobRecord[]>([])
  const [busy, setBusy] = useState(false)
  const [program, setProgram] = useState('claude')
  const [notice, setNotice] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      setJobs(await listJobs())
    } catch {
      setJobs([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const advance = async (job: JobRecord, to: JobStatusName) => {
    setBusy(true)
    try {
      await setJobStatus(job.id, to)
      await refresh()
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <ListChecks className="size-3.5" /> Jobs — plans waiting for a machine
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Refresh
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Every plan is one read-only reviewer, one worktree per writer, and exactly one integrator
        that owns the merge. <span className="font-mono">!push</span> at the very start of the request
        is the only way a job may open a PR.
      </p>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">
          Harness command (resolved on your PATH)
        </span>
        <input
          value={program}
          onChange={(e) => setProgram(e.target.value)}
          placeholder="claude"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      {notice && <div className="font-mono text-[10px] text-fg-2">{notice}</div>}

      {jobs.length === 0 && (
        <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
          No jobs yet. Verified deliveries in Settings → Webhooks can be planned into one.
        </div>
      )}

      {jobs.map((job) => (
        <div key={job.id} className="space-y-2 rounded-md border border-line bg-sunken/60 p-2.5">
          <div className="flex items-center gap-2">
            <span className="rounded bg-surface px-1.5 py-0.5 font-mono text-[9px] uppercase text-fg-2">
              {job.status}
            </span>
            <span className="font-mono text-[10px] text-fg-2">{job.intent.source}</span>
            <span className="truncate text-[11px] font-medium text-fg">{job.intent.text}</span>
            <div className="ml-auto flex items-center gap-1">
              {job.plan.mayPush && (
                <span className="rounded bg-surface px-1.5 py-0.5 text-[9px] text-fg-2">may push</span>
              )}
              {job.status === 'planned' && (
                <Btn
                  variant="ghost"
                  disabled={busy}
                  onClick={async () => {
                    setBusy(true)
                    try {
                      const links = await executeJob(job.id, program.trim() || 'claude')
                      setNotice(`Running ${job.id}: ${links.length} panes`)
                      await refresh()
                    } catch (e) {
                      setNotice(String(e))
                    } finally {
                      setBusy(false)
                    }
                  }}
                >
                  <Play className="size-3" /> Run
                </Btn>
              )}
              {(NEXT[job.status] ?? []).map((s) => (
                <Btn key={s.to} variant="ghost" disabled={busy} onClick={() => advance(job, s.to)}>
                  {s.label}
                </Btn>
              ))}
              {(job.status === 'running' || job.status === 'review') && (
                <Btn
                  variant="ghost"
                  disabled={busy}
                  onClick={() => advance(job, 'cancelled')}
                >
                  Cancel
                </Btn>
              )}
              <Btn
                variant="ghost"
                onClick={async () => {
                  await deleteJob(job.id)
                  await refresh()
                }}
              >
                <Trash2 className="size-3" />
              </Btn>
            </div>
          </div>

          <div className="space-y-1 pl-1">
            {job.plan.tasks.map((t) => (
              <div key={t.id} className="flex items-start gap-2 text-[10px]">
                <span className="shrink-0 rounded bg-surface px-1.5 py-0.5 text-fg-2">
                  {ROLE_LABEL[t.role] ?? t.role}
                </span>
                <span className="min-w-0 flex-1 truncate font-mono text-fg-2">{t.prompt}</span>
                {t.branch && (
                  <span className="flex shrink-0 items-center gap-1 font-mono text-fg-3">
                    <GitBranch className="size-3" />
                    {t.branch}
                  </span>
                )}
                {job.panes.find((p) => p.taskId === t.id) && (
                  <span className="shrink-0 rounded bg-surface px-1.5 py-0.5 text-[9px] text-fg-2">
                    pane
                  </span>
                )}
              </div>
            ))}
          </div>
        </div>
      ))}
    </div>
  )
}