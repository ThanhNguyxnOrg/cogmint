type CompanionAddress =
  | { kind: 'empty' | 'invalid' | 'public' | 'unsupported-ipv6' }
  | { kind: 'private'; baseUrl: string; warnInsecure: boolean }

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

  const host = url.hostname.replace(/\.$/, '')
  const [first, second] = host.split('.').map(Number)
  const ipv4 = /^\d+(\.\d+){3}$/.test(host)
  const privateV4 = ipv4 && (first === 10 ||
    (first === 172 && second >= 16 && second <= 31) ||
    (first === 192 && second === 168))
  const tailscaleV4 = ipv4 && first === 100 && second >= 64 && second <= 127
  const trustedHttpHost = tailscaleV4 || (ipv4 && first === 127) ||
    host === '[::1]' || host === 'localhost' || host.endsWith('.localhost') ||
    host.endsWith('.ts.net')
  if (/^\[(?:fe[89ab][0-9a-f]|fc[0-9a-f]{2}):/.test(host)) return { kind: 'unsupported-ipv6' }
  const ipv4LinkLocal = ipv4 && first === 169 && second === 254
  const ipv6Local = /^\[fd[0-9a-f]{2}:/.test(host)

  if (!trustedHttpHost && !privateV4 && !ipv4LinkLocal && !ipv6Local) return { kind: 'public' }
  return {
    kind: 'private',
    baseUrl: url.origin,
    warnInsecure: url.protocol === 'http:' && !trustedHttpHost,
  }
}

export function companionPairingUrl(baseUrl: string, code: string): string {
  return `${baseUrl}/phone#pair=${encodeURIComponent(code)}`
}
