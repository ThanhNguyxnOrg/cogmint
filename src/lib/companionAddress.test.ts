import { expect, test } from 'vitest'
import { classifyCompanionAddress, companionPairingUrl } from './companionAddress'

test.each([
  'http://100.64.0.1',
  'http://100.127.255.255',
  'http://localhost:7800',
  'http://127.0.0.1',
  'http://[::1]',
  'http://host.tailnet.ts.net',
])('%s is a private companion address without an HTTP warning', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'private', baseUrl: url, warnInsecure: false })
})

test.each([
  'http://10.1.2.3:7800',
  'http://172.16.0.1',
  'http://172.31.255.255',
  'http://192.168.1.2',
  'http://169.254.1.2',
  'http://[fd00::2]',
  'http://[fd7a:115c:a1e0::1]',
])('%s is a private companion address but warns about HTTP', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'private', baseUrl: url, warnInsecure: true })
})

test.each([
  'http://[fe80::1]',
  'https://[febf::1]',
  'http://[fc00::2]',
  'https://[fcff::2]',
])('%s is outside the private IPv6 ranges the listener supports', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'unsupported-ipv6' })
})

test('does not warn for HTTPS on a private LAN address', () => {
  expect(classifyCompanionAddress('https://192.168.1.2')).toEqual({
    kind: 'private', baseUrl: 'https://192.168.1.2', warnInsecure: false,
  })
})

test.each([
  'http://172.15.255.255',
  'http://172.32.0.1',
  'http://100.63.255.255',
  'http://100.128.0.1',
  'http://host.tailnet.ts.net.example.org',
  'http://localhost.example.org',
  'http://[2001:db8::1]',
  'https://example.org',
])('%s is rejected as public', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'public' })
})

test.each([
  'host.tailnet.ts.net', 'ftp://192.168.1.1', 'https:///192.168.1.1',
  'https://user:secret@example.org', 'https://@example.org',
  'https://example.org/?', 'https://example.org/?a=1', 'https://example.org/#pair=OLD',
  'https://host.tailnet.ts.net/companion/',
])('rejects invalid companion address %s', (url) => {
  expect(classifyCompanionAddress(url)).toEqual({ kind: 'invalid' })
})

test.each(['', '/', '/phone', '/phone/'])('normalizes the private HTTPS base with path %j', (path) => {
  const address = classifyCompanionAddress(` https://Host.Tailnet.ts.net:443${path} `)
  expect(address).toEqual({
    kind: 'private', baseUrl: 'https://host.tailnet.ts.net', warnInsecure: false,
  })
})

test('targets /phone and keeps the pairing code in the fragment', () => {
  const url = new URL(companionPairingUrl('https://host.tailnet.ts.net', 'AB12&CD34'))
  expect(url.pathname).toBe('/phone')
  expect(url.search).toBe('')
  expect(url.hash).toBe('#pair=AB12%26CD34')
  expect(classifyCompanionAddress('  ')).toEqual({ kind: 'empty' })
})
