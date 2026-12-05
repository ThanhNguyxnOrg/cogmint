(() => {
  const properties = [
    'display', 'position', 'box-sizing', 'color', 'background-color', 'opacity',
    'font-family', 'font-size', 'font-weight', 'line-height', 'letter-spacing', 'text-align',
    'padding-top', 'padding-right', 'padding-bottom', 'padding-left',
    'margin-top', 'margin-right', 'margin-bottom', 'margin-left',
    'border-width', 'border-style', 'border-color', 'border-radius', 'box-shadow',
    'gap', 'align-items', 'justify-content', 'flex-direction', 'grid-template-columns',
  ]
  const escapeChar = (char) => `\\${char.codePointAt(0).toString(16)} `
  const escapeTag = (tag) => tag.replace(/[^a-z0-9_-]/gi, escapeChar)
  const escapeAttribute = (value) => value.replace(/["\\\x00-\x1f\x7f]/g, escapeChar)

  const find = (selector) => {
    try {
      const matches = document.querySelectorAll(selector)
      return matches.length === 1 ? matches[0] : null
    } catch {
      return null
    }
  }

  const selectorFor = (element) => {
    const path = []
    for (let node = element; node; node = node.parentElement) {
      for (const attr of ['data-testid', 'data-test', 'data-cy', 'id']) {
        const value = node.getAttribute(attr)
        if (!value || value.length > 128) continue
        const key = `[${attr}="${escapeAttribute(value)}"]`
        if (find(key) === node) return [key, ...path].join(' > ')
      }
      const tag = node.localName
      const siblings = Array.from(node.parentElement?.children ?? []).filter(
        (sibling) => sibling.localName === tag,
      )
      path.unshift(siblings.length > 1 ? `${escapeTag(tag)}:nth-of-type(${siblings.indexOf(node) + 1})` : escapeTag(tag))
    }
    return path.join(' > ')
  }

  const snapshot = (element, selector) => {
    const { x, y, width, height } = element.getBoundingClientRect()
    const round = (n) => Math.round(n * 10) / 10
    const style = getComputedStyle(element)
    return {
      url: location.href.slice(0, 2048),
      selector,
      tag: element.localName,
      text: (element.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, 300),
      html: element.outerHTML.slice(0, 1500),
      box: { x: round(x + scrollX), y: round(y + scrollY), width: round(width), height: round(height) },
      styles: Object.fromEntries(properties.map((name) => [name, style.getPropertyValue(name).slice(0, 160)])),
    }
  }

  let overlay
  let picking = false
  let result = { status: 'idle' }
  const stop = () => {
    picking = false
    overlay?.remove()
    overlay = undefined
  }
  const hover = (event) => {
    if (!(event.target instanceof Element)) return
    const { x, y, width, height } = event.target.getBoundingClientRect()
    Object.assign(overlay.style, { left: `${x}px`, top: `${y}px`, width: `${width}px`, height: `${height}px` })
  }
  const suppress = (event) => {
    event.preventDefault()
    event.stopImmediatePropagation()
  }
  const select = (event) => {
    if (event.button !== 0 || !(event.target instanceof Element)) return
    suppress(event)
    const element = event.target
    stop()
    const selector = selectorFor(element)
    result = selector.length <= 4096 && find(selector) === element
      ? { status: 'selected', element: snapshot(element, selector) }
      : { status: 'missing' }
  }
  const cancel = () => {
    stop()
    result = { status: 'idle' }
    return result
  }
  const listeners = [
    ['pointermove', hover], ['pointerdown', suppress], ['pointerup', suppress],
    ['click', select], ['keydown', (event) => {
      if (event.key === 'Escape') {
        suppress(event)
        cancel()
      }
    }],
  ].map(([type, listener]) => [type, (event) => {
    if (picking) listener(event)
  }])
  const attachListeners = () => {
    for (const [type, listener] of listeners) window.addEventListener(type, listener, true)
  }
  attachListeners()

  window.__cogmintDesignPicker = {
    start() {
      if (!document.documentElement) return null
      stop()
      attachListeners()
      overlay = document.createElement('div')
      overlay.style.cssText = 'all:initial;position:fixed;pointer-events:none;z-index:2147483647;box-sizing:border-box;border:2px solid #20dfac;background:#20dfac25'
      document.documentElement.append(overlay)
      picking = true
      result = { status: 'picking' }
      return result
    },
    cancel,
    read: () => result,
    verify(selector) {
      const element = find(selector)
      return element ? { status: 'selected', element: snapshot(element, selector) } : { status: 'missing' }
    },
  }
})()
