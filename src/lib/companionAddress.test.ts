import { expect, test } from 'vitest'
import { classifyCompanionAddress, companionPairingUrl } from './companionAddress'

test.each([
  'http://127.0.0.1:7800',
  'http://127.0.0.2:7800',
  'http://[::1]:7800',
])('%s is accepted for same-machine testing', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'loopback', baseUrl: url })
})

test.each([
  'https://host.tailnet.ts.net',
  'https://host.tailnet.ts.net:8443',
])('%s is accepted as a Tailscale Serve address', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'tailscale', baseUrl: url })
})

test.each([
  'http://10.1.2.3:7800',
  'http://172.16.0.1',
  'http://172.31.255.255',
  'http://192.168.1.2',
  'https://192.168.1.2',
  'http://100.64.0.1',
  'http://100.127.255.255',
  'http://169.254.1.2',
  'http://[fd00::2]',
  'http://[fd7a:115c:a1e0::1]',
  'http://[fe80::1]',
  'https://[febf::1]',
  'http://[fc00::2]',
  'https://[fcff::2]',
  'http://172.15.255.255',
  'http://172.32.0.1',
  'http://100.63.255.255',
  'http://100.128.0.1',
  'https://host.tailnet.ts.net.example.org',
  'https://host.tailnet.ts.net.',
  'https://-host.tailnet.ts.net',
  'https://ts.net',
  'http://host.tailnet.ts.net',
  'http://localhost.example.org',
  'http://localhost:7800',
  'https://localhost:7800',
  'http://[2001:db8::1]',
  'https://example.org',
])('%s is neither an HTTPS Tailscale Serve address nor an HTTP loopback address', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'unsupported' })
})

test.each([
  'host.tailnet.ts.net', 'ftp://192.168.1.1', 'https:///192.168.1.1',
  'https://user:secret@example.org', 'https://@example.org',
  'https://example.org/?', 'https://example.org/?a=1', 'https://example.org/#pair=OLD',
  'https://host.tailnet.ts.net/companion/',
])('rejects invalid companion address %s', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'invalid' })
})

test.each(['', '/', '/phone', '/phone/'])('normalizes the Tailscale Serve base with path %j', (path) => {
  const address = classifyCompanionAddress(` https://Host.Tailnet.ts.net:443${path} `)
  expect(address).toEqual({
    kind: 'tailscale', baseUrl: 'https://host.tailnet.ts.net',
  })
})

test('targets /phone and keeps the pairing code in the fragment', () => {
  const url = new URL(companionPairingUrl('https://host.tailnet.ts.net', 'AB12&CD34'))
  expect(url.pathname).toBe('/phone')
  expect(url.search).toBe('')
  expect(url.hash).toBe('#pair=AB12%26CD34')
  expect(classifyCompanionAddress('  ')).toEqual({ kind: 'empty' })
})
