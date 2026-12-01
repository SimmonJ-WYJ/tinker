import * as React from 'react'
import { flushSync } from 'react-dom'
import { FileText } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog'
import { useT } from '@/hooks/useT'
import type { TFunction } from 'i18next'
import type { NativeDocumentSource } from '@asci/shared'
import { documentSelection, type DocumentSearchHit, type DocumentSearchResult, type DocumentSummary, type NativeProjectDocuments } from '../../../tauri-formal/project-documents'

interface Props {
  workspaceId: string
  onCite?(source: NativeDocumentSource): void
  source?: NativeDocumentSource
}
type Excerpt = Awaited<ReturnType<NativeProjectDocuments['read']>>

export function documentSourceLabel(t: TFunction<'nav'>, source: NativeDocumentSource) {
  return t(source.page === undefined ? 'documents.source' : 'documents.pageSource', {
    name: source.filename, page: source.page, start: source.startLine, end: source.endLine,
  })
}

function errorKey(error: unknown, searching = false) {
  const code = error && typeof error === 'object' && 'code' in error ? error.code : null
  switch (code) {
    case 'hostBusy': return searching ? 'documents.searchBusy' : 'documents.error'
    case 'invalidParams': return searching ? 'documents.searchQueryError' : 'documents.error'
    case 'unsupportedDocumentFormat': return 'documents.unsupported'
    case 'documentTooLarge': return 'documents.tooLarge'
    case 'pdfEncrypted': return 'documents.pdfEncrypted'
    case 'pdfNoText': return 'documents.pdfNoText'
    case 'invalidPdf': return 'documents.invalidPdf'
    case 'pdfParseTimeout': return 'documents.pdfParseTimeout'
    case 'pdfParserUnavailable':
    case 'unsupportedPlatform': return 'documents.pdfParserUnavailable'
    case 'invalidDocument': return 'documents.invalid'
    case 'invalidDocumentRange':
    case 'documentExcerptTooLarge': return 'documents.rangeError'
    case 'documentUnavailable': return 'documents.unavailable'
    case 'documentQuotaExceeded': return 'documents.quota'
    case 'documentNotFound': return 'documents.missing'
    default: return 'documents.error'
  }
}

/** 每次打开挂载一个独立面板，关闭或切换项目后丢弃未完成请求的界面结果。 */
function DocumentPanel({ workspaceId, onCite, source, api, close }: Props & {
  api: NativeProjectDocuments; close(): void
}) {
  const { t } = useT('nav')
  const [documents, setDocuments] = React.useState<DocumentSummary[] | null>(null)
  const [selected, setSelected] = React.useState<DocumentSummary | null>(null)
  const [excerpt, setExcerpt] = React.useState<Excerpt | null>(null)
  const [page, setPage] = React.useState<number>()
  const [start, setStart] = React.useState('')
  const [end, setEnd] = React.useState('')
  const [query, setQuery] = React.useState('')
  const [matches, setMatches] = React.useState<DocumentSearchResult | null>(null)
  const [pending, setPending] = React.useState<'read' | 'search' | null>('read')
  const busy = pending !== null
  const [error, setError] = React.useState<ReturnType<typeof errorKey> | null>(null)
  const location = React.useRef<HTMLSpanElement>(null)
  const focusHit = React.useRef(false)
  React.useEffect(() => {
    if (focusHit.current && excerpt) {
      focusHit.current = false
      location.current?.focus()
    }
  }, [excerpt])
  const token = React.useRef(0)
  // 改词使结果失效，但原生命令完成前仍占用唯一搜索席位。
  const activeSearch = React.useRef<'current' | 'stale' | null>(null)
  const operation = React.useCallback(async function run<T>(work: () => Promise<T>, apply: (result: T) => void, kind: 'read' | 'search' = 'read') {
    if (activeSearch.current !== null) return
    if (kind === 'search') activeSearch.current = 'current'
    const id = ++token.current
    const acceptsResult = () => id === token.current && activeSearch.current !== 'stale'
    setPending(kind)
    setError(null)
    try {
      const result = await work()
      if (acceptsResult()) apply(result)
    } catch (reason) {
      if (acceptsResult()) setError(errorKey(reason, kind === 'search'))
    } finally {
      if (kind === 'search') activeSearch.current = null
      if (id === token.current) setPending(null)
    }
  }, [])

  const load = React.useCallback(() => source
    ? operation(() => api.read(workspaceId, documentSelection(source)), setExcerpt)
    : operation(() => api.list(workspaceId), setDocuments), [api, workspaceId, operation, source])
  React.useEffect(() => { void load(); return () => { ++token.current } }, [load])

  const preview = (documentId: string, pageNumber: number | undefined, first: number, last: number, mode: 'range' | 'initial' | 'hit' = 'range') => {
    focusHit.current = mode === 'hit'
    setExcerpt(null)
    return operation(async () => {
      const id = token.current
      const read = (endLine: number) => api.read(workspaceId, { documentId, ...(pageNumber !== undefined && { page: pageNumber }), startLine: first, endLine })
      try {
        return await read(last)
      } catch (reason) {
        // 初始页可能超出摘录字节上限。单行在导入时已受限，显式选区则保留原范围并提示。
        if (mode !== 'initial' || last === first || id !== token.current || errorKey(reason) !== 'documents.rangeError') throw reason
        return read(first)
      }
    }, result => {
      setSelected(result.document)
      setPage(result.page)
      setStart(String(result.startLine))
      setEnd(String(result.endLine))
      setExcerpt(result)
    })
  }
  const select = (item: DocumentSummary, pageNumber = item.pageLineCounts ? 1 : undefined) => {
    const lines = pageNumber === undefined ? item.lineCount : item.pageLineCounts?.[pageNumber - 1] ?? 0
    const last = Math.min(lines, 12)
    setSelected(item)
    setPage(pageNumber)
    setStart(lines ? '1' : '')
    setEnd(lines ? String(last) : '')
    setExcerpt(null)
    if (lines) void preview(item.documentId, pageNumber, 1, last, 'initial')
    else setError(null)
  }
  const changeQuery = (value: string) => {
    if (activeSearch.current !== null) activeSearch.current = 'stale'
    setError(null)
    setQuery(value)
    setMatches(null)
    setSelected(null)
    setExcerpt(null)
  }
  const term = query.trim()
  const search = () => {
    if (!term || busy) return
    setSelected(null)
    setExcerpt(null)
    setMatches(null)
    void operation(() => api.search(workspaceId, term), setMatches, 'search')
  }
  const openHit = (hit: DocumentSearchHit) => {
    setSelected(null)
    void preview(hit.documentId, hit.page, hit.startLine, hit.endLine, 'hit')
  }
  const importFile = () => operation(() => api.pick(workspaceId), item => {
    if (!item) return
    setQuery('')
    setMatches(null)
    setDocuments(rows => [...(rows ?? []).filter(row => row.documentId !== item.documentId), item])
    select(item)
  })
  const first = Number(start), last = Number(end)
  const lineCount = page === undefined ? selected?.lineCount ?? 0 : selected?.pageLineCounts?.[page - 1] ?? 0
  const valid = selected && first >= 1 && Number.isInteger(first) && Number.isInteger(last)
    && last >= first && last <= lineCount && last - first < 80
  const visibleSource = excerpt && {
    ...documentSelection({ documentId: excerpt.document.documentId, page: excerpt.page, startLine: excerpt.startLine, endLine: excerpt.endLine }),
    filename: excerpt.document.filename,
  }
  const target = source ?? (selected && { documentId: selected.documentId, page, startLine: first, endLine: last })
  const current = target && visibleSource && visibleSource.page === target.page && visibleSource.startLine === target.startLine
    && visibleSource.endLine === target.endLine && visibleSource.documentId === target.documentId
  return <>
    <DialogHeader><DialogTitle>{source ? source.filename : t('documents.title')}</DialogTitle></DialogHeader>
    {!source && <>
      <div><Button type="button" size="sm" variant="outline" data-document-import disabled={busy || !documents} onClick={() => void importFile()}>{t('documents.import')}</Button></div>
      {documents && <div role="search" aria-label={t('documents.searchText')} className="flex items-center gap-2">
        <input type="search" aria-label={t('documents.searchText')} placeholder={t('documents.searchText')}
          data-document-search-query value={query} disabled={pending === 'read'}
          className="min-w-0 flex-1 rounded border bg-background px-2 py-1 text-sm"
          onChange={event => changeQuery(event.target.value)}
          onPaste={event => {
            const text = event.clipboardData.getData('text/plain')
            if (!/[\r\n]/.test(text)) return
            event.preventDefault()
            const input = event.currentTarget
            const phrase = text.replace(/\s+/gu, space => /[\r\n]/.test(space) ? ' ' : space)
            const start = input.selectionStart ?? input.value.length
            const end = input.selectionEnd ?? start
            const next = input.value.slice(0, start) + phrase + input.value.slice(end)
            flushSync(() => changeQuery(next))
            input.setSelectionRange(start + phrase.length, start + phrase.length)
          }}
          onKeyDown={event => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              event.preventDefault()
              event.stopPropagation()
              search()
            }
          }} />
        <Button type="button" size="sm" variant="outline" data-document-search-submit disabled={!term || busy}
          onClick={search}>{t('documents.search')}</Button>
      </div>}
      {matches && <div data-document-search-ready className="space-y-1">
        <p role="status" data-document-search-status className="text-sm text-muted-foreground">
          {matches.truncated ? t('documents.searchTruncated', { count: matches.hits.length })
            : matches.hits.length ? t('documents.searchCount', { count: matches.hits.length }) : t('documents.noMatches')}
        </p>
        {matches.hits.length > 0 && <ul className="max-h-36 overflow-y-auto">
          {matches.hits.map(hit => <li key={JSON.stringify(documentSelection(hit))}>
            <button type="button" disabled={busy} data-document-search-hit={hit.documentId} data-page={hit.page}
              data-start-line={hit.startLine} data-end-line={hit.endLine} onClick={() => openHit(hit)}
              className="w-full rounded px-2 py-1 text-left text-sm hover:bg-muted focus-visible:outline-ring">
              <span className="block font-medium">{documentSourceLabel(t, hit)}</span>
              <span className="block break-words text-muted-foreground">{hit.snippet}</span>
            </button>
          </li>)}
        </ul>}
      </div>}
      {documents && !term && <div data-document-list-ready className="max-h-32 overflow-y-auto">
        {documents.length === 0 && <p className="text-sm text-muted-foreground">{t('documents.empty')}</p>}
        {documents.map(item => <Button type="button" variant={selected?.documentId === item.documentId ? 'secondary' : 'ghost'} size="sm" key={item.documentId}
          data-document-id={item.documentId} disabled={busy} onClick={() => select(item)}>{item.filename}</Button>)}
      </div>}
    </>}
    {selected?.pageLineCounts && <label className="flex items-center gap-2 text-sm">
      {t('documents.page')}
      <select aria-label={t('documents.page')} data-document-page value={page} disabled={busy}
        className="rounded border bg-background px-1" onChange={event => select(selected, Number(event.target.value))}>
        {selected.pageLineCounts.map((_, index, pages) => <option value={index + 1} key={index}>
          {t('documents.pagePosition', { page: index + 1, total: pages.length })}
        </option>)}
      </select>
    </label>}
    {selected && lineCount === 0 && <p role="status" className="text-sm text-muted-foreground">{t('documents.emptyPage')}</p>}
    {selected && lineCount > 0 && <div className="flex flex-wrap items-end gap-2 text-sm">
      {([{ value: start, update: setStart, key: 'start' }, { value: end, update: setEnd, key: 'end' }] as const).map(field =>
        <label key={field.key}>{t(`documents.${field.key}`)}
          <input type="number" min={1} max={lineCount} value={field.value} disabled={busy}
            data-document-start={field.key === 'start' ? '' : undefined} data-document-end={field.key === 'end' ? '' : undefined}
            className="ml-1 w-16 rounded border bg-background px-1" onChange={event => field.update(event.target.value)} />
        </label>)}
      <Button type="button" size="sm" variant="outline" data-document-preview disabled={busy || !valid}
        onClick={() => void preview(selected.documentId, page, first, last)}>{t('documents.preview')}</Button>
      <span className="text-muted-foreground">{t('documents.lineCount', { count: lineCount })}</span>
      {!valid && <p role="status">{t('documents.rangeError')}</p>}
    </div>}
    {excerpt && visibleSource && (source || current) && <>
      <span ref={location} tabIndex={-1} data-document-location className="text-sm text-muted-foreground">{documentSourceLabel(t, visibleSource)}</span>
      <div data-document-text className="max-h-56 overflow-auto rounded-md bg-muted p-3 font-mono text-sm">
        {excerpt.text.split('\n').map((line, index) => {
          const number = excerpt.startLine + index
          return <div key={number} data-document-line={number} className="flex gap-3">
            <span data-document-line-number className="w-[4ch] shrink-0 select-none text-right tabular-nums text-muted-foreground">{number}</span>
            <span data-document-line-text className="min-w-0 whitespace-pre-wrap break-words">{line}</span>
          </div>
        })}
      </div>
    </>}
    {busy && <p role="status" className="text-sm text-muted-foreground">{t(pending === 'search' ? 'documents.searching' : 'documents.loading')}</p>}
    {error && <div role="alert" data-document-error className="text-sm text-destructive">{t(error)}
      {(source || !documents) && <Button type="button" size="sm" variant="ghost" onClick={() => void load()}>{t('documents.retry')}</Button>}
    </div>}
    {onCite && target && <div>
      <p className="mb-2 text-sm text-muted-foreground">{t('documents.sendHint')}</p>
      <Button type="button" size="sm" data-document-cite disabled={busy || !current} onClick={() => {
        if (visibleSource && current) {
          onCite(visibleSource)
          close()
        }
      }}>{t('documents.cite')}</Button>
    </div>}
  </>
}

export function ProjectDocuments(props: Props) {
  const key = [props.workspaceId, props.source?.documentId, props.source?.page, props.source?.startLine, props.source?.endLine]
  return <ScopedProjectDocuments key={JSON.stringify(key)} {...props} />
}

function ScopedProjectDocuments({ workspaceId, onCite, source }: Props) {
  const { t } = useT('nav')
  const [open, setOpen] = React.useState(false)
  const api = window.__TAURI_FORMAL__?.projectDocuments
  if (!api) return null
  const label = source ? documentSourceLabel(t, source) : t('documents.title')
  return <Dialog open={open} onOpenChange={setOpen}>
    <DialogTrigger asChild>
      <Button type="button" size={!source && onCite ? 'icon-sm' : 'sm'} variant={!source && onCite ? 'ghost' : 'outline'} aria-label={label} title={label}
        data-project-documents={source ? undefined : onCite ? 'composer' : 'library'} data-document-source={source?.documentId}>
        <FileText aria-hidden="true" />{(source || !onCite) ? label : null}
      </Button>
    </DialogTrigger>
    {open && <DialogContent className="max-h-[90vh] overflow-y-auto">
      <DocumentPanel api={api} workspaceId={workspaceId} source={source} onCite={onCite} close={() => setOpen(false)} />
    </DialogContent>}
  </Dialog>
}
