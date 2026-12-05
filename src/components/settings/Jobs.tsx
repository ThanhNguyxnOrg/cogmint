import { useCallback, useEffect, useState } from 'react'
import { GitBranch, ListChecks, Trash2 } from 'lucide-react'
import type { JobRecord, JobStatusName } from '../../types/ipc'
import { deleteJob, listJobs, resendJobReply, setJobStatus } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'

const NEXT: Partial<Record<JobStatusName, { to: JobStatusName; label: string }[]>> = {
  planned: [{ to: 'running', label: 'Mark running' }],
  running: [{ to: 'review', label: 'Mark in review' }],
  review: [{ to: 'integrated', label: 'Mark integrated' }],
}

const ROLE_LABEL: Record<string, string> = {
  reviewer: 'review (read-only)',
  writer: 'writer (worktree)',
  integrator: 'integrate',
}

function isActive(job: JobRecord) {
  return job.status === 'planned' || job.status === 'running' || job.status === 'review'
}

export function Jobs() {
  const [jobs, setJobs] = useState<Awaited<ReturnType<typeof listJobs>>>([])
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [summaries, setSummaries] = useState<Record<string, string>>({})

  const refresh = useCallback(async () => {
    try {
      setJobs(await listJobs())
    } catch {
      setError('Could not load plans.')
    }
  }, [])

  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => void refresh(), 1500)
    return () => window.clearInterval(timer)
  }, [refresh])

  const advance = async (job: JobRecord, to: JobStatusName) => {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      const { replySent, checkWarning } = await setJobStatus(job.id, to, summaries[job.id])
      if (replySent) setNotice('Job integrated and reply sent to the original conversation.')
      if (checkWarning) setError(checkWarning)
    } catch (error) {
      setError(error && typeof error === 'object' && 'message' in error ? String(error.message) : String(error))
    } finally {
      await refresh()
      setBusy(false)
    }
  }

  const resend = async (id: string) => {
    setBusy(true)
    setError(null)
    setNotice(null)
    try {
      if (await resendJobReply(id)) setNotice('Reply sent to the original conversation.')
    } catch (error) {
      setError(error && typeof error === 'object' && 'message' in error ? String(error.message) : String(error))
    } finally {
      await refresh()
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <ListChecks className="size-3.5" /> Job plans
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Refresh
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Configured connector jobs run without opening panes. Manually planned deliveries do not
        run automatically. Their status buttons update the record and report a check for eligible
        GitHub App deliveries. Enter a result to reply when integrating a manual connector plan. Worktree plans assign one
        proposed worktree per writer; read-only plans have no writers. Push must be selected when
        planning and the request must begin with <span className="font-mono">!push</span>.
      </p>
      {error && <p role="alert" className="text-[10px] text-fg-2">{error}</p>}
      {notice && <p role="status" className="text-[10px] text-fg-2">{notice}</p>}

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
            {job.headless && (
              <span className="shrink-0 text-[10px] text-fg-2">Headless · {job.headless.harness}</span>
            )}
            <span className="truncate text-[11px] font-medium text-fg">{job.intent.text}</span>
            <div className="ml-auto flex items-center gap-1">
              {job.plan.mayPush && (
                <span className="rounded bg-surface px-1.5 py-0.5 text-[9px] text-fg-2">may push</span>
              )}
              {!job.headless && (NEXT[job.status] ?? []).map((s) => (
                <Btn key={s.to} variant="ghost"
                  disabled={busy || (s.to === 'integrated' && job.canReply && !summaries[job.id]?.trim())}
                  onClick={() => advance(job, s.to)}>
                  {s.to === 'integrated' && job.canReply ? 'Mark integrated and send reply' : s.label}
                </Btn>
              ))}
              {isActive(job) && (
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
                disabled={!!job.headless && isActive(job)}
                onClick={async () => {
                  setError(null)
                  try {
                    await deleteJob(job.id)
                    await refresh()
                  } catch {
                    setError('Could not delete the plan.')
                  }
                }}
              >
                <Trash2 className="size-3" />
              </Btn>
            </div>
          </div>
          <p className="break-all font-mono text-[10px] text-fg-2">{job.intent.repoPath}</p>
          {job.headless?.error && <p className="break-words text-[10px] text-fg-2">{job.headless.error}</p>}
          {job.headless?.replyError && (
            <p className="break-words text-[10px] text-fg-2">Could not reply: {job.headless.replyError}</p>
          )}
          {job.headless?.result && (
            <pre className="max-h-52 overflow-auto whitespace-pre-wrap break-words text-[10px] text-fg-2">
              {job.headless.result}
            </pre>
          )}
          {job.replyStatus === 'expired' && (
            <p className="text-[10px] text-fg-2">Job integrated locally. Reply not sent because the reply window expired.</p>
          )}
          {job.replyStatus === 'sent' && (
            <p className="text-[10px] text-fg-2">Reply sent.</p>
          )}
          {job.replyStatus === 'rejected' && (
            <div className="flex items-center gap-2">
              <p className="text-[10px] text-fg-2">The connector rejected the reply. Check its settings before resending.</p>
              <Btn variant="ghost" disabled={busy} onClick={() => resend(job.id)}>Resend reply</Btn>
            </div>
          )}
          {job.replyStatus === 'unconfirmed' && (
            <p className="text-[10px] text-fg-2">Reply delivery is unconfirmed. It won’t be retried to avoid duplicates.</p>
          )}
          {job.replySummary && (
            <label className="block space-y-1 text-[11px] text-fg">
              Job result
              <textarea
                className="block w-full rounded border border-line bg-surface px-2 py-1.5"
                value={job.replySummary}
                readOnly
              />
            </label>
          )}
          {!job.headless && job.status === 'review' && job.canReply && (
            <label className="block space-y-1 text-[11px] text-fg">
              Job result to send
              <textarea
                className="block w-full rounded border border-line bg-surface px-2 py-1.5"
                value={summaries[job.id] ?? ''}
                onChange={(e) => setSummaries({ ...summaries, [job.id]: e.target.value })}
              />
            </label>
          )}

          <div className="space-y-1 pl-1">
            {job.plan.tasks.map((t) => {
              const step = job.headless?.steps.find((step) => step.taskId === t.id)
              return (
              <div key={t.id} className="flex items-start gap-2 text-[10px]">
                <span className="shrink-0 rounded bg-surface px-1.5 py-0.5 text-fg-2">
                  {ROLE_LABEL[t.role] ?? t.role}
                </span>
                <details className="min-w-0 flex-1 font-mono text-fg-2">
                  <summary>Show prompt</summary>
                  {(step?.worktreePath ?? t.worktreePath) && (
                    <div className="break-all">{step?.worktreePath ?? t.worktreePath}</div>
                  )}
                  <pre className="whitespace-pre-wrap break-all">{t.prompt}</pre>
                </details>
                {step && (
                  <details className="min-w-0 flex-1 font-mono text-fg-2">
                    <summary>Log · {step.status.replace('_', ' ')}</summary>
                    {step.error && <p className="break-words">{step.error}</p>}
                    {step.stdout && <pre className="max-h-52 overflow-auto whitespace-pre-wrap break-all">{step.stdout}</pre>}
                    {step.stderr && <pre className="max-h-52 overflow-auto whitespace-pre-wrap break-all">{step.stderr}</pre>}
                  </details>
                )}
                {t.branch && (
                  <span className="flex shrink-0 items-center gap-1 font-mono text-fg-3">
                    <GitBranch className="size-3" />
                    {t.branch}
                  </span>
                )}
              </div>
              )
            })}
          </div>
        </div>
      ))}
    </div>
  )
}