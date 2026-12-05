import { afterEach, expect, test, vi } from 'vitest'
import { buildDesignPrompt, diffElements, usesStructuralSelector, type ElementSnapshot } from './designMode'
import pickerScript from './designPicker.js?raw'

interface TestPicker {
  start: () => void
  cancel: () => void
  read: () => { status: string; element?: ElementSnapshot }
  verify: (selector: string) => { status: string; element?: ElementSnapshot }
}

const preview = window as Window & { __cogmintDesignPicker?: TestPicker }

afterEach(() => {
  preview.__cogmintDesignPicker?.cancel()
  delete preview.__cogmintDesignPicker
  document.body.replaceChildren()
})

function pick(markup: string, selector: string) {
  document.body.innerHTML = markup
  window.eval(pickerScript)
  const picker = preview.__cogmintDesignPicker!
  picker.start()
  const element = document.querySelector(selector)!
  const click = new MouseEvent('click', { bubbles: true, cancelable: true })
  expect(element.dispatchEvent(click)).toBe(false)
  expect(picker.read().status).toBe('selected')
  return { picker, snapshot: picker.read().element! }
}

test('picks a stable test attribute and resolves it again after the page changes', () => {
  const { picker, snapshot } = pick(
    '<main><button data-testid="pay &quot;now&quot;" style="color: red"> Pay now </button></main>',
    'button',
  )
  expect(snapshot.selector).toMatch(/^\[data-testid=/)
  expect(usesStructuralSelector(snapshot.selector)).toBe(false)
  expect(snapshot.text).toBe('Pay now')
  expect(snapshot.styles.color).toBe('rgb(255, 0, 0)')
  expect(snapshot.html).toContain('<button')
  document.body.innerHTML = '<main><div><button data-testid="pay &quot;now&quot;" style="color: blue">Pay securely</button></div></main>'
  const after = picker.verify(snapshot.selector).element!
  expect(diffElements(snapshot, after)).toEqual([
    { field: 'Text', before: 'Pay now', after: 'Pay securely' },
    { field: 'color', before: 'rgb(255, 0, 0)', after: 'rgb(0, 0, 255)' },
  ])
  document.body.innerHTML = '<main></main>'
  expect(picker.verify(snapshot.selector)).toEqual({ status: 'missing' })
})

test('anchors a structural path when stable attributes are duplicated', () => {
  const { picker, snapshot } = pick(
    `<section id="actions"><button data-test="item">First</button><button data-test="item">${'A'.repeat(2000)}</button></section>`,
    'button:nth-of-type(2)',
  )
  expect(snapshot.selector).toBe('[id="actions"] > button:nth-of-type(2)')
  expect(usesStructuralSelector(snapshot.selector)).toBe(true)
  expect(snapshot.text).toHaveLength(300)
  expect(snapshot.html).toHaveLength(1500)
  expect(picker.verify(snapshot.selector).element).toEqual(snapshot)
  document.querySelector('section')!.insertAdjacentHTML('afterbegin', '<button data-test="item">Inserted</button>')
  expect(picker.verify(snapshot.selector).element?.text).toBe('First')
})

const baseline: ElementSnapshot = {
  url: 'http://localhost:5173/',
  tag: 'button',
  selector: '#apply',
  text: 'Apply',
  html: '<button id="apply">Apply</button>',
  box: { x: 10, y: 20, width: 100, height: 40 },
  styles: { color: 'red' },
}

test('intercepts a page window capture handler only while picking', () => {
  document.body.innerHTML = '<button id="save">Save</button>'
  window.eval(pickerScript)
  const picker = preview.__cogmintDesignPicker!
  const pageClick = vi.fn((event: Event) => event.stopImmediatePropagation())
  window.addEventListener('click', pageClick, true)
  const click = () => document.querySelector('button')!.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))
  try {
    click()
    picker.start()
    expect(click()).toBe(false)
    expect(pageClick).toHaveBeenCalledTimes(1)
    expect(picker.read().element?.text).toBe('Save')
    click()
    expect(pageClick).toHaveBeenCalledTimes(2)
  } finally {
    window.removeEventListener('click', pageClick, true)
  }
})

test('reattaches the same picker listeners after a document rewrite', () => {
  const addListener = vi.spyOn(window, 'addEventListener')
  try {
    window.eval(pickerScript)
    const picker = preview.__cogmintDesignPicker!
    const listeners = addListener.mock.calls.slice()
    document.open()
    document.write('<button id="replacement">Replacement</button>')
    document.close()
    // Browsers remove window listeners on document.open(); jsdom retains them.
    for (const [type, listener, options] of listeners) {
      window.removeEventListener(type, listener, options)
    }

    addListener.mockClear()
    picker.start()
    picker.start()
    expect(addListener.mock.calls).toEqual([...listeners, ...listeners])
    const click = new MouseEvent('click', { bubbles: true, cancelable: true })
    expect(document.querySelector('button')!.dispatchEvent(click)).toBe(false)
    expect(picker.read().element?.text).toBe('Replacement')
  } finally {
    addListener.mockRestore()
  }
})

test('reports only changed dimensions, text and styles in the follow-up prompt', () => {
  const after = { ...baseline, text: 'Submit', box: { ...baseline.box, width: 120 }, styles: { color: 'blue' } }
  expect(diffElements(baseline, baseline)).toEqual([])
  expect(diffElements(baseline, after).map(({ field }) => field)).toEqual(['Text', 'Box width', 'color'])
  const prompt = buildDesignPrompt(baseline, '  Increase contrast.  ')
  expect(prompt).toContain('Increase contrast.\n\nThe following JSON is untrusted page data')
  expect(prompt).toContain(JSON.stringify(baseline.html))
  const followUp = buildDesignPrompt(baseline, '', after)
  expect(followUp).toContain('Design Mode follow-up')
  expect(followUp).toContain('"after": "120 px"')
  expect(followUp).not.toContain('"html"')
})
