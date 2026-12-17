import '@testing-library/jest-dom/vitest'
import { useRef } from 'react'
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { render, screen, fireEvent } from '@testing-library/react'
import { ScrollToTopButton } from './ScrollToTopButton'

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) => key,
  }),
}))

function TestHarness() {
  const ref = useRef<HTMLDivElement>(null)
  return (
    <div>
      <div ref={ref} data-testid="scroll-container" />
      <ScrollToTopButton scrollContainerRef={ref} />
    </div>
  )
}

function mockMatchMedia(matches: boolean) {
  Object.defineProperty(window, 'matchMedia', {
    writable: true,
    configurable: true,
    value: vi.fn().mockImplementation((query: string) => ({
      matches,
      media: query,
      onchange: null,
      addListener: vi.fn(),
      removeListener: vi.fn(),
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      dispatchEvent: vi.fn(),
    })),
  })
}

describe('ScrollToTopButton', () => {
  const originalMatchMedia = window.matchMedia
  const originalScrollTo = window.scrollTo

  beforeEach(() => {
    mockMatchMedia(false)
    Object.defineProperty(window, 'scrollY', { value: 0, writable: true, configurable: true })
    window.scrollTo = vi.fn()
  })

  afterEach(() => {
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      configurable: true,
      value: originalMatchMedia,
    })
    window.scrollTo = originalScrollTo
  })

  it('stays hidden at or below 400px and appears once scrolled past 400px', () => {
    render(<TestHarness />)
    const container = screen.getByTestId('scroll-container')

    expect(screen.queryByRole('button', { name: 'common.scrollToTop' })).not.toBeInTheDocument()

    Object.defineProperty(container, 'scrollTop', { value: 400, writable: true, configurable: true })
    fireEvent.scroll(container)
    expect(screen.queryByRole('button', { name: 'common.scrollToTop' })).not.toBeInTheDocument()

    Object.defineProperty(container, 'scrollTop', { value: 401, writable: true, configurable: true })
    fireEvent.scroll(container)
    const button = screen.getByRole('button', { name: 'common.scrollToTop' })
    expect(button).toBeInTheDocument()
    expect(button.className).toContain('env(safe-area-inset-bottom)')
    expect(button.className).toContain('md:bottom-20')

    Object.defineProperty(container, 'scrollTop', { value: 120, writable: true, configurable: true })
    fireEvent.scroll(container)
    expect(screen.queryByRole('button', { name: 'common.scrollToTop' })).not.toBeInTheDocument()
  })

  it('scrolls the primary container smoothly to the top on click', () => {
    render(<TestHarness />)
    const container = screen.getByTestId('scroll-container')
    const scrollToSpy = vi.fn()
    container.scrollTo = scrollToSpy

    Object.defineProperty(container, 'scrollTop', { value: 650, writable: true, configurable: true })
    fireEvent.scroll(container)

    fireEvent.click(screen.getByRole('button', { name: 'common.scrollToTop' }))

    expect(scrollToSpy).toHaveBeenCalledTimes(1)
    expect(scrollToSpy).toHaveBeenCalledWith({ top: 0, behavior: 'smooth' })
  })

  it('uses instant/auto scroll when prefers-reduced-motion is enabled', () => {
    mockMatchMedia(true)
    render(<TestHarness />)
    const container = screen.getByTestId('scroll-container')
    const scrollToSpy = vi.fn()
    container.scrollTo = scrollToSpy

    Object.defineProperty(container, 'scrollTop', { value: 500, writable: true, configurable: true })
    fireEvent.scroll(container)

    fireEvent.click(screen.getByRole('button', { name: 'common.scrollToTop' }))

    expect(scrollToSpy).toHaveBeenCalledWith({ top: 0, behavior: 'auto' })
  })

  it('also responds to window scroll when the viewport scrolls directly', () => {
    render(<TestHarness />)

    Object.defineProperty(window, 'scrollY', { value: 520, writable: true, configurable: true })
    fireEvent.scroll(window)

    fireEvent.click(screen.getByRole('button', { name: 'common.scrollToTop' }))

    expect(window.scrollTo).toHaveBeenCalledWith({ top: 0, behavior: 'smooth' })
  })
})
