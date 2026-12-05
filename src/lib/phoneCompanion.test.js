import { readFileSync } from 'node:fs'
import { JSDOM } from 'jsdom'
import { afterEach, expect, test, vi } from 'vitest'

const html = readFileSync('src-tauri/src/remote/phone.html', 'utf8')
const script = readFileSync('src-tauri/src/remote/phone.js', 'utf8')
const token = 'a'.repeat(64)
const storageKey = 'cogmint-phone-token'
let window

function boot(fetch, { hash = '', savedToken, badge } = {}) {
  const dom = new JSDOM(html, {
    url: 'https://host.tailnet.ts.net/phone' + hash,
    runScripts: 'outside-only',
    pretendToBeVisual: true,
  })
  window = dom.window
  window.fetch = fetch
  if (badge) window.navigator.setAppBadge = badge
  if (savedToken) window.localStorage.setItem(storageKey, savedToken)
  window.eval(script)
  return window.document
}

function reply(status, body = {}) {
  return { status, ok: status >= 200 && status < 300, json: async () => body }
}

afterEach(() => {
  window?.close()
  window = undefined
})

test('redeems the fragment code once, stores the token and clears the fragment', async () => {
  const fetch = vi.fn()
    .mockResolvedValueOnce(reply(200, { token }))
    .mockResolvedValueOnce(reply(200, { payload: { panes: [], scope: 'observer' } }))
  const document = boot(fetch, { hash: '#pair=ABCD2345' })
  await vi.waitFor(() => expect(document.getElementById('status').textContent).toBe('Connected · read only'))
  expect(window.location.hash).toBe('')
  expect(window.localStorage.getItem(storageKey)).toBe(token)
  expect(fetch).toHaveBeenCalledTimes(2)
  const [pairUrl, pairRequest] = fetch.mock.calls[0]
  expect(pairUrl).toBe('/remote/pair/redeem')
  expect(pairRequest.method).toBe('POST')
  expect(JSON.parse(pairRequest.body)).toEqual({ code: 'ABCD2345', label: 'Phone companion' })
  const [actionUrl, actionRequest] = fetch.mock.calls[1]
  expect(actionUrl).toBe('/remote/action')
  expect(actionRequest.headers.Authorization).toBe('Bearer ' + token)
})

test('shows how to recover from a used or expired QR and clears the fragment', async () => {
  const fetch = vi.fn().mockResolvedValue(reply(401))
  const document = boot(fetch, { hash: '#pair=ABCD2345' })
  await vi.waitFor(() => expect(document.getElementById('status').textContent).toMatch(/expired or was already used/))
  expect(window.location.hash).toBe('')
  expect(window.localStorage.getItem(storageKey)).toBeNull()
  expect(document.getElementById('token-form').hidden).toBe(false)
  expect(fetch).toHaveBeenCalledTimes(1)
})

test('groups distinct worktrees, puts waiting panes first and opens the selected pane', async () => {
  const panes = [
    { paneId: 'a', title: 'Working', cwd: '/other/shared', state: 'running' },
    { paneId: 'b', title: 'Another', cwd: '/repo/shared', state: 'running' },
    { paneId: 'c', title: 'Waiting', cwd: '/repo/shared/', state: 'needs_attention' },
  ]
  const badge = vi.fn().mockResolvedValue()
  const fetch = vi.fn(async (_, { body }) => {
    const { action } = JSON.parse(body)
    return reply(200, { payload: action.kind === 'list_panes'
      ? { panes, scope: 'control' }
      : { text: 'Output from ' + action.pane_id, nextOffset: 20, truncated: false } })
  })
  const document = boot(fetch, { savedToken: token, badge })
  const output = document.getElementById('output')
  await vi.waitFor(() => expect(output.textContent).toBe('Output from a'))
  const worktrees = [...document.querySelectorAll('#worktrees section')]
  expect(worktrees.map((group) => group.querySelector('p').textContent)).toEqual(['/repo/shared', '/other/shared'])
  expect(worktrees.map((group) => group.querySelector('h3').textContent)).toEqual([
    'shared · 2 · 1 waiting',
    'shared · 1 · 0 waiting',
  ])
  const buttons = [...worktrees[0].querySelectorAll('button')]
  expect(buttons.map((button) => button.textContent)).toEqual(['Waiting · needs input', 'Another'])
  expect(document.getElementById('attention-count').textContent).toBe('1')
  expect(document.title).toBe('(1) Cogmint · Phone')
  expect(badge).toHaveBeenCalledWith(1)
  buttons[0].click()
  expect(buttons[0].getAttribute('aria-current')).toBe('true')
  expect(document.getElementById('panes').value).toBe('c')
  await vi.waitFor(() => expect(output.textContent).toBe('Output from c'))

  const draft = document.getElementById('text')
  draft.value = 'Work in progress'
  buttons[0].click()
  expect(draft.value).toBe('Work in progress')
  expect(output.textContent).toBe('Output from c')
})

test.each([401, 403])('retries offline connections and clears a device rejected with %s', async (status) => {
  const fetch = vi.fn()
    .mockImplementationOnce(async () => { throw new window.TypeError('Offline') })
    .mockResolvedValueOnce(reply(200, { payload: { panes: [], scope: 'observer' } }))
    .mockResolvedValueOnce(reply(status))
  const document = boot(fetch, { savedToken: token })
  const banner = document.getElementById('offline')
  await vi.waitFor(() => expect(banner.hidden).toBe(false))
  expect(window.localStorage.getItem(storageKey)).toBe(token)
  document.getElementById('retry').click()
  await vi.waitFor(() => expect(banner.hidden).toBe(true))
  window.dispatchEvent(new window.Event('focus'))
  await vi.waitFor(() => expect(document.getElementById('status').textContent).toMatch(/device was revoked/))
  expect(window.localStorage.getItem(storageKey)).toBeNull()
  expect(document.getElementById('inbox').hidden).toBe(true)
  expect(document.getElementById('token-form').hidden).toBe(false)
})

test('a draft that requires re-pairing preserves the existing read session', async () => {
  const panes = [{ paneId: 'a', title: 'Working', cwd: '/repo', state: 'running' }]
  const fetch = vi.fn()
    .mockResolvedValueOnce(reply(200, { payload: { panes, scope: 'control' } }))
    .mockResolvedValueOnce(reply(200, { payload: { text: 'Output', nextOffset: 6, truncated: false } }))
    .mockResolvedValueOnce(reply(403, { reason: 'repair_required' }))
  const document = boot(fetch, { savedToken: token })
  await vi.waitFor(() => expect(document.getElementById('output').textContent).toBe('Output'))

  document.querySelector('[data-key="enter"]').click()
  await vi.waitFor(() => expect(document.getElementById('input-status').textContent).toMatch(/Re-pair this phone/))
  expect(window.localStorage.getItem(storageKey)).toBe(token)
  expect(document.getElementById('console').hidden).toBe(false)
})
