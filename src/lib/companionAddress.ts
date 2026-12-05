type CompanionAddress =
  | { kind: 'empty' | 'invalid' | 'unsupported' }
  | { kind: 'loopback' | 'tailscale'; baseUrl: string }

export function classifyCompanionAddress(input: string): CompanionAddress {
  const value = input.trim()
  if (!value) return { kind: 'empty' }
  if (!/^https?:\/\/[^/]/i.test(value) || /[\\?#\s]/.test(value)) {
    return { kind: 'invalid' }
  }

  let url: URL
  try {
    url = new URL(value)
  } catch {
    return { kind: 'invalid' }
  }
  if (url.username || url.password || value.split('/')[2]?.includes('@') || url.href.length > 1024) {
    return { kind: 'invalid' }
  }
  const path = url.pathname.replace(/\/+$/, '')
  if (path && path !== '/phone') return { kind: 'invalid' }

  const host = url.hostname
  if (url.protocol === 'http:' && (host === 'localhost' || host === '[::1]' || /^127(?:\.\d+){3}$/.test(host))) {
    return { kind: 'loopback', baseUrl: url.origin }
  }
  if (url.protocol === 'https:' && host.length <= 253 && host.endsWith('.ts.net') &&
    host.split('.').every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label))) {
    return { kind: 'tailscale', baseUrl: url.origin }
  }
  return { kind: 'unsupported' }
}

export function companionPairingUrl(baseUrl: string, code: string): string {
  return `${baseUrl}/phone#pair=${encodeURIComponent(code)}`
}
