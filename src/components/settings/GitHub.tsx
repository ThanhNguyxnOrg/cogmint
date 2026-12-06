import { useCallback, useEffect, useState } from 'react'
import { Github, Save } from 'lucide-react'
import type { GitHubSettings } from '../../types/ipc'
import { getGitHubSettings, saveGitHubSettings } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'
import { RecurringTemplates } from './RecurringTemplates'
import { TestReplyButton, useTestReply } from './TestReplyButton'

function blank(): GitHubSettings {
  return {
    webhookSecret: '',
    token: '',
    appId: '',
    appPrivateKeyConfigured: false,
    botLogin: '',
    allowedRepos: [],
    command: '/cogmint',
    issueAssigned: true,
    issueCommand: true,
    pullRequestReview: true,
    enabled: false,
  }
}

/**
 * GitHub as a work source: an issue assigned to the bot (or a `/cogmint`
 * comment) becomes a job, and the answer is posted back into that thread.
 *
 * Deliveries are verified with GitHub's own scheme — `X-Hub-Signature-256`,
 * `sha256=` plus the hex HMAC-SHA256 of the raw body — before anything is
 * parsed, and redeliveries are dropped by the delivery id GitHub supplies.
 */
export function GitHub() {
  const [settings, setSettings] = useState<GitHubSettings>(blank)
  const [appPrivateKey, setAppPrivateKey] = useState('')
  const [reposText, setReposText] = useState('')
  const [savedRepos, setSavedRepos] = useState<string[] | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const testReply = useTestReply('github')

  const refresh = useCallback(async () => {
    setAppPrivateKey('')
    try {
      const loaded = await getGitHubSettings()
      setSettings(loaded)
      setReposText(loaded.allowedRepos.join(', '))
      setSavedRepos(loaded.enabled ? loaded.allowedRepos : null)
    } catch {
      setSettings(blank())
      setSavedRepos(null)
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const save = async () => {
    testReply.clear()
    setBusy(true)
    setNotice(null)
    try {
      const next: GitHubSettings = {
        ...settings,
        allowedRepos: reposText
          .split(',')
          .map((r) => r.trim())
          .filter(Boolean),
      }
      await saveGitHubSettings({ ...next, appPrivateKey })
      setSettings(next)
      setNotice('Saved. GitHub will answer 200 to anything it signed.')
      await refresh()
    } catch (err) {
      setNotice(err && typeof err === 'object' && 'message' in err ? String(err.message) : String(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Github className="size-3.5" /> GitHub — verified deliveries for job planning
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Reload
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Point your repository webhook at{' '}
        <span className="font-mono">https://YOUR-HOST/github/events</span> with content type{' '}
        <span className="font-mono">application/json</span> and the same secret you set here. Each
        delivery is verified with <span className="font-mono">X-Hub-Signature-256</span> before it is
        parsed, and a redelivery is dropped by the delivery id. Forward the HTTPS endpoint to the
        local listener (by default <span className="font-mono">127.0.0.1:7808</span>). Plan jobs from
        received deliveries in Settings → Webhooks.
      </p>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Webhook secret</span>
        <input
          value={settings.webhookSecret}
          onChange={(e) => {
            testReply.clear()
            setSettings({ ...settings, webhookSecret: e.target.value })
          }}
          placeholder="It's a Secret to Everybody"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Reply token (Issues or Pull requests: write)</span>
        <input
          type="password"
          autoComplete="off"
          value={settings.token ?? ''}
          onChange={(e) => {
            testReply.clear()
            setSettings({ ...settings, token: e.target.value })
          }}
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>
      <fieldset className="space-y-2 rounded-md border border-line p-2.5" disabled={busy}>
        <legend className="px-1 text-[11px] font-semibold text-fg">GitHub App authentication</legend>
        <p className="text-[10px] leading-relaxed text-fg-2">
          Install the app on the allowed repos and point its webhook at the endpoint above.
          Grant Checks write permission for check runs and Issues or Pull requests write permission
          for replies. Leave the App ID blank to use personal access token authentication instead.
        </p>
        <label className="block space-y-1">
          <span className="text-[10px] uppercase tracking-wide text-fg-2">App ID</span>
          <input
            value={settings.appId}
            inputMode="numeric"
            onChange={(e) => {
              testReply.clear()
              setSettings({ ...settings, appId: e.target.value })
            }}
            className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
          />
        </label>
        <label className="block space-y-1">
          <span className="text-[10px] uppercase tracking-wide text-fg-2">App private key (PEM)</span>
          <textarea
            value={appPrivateKey}
            onChange={(e) => {
              testReply.clear()
              setAppPrivateKey(e.target.value)
            }}
            autoComplete="off"
            spellCheck={false}
            rows={3}
            placeholder={settings.appPrivateKeyConfigured
              ? 'Private key saved — paste a new one to replace'
              : 'Paste the App private key PEM'}
            className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
          />
        </label>
      </fieldset>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">Access token (optional, for replies without a GitHub App)</span>
        <input
          type="password"
          value={settings.token ?? ''}
          onChange={(e) => setSettings({ ...settings, token: e.target.value })}
          placeholder="github_pat_…"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <div className="grid grid-cols-2 gap-2">
        <label className="block space-y-1">
          <span className="text-[10px] uppercase tracking-wide text-fg-2">Bot login</span>
          <input
            value={settings.botLogin}
            onChange={(e) => setSettings({ ...settings, botLogin: e.target.value })}
            placeholder="cogmint[bot]"
            className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
          />
        </label>
        <label className="block space-y-1">
          <span className="text-[10px] uppercase tracking-wide text-fg-2">Comment command</span>
          <input
            value={settings.command}
            onChange={(e) => setSettings({ ...settings, command: e.target.value })}
            placeholder="/cogmint"
            className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
          />
        </label>
      </div>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">
          Allowed repos (owner/name, comma separated)
        </span>
        <input
          value={reposText}
          onChange={(e) => setReposText(e.target.value)}
          placeholder="octocat/hello-world, my-org/my-repo"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <div className="space-y-1.5">
        {(
          [
            ['issueAssigned', 'An issue is assigned to the bot login'],
            ['issueCommand', 'A comment leads with the command above'],
            ['pullRequestReview', 'A pull request is opened or updated (review only)'],
          ] as const
        ).map(([key, label]) => (
          <label key={key} className="flex items-center gap-2 text-[11px] text-fg">
            <input
              type="checkbox"
              checked={settings[key]}
              onChange={(e) => setSettings({ ...settings, [key]: e.target.checked })}
            />
            {label}
          </label>
        ))}
        <label className="flex items-center gap-2 text-[11px] font-medium text-fg">
          <input
            type="checkbox"
            checked={settings.enabled}
            onChange={(e) => setSettings({ ...settings, enabled: e.target.checked })}
          />
          Enable the endpoint (needs a secret, the bot login and a repo)
        </label>
      </div>

      <Btn variant="primary" onClick={save} disabled={busy}>
        <Save className="size-3" /> {busy ? 'Saving…' : 'Save'}
      </Btn>

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}
      <TestReplyButton reply={testReply} disabled={busy} />
      {savedRepos && <RecurringTemplates destinations={savedRepos} />}
    </div>
  )
}