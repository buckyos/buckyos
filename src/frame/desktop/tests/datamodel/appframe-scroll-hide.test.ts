import { nextScrollHide, scrollHideStart, type ScrollHideState, type ScrollSample } from '../../src/shared/appframe/scrollHide.ts'

function run(samples: Array<number | ScrollSample>, state: ScrollHideState = scrollHideStart()): boolean[] {
  const seen: boolean[] = []
  for (const sample of samples) {
    state = nextScrollHide(state, typeof sample === 'number' ? { top: sample, end: false } : sample)
    seen.push(state.hidden)
  }
  return seen
}

function assertEquals<T>(actual: T, expected: T, message = 'value') {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) {
    throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
  }
}

Deno.test('hides after scrolling on more than 24px past the first 56px, shows after scrolling back more than 12px', () => {
  assertEquals(run([20, 40, 60, 90]), [false, false, true, true], 'on')
  assertEquals(run([20, 40, 60, 90, 85, 80, 77]), [false, false, true, true, true, true, false], 'back')
})

Deno.test('a short run on does not hide, nor does running on near the top', () => {
  assertEquals(run([110, 120, 115, 125, 135], scrollHideStart(100)), [false, false, false, false, false], 'short runs')
  assertEquals(run([10, 30, 50]), [false, false, false], 'near the top')
})

Deno.test('shows at the top, at the end, and when there is nothing to scroll', () => {
  const hidden = { hidden: true, top: 400, run: 0 }
  assertEquals(run([4], hidden), [false], 'top')
  assertEquals(run([{ top: 430, end: true }], hidden), [false], 'end')
  assertEquals(run([{ top: 0, end: true }], hidden), [false], 'short content')
})

Deno.test('a reset (another tab, an App opened) starts shown at its own offset', () => {
  const reset = scrollHideStart(300)
  assertEquals(reset.hidden, false)
  assertEquals(run([320, 340], reset), [false, true])
})
