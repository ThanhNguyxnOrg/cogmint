import '@testing-library/jest-dom/vitest'

if (typeof window !== 'undefined' && !window.matchMedia) {
  window.matchMedia = (query: string) =>
    ({
      matches: false,
      media: query,
      onchange: null,
      addListener: () => {},
      removeListener: () => {},
      addEventListener: () => {},
      removeEventListener: () => {},
      dispatchEvent: () => false,
    }) as MediaQueryList
}

// jsdom has no canvas implementation, and xterm's WebGL addon throws while it
// is looking for one, which hangs pane tests. A tiny stub is enough: these tests
// exercise layout and behavior, not GPU rendering.
if (typeof window !== 'undefined' && typeof HTMLCanvasElement !== 'undefined') {
  const noop = () => {}
  Object.defineProperty(HTMLCanvasElement.prototype, 'getContext', {
    configurable: true,
    writable: true,
    value: function () {
      return {
        fillRect: noop,
        clearRect: noop,
        getImageData: () => ({ data: new Uint8ClampedArray(4) }),
        createLinearGradient: () => ({ addColorStop: noop }),
        createImageData: () => ({ data: new Uint8ClampedArray(4) }),
        measureText: () => ({ width: 0 }),
        drawImage: noop,
        save: noop,
        restore: noop,
      }
    },
  })
}
