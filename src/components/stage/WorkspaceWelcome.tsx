import { ArrowUpRight, FolderOpen, GitBranch, Layers3, ShieldCheck, Terminal } from 'lucide-react'
import { Btn, Kbd, LogoMark } from '../ui/Primitives'
import { HarnessLogo } from '../ui/HarnessLogo'

const STEPS = [
  { icon: FolderOpen, title: 'Open your project', detail: 'Start with a Git repository or any local folder.' },
  { icon: GitBranch, title: 'Give each idea a branch', detail: 'Use isolated worktrees to keep changes separate.' },
  { icon: Terminal, title: 'Run agents side by side', detail: 'Bring your CLI tools. Keep every terminal in view.' },
]

export function WorkspaceWelcome({ onAddProject }: { onAddProject: () => void }) {
  return (
    <section aria-label="Get started" className="flex min-h-0 min-w-0 flex-1 flex-col overflow-y-auto bg-canvas">
      <div className="panel-heading gap-3 text-xs">
        <span className="flex items-center gap-2 text-fg-2"><Layers3 className="size-3.5" /> Workspace</span>
        <span className="font-mono text-[10px] text-fg-3">GET STARTED</span>
      </div>
      <div className="m-auto w-full max-w-5xl px-6 py-12 lg:px-14">
        <div className="grid items-center gap-12 xl:grid-cols-[1.15fr_1fr] xl:gap-16">
          <div>
            <div className="mb-7 inline-flex size-14 items-center justify-center rounded-2xl border border-line-strong bg-raised shadow-lg shadow-black/10"><LogoMark size={34} /></div>
            <p className="mb-3 text-[10px] font-medium tracking-[0.18em] text-mint uppercase">Local-first. Multi-agent.</p>
            <h1 className="max-w-md text-3xl leading-[1.15] font-semibold tracking-[-0.04em] text-fg lg:text-[40px]">Your agent<br />workspace.</h1>
            <p className="mt-5 max-w-sm text-[13px] leading-6 text-fg-2">Run coding agents in parallel, review their changes, and keep your projects on your machine.</p>
            <Btn variant="primary" className="mt-7 h-10 gap-3 px-4 text-xs" onClick={onAddProject}>
              <FolderOpen className="size-4" /> Add Project <ArrowUpRight className="size-3.5" />
            </Btn>
            <p className="mt-3 text-[11px] text-fg-3">A Git repository or local folder. No account needed.</p>
          </div>
          <ol className="divide-y divide-line rounded-xl border border-line bg-rail px-5">
            {STEPS.map(({ icon: Icon, title, detail }, index) => (
              <li key={title} className="flex gap-4 py-6">
                <span className="mt-0.5 font-mono text-[10px] text-fg-3">0{index + 1}</span>
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2 text-xs font-medium text-fg"><Icon className="size-3.5 text-mint" /><h2>{title}</h2></div>
                  <p className="mt-2 text-[11px] leading-5 text-fg-3">{detail}</p>
                </div>
              </li>
            ))}
          </ol>
        </div>
        <div className="mt-12 flex flex-wrap items-center justify-between gap-5 border-t border-line pt-5">
          <div className="flex items-center gap-3">
            <div className="flex items-center gap-2.5" aria-hidden="true">
              {['claude', 'codex', 'gemini', 'opencode'].map((id) => <HarnessLogo key={id} id={id} size={17} />)}
            </div>
            <span className="text-[10px] text-fg-3">Your tools, one place</span>
          </div>
          <span className="flex items-center gap-1.5 text-[10px] text-fg-3"><ShieldCheck className="size-3 text-mint" /> No telemetry</span>
        </div>
        <p className="mt-7 flex items-center gap-2 text-[10px] text-fg-3"><Kbd keys="⌘K" /> Search commands from anywhere</p>
      </div>
    </section>
  )
}
