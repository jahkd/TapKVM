<script setup lang="ts">
import { computed, onMounted, onScopeDispose, shallowRef } from 'vue'
import { RouterLink } from 'vue-router'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import { BACKGROUND, api, post } from '@/lib/api'
import { ask } from '@/lib/ask-fields'
import { confirmDialog, toast } from '@/lib/dialogs'
import { saveFile } from '@/lib/files'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { runJob } from '@/lib/jobs'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { LYNIS_NOTE, lynisCheck, lynisNote } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { loadTools, notInstalled } from '@/lib/tools'

const mayFix = can('compliance.fix'), maySchedule = can('security.manage')
/** The report that View picked, or null for the newest. */
const picked = shallowRef<number | null>(null)
let started = false
const scan = useLoad(async (poll) => {
  // A scan that this page started ends on its own report, the newest.
  if (poll && started) picked.value = null
  const r = await api(`/api/lynis${picked.value ? `?report=${picked.value}` : ''}`, poll ? BACKGROUND : {})
  if (!r.running) started = false
  return r
}, { perm: 'compliance.view', every: (r: any) => (r.running ? 15_000 : null) })
const show = (id: number | null) => { picked.value = id; return scan.load() }
onMounted(() => { loadTools().catch(() => {}) })

const r = scan.data
const accepted = computed<Record<string, any>>(() => r.value?.accepted ?? {})
const all = computed<any[]>(() => r.value?.report?.findings ?? [])
const unanswered = computed(() => all.value.filter((f) => !accepted.value[f.id]))
const warnings = computed(() => unanswered.value.filter((f) => f.kind === 'warning').length)
const meta = computed<any>(() => r.value?.report?.meta ?? {})
const chip = computed<[string, string]>(() => {
  const v = r.value
  if (!v) return ['…', '']
  if (v.running) return ['scan running…', '']
  if (!v.installed) return [notInstalled(), 'warn']
  return v.report ? [`index ${meta.value.hardening_index ?? '?'}/100`, warnings.value ? 'warn' : 'ok'] : ['no scan yet', 'warn']
})
const last = (j: any) => (j?.last ? `${fmtTime(j.last)}: ${j.result || ''}` : 'not yet')
const statusRows = computed<[string, unknown][]>(() => (r.value ? [
  ['Installed', r.value.official ? `Lynis ${r.value.official} (official, signature checked)` : r.value.installed ? "the distribution's package (the update job replaces it)" : 'no'],
  ['Last update check', last(r.value.jobs?.lynis_update)], ['Last scheduled scan', last(r.value.jobs?.lynis_scan)],
] : []))
const reportRows = computed<[string, unknown][]>(() => (r.value?.report ? [
  ['Finished', meta.value.report_datetime_end], ['Lynis', meta.value.lynis_version], ['System', [meta.value.os_name, meta.value.os_version].filter(Boolean).join(' ')],
  ['Tests run', r.value.report.tests_executed], ['Open', `${warnings.value} warning(s), ${unanswered.value.length - warnings.value} suggestion(s)`], ['Accepted risks', Object.keys(accepted.value).length],
] : []))

const FILTERS = [['warning', 'Warnings'], ['suggestion', 'Suggestions'], ['new', 'New'], ['resolved', 'Resolved'], ['accepted', 'Accepted risks'], ['handled', 'Handled by TapKVM']] as const
const filter = shallowRef<(typeof FILTERS)[number][0]>('warning')
const handled = computed(() => filter.value === 'handled')
const findings = computed<any[]>(() => {
  switch (filter.value) {
    case 'accepted': return all.value.filter((f) => accepted.value[f.id])
    case 'new': return r.value?.compare?.new ?? []
    case 'resolved': return r.value?.compare?.resolved ?? []
    case 'handled': return r.value?.report?.handled ?? []
    default: return unanswered.value.filter((f) => f.kind === filter.value)
  }
})
const pages = usePaging(() => findings.value, { key: () => filter.value })

let timer = 0
onScopeDispose(() => clearTimeout(timer))
const run = guard(async () => {
  await post('/api/compliance/fix', { id: 'lynis_scan' })
  toast('Scan started. It takes several minutes.')
  started = true
  timer = window.setTimeout(() => { void show(null) }, 3000)
})
const updating = shallowRef(false)
const update = guard(async () => {
  updating.value = true
  try {
    const j = await runJob('lynis_update', 300)
    toast(j.ok ? j.result : `Update failed: ${j.result}`, !j.ok)
  } finally { updating.value = false }
  await scan.load()
})
const jobs = computed(() => [['ly-every-scan', 'Scan', r.value?.jobs?.lynis_scan], ['ly-every-update', 'Install new Lynis releases', r.value?.jobs?.lynis_update]] as [string, string, any][])
const schedule = guard(async (job: any, el: HTMLSelectElement) => {
  // After a refusal, the field shows what is still in force.
  try { await post(`/api/jobs/${encodeURIComponent(job.id)}`, { every: el.value }) } catch (e) { el.value = job.schedule; throw e }
  toast('Schedule saved')
  await scan.load()
})
const removeScan = guard(async (id: number) => {
  if (!(await confirmDialog('The report is removed from the device for good. The deletion is recorded in the audit trail.', { title: 'Delete this scan report?', action: 'Delete', danger: true }))) return
  await api(`/api/lynis/reports/${id}`, { method: 'DELETE' })
  toast('Report deleted')
  await show(null)
})
const accept = guard(async (id: string) => {
  const v = await ask({
    title: 'Accept as a known risk:', code: id, action: 'Accept risk',
    text: `It moves to Accepted risks and no longer counts as open. Say why in ${LYNIS_NOTE.min} to ${LYNIS_NOTE.max} characters (an auditor will read this).`,
    fields: [{ name: 'accept_note', label: 'Why the risk is accepted' }],
    check: (x) => { const message = lynisNote(x.accept_note).error; return message ? { name: 'accept_note', message } : null },
  })
  await post('/api/compliance/lynis', { id, note: lynisNote(v.accept_note).note, accept: true })
  toast('Risk accepted')
  await scan.load()
})
const withdraw = guard(async (id: string) => {
  await post('/api/compliance/lynis', { id, accept: false })
  toast('Accepted risk withdrawn')
  await scan.load()
})
const save = () => saveFile(new Blob([r.value.raw], { type: 'text/plain' }), `lynis-report-${String(meta.value.report_datetime_end ?? '').replace(/\D/g, '').slice(0, 12)}.dat`)
</script>

<template>
  <div v-balance class="grid-forms">
    <div class="card" data-section="scanner">
      <div class="row"><h2 class="!m-0">Lynis</h2><span class="flex-1" /><span id="ly-chip" class="chip" :class="chip[1]">{{ chip[0] }}</span></div>
      <HintText>An open-source security scanner (CISOfy, GPL-3).<template #more>TapKVM installs the official release and keeps it current: a new version is installed only if CISOfy's signature checks out.</template></HintText>
      <KeyValues id="ly-status" class="my-2" :rows="statusRows" />
      <div v-if="mayFix" class="row"><button v-if="r?.installed" id="ly-run" class="btn btn-sm btn-primary" type="button" :disabled="!!r.running" @click="run">Run scan</button><button id="ly-update" class="btn btn-sm" type="button" :disabled="updating || !r" @click="update">{{ r && !r.official && !r.installed ? 'Install Lynis' : 'Update now' }}</button></div>
    </div>
    <div class="card" data-section="schedules">
      <h2>Schedules</h2>
      <template v-for="[id, label, job] in jobs" :key="id">
        <label class="label" :for="id">{{ label }}</label>
        <select :id="id" class="field w-full" :disabled="!job || !maySchedule" :value="job?.schedule" @change="schedule(job, $event.target as HTMLSelectElement)"><option v-for="c in job?.choices" :key="c">{{ c }}</option></select>
      </template>
      <p class="muted small mt-2">Scans run at low priority, so streaming stays smooth. All jobs: <RouterLink to="/system/jobs">System → Jobs</RouterLink>.</p>
    </div>
    <div class="card wide" data-section="scans">
      <div class="row"><h2 class="!m-0">Scans</h2><span class="flex-1" /><span class="muted small">newest 20 kept</span></div>
      <DataTable id="ly-scans" fold="mid" :heads="['Scan', 'Hardening', 'Warnings', 'Suggestions', 'Lynis', '']" :count="r?.history?.length ?? 0" :state="scan.state.value" :error="scan.error.value" empty="No scans kept yet. Run a scan.">
        <tr v-for="h in r?.history" :key="h.id" :class="{ 'bg-brand-500/10': h.id === r?.selected }"><td>{{ fmtTime(h.id) }}</td><td>{{ h.hardening ?? '?' }}/100</td><td>{{ h.warnings }}</td><td>{{ h.suggestions }}</td><td>{{ h.version }}</td><td class="actions"><button class="btn btn-sm" type="button" @click="show(h.id)">View</button><button v-if="mayFix" class="btn btn-sm" type="button" @click="removeScan(h.id)">Delete</button></td></tr>
      </DataTable>
    </div>
    <div id="ly-card" class="card wide" data-section="findings">
      <div class="row"><h2 class="!m-0">Findings</h2><span v-if="r?.selected" id="ly-which" class="muted small"> · scan of {{ fmtTime(r.selected) }}</span></div>
      <KeyValues id="ly-kv" class="my-2" :rows="reportRows" />
      <div class="row">
        <button id="ly-dl" class="btn btn-sm" type="button" :disabled="!r?.raw" @click="save">Download report</button><span class="flex-1" />
        <div id="ly-filter" class="tabs" role="tablist"><button v-for="[key, name] in FILTERS" :key="key" type="button" role="tab" :aria-selected="filter === key" :class="{ active: filter === key }" @click="filter = key">{{ name }}</button></div>
      </div>
      <DataTable id="ly-table" class="mt-2" fold="wide" :heads="handled ? ['Test', 'Finding', 'How TapKVM answers it'] : ['Test', 'Finding', 'Details', 'Solution', '']" :count="findings.length" :state="scan.state.value" :error="scan.error.value" empty="Nothing here. Run a scan to see findings.">
        <template v-if="handled"><tr v-for="(f, i) in pages.rows" :key="i"><td class="font-mono">{{ f.id }}</td><td>{{ f.text }}</td><td class="small">{{ f.why }}</td></tr></template>
        <template v-else>
          <tr v-for="(f, i) in pages.rows" :key="`${f.id}-${i}`">
            <td><a :href="`https://cisofy.com/lynis/controls/${encodeURIComponent(f.id)}/`" target="_blank" rel="noopener noreferrer" class="font-mono">{{ f.id }}</a></td>
            <td>{{ f.text }}<div v-if="accepted[f.id]" class="muted small">accepted by {{ accepted[f.id].by }}, {{ fmtTime(accepted[f.id].at) }}: {{ accepted[f.id].note }}</div></td>
            <td class="small">{{ f.details }}</td>
            <td class="small">{{ f.solution }}<div v-if="lynisCheck(f)">TapKVM can set this. See the check <RouterLink to="/compliance/checks">{{ lynisCheck(f) }}</RouterLink>.</div></td>
            <td class="actions"><template v-if="mayFix"><button v-if="accepted[f.id]" class="btn btn-sm" type="button" @click="withdraw(f.id)">Withdraw</button><button v-else class="btn btn-sm" type="button" @click="accept(f.id)">Accept risk…</button></template></td>
          </tr>
        </template>
      </DataTable>
      <PageBar id="ly-pages" :p="pages" />
      <HintText>Each ID links to Lynis's own explanation of the test.<template #more>Accepting a risk needs a reason and elevated mode. The audit trail records it, and you can withdraw it. <i>New</i> and <i>Resolved</i> compare with the scan before this one.</template></HintText>
    </div>
  </div>
</template>
