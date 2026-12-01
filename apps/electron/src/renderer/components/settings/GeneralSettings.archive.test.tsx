import { afterEach, expect, mock, spyOn, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { createStore, Provider } from 'jotai'
import type { AgentSessionMeta } from '@asci/shared'
import { agentSessionsAtom } from '@/atoms/agent-atoms'
import { setAppLanguage } from '@/lib/i18n'
import { GeneralSettings } from './GeneralSettings'

const originalApi = window.electronAPI
const originalMarker = window.__TAURI_FORMAL__
afterEach(() => {
  cleanup()
  window.electronAPI = originalApi
  window.__TAURI_FORMAL__ = originalMarker
})

async function setup(native: boolean, save: (patch: { archiveAfterDays: number }) => Promise<{ archiveAfterDays: number }>) {
  await setAppLanguage('en')
  const row: AgentSessionMeta = { id: 'old', title: 'Old session', createdAt: 1, updatedAt: 2, archived: false }
  const store = createStore()
  store.set(agentSessionsAtom, [row])
  const list = mock(async (): Promise<AgentSessionMeta[]> => [{ ...row, archived: true }])
  window.electronAPI = {
    getSettings: async () => ({ archiveAfterDays: 14 }), updateSettings: save, listAgentSessions: list,
  } as unknown as Window['electronAPI']
  window.__TAURI_FORMAL__ = native ? { hydrated() {} } : undefined
  const view = () => <Provider store={store}><GeneralSettings /></Provider>
  const panel = render(view())
  const trigger = () => screen.getAllByRole('combobox').find(el => /days|disabled/i.test(el.textContent ?? ''))!
  await waitFor(() => expect(trigger()).toHaveTextContent('14 days'))
  const choose = async (days: number) => {
    fireEvent.keyDown(trigger(), { key: 'Enter' })
    const option = await screen.findByRole('option', { name: days + ' days' })
    await act(async () => { fireEvent.click(option) })
  }
  return { store, list, panel, view, trigger, choose }
}

test('native archive settings publish one change across remount and refresh archived rows', async () => {
  let finish!: (value: { archiveAfterDays: number }) => void
  const save = mock(() => new Promise<{ archiveAfterDays: number }>(resolve => { finish = resolve }))
  const { store, list, panel, view, trigger, choose } = await setup(true, save)
  await choose(7)
  expect(save).toHaveBeenCalledTimes(1)
  expect(save).toHaveBeenCalledWith({ archiveAfterDays: 7 })
  expect(list).not.toHaveBeenCalled()
  panel.unmount()
  render(view())
  expect(trigger()).toBeDisabled()
  await act(async () => finish({ archiveAfterDays: 7 }))
  await waitFor(() => expect(store.get(agentSessionsAtom)[0]?.archived).toBe(true))
  expect(trigger()).toHaveTextContent('7 days')
  expect(trigger()).not.toBeDisabled()
  expect(list).toHaveBeenCalledTimes(1)
})

test('failed native save keeps the previous interval; Electron saves without a native list refresh', async () => {
  using log = spyOn(console, 'error').mockImplementation(() => {})
  const save = mock(async () => { throw Error('synthetic failure') })
  const native = await setup(true, save)
  await native.choose(7)
  await waitFor(() => expect(native.trigger()).toHaveTextContent('14 days'))
  expect(await screen.findByRole('alert')).toHaveTextContent('Could not confirm the archive setting')
  expect(native.list).not.toHaveBeenCalled()
  expect(log).toHaveBeenCalled()
  native.panel.unmount()
  const electron = await setup(false, async patch => patch)
  await electron.choose(7)
  await waitFor(() => expect(electron.trigger()).toHaveTextContent('7 days'))
  expect(electron.list).not.toHaveBeenCalled()
})

test('an equivalent concurrent list accepts archive changes and preserves edits, deletions and additions', async () => {
  const { store, list, choose } = await setup(true, async patch => patch)
  const base = store.get(agentSessionsAtom)[0]!
  const before = [
    { ...base, id: 'same', nativeRevisionRoute: { channelId: 'one', modelId: 'model', configRevision: 'v1' } },
    { ...base, id: 'edited' }, { ...base, id: 'deleted' },
  ]
  store.set(agentSessionsAtom, before)
  let resolve!: (sessions: AgentSessionMeta[]) => void
  list.mockImplementation(() => new Promise(done => { resolve = done }))
  await choose(7)
  const current = [
    { ...base, id: 'same', nativeRevisionRoute: { configRevision: 'v1', modelId: 'model', channelId: 'one' } },
    { ...base, id: 'edited', title: 'Local rename' }, { ...base, id: 'locally-added' },
  ]
  store.set(agentSessionsAtom, current)
  const incoming = [...before.map(row => ({ ...row, archived: true })), { ...base, id: 'from-host' }]
  await act(async () => resolve(incoming))
  expect(store.get(agentSessionsAtom)).toEqual([incoming[0]!, current[1]!, current[2]!, incoming[3]!])
})

test('native list failure reports a confirmed setting and retains the previous list', async () => {
  using log = spyOn(console, 'error').mockImplementation(() => {})
  const { list, choose, trigger, store } = await setup(true, async patch => patch)
  const before = store.get(agentSessionsAtom)
  list.mockImplementation(async () => { throw Error('private mock error') })
  await choose(7)
  expect(await screen.findByRole('alert')).toHaveTextContent('Setting saved')
  expect(screen.getByRole('alert')).not.toHaveTextContent('private mock error')
  expect(trigger()).toHaveTextContent('7 days')
  expect(store.get(agentSessionsAtom)).toBe(before)
  expect(log).toHaveBeenCalled()
})
