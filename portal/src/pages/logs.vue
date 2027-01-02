<script setup lang="ts">
import { onMounted, onScopeDispose, shallowRef, watch } from 'vue'
import { useRoute } from 'vue-router'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import { download, ensureElevated } from '@/lib/actions'
import { api } from '@/lib/api'
import { fmtMs } from '@/lib/format'
import { guard } from '@/lib/guard'
import type { LoadState } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { latestOnly, liveLogNote } from '@/lib/pure.js'
import { can } from '@/lib/session'

const FETCH = 300 // rows of one answer: three pages
const seeEvents = can('logs.view'), seeAudit = can('audit.view')
const audit = shallowRef(seeAudit && (!seeEvents || useRoute().hash === '#audit'))

/** A list with a search field, in pages. The server gives older rows when a page needs them. Only the newest answer is shown. */
function useOlder(url: () => string, cursor: (row: any) => string) {
  const rows = shallowRef<any[]>([])
  const state = shallowRef<LoadState>('loading')
  const error = shallowRef('')
  const seq = latestOnly()
  const ended = shallowRef(false)
  // eslint-disable-next-line @typescript-eslint/no-use-before-define -- the pages and their load call each other
  const pages = usePaging(() => rows.value, { size: 100, older: { ended: () => ended.value, load: () => fetchRows(true) } })
  const fetchRows = guard(async (older: boolean) => {
    const last = older ? rows.value.at(-1) : null
    const n = seq.next()
    try {
      const more: any[] = await api(url() + (last ? `&before=${encodeURIComponent(cursor(last))}` : ''))
      if (!seq.isLatest(n)) return
      rows.value = older ? [...rows.value, ...more] : more
      ended.value = more.length < FETCH
      if (!older) pages.first()
      state.value = 'ready'
    } catch (e) {
      if (state.value === 'loading') { state.value = 'failed'; error.value = (e as Error).message }
      throw e
    }
  })
  return { rows, state, error, pages, load: () => fetchRows(false) }
}
function whenTyped(value: () => string, run: () => void) {
  let timer = 0
  watch(value, () => { clearTimeout(timer); timer = window.setTimeout(run, 300) })
  onScopeDispose(() => clearTimeout(timer))
}

// ---- Events
const level = shallowRef<'info' | 'warn' | 'error'>('info')
const q = shallowRef('')
const query = () => new URLSearchParams({ level: level.value, q: q.value })
// The cursor is the time and the id of the last row: rows with the same time still come.
const events = useOlder(() => `/api/events?${query()}&limit=${FETCH}`, (e) => `${e.ts}:${e.id}`)
const RANK: Record<string, number> = { info: 0, warn: 1, error: 2 }
function matches(e: any) {
  const s = q.value.toLowerCase()
  return RANK[e.level]! >= RANK[level.value]! && (!s || e.message.toLowerCase().includes(s) || e.source.toLowerCase().includes(s))
}
const live = shallowRef(true)
const liveNote = shallowRef('')
let sse: EventSource | undefined
function stopLive() { sse?.close(); sse = undefined }
function startLive() {
  stopLive()
  if (!live.value) { liveNote.value = ''; return }
  const s = sse = new EventSource('/api/events/live')
  const note = () => {
    if (sse !== s) return
    liveNote.value = liveLogNote(s.readyState)
    if (s.readyState === 2) { sse = undefined; live.value = false }
  }
  s.onopen = note
  s.onerror = note
  s.onmessage = (m) => { const e = JSON.parse(m.data); if (matches(e)) { events.rows.value = [e, ...events.rows.value]; events.pages.added() } }
}
const loadEvents = async () => { await events.load(); startLive() }
const exportEvents = () => download(`/api/events/download?${query()}`)
const diagnostics = guard(async () => { await ensureElevated(); download('/api/system/diagnostics') })
watch(level, loadEvents)
whenTyped(() => q.value, loadEvents)

// ---- Audit trail
const aq = shallowRef('')
const trail = useOlder(() => `/api/audit?${new URLSearchParams({ q: aq.value, limit: String(FETCH) })}`, (r) => String(r.id))
const chain = shallowRef<any>(null)
const verify = guard(async () => { chain.value = await api('/api/audit/verify') })
whenTyped(() => aq.value, () => { void trail.load() })
const review = guard(async () => { await ensureElevated(); download('/api/access-review?format=csv') })
const hint = shallowRef(false)

let opened = false
onMounted(() => { opened = true; if (seeEvents) void loadEvents(); if (seeAudit) void verify() })
onScopeDispose(() => { opened = false; stopLive() })
watch(audit, (a) => { if (a) void trail.load() }, { immediate: true })
// After the live connection ended by itself, a new tick starts it again.
const toggleLive = () => { if (opened) startLive() }
</script>

<template>
  <div class="card">
    <div class="row mb-3">
      <div class="tabs" role="tablist">
        <button v-if="seeEvents" id="lg-tab-ev" type="button" role="tab" :aria-selected="!audit" :class="{ active: !audit }" @click="audit = false">Events</button>
        <button v-if="seeAudit" id="lg-tab-au" type="button" role="tab" :aria-selected="audit" :class="{ active: audit }" @click="audit = true">Audit trail</button>
      </div>
      <span class="flex-1" />
      <span v-if="chain" id="au-verify" class="chip" :class="chain.ok ? 'ok' : 'err'">{{ chain.ok ? `audit chain verified (${chain.rows})` : `AUDIT CHAIN BROKEN at #${chain.first_bad_id}` }}</span>
    </div>
    <div v-if="seeEvents" v-show="!audit" id="lg-events">
      <div class="row mb-3">
        <select id="lg-level" v-model="level" class="field" aria-label="Events to show"><option value="info">info + warnings + errors</option><option value="warn">warnings + errors</option><option value="error">errors only</option></select>
        <input id="lg-q" v-model="q" class="field" placeholder="search…" aria-label="Search the events" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false">
        <label class="check"><input id="lg-live" v-model="live" type="checkbox" @change="toggleLive"> live</label>
        <span v-if="liveNote" id="lg-live-note" class="small text-amber-600" role="status">{{ liveNote }}</span>
        <span class="flex-1" />
        <button id="lg-export" class="btn btn-sm" type="button" @click="exportEvents">Download full log</button>
        <button id="lg-diag" class="btn btn-sm" type="button" @click="diagnostics">Diagnostics bundle</button>
      </div>
      <div id="lg-list" class="log">
        <div v-for="e in events.pages.rows" :key="`${e.ts}:${e.id}`" class="ev" :class="e.level"><span class="muted">{{ fmtMs(e.ts) }}</span><span :class="`lvl-${e.level}`">{{ e.level }}</span><span class="muted">{{ e.source }}</span><span>{{ e.message }}</span></div>
        <p v-if="!events.rows.value.length" class="muted">{{ events.state.value === 'loading' ? 'Loading…' : events.state.value === 'failed' ? `Could not load this list: ${events.error.value}` : 'No events match.' }}</p>
      </div>
      <PageBar id="lg-pages" :p="events.pages" back="Newer" forward="Older" />
    </div>
    <div v-if="seeAudit && audit" id="lg-audit">
      <div class="row mb-3">
        <input id="au-q" v-model="aq" class="field" placeholder="filter by user, IP, action, target…" aria-label="Filter the audit trail" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false">
        <span class="flex-1" />
        <button id="au-export" class="btn btn-sm" type="button" @click="download('/api/audit/download')">Download audit (CSV)</button>
        <template v-if="can('users.view')"><button id="au-review" class="btn btn-sm" type="button" @click="review">Access review (CSV)</button><button type="button" class="hint-btn" :aria-expanded="hint" aria-label="More about this" @click="hint = !hint">?</button><div v-if="hint" class="hint-detail">Every account and sign-in with its rights, for a periodic access review. Needs elevation. The export is audited.</div></template>
      </div>
      <DataTable id="au-table" fold="mid" :heads="['Time', 'Actor', 'IP', 'Action', 'Target', 'Result']" :count="trail.rows.value.length" :state="trail.state.value" :error="trail.error.value" empty="No audit entries match.">
        <tr v-for="r in trail.pages.rows" :key="r.id"><td class="muted small nw">{{ fmtMs(r.ts) }}</td><td class="nw">{{ r.actor }}</td><td class="font-mono small addr">{{ r.ip }}</td><td class="font-mono small nw">{{ r.action }}</td><td class="small grow">{{ r.target }}</td><td><span class="chip" :class="r.result === 'ok' ? 'ok' : 'err'">{{ r.result }}</span></td></tr>
      </DataTable>
      <PageBar id="au-pages" :p="trail.pages" back="Newer" forward="Older" />
    </div>
  </div>
</template>
