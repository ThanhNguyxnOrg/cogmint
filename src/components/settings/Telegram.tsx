import { useCallback, useEffect, useState } from 'react'
import { Send, Save } from 'lucide-react'
import type { TelegramSettings } from '../../types/ipc'
import { getTelegramSettings, saveTelegramSettings } from '../../lib/tauri'
import { Btn } from '../ui/Primitives'
import { TestReplyButton, useTestReply } from './TestReplyButton'
import { RecurringTemplates } from './RecurringTemplates'

function blank(): TelegramSettings {
  return { botToken: '', secretToken: '', allowedChats: [], enabled: false }
}

/**
 * Telegram as a work source: a message to the bot becomes a job, the answer
 * goes back into the same chat.
 *
 * Telegram's scheme is a plain secret-token header (`X-Telegram-Bot-Api-Secret-
 * Token`, set with setWebhook's secret_token) — no HMAC, so the body is not
 * bound and a captured request would replay. The honest answer is the update id,
 * which Telegram makes strictly increasing per bot: it is the dedup key, and a
 * replay is a no-op the route reports rather than hides.
 */
export function Telegram() {
  const [settings, setSettings] = useState<TelegramSettings>(blank)
  const [chatsText, setChatsText] = useState('')
  const [notice, setNotice] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [savedDestinations, setSavedDestinations] = useState<string[]>([])
  const testReply = useTestReply('telegram')

  const refresh = useCallback(async () => {
    try {
      const loaded = await getTelegramSettings()
      setSettings(loaded)
      setSavedDestinations(loaded.enabled && loaded.botToken.trim() && /^[A-Za-z0-9_-]{32,256}$/.test(loaded.secretToken)
        ? loaded.allowedChats.map(String) : [])
      setChatsText(loaded.allowedChats.join(', '))
    } catch {
      setSettings(blank())
      setSavedDestinations([])
    }
  }, [])

  useEffect(() => {
    void refresh()
  }, [refresh])

  const save = async () => {
    testReply.clear()
    const secretToken = settings.secretToken.trim()
    if ((settings.enabled || secretToken) && !/^[A-Za-z0-9_-]{32,256}$/.test(secretToken)) {
      setNotice('Telegram’s secret token must be 32–256 characters using A–Z, a–z, 0–9, _ or -.')
      return
    }
    setBusy(true)
    setNotice(null)
    try {
      const next: TelegramSettings = {
        ...settings,
        secretToken,
        allowedChats: chatsText
          .split(',')
          .map((c) => Number(c.trim()))
          .filter((c) => Number.isFinite(c) && c !== 0),
      }
      await saveTelegramSettings(next)
      setSettings(next)
      setNotice('Saved. Telegram will answer 200 to anything it signed.')
      await refresh()
    } catch (e) {
      setNotice(String(e))
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between">
        <span className="flex items-center gap-1.5 text-[11px] font-semibold text-fg">
          <Send className="size-3.5" /> Telegram — a message to the bot becomes a job
        </span>
        <Btn variant="ghost" onClick={refresh}>
          Reload
        </Btn>
      </div>

      <p className="text-[10px] leading-relaxed text-fg-2">
        Register the webhook with a secret token and your machine's address:
        <span className="font-mono"> setWebhook(url=https://YOUR-HOST/telegram/updates, secret_token=…)</span>.
        Forward the HTTPS endpoint to the local listener (by default{' '}
        <span className="font-mono">127.0.0.1:7808</span>). Updates are deduplicated by update id.
        Plan jobs from received deliveries in Settings → Webhooks.
      </p>

      <div className="grid grid-cols-2 gap-2">
        <label className="block space-y-1">
          <span className="text-[10px] uppercase tracking-wide text-fg-2">Bot token</span>
          <input
            type="password"
            value={settings.botToken}
            onChange={(e) => {
              testReply.clear()
              setSettings({ ...settings, botToken: e.target.value })
            }}
            placeholder="123456:ABC-DEF…"
            className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
          />
        </label>
        <label className="block space-y-1">
          <span className="text-[10px] uppercase tracking-wide text-fg-2">Secret token</span>
          <input
            value={settings.secretToken}
            onChange={(e) => {
              testReply.clear()
              setSettings({ ...settings, secretToken: e.target.value })
            }}
            placeholder="32–256 chars A-Z a-z 0-9 _ -"
            className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
          />
        </label>
      </div>

      <label className="block space-y-1">
        <span className="text-[10px] uppercase tracking-wide text-fg-2">
          Allowed chat ids (comma separated)
        </span>
        <input
          value={chatsText}
          onChange={(e) => setChatsText(e.target.value)}
          placeholder="123456789, -1001234567890"
          className="w-full rounded border border-line bg-surface px-2 py-1.5 font-mono text-[11px] text-fg"
        />
      </label>

      <label className="flex items-center gap-2 text-[11px] font-medium text-fg">
        <input
          type="checkbox"
          checked={settings.enabled}
          onChange={(e) => setSettings({ ...settings, enabled: e.target.checked })}
        />
        Enable the endpoint (needs a bot token, a secret token and a chat)
      </label>

      <div className="flex items-center gap-1.5">
        <Btn variant="primary" onClick={save} disabled={busy}>
          <Save className="size-3" /> {busy ? 'Saving…' : 'Save'}
        </Btn>
      </div>

      {notice && <div className="text-[10px] text-fg-2">{notice}</div>}
      <TestReplyButton reply={testReply} disabled={busy} />
      {savedDestinations.length > 0 && <RecurringTemplates connector="telegram" destinations={savedDestinations} />}
    </div>
  )
}