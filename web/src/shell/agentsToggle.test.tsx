import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, describe, expect, it, vi } from 'vitest'

import { setLocale } from '../i18n'

const set = vi.fn()
let kept = false
vi.mock('./live', () => ({
  ask: async (call: () => unknown) => ({ data: await call(), error: null, loading: false }),
  commands: {
    agentsMode: async () => ({ on: kept }),
    agentsModeSet: async (projectId: string, on: boolean) => {
      set(projectId, on)
      kept = on
      return { on }
    },
  },
}))

vi.mock('./PaneCorner', () => ({ PaneCorner: ({ children }: { children: React.ReactNode }) => <div>{children}</div> }))
vi.mock('./OrchestratorChat', () => ({ SessionsChip: () => null }))
vi.mock('./AssistantToggle', () => ({ AssistantToggle: () => null }))
vi.mock('./RemoteToggle', () => ({ RemoteToggle: () => null }))
vi.mock('./ChatCardChip', () => ({ ChatCardChip: () => null }))

const { AgentsToggle } = await import('./AgentsToggle')
const { ChatHead } = await import('./ChatHead')

afterEach(() => {
  vi.unstubAllEnvs()
  cleanup()
  set.mockClear()
  kept = false
  setLocale('en')
})

describe('Agents mode in the orchestrator chat', () => {
  it('is off by default, and a click turns it on and keeps it', async () => {
    render(<AgentsToggle projectId="orch" />)
    const toggle = screen.getByRole('button', { name: 'Agents mode' })
    expect(toggle.getAttribute('aria-pressed')).toBe('false')
    fireEvent.click(toggle)
    await waitFor(() => expect(toggle.getAttribute('aria-pressed')).toBe('true'))
    expect(set).toHaveBeenCalledWith('orch', true)
    cleanup()
    // Opened again, it reads what was kept.
    render(<AgentsToggle projectId="orch" />)
    await waitFor(() => expect(screen.getByRole('button', { name: 'Agents mode' }).getAttribute('aria-pressed')).toBe('true'))
  })

  it('turns off again on the next click', async () => {
    kept = true
    render(<AgentsToggle projectId="orch" />)
    const toggle = screen.getByRole('button', { name: 'Agents mode' })
    await waitFor(() => expect(toggle.getAttribute('aria-pressed')).toBe('true'))
    fireEvent.click(toggle)
    await waitFor(() => expect(toggle.getAttribute('aria-pressed')).toBe('false'))
    expect(set).toHaveBeenCalledWith('orch', false)
  })

  it('says what it does in Portuguese', async () => {
    setLocale('pt-BR')
    render(<AgentsToggle projectId="orch" />)
    const toggle = screen.getByRole('button', { name: 'Modo Agentes' })
    expect(toggle.getAttribute('title')).toContain('Desligado')
  })

  /* It lists agents nothing can make yet: a release shows no such switch. */
  it('is drawn in a development build and never in a release', () => {
    const head = (
      <ChatHead tabId="c1" title="Plan" onRename={vi.fn()} onExport={async () => null} card={null} context={null} session={null} cost={null} metered orchestrator="claude" projectId="orch" sending={false} supervised={false} activity="all" onActivity={vi.fn()} />
    )
    vi.stubEnv('DEV', true)
    render(head)
    expect(screen.queryByRole('button', { name: 'Agents mode' })).not.toBeNull()
    cleanup()
    vi.stubEnv('DEV', false)
    render(head)
    expect(screen.queryByRole('button', { name: 'Agents mode' })).toBeNull()
  })
})
