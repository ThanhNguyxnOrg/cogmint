import { useEffect, useMemo, useState } from 'react'
import { Plus, Save, Trash2 } from 'lucide-react'
import type { HarnessSpec, SessionPresetRecord } from '../../types/ipc'
import { emptyPreset, usePresetsStore } from '../../stores/usePresetsStore'
import { Btn } from '../ui/Primitives'

interface PresetsPanelProps {
  harnesses: HarnessSpec[]
}

/**
 * Manage JetBrains-Air-style session presets: a named launch recipe
 * (harness + args + injected instructions + worktree mode).
 */
export function PresetsPanel({ harnesses }: PresetsPanelProps) {
  const { presets, loaded, loadError, refresh, save, remove } = usePresetsStore()
  const [draft, setDraft] = useState<SessionPresetRecord | null>(null)
  const [extraArgsRaw, setExtraArgsRaw] = useState('')
  const [saving, setSaving] = useState(false)
  const [deletingId, setDeletingId] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)

  useEffect(() => {
    if (!loaded) void refresh()
  }, [loaded, refresh])

  const selectable = useMemo(() => harnesses.filter((h) => h.enabled), [harnesses])
  const unavailableHarnessId = draft?.harnessId && !selectable.some((h) => h.id === draft.harnessId)
    ? draft.harnessId
    : null

  const startNew = () => {
    const base = emptyPreset()
    base.harnessId = selectable[0]?.id ?? ''
    setDraft(base)
    setExtraArgsRaw('')
    setNotice(null)
  }

  const startEdit = (preset: SessionPresetRecord) => {
    setDraft({ ...preset })
    setExtraArgsRaw(preset.customArgs.join(' '))
    setNotice(null)
  }

  const onSave = async () => {
    if (!draft || deletingId === draft.id) return
    const name = draft.name.trim()
    if (!name || !draft.harnessId) {
      setNotice('Name and harness are required.')
      return
    }
    setSaving(true)
    try {
      const customArgs = extraArgsRaw === draft.customArgs.join(' ')
        ? draft.customArgs
        : extraArgsRaw.trim().split(/\s+/).filter(Boolean)
      await save({ ...draft, name, customArgs })
      setDraft(null)
      setNotice(`Saved "${name}".`)
    } catch (err) {
      setNotice(err instanceof Error ? err.message : String(err))
    } finally {
      setSaving(false)
    }
  }

  const onDelete = async (preset: SessionPresetRecord) => {
    setDeletingId(preset.id)
    try {
      await remove(preset.id)
      setDraft((current) => current?.id === preset.id ? null : current)
      setNotice(`Deleted "${preset.name}".`)
    } catch (err) {
      setNotice(err instanceof Error ? err.message : String(err))
    } finally {
      setDeletingId(null)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="text-[11px] font-semibold text-fg">
          Session Presets
        </span>
        <Btn variant="ghost" onClick={startNew}>
          <Plus size={12} /> New preset
        </Btn>
      </div>

      {loadError && <div className="text-[11px] text-danger">{loadError}</div>}
      {notice && <div className="text-[11px] text-fg-2">{notice}</div>}

      {/* Existing presets */}
      <div className="space-y-1.5">
        {presets.length === 0 && !draft && (
          <div className="rounded-md border border-line bg-sunken/60 p-3 text-[11px] text-fg-2">
            No presets yet. Save a harness and its options here. Launching from a
            saved preset isn't available yet.
          </div>
        )}
        {presets.map((p) => (
          <div
            key={p.id}
            className="flex items-center justify-between rounded-md border border-line bg-sunken/60 px-2.5 py-2"
          >
            <div className="min-w-0">
              <div className="flex items-center gap-1.5">
                <span
                  className="inline-block h-2 w-2 rounded-full"
                  style={{ background: p.accentColor || '#64748B' }}
                />
                <span className="truncate text-[11px] font-medium text-fg">{p.name}</span>
              </div>
              <div className="truncate text-[10px] text-fg-2">
                {p.harnessId}
                {p.customArgs.length > 0 && ` · ${p.customArgs.join(' ')}`}
                {p.worktreeMode === 'worktree' && ' · worktree'}
                {p.instructions && ' · +instructions'}
              </div>
            </div>
            <div className="flex items-center gap-1">
              <Btn variant="ghost" onClick={() => startEdit(p)}>
                Edit
              </Btn>
              <Btn
                variant="ghost"
                aria-label={`Delete ${p.name}`}
                disabled={saving || deletingId !== null}
                onClick={() => void onDelete(p)}
              >
                <Trash2 size={12} />
              </Btn>
            </div>
          </div>
        ))}
      </div>

      {/* Editor */}
      {draft && (
        <div className="space-y-2.5 rounded-md border border-line bg-sunken/80 p-3">
          <div className="flex items-center justify-between">
            <span className="text-[11px] font-semibold text-fg">
              {draft.id ? `Edit preset (${draft.id.slice(0, 8)})` : 'New preset'}
            </span>
          </div>

          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">Name</span>
            <input
              value={draft.name}
              onChange={(e) => setDraft({ ...draft, name: e.target.value })}
              placeholder="Deep review with fresh worktree"
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            />
          </label>

          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">Harness</span>
            <select
              value={draft.harnessId}
              onChange={(e) => setDraft({ ...draft, harnessId: e.target.value })}
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            >
              {!draft.harnessId && <option value="" disabled>Select a harness</option>}
              {unavailableHarnessId && (
                <option value={unavailableHarnessId}>
                  {harnesses.find((h) => h.id === unavailableHarnessId)?.name ?? unavailableHarnessId} (unavailable)
                </option>
              )}
              {selectable.map((h) => (
                <option key={h.id} value={h.id}>
                  {h.name} ({h.command})
                </option>
              ))}
            </select>
          </label>

          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">
              Extra args (space separated)
            </span>
            <input
              value={extraArgsRaw}
              onChange={(e) => setExtraArgsRaw(e.target.value)}
              placeholder="--model opus --verbose"
              className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
            />
          </label>

          <label className="block space-y-1">
            <span className="text-[10px] uppercase tracking-wide text-fg-2">
              Preset instructions
            </span>
            <textarea
              value={draft.instructions}
              onChange={(e) => setDraft({ ...draft, instructions: e.target.value })}
              rows={3}
              placeholder="Review every diff line before finishing. Run tests first."
              className="w-full rounded border border-line bg-surface px-2 py-1.5 text-[11px] text-fg"
            />
          </label>

          <label className="flex items-center gap-2 text-[11px] text-fg">
            <input
              type="checkbox"
              checked={draft.worktreeMode === 'worktree'}
              onChange={(e) =>
                setDraft({ ...draft, worktreeMode: e.target.checked ? 'worktree' : 'none' })
              }
            />
            Prefer a fresh Git worktree
          </label>

          <div className="flex items-center gap-1.5">
            <Btn variant="primary" onClick={onSave} disabled={saving || deletingId === draft.id}>
              <Save size={12} /> {saving ? 'Saving…' : 'Save preset'}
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