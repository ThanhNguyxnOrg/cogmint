import { useEffect, useRef, useState } from 'react'
import {
  canUsePlugin,
  installPlugin,
  listPlugins,
  loadPluginCatalog,
  reviewDevPlugin,
  reviewPlugin,
  setPluginEnabled,
  setPluginGrants,
  uninstallPlugin,
  type CatalogEntry,
  type InstalledPlugin,
  type PluginReview,
} from '../../lib/plugins'
import { pickDirectoryDialog } from '../../lib/tauri'
import { usePluginActivationAllowed, usePluginsStore } from '../../stores/usePluginsStore'
import { Btn } from '../ui/Primitives'

const FIELD = 'w-full rounded-md border border-line-strong bg-sunken px-3 py-2 text-fg'
type PermissionSheetModel =
  | { mode: 'install'; plugin: PluginReview }
  | { mode: 'manage'; plugin: InstalledPlugin }

function message(error: unknown): string {
  return error && typeof error === 'object' && 'message' in error
    ? String(error.message)
    : String(error)
}

function PermissionSheet({ sheet, onCancel, onAccept }: {
  sheet: PermissionSheetModel
  onCancel: () => void
  onAccept: (grants: string[]) => void
}) {
  const { manifest, dev, permission_sheet: requests } = sheet.plugin
  const [grants, setGrants] = useState(() =>
    sheet.mode === 'install'
      ? requests.filter((request) => request.default_granted).map((request) => request.permission)
      : sheet.plugin.grants,
  )
  const dialogRef = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const dialog = dialogRef.current
    dialog?.showModal()
    return () => { if (dialog?.open) dialog.close() }
  }, [])

  return (
    <dialog
      ref={dialogRef}
      aria-labelledby="plugin-review-title"
      onCancel={(event) => { event.preventDefault(); onCancel() }}
      className="fixed inset-0 m-auto max-h-[85vh] w-[min(28rem,90vw)] overflow-auto rounded-xl border border-[#475569] bg-[#101416] p-5 text-[#edf2ef] shadow-2xl backdrop:bg-black/70"
    >
      <h3 id="plugin-review-title" className="text-base font-semibold">{sheet.mode === 'install' ? 'Review plugin permissions' : 'Manage plugin permissions'}</h3>
      <p className="mt-3 break-words font-semibold"><bdi>{manifest.name}</bdi> · v{manifest.version}</p>
      <p className="break-all text-[#b8c5bf]">{manifest.id} · {manifest.kind}</p>
      {dev && <p className="mt-2 text-[#b8c5bf]">Local development package (no catalog checksum).</p>}
      {manifest.authors.length > 0 && <p className="mt-1 break-words">By <bdi>{manifest.authors.join(', ')}</bdi></p>}
      {manifest.description && <p className="mt-2 break-words"><bdi>{manifest.description}</bdi></p>}
      <p className="mt-4 font-semibold">Requested permissions</p>
      <ul className="mt-1 space-y-1">
        {requests.map(({ permission, label, review_required: reviewRequired }) => (
          <li key={permission}>
            <label className="flex items-start gap-2">
              <input type="checkbox" className="mt-0.5 focus-visible:outline-white" checked={grants.includes(permission)} onChange={(event) => {
                const checked = event.target.checked
                setGrants((current) => checked ? [...current, permission] : current.filter((grant) => grant !== permission))
              }} />
              <span>
                {label} <code>({permission})</code>
                {reviewRequired && <span className="block text-[#b8c5bf]">Requires human review of this exact release</span>}
              </span>
            </label>
          </li>
        ))}
      </ul>
      <p className="mt-3 text-[#b8c5bf]">Only checked permissions are granted. In v1, plugins cannot run commands or access your files or the network.</p>
      <div className="mt-5 flex justify-end gap-2">
        <button type="button" autoFocus onClick={onCancel} className="rounded-md border border-[#64748b] px-3 py-2 focus-visible:outline-white">
          Cancel
        </button>
        <button type="button" onClick={() => onAccept(grants)} className="rounded-md bg-[#245dcc] px-3 py-2 font-semibold text-white focus-visible:outline-white">
          {sheet.mode === 'install' ? 'Accept & install' : 'Save permissions'}
        </button>
      </div>
    </dialog>
  )
}

function Preview({ label, format }: { label: string; format: 'text' | 'json' }) {
  const [input, setInput] = useState('')
  const [output, setOutput] = useState<string | null>(null)
  const [error, setError] = useState(false)

  function renderPreview() {
    try {
      if (format === 'json') JSON.parse(input)
      setError(false)
      setOutput(input)
    } catch {
      setOutput(null)
      setError(true)
    }
  }

  return (
    <section aria-label="Plugin preview" className="space-y-2 rounded-lg border border-line p-3">
      <h3 className="font-semibold break-words" dir="auto">{label}</h3>
      <label htmlFor="plugin-preview-input" className="block text-fg-2">Paste {format === 'json' ? 'JSON' : 'text'} to preview</label>
      <textarea
        id="plugin-preview-input"
        className={FIELD}
        rows={4}
        maxLength={16_384}
        value={input}
        onChange={(event) => { setInput(event.target.value); setOutput(null); setError(false) }}
      />
      <Btn onClick={renderPreview} disabled={!input}>Render preview</Btn>
      {error && <p role="alert" className="text-fail">Enter valid JSON.</p>}
      {output !== null && (
        <pre className="selectable max-h-48 overflow-auto whitespace-pre-wrap break-all rounded bg-sunken p-3 text-fg">{output}</pre>
      )}
    </section>
  )
}

export function PluginsPanel() {
  const activationAllowed = usePluginActivationAllowed()
  const { catalogSource, themeId, installed, setCatalogSource, setThemeId, setInstalled, updatePlugin } = usePluginsStore()
  const [sourceInput, setSourceInput] = useState(catalogSource)
  const [catalog, setCatalog] = useState<CatalogEntry[]>([])
  const [sheet, setSheet] = useState<PermissionSheetModel | null>(null)
  const [previewId, setPreviewId] = useState<string | null>(null)
  const [loading, setLoading] = useState(true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [catalogError, setCatalogError] = useState<string | null>(null)

  useEffect(() => {
    let current = true
    const initial = usePluginsStore.getState().catalogSource
    void Promise.allSettled([listPlugins(), loadPluginCatalog(initial)]).then(([plugins, entries]) => {
      if (!current) return
      if (plugins.status === 'fulfilled') setInstalled(plugins.value)
      else setError(message(plugins.reason))
      if (entries.status === 'fulfilled') setCatalog(entries.value)
      else setCatalogError(message(entries.reason))
      setLoading(false)
    })
    return () => { current = false }
  }, [setInstalled])

  async function run(action: () => Promise<void>) {
    setBusy(true)
    setError(null)
    try {
      await action()
    } catch (err) {
      setError(message(err))
    } finally {
      setBusy(false)
    }
  }

  const preview = installed.find((plugin) => plugin.manifest.id === previewId && canUsePlugin(plugin, 'ui:preview'))?.contribution
  const disabled = loading || busy || sheet !== null

  return (
    <div className="space-y-5">
      <form className="space-y-2" onSubmit={(event) => {
        event.preventDefault()
        const source = sourceInput.trim()
        void run(async () => {
          setCatalogError(null)
          const entries = await loadPluginCatalog(source)
          setCatalogSource(source)
          setSourceInput(source)
          setCatalog(entries)
        })
      }}>
        <label htmlFor="plugin-catalog-source" className="block font-semibold">Catalog source</label>
        <p className="text-fg-2">Use a trusted HTTPS URL or absolute path to a catalog JSON file. Leave blank to use the bundled catalog.</p>
        <div className="flex gap-2">
          <input
            id="plugin-catalog-source"
            className={FIELD}
            value={sourceInput}
            onChange={(event) => setSourceInput(event.target.value)}
            disabled={disabled}
            placeholder="Bundled catalog"
          />
          <Btn type="submit" className="shrink-0" disabled={disabled}>Load catalog</Btn>
        </div>
      </form>
      {error && <p role="alert" className="break-words text-fail">{error}</p>}
      {loading && <p role="status" className="text-fg-2">Loading plugins…</p>}
      {busy && <p role="status" className="text-fg-2">Working…</p>}
      <section aria-label="Installed plugins" className="space-y-2">
        <div className="flex items-center justify-between gap-2">
          <h3 className="font-semibold">Installed plugins</h3>
          <Btn disabled={disabled} onClick={() => void run(async () => {
            const directory = await pickDirectoryDialog()
            if (directory) setSheet({ mode: 'install', plugin: await reviewDevPlugin(directory) })
          })}>Install dev plugin</Btn>
        </div>
        {!activationAllowed && <p className="text-fg-2">Restricted Mode: trust this workspace to use plugin themes and previews.</p>}
        {!loading && installed.length === 0 && <p className="text-fg-2">No plugins installed.</p>}
        {installed.map((plugin) => {
          const { manifest, contribution, enabled, dev } = plugin
          const { id, name, version, kind } = manifest
          return (
            <div key={id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-line p-3">
              <div className="min-w-0">
                <p className="break-words font-semibold" dir="auto">{name}</p>
                <p className="text-fg-2">v{version} · {kind} · {enabled ? 'Enabled' : 'Disabled'}{dev && ' · Dev'}</p>
              </div>
              <div className="flex flex-wrap gap-2">
                {contribution.kind === 'theme' && canUsePlugin(plugin, 'ui:theme') && (
                  <Btn disabled={disabled || (!activationAllowed && themeId !== id)} onClick={() => setThemeId(themeId === id ? '' : id)}>
                    {themeId === id ? 'Use default theme' : 'Use theme'}
                  </Btn>
                )}
                {contribution.kind === 'previewer' && canUsePlugin(plugin, 'ui:preview') && (
                  <Btn disabled={disabled || !activationAllowed} onClick={() => setPreviewId(previewId === id ? null : id)}>
                    {previewId === id ? 'Close preview' : 'Open preview'}
                  </Btn>
                )}
                <Btn disabled={disabled} onClick={() => setSheet({ mode: 'manage', plugin })}>Permissions</Btn>
                <Btn disabled={disabled} onClick={() => void run(async () => {
                  updatePlugin(id, await setPluginEnabled(id, !enabled))
                  if (previewId === id) setPreviewId(null)
                })}>{enabled ? 'Disable' : 'Enable'}</Btn>
                <Btn variant="danger" disabled={disabled} onClick={() => void run(async () => {
                  await uninstallPlugin(id)
                  updatePlugin(id)
                  if (previewId === id) setPreviewId(null)
                })}>Uninstall</Btn>
              </div>
            </div>
          )
        })}
        {activationAllowed && preview?.kind === 'previewer' && <Preview key={previewId} label={preview.label} format={preview.format} />}
      </section>
      <section aria-label="Catalog plugins" className="space-y-2">
        <h3 className="font-semibold">Catalog</h3>
        {catalogError && <p role="alert" className="break-words text-fail">{catalogError}</p>}
        {!loading && !catalogError && catalog.length === 0 && <p className="text-fg-2">This catalog has no plugins.</p>}
        {catalog.map((entry) => {
          const current = installed.find((plugin) => plugin.manifest.id === entry.id)
          return (
            <div key={entry.id} className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-line p-3">
              <div className="min-w-0">
                <p className="break-words font-semibold"><bdi>{entry.name ?? entry.id}</bdi> <span className="font-normal text-fg-2">· v{entry.version}</span></p>
                {(entry.name || entry.author) && (
                  <p className="break-all text-fg-2">{entry.id}{entry.author && <> · by <bdi>{entry.author}</bdi></>}</p>
                )}
                {entry.description && <p className="break-words text-fg-2" dir="auto">{entry.description}</p>}
                {entry.repo && <p className="break-all text-fg-3">github.com/{entry.repo}</p>}
              </div>
              {current ? (
                <span className="text-fg-2">{current.manifest.version === entry.version ? 'Installed' : 'Uninstall the current version to replace it'}</span>
              ) : (
                <Btn variant="primary" disabled={disabled} onClick={() => void run(async () => {
                  setSheet({ mode: 'install', plugin: await reviewPlugin(catalogSource, entry) })
                })}>Review &amp; install</Btn>
              )}
            </div>
          )
        })}
      </section>
      {sheet && <PermissionSheet
        sheet={sheet}
        onCancel={() => setSheet(null)}
        onAccept={(grants) => {
          setSheet(null)
          void run(async () => {
            const { id } = sheet.plugin.manifest
            const plugin = sheet.mode === 'install'
              ? await installPlugin(sheet.plugin.token, grants)
              : await setPluginGrants(id, grants)
            updatePlugin(id, plugin)
            if (previewId === id && !canUsePlugin(plugin, 'ui:preview')) setPreviewId(null)
          })
        }}
      />}
    </div>
  )
}
