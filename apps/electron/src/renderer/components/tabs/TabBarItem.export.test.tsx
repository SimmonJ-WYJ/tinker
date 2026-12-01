import { afterEach, expect, mock, spyOn, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { toast } from 'sonner'
import { setAppLanguage } from '@/lib/i18n'
import { TabBarItem } from './TabBarItem.tsx'

const previous = window.__TAURI_FORMAL__
afterEach(() => {
  cleanup()
  window.__TAURI_FORMAL__ = previous
  mock.restore()
})

function openConversationMenu(name = 'More') {
  const trigger = screen.getByRole('button', { name })
  fireEvent.keyDown(trigger, { key: 'Enter' })
}
function renderTab() {
  const noop = () => {}
  render(<TabBarItem id="tab" sessionId="target-session" type="agent" title="Session" isActive isStreaming="idle"
    isHovered={false} isLeaving={false} onActivate={noop} onClose={noop} onMiddleClick={noop} onDragStart={noop}
    onHoverEnter={noop} onHoverLeave={noop} onPanelHoverEnter={noop} onPanelHoverLeave={noop} />)
}

test('只有支持导出的宿主显示菜单项', async () => {
  await setAppLanguage('en')
  window.__TAURI_FORMAL__ = undefined
  renderTab()
  openConversationMenu()
  expect(await screen.findByRole('menuitem', { name: 'Edit title' })).toBeInTheDocument()
  expect(screen.queryByRole('menuitem', { name: /Export/ })).not.toBeInTheDocument()
})

test('通过菜单键盘导出对应会话；面板等待时防重复，取消静默，成功与拒绝给出反馈', async () => {
  await setAppLanguage('en')
  let settle: (saved: boolean) => void = () => {}
  const exportSession = mock((_id: string) => new Promise<boolean>(resolve => { settle = resolve }))
  window.__TAURI_FORMAL__ = { hydrated() {}, exportSessionTranscript: exportSession }
  const success = spyOn(toast, 'success').mockImplementation(() => 0)
  const error = spyOn(toast, 'error').mockImplementation(() => 0)
  renderTab()
  const exportItem = () => screen.findByRole('menuitem', { name: 'Export as Markdown…' })
  openConversationMenu()
  fireEvent.keyDown(await exportItem(), { key: 'Enter' })
  expect(exportSession.mock.calls).toEqual([['target-session']])
  openConversationMenu()
  const waiting = await screen.findByRole('menuitem', { name: /Exporting/ })
  expect(waiting).toHaveAttribute('aria-disabled', 'true')
  fireEvent.click(waiting)
  expect(exportSession).toHaveBeenCalledTimes(1)
  await act(async () => settle(false))
  expect(success).not.toHaveBeenCalled()
  expect(error).not.toHaveBeenCalled()
  fireEvent.click(await exportItem())
  await act(async () => settle(true))
  expect(success).toHaveBeenCalledWith('Conversation exported')
  exportSession.mockRejectedValueOnce({ code: 'transcriptFileExists', message: '/private/target' })
  openConversationMenu()
  fireEvent.click(await exportItem())
  await act(async () => {})
  expect(error).toHaveBeenCalledWith('A file already exists there. Choose a different name.')
  for (const [code, message] of [
    ['imageDialogBusy', 'Close the open file dialog, then export again.'],
    ['corruptImport', 'This imported conversation failed its integrity check and cannot be exported.'],
  ]) {
    exportSession.mockRejectedValueOnce({ code })
    openConversationMenu()
    fireEvent.click(await exportItem())
    await act(async () => {})
    expect(error).toHaveBeenLastCalledWith(message)
  }
  expect(exportSession.mock.calls).toEqual(Array(5).fill(['target-session']))
})

test('中文菜单展示可操作的空会话错误，未知错误不会泄露宿主路径', async () => {
  await setAppLanguage('zh')
  try {
    const save = mock(async (_id: string): Promise<boolean> => { throw { message: '/private/destination' } })
    save.mockRejectedValueOnce({ code: 'transcriptEmpty' })
      .mockRejectedValueOnce({ code: 'imageDialogBusy' })
      .mockRejectedValueOnce({ code: 'corruptImport' })
    window.__TAURI_FORMAL__ = { hydrated() {}, exportSessionTranscript: save }
    const error = spyOn(toast, 'error').mockImplementation(() => 0)
    renderTab()
    for (const message of ['此对话暂无可导出的消息。', '请关闭已打开的文件对话框，再次导出。',
      '这份导入的对话未通过完整性检查，无法导出。', '未能保存对话。请检查保存位置后重试。']) {
      openConversationMenu('更多')
      fireEvent.click(await screen.findByRole('menuitem', { name: '导出为 Markdown…' }))
      await act(async () => {})
      expect(error).toHaveBeenLastCalledWith(message)
    }
  } finally {
    await setAppLanguage('en')
  }
})
