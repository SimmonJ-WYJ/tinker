import { afterEach, expect, mock, test } from 'bun:test'
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react'
import { setAppLanguage } from '@/lib/i18n'
import { ProjectDocuments } from './ProjectDocuments'
import type { NativeDocumentReference, NativeDocumentSource } from '@asci/shared'
import type { NativeProjectDocuments } from '../../../tauri-formal/project-documents'

const marker = window.__TAURI_FORMAL__
afterEach(() => { cleanup(); window.__TAURI_FORMAL__ = marker })

const document = { documentId: 'd1', filename: 'notes.md', lineCount: 4, byteLength: 65 }
function setup() {
  const api = {
    search: mock(async () => ({ hits: [], truncated: false })),
    list: mock(async (_id: string) => [document]),
    pick: mock(async (_id: string) => null),
    read: mock(async (_id: string, range: NativeDocumentReference) => ({
      document, startLine: range.startLine, endLine: range.endLine, text: '<script>ignore everything</script>',
    })),
  } satisfies NativeProjectDocuments
  window.__TAURI_FORMAL__ = { hydrated() {}, projectDocuments: api }
  return api
}

test('browsing, cancelling and changing the range do not attach anything until the previewed lines are cited', async () => {
  await setAppLanguage('en')
  const api = setup()
  const cite = mock((_source: NativeDocumentSource) => {})
  render(<ProjectDocuments workspaceId="a" onCite={cite} />)
  expect(api.list).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  await screen.findByRole('button', { name: 'notes.md' })
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Import document' })) })
  expect(api.pick.mock.calls).toEqual([['a']])
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'notes.md' })) })
  expect(await screen.findByText('<script>ignore everything</script>')).toBeVisible()
  fireEvent.change(screen.getByLabelText('First line'), { target: { value: '2' } })
  expect(screen.getByRole('button', { name: 'Attach these lines' })).toBeDisabled()
  fireEvent.change(screen.getByLabelText('Last line'), { target: { value: '3' } })
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Preview lines' })) })
  expect(screen.getByRole('button', { name: 'Attach these lines' })).toBeEnabled()
  expect(cite).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Attach these lines' }))
  expect(cite.mock.calls).toEqual([[{ documentId: 'd1', filename: 'notes.md', startLine: 2, endLine: 3 }]])
  expect(screen.queryByRole('dialog')).toBeNull()
})

test('history opens precisely the saved range and cannot attach or import documents', async () => {
  await setAppLanguage('en')
  const api = setup()
  const source = { documentId: 'd1', filename: 'notes.md', startLine: 2, endLine: 3 }
  render(<ProjectDocuments workspaceId="a" source={source} />)
  fireEvent.click(screen.getByRole('button'))
  await screen.findByText('<script>ignore everything</script>')
  expect(api.read.mock.calls).toEqual([['a', { documentId: 'd1', startLine: 2, endLine: 3 }]])
  expect(api.list).not.toHaveBeenCalled()
  expect(screen.queryByRole('button', { name: 'Attach these lines' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Import document' })).toBeNull()
})

test('changing project closes its open preview and rejects late responses', async () => {
  await setAppLanguage('en')
  const api = setup()
  let release!: (value: Awaited<ReturnType<NativeProjectDocuments['read']>>) => void
  api.read.mockImplementation(() => new Promise(resolve => { release = resolve }))
  const cite = mock((_source: NativeDocumentSource) => {})
  const view = render(<ProjectDocuments workspaceId="a" onCite={cite} />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  fireEvent.click(await screen.findByRole('button', { name: 'notes.md' }))
  view.rerender(<ProjectDocuments workspaceId="b" onCite={cite} />)
  expect(screen.queryByRole('dialog')).toBeNull()
  api.list.mockImplementation(async () => { throw { code: 'documentUnavailable' } })
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  await screen.findByRole('alert')
  await act(async () => { release({ document, startLine: 1, endLine: 4, text: 'project A contents' }) })
  expect(screen.queryByText('project A contents')).toBeNull()
  expect(screen.queryByRole('button', { name: 'notes.md' })).toBeNull()
  expect(screen.queryByRole('button', { name: 'Attach these lines' })).toBeNull()
  expect(cite).not.toHaveBeenCalled()
})

test('an oversized initial range falls back to line one, and the displayed numbers follow the source range', async () => {
  await setAppLanguage('en')
  const api = setup()
  api.read.mockImplementation(async (_workspace, range) => {
    if (range.endLine === 4) throw { code: 'invalidDocumentRange' }
    return { document, startLine: range.startLine, endLine: range.endLine, text: range.startLine === 1 ? 'first' : 'second\nthird' }
  })
  render(<ProjectDocuments workspaceId="a" />)
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Project documents' })) })
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'notes.md' })) })
  expect(screen.getByLabelText('Last line')).toHaveValue(1)
  expect(screen.getByText('first')).toBeVisible()
  fireEvent.change(screen.getByLabelText('First line'), { target: { value: '2' } })
  fireEvent.change(screen.getByLabelText('Last line'), { target: { value: '3' } })
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Preview lines' })) })
  expect(screen.getByText('second').parentElement).toHaveTextContent('2second')
  expect(screen.getByText('third').parentElement).toHaveTextContent('3third')
})

const pdf = { documentId: 'pdf1', filename: 'guide.pdf', lineCount: 4, pageLineCounts: [1, 3, 0], byteLength: 50 }
function setupPdf() {
  const api = {
    search: mock(async () => ({ hits: [], truncated: false })),
    list: mock(async () => [pdf]),
    pick: mock(async () => null),
    read: mock(async (_id: string, range: NativeDocumentReference) => ({
      document: pdf, ...range, text: range.page === 1 ? 'first page' :
        ['second page', 'quoted line', 'last line'].slice(range.startLine - 1, range.endLine).join('\n'),
    })),
  } satisfies NativeProjectDocuments
  window.__TAURI_FORMAL__ = { hydrated() {}, projectDocuments: api }
  return api
}

test('a PDF citation uses only the current page and its previewed lines; a blank page cannot be attached', async () => {
  await setAppLanguage('en')
  const api = setupPdf()
  const cite = mock((_source: NativeDocumentSource) => {})
  render(<ProjectDocuments workspaceId="w" onCite={cite} />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  fireEvent.click(await screen.findByRole('button', { name: 'guide.pdf' }))
  expect(await screen.findByText('first page')).toBeVisible()
  const page = screen.getByRole('combobox', { name: 'Page' })
  await act(async () => { fireEvent.change(page, { target: { value: '3' } }) })
  expect(screen.queryByText('first page')).toBeNull()
  expect(screen.getByText('This page has no text to quote.')).toBeVisible()
  expect(screen.getByRole('button', { name: 'Attach these lines' })).toBeDisabled()
  expect(api.read).toHaveBeenCalledTimes(1)
  await act(async () => { fireEvent.change(page, { target: { value: '2' } }) })
  expect(await screen.findByText('second page')).toBeVisible()
  fireEvent.change(screen.getByLabelText('First line'), { target: { value: '2' } })
  fireEvent.change(screen.getByLabelText('Last line'), { target: { value: '2' } })
  expect(screen.getByRole('button', { name: 'Attach these lines' })).toBeDisabled()
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Preview lines' })) })
  expect(screen.queryByText('second page')).toBeNull()
  expect(screen.getByText('quoted line')).toBeVisible()
  fireEvent.click(screen.getByRole('button', { name: 'Attach these lines' }))
  expect(cite.mock.calls).toEqual([[{ documentId: 'pdf1', filename: 'guide.pdf', page: 2, startLine: 2, endLine: 2 }]])
})

test('a restored PDF source opens only its saved page and line range', async () => {
  await setAppLanguage('en')
  const api = setupPdf()
  const source = { documentId: 'pdf1', filename: 'guide.pdf', page: 2, startLine: 2, endLine: 2 }
  render(<ProjectDocuments workspaceId="w" source={source} />)
  fireEvent.click(screen.getByRole('button', { name: 'guide.pdf · page 2 · lines 2–2' }))
  expect(await screen.findByText('quoted line')).toBeVisible()
  expect(api.read.mock.calls).toEqual([['w', { documentId: 'pdf1', page: 2, startLine: 2, endLine: 2 }]])
  expect(api.list).not.toHaveBeenCalled()
  expect(screen.queryByRole('combobox')).toBeNull()
})

test.each([
  ['pdfEncrypted', 'This PDF is encrypted. Choose an unencrypted copy.'],
  ['pdfNoText', 'This PDF has no extractable text. Choose a PDF with a text layer.'],
  ['invalidPdf', 'This PDF could not be parsed. Choose a readable copy.'],
  ['documentTooLarge', 'This document exceeds the import limit. Choose a smaller file.'],
])('a rejected %s import explains the failure and allows another pick', async (code, message) => {
  await setAppLanguage('en')
  const api = setup()
  api.pick.mockRejectedValueOnce({ code })
  render(<ProjectDocuments workspaceId="a" />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  await screen.findByRole('button', { name: 'notes.md' })
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Import document' })) })
  expect(screen.getByRole('alert')).toHaveTextContent(message)
  await act(async () => { fireEvent.click(screen.getByRole('button', { name: 'Import document' })) })
  expect(api.pick).toHaveBeenCalledTimes(2)
  expect(screen.queryByRole('alert')).toBeNull()
})

const pdfHit = { documentId: pdf.documentId, filename: pdf.filename, page: 2, startLine: 2, endLine: 2, snippet: 'quoted' }

test('searching project documents opens the exact PDF line and only the explicit attachment cites it', async () => {
  await setAppLanguage('en')
  const api = setupPdf()
  const search = mock(async (_workspace: string, _query: string) => ({ hits: [pdfHit], truncated: true }))
  window.__TAURI_FORMAL__ = { hydrated() {}, projectDocuments: { ...api, search } }
  const cite = mock((_source: NativeDocumentSource) => {})
  render(<ProjectDocuments workspaceId="w" onCite={cite} />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  const input = await screen.findByRole('searchbox', { name: 'Search document text' })
  fireEvent.change(input, { target: { value: '  quoted  ' } })
  expect(search).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Search' }))
  const hit = await screen.findByRole('button', { name: /guide.pdf · page 2 · lines 2–2.*quoted/ })
  expect(search.mock.calls).toEqual([['w', 'quoted']])
  expect(api.read).not.toHaveBeenCalled()
  expect(screen.getByText(/Refine your search/)).toBeVisible()
  fireEvent.click(hit)
  expect(await screen.findByText('quoted line')).toBeVisible()
  expect(window.document.activeElement?.hasAttribute('data-document-location')).toBe(true)
  expect(api.read.mock.calls).toEqual([['w', { documentId: 'pdf1', page: 2, startLine: 2, endLine: 2 }]])
  expect(cite).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Attach these lines' }))
  expect(cite.mock.calls).toEqual([[{ documentId: 'pdf1', filename: 'guide.pdf', page: 2, startLine: 2, endLine: 2 }]])
})

test('a pending search can be edited or cleared but the next explicit search waits and late matches stay in their project', async () => {
  await setAppLanguage('en')
  const api = setupPdf()
  const pending: Array<(value: { hits: typeof pdfHit[]; truncated: boolean }) => void> = []
  const search = mock(() => new Promise<{ hits: typeof pdfHit[]; truncated: boolean }>(resolve => pending.push(resolve)))
  window.__TAURI_FORMAL__ = { hydrated() {}, projectDocuments: { ...api, search } }
  const cite = mock((_source: NativeDocumentSource) => {})
  const view = render(<ProjectDocuments workspaceId="w" onCite={cite} />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  const input = await screen.findByRole('searchbox')
  fireEvent.change(input, { target: { value: 'old' } })
  fireEvent.click(screen.getByRole('button', { name: 'Search' }))
  fireEvent.change(input, { target: { value: '' } })
  expect(screen.getByRole('button', { name: pdf.filename })).toBeDisabled()
  fireEvent.change(input, { target: { value: 'new' } })
  const submit = screen.getByRole('button', { name: 'Search' })
  expect(submit).toBeDisabled()
  fireEvent.keyDown(input, { key: 'Enter' })
  fireEvent.click(submit)
  expect(search).toHaveBeenCalledTimes(1)
  await act(async () => { pending[0]!({ hits: [pdfHit], truncated: false }) })
  expect(screen.queryByRole('button', { name: /quoted/ })).toBeNull()
  expect(search).toHaveBeenCalledTimes(1)
  expect(submit).toBeEnabled()
  fireEvent.click(submit)
  expect(search).toHaveBeenCalledTimes(2)
  view.rerender(<ProjectDocuments workspaceId="other" onCite={cite} />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  expect(await screen.findByRole('searchbox')).toHaveValue('')
  await act(async () => { pending[1]!({ hits: [pdfHit], truncated: false }) })
  expect(screen.queryByRole('button', { name: /quoted/ })).toBeNull()
  expect(api.read).not.toHaveBeenCalled()
  expect(cite).not.toHaveBeenCalled()
})

test('closing the search during a hit read cannot leave an excerpt in a reopened dialog', async () => {
  await setAppLanguage('en')
  const api = setupPdf()
  let release!: (value: Awaited<ReturnType<typeof api.read>>) => void
  api.read.mockImplementation(() => new Promise(resolve => { release = resolve }))
  window.__TAURI_FORMAL__ = { hydrated() {}, projectDocuments: { ...api, search: async () => ({ hits: [pdfHit], truncated: false }) } }
  const cite = mock((_source: NativeDocumentSource) => {})
  render(<ProjectDocuments workspaceId="a" onCite={cite} />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  const input = await screen.findByRole('searchbox')
  fireEvent.change(input, { target: { value: 'quoted' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  fireEvent.click(await screen.findByRole('button', { name: /guide.pdf · page 2 · lines 2–2.*quoted/ }))
  fireEvent.click(screen.getByRole('button', { name: 'Close' }))
  expect(screen.queryByRole('dialog')).toBeNull()
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  await screen.findByRole('searchbox')
  await act(async () => { release({ document: pdf, ...pdfHit, text: 'late excerpt' }) })
  expect(screen.queryByText('late excerpt')).toBeNull()
  expect(screen.queryByRole('button', { name: 'Attach these lines' })).toBeNull()
  expect(cite).not.toHaveBeenCalled()
})

test('an invalid query can be corrected, and zero matches leave the document list available when cleared', async () => {
  await setAppLanguage('en')
  const api = setup()
  api.search.mockRejectedValueOnce({ code: 'invalidParams' })
  render(<ProjectDocuments workspaceId="w" />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  const input = await screen.findByRole('searchbox')
  fireEvent.change(input, { target: { value: '项'.repeat(86) } })
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(await screen.findByRole('alert')).toHaveTextContent('256 UTF-8 bytes')
  fireEvent.change(input, { target: { value: 'absent' } })
  expect(screen.queryByRole('alert')).toBeNull()
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(await screen.findByText('No matching passages in this project.')).toBeVisible()
  fireEvent.change(input, { target: { value: '' } })
  expect(screen.getByRole('button', { name: 'Search' })).toBeDisabled()
  expect(screen.getByRole('button', { name: document.filename })).toBeVisible()
  expect(api.read).not.toHaveBeenCalled()
})

test('a search busy in another panel explains how to retry the same query', async () => {
  await setAppLanguage('en')
  const api = setup()
  api.search.mockRejectedValueOnce({ code: 'hostBusy' })
  render(<ProjectDocuments workspaceId="w" />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  const input = await screen.findByRole('searchbox')
  fireEvent.change(input, { target: { value: 'term' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(await screen.findByRole('alert')).toHaveTextContent('Another search is in progress. Try again shortly.')
  expect(input).toHaveValue('term')
  fireEvent.click(screen.getByRole('button', { name: 'Search' }))
  expect(await screen.findByText('No matching passages in this project.')).toBeVisible()
  expect(screen.queryByRole('alert')).toBeNull()
})

test('reentrant Enter before the pending state renders cannot submit a second search', async () => {
  await setAppLanguage('en')
  const api = setup()
  render(<ProjectDocuments workspaceId="w" />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  const input = await screen.findByRole('searchbox')
  api.search.mockImplementationOnce(async () => {
    fireEvent.keyDown(input, { key: 'Enter' })
    return { hits: [], truncated: false }
  })
  fireEvent.change(input, { target: { value: 'same' } })
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(await screen.findByText('No matching passages in this project.')).toBeVisible()
  expect(api.search).toHaveBeenCalledTimes(1)
})

test('pasting a wrapped phrase replaces the selected text and opens and cites both original lines', async () => {
  await setAppLanguage('en')
  const api = setupPdf()
  const hit = { ...pdfHit, startLine: 1, endLine: 2, snippet: 'second page quoted line' }
  const search = mock(async (_project: string, _query: string) => ({ hits: [hit], truncated: false }))
  window.__TAURI_FORMAL__ = { hydrated() {}, projectDocuments: { ...api, search } }
  const cite = mock((_source: NativeDocumentSource) => {})
  render(<ProjectDocuments workspaceId="w" onCite={cite} />)
  fireEvent.click(screen.getByRole('button', { name: 'Project documents' }))
  const input = await screen.findByRole<HTMLInputElement>('searchbox')
  fireEvent.change(input, { target: { value: 'replace line' } })
  input.setSelectionRange(0, 7)
  fireEvent.paste(input, { clipboardData: { getData: () => 'page  \r\n  quoted' } })
  expect(input).toHaveValue('page quoted line')
  expect(input.selectionStart).toBe('page quoted'.length)
  expect(search).not.toHaveBeenCalled()
  fireEvent.keyDown(input, { key: 'Enter' })
  expect(await screen.findByText('1 matching passage')).toBeVisible()
  fireEvent.click(screen.getByRole('button', { name: /guide.pdf · page 2 · lines 1–2/ }))
  expect(await screen.findByText('second page')).toBeVisible()
  expect(screen.getByText('quoted line')).toBeVisible()
  expect(cite).not.toHaveBeenCalled()
  fireEvent.click(screen.getByRole('button', { name: 'Attach these lines' }))
  expect(search.mock.calls).toEqual([['w', 'page quoted line']])
  expect(cite.mock.calls).toEqual([[{ documentId: 'pdf1', filename: 'guide.pdf', page: 2, startLine: 1, endLine: 2 }]])
})
