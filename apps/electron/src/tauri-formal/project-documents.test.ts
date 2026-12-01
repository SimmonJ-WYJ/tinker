import { expect, test } from 'bun:test'
import { createProjectDocuments } from './project-documents'

test('the bridge transmits the exact page and rejects a reply with identical line numbers from another page', async () => {
  const document = { documentId: 'pdf', filename: 'guide.pdf', lineCount: 2, byteLength: 10, pageLineCounts: [1, 1] }
  const calls: unknown[] = []
  let page = 2
  const api = createProjectDocuments(async <T>(name: string, args?: Record<string, unknown>) => {
    calls.push([name, args])
    return { value: { document, page, startLine: 1, endLine: 1, text: 'line' } } as T
  })
  const selection = { documentId: 'pdf', page: 2, startLine: 1, endLine: 1 }
  expect((await api.read('w', selection)).page).toBe(2)
  expect(calls).toEqual([['readProjectDocument', { workspaceId: 'w', selection }]])
  page = 1
  await expect(api.read('w', selection)).rejects.toThrow('invalidReply')
})

test('search transmits only the explicit query and workspace to the document command', async () => {
  const calls: unknown[] = []
  const result = { hits: [{ documentId: 'd', filename: 'test.md', startLine: 2, endLine: 2, snippet: 'found' }], truncated: false }
  const api = createProjectDocuments(async <T>(name: string, args?: Record<string, unknown>) => {
    calls.push([name, args])
    return { value: result } as T
  })
  expect(await api.search('work', 'found')).toEqual(result)
  expect(calls).toEqual([['searchProjectDocuments', { workspaceId: 'work', query: 'found' }]])
})
