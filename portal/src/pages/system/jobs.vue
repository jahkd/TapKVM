<script setup lang="ts">
import { computed, reactive, shallowRef, watch } from 'vue'
import DataTable from '@/components/DataTable.vue'
import PageBar from '@/components/PageBar.vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import { withRisk } from '@/lib/actions'
import { BACKGROUND, api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { SYSTEM_UPDATES, askRestart } from '@/lib/jobs'
import { useLoad } from '@/lib/load'
import { usePaging } from '@/lib/paging'
import { followTask } from '@/lib/notices'
import { fromOldLink } from '@/lib/pages'
import { fmtDur, jobsPoll, suChip, suDay, suDayKey, suMoves, suNoChanges, suRows, suRunKey, suWaiting } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { clock } from '@/lib/status'

const opts = (poll: boolean) => (poll ? BACKGROUND : {})
const jobs = useLoad((poll) => api('/api/jobs', opts(poll)), { perm: 'settings.view', every: (r: any) => jobsPoll(r.jobs, false) })
const su = useLoad((poll) => api('/api/jobs/system_updates', opts(poll)), { perm: 'settings.view', every: (d: any) => (suMoves(d) ? 5000 : null) })
const rows = computed<any[]>(() => jobs.data.value?.jobs ?? [])
const d = su.data
const helper = computed(() => d.value?.helper ?? {})
const waiting = computed(() => (d.value ? suWaiting(d.value, fmtTime) : null))
const chip = computed<string[]>(() => (su.stale.value ? ['no answer', 'warn'] : d.value ? suChip(d.value) : [su.state.value === 'failed' ? 'no answer' : '…', su.state.value === 'failed' ? 'warn' : '']))
const changes = computed<any[]>(() => helper.value.run?.changes ?? [])
const changePages = usePaging(() => changes.value)
const both = () => Promise.all([jobs.load(), su.load()])
const nextText = (j: any) => (j.next == null ? '–' : j.next <= clock.value / 1000 ? 'soon' : fmtTime(j.next))
const took = (ms: number) => (ms < 60_000 ? `${ms} ms` : fmtDur(ms / 1000))

/** The form keeps what a person typed while the page polls. */
const form = reactive({ every: 'off', nth: 'first', weekday: 'sunday', date: 1, from: '', to: '', restart: 'ask' })
const edited = shallowRef(false)
watch(d, (v) => {
  if (!v || edited.value) return
  Object.assign(form, suDay(v.day), { every: v.job.schedule, from: v.from, to: v.to, restart: v.restart.mode })
})

const setSchedule = guard(async (j: any, box: HTMLSelectElement) => {
  const every = box.value
  try {
    await post(`/api/jobs/${encodeURIComponent(j.id)}`, { every })
    if (j.id === SYSTEM_UPDATES) form.every = every
    toast('Schedule saved')
  } catch (e) {
    box.value = j.schedule // refused: show what is still in force
    throw e
  } finally {
    await (j.id === SYSTEM_UPDATES ? both() : jobs.load())
  }
})
const askUpdates = () => confirmDialog('Install all updates of the operating system now? This can take an hour or more on a small board. Do not disconnect the power while it runs.', { title: 'Install system updates', action: 'Install' })
const starting = shallowRef('')
const run = guard(async (id: string, reboot = false) => {
  if (reboot && !(await askRestart())) return
  if (id === SYSTEM_UPDATES && !(await askUpdates())) return
  starting.value = id
  try {
    // A restart saves to the system disk first. If that fails, it asks to accept the risk.
    const started = await withRisk(`/api/jobs/${encodeURIComponent(id)}/run`, {})
    toast('Started. The bell shows when it ends.')
    if (started?.task) followTask(started.task).then(both).catch(() => {})
    await both()
  } finally { starting.value = '' }
})
async function save() {
  await post('/api/jobs/system_updates', { every: form.every, from: form.from, to: form.to, restart: form.restart, day: suDayKey(form) })
  edited.value = false
  toast('Schedule saved')
  await both()
}
const restart = guard(async () => {
  if (!(await askRestart())) return
  await withRisk('/api/jobs/system_updates/restart', {})
  toast('Restarting…')
  await su.refresh()
})
const later = guard(async () => {
  const r = await post('/api/jobs/system_updates/postpone', { until: 'window' })
  toast(`Restart postponed to ${fmtTime(r.after)}`)
  await su.refresh()
})

const logOpen = shallowRef(false)
const log = shallowRef<any>(null)
const readLog = guard(async (id?: string, poll?: boolean) => {
  if (!id && d.value && !helper.value.error && !helper.value.run) { log.value = null; return }
  log.value = await api(`/api/jobs/system_updates/log${id ? `?id=${encodeURIComponent(id)}` : ''}`, opts(!!poll))
})
const logText = computed(() => (log.value?.lines?.length ? `${log.value.truncated ? '(only the last lines)\n' : ''}${log.value.lines.join('\n')}` : 'No log yet.'))
watch(logOpen, (open) => { if (open) void readLog() })
// A run that starts or ends while the log is open brings its own log.
watch(() => (d.value && !helper.value.error ? suRunKey(d.value) : undefined), (key, old) => { if (logOpen.value && old !== undefined && key !== old) void readLog(undefined, true) })
</script>

<template>
  <div v-balance class="grid-forms">
    <div v-if="waiting" id="su-wait" class="card wide" data-section="restart">
      <h2>A restart is needed</h2>
      <p>{{ waiting.text }}</p>
      <div class="row mt-3">
        <button v-if="waiting.now && can('system.manage')" id="su-restart" class="btn btn-danger" type="button" @click="restart">Restart now…</button>
        <button v-if="waiting.later && can('kvm.control|system.manage')" id="su-later" class="btn" type="button" @click="later">Later</button>
      </div>
    </div>
    <div class="card wide" data-section="jobs">
      <div class="row"><h2 class="!m-0">Jobs</h2><span class="flex-1" /><span v-if="jobs.data.value?.clock_trusted === false" id="jb-clock" class="chip warn">clock not trusted: scheduled runs wait</span><button id="jb-refresh" class="btn btn-sm" type="button" @click="both">Refresh</button></div>
      <p class="muted small">Everything that runs on a timer. Change a schedule here. Jobs with a link are timed on their own page. Nothing scheduled runs while the clock is not trusted.</p>
      <DataTable id="jb-table" fold="mid" :heads="['Job', 'Schedule', 'Last run', 'Next', '']" :count="rows.length" :state="jobs.state.value" :error="jobs.error.value" empty="No jobs.">
        <tr v-for="j in rows" :key="j.id">
          <td>
            <b>{{ j.title }}</b><div class="muted small">{{ j.what }}</div>
            <details v-if="j.history?.length" class="small mt-1">
              <summary class="muted cursor-pointer">History</summary>
              <ul class="mt-1 space-y-1"><li v-for="h in j.history.slice(0, 20)" :key="h.t"><span class="chip" :class="h.ok ? 'ok' : 'err'">{{ h.ok ? 'ok' : 'failed' }}</span> {{ fmtTime(h.t) }} · {{ h.by }} · {{ took(h.ms) }}: {{ h.result }}</li></ul>
            </details>
          </td>
          <td>
            <select v-if="j.choices?.length && can(j.set_perm)" class="field" :aria-label="`How often: ${j.title}`" :value="j.schedule" @change="setSchedule(j, $event.target as HTMLSelectElement)"><option v-for="c in j.choices" :key="c">{{ c }}</option></select>
            <template v-else>{{ j.schedule || '–' }} <RouterLink v-if="j.link" class="small" :to="fromOldLink('/', j.link) ?? j.link">change</RouterLink></template>
          </td>
          <td>
            <span v-if="j.running" class="chip">running…</span>
            <template v-else-if="j.last"><span class="chip" :class="j.ok ? 'ok' : 'err'">{{ j.ok ? 'ok' : 'failed' }}</span> {{ fmtTime(j.last) }}<div class="muted small">{{ j.result }}</div></template>
            <span v-else class="muted">never</span>
          </td>
          <td class="small">{{ nextText(j) }}</td>
          <td class="actions"><button v-if="j.can_run && can(j.run_perm)" class="btn btn-sm" type="button" :disabled="j.running || starting === j.id" @click="run(j.id, j.reboot)">Run now</button></td>
        </tr>
      </DataTable>
    </div>
    <div class="card wide" data-section="updates">
      <div class="row"><h2 class="!m-0">All other system updates</h2><span class="flex-1" /><span id="su-chip" class="chip" :class="chip[1]">{{ chip[0] }}</span></div>
      <HintText>Installs all updates of the operating system once a month. It does not change TapKVM.<template #more>The times are local time on this device. The updates wait during a recording or a backup, and when space, voltage or the clock are not right. A restart by itself never comes while someone controls, records or watches.</template></HintText>
      <KeyValues v-if="d" id="su-kv" class="mt-2" :rows="suRows(d, fmtTime) as any" />
      <PageForm v-if="d && !helper.unsupported && can('system.manage')" id="su-form" class="mt-3" :submit="save" @input="edited = true">
        <div class="grid gap-x-3 gap-y-2 @md:grid-cols-2 @2xl:grid-cols-3">
          <div class="fld"><label class="small muted" for="su-every">Schedule</label><select id="su-every" v-model="form.every" class="field" name="every"><option value="off">off</option><option value="monthly">monthly</option></select></div>
          <div class="fld"><label class="small muted" for="su-nth">Day</label><select id="su-nth" v-model="form.nth" class="field" name="nth"><option v-for="n in ['first', 'second', 'third', 'fourth', 'last']" :key="n">{{ n }}</option><option value="date">day of the month</option></select></div>
          <div v-if="form.nth !== 'date'" class="fld"><label class="small muted" for="su-weekday">Weekday</label><select id="su-weekday" v-model="form.weekday" class="field" name="weekday"><option v-for="w in ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']" :key="w" :value="w.toLowerCase()">{{ w }}</option></select></div>
          <div v-else class="fld"><label class="small muted" for="su-date">Date (1 to 31)</label><input id="su-date" v-model.number="form.date" class="field" name="date" data-setting="sysupdates.day" type="number" inputmode="numeric" min="1" max="31" step="1" required autocomplete="off"></div>
          <div class="fld"><label class="small muted" for="su-from">From</label><input id="su-from" v-model="form.from" class="field" name="from" data-setting="sysupdates.from" placeholder="03:00" pattern="([01][0-9]|2[0-3]):[0-5][0-9]" data-rule="A time like 03:00 (24 hours)" maxlength="5" required autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"></div>
          <div class="fld"><label class="small muted" for="su-to">To</label><input id="su-to" v-model="form.to" class="field" name="to" data-setting="sysupdates.to" placeholder="05:00" pattern="([01][0-9]|2[0-3]):[0-5][0-9]" data-rule="A time like 05:00 (24 hours)" maxlength="5" required autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"></div>
          <div class="fld"><label class="small muted" for="su-mode">If a restart is needed</label><select id="su-mode" v-model="form.restart" class="field" name="restart"><option value="ask">ask me</option><option value="needed">restart in this window</option><option value="never">do nothing</option></select></div>
        </div>
        <div class="row mt-3"><button class="btn btn-primary" type="submit">Save</button><button id="su-run" class="btn" type="button" :disabled="!!(helper.running || helper.error) || starting === SYSTEM_UPDATES" @click="run(SYSTEM_UPDATES)">Run now…</button></div>
      </PageForm>
      <details class="mt-3">
        <summary class="cursor-pointer">Packages of the last run</summary>
        <DataTable id="su-changes" class="mt-1" :heads="['Package', 'Before', 'Now']" :count="changes.length" :state="su.state.value" :error="su.error.value" :empty="d ? suNoChanges(d) : ''">
          <tr v-for="c in changePages.rows" :key="c.name"><td class="font-mono">{{ c.name }}</td><td class="small">{{ c.old || 'new package' }}</td><td class="small">{{ c.new || 'removed' }}</td></tr>
        </DataTable>
        <PageBar id="su-pages" :p="changePages" />
      </details>
      <details id="su-log-box" class="mt-2" @toggle="logOpen = ($event.target as HTMLDetailsElement).open">
        <summary class="cursor-pointer">Log</summary>
        <label class="label" for="su-log-run">Run</label><select id="su-log-run" class="field" :value="log?.id" @change="readLog(($event.target as HTMLSelectElement).value)"><option v-for="t in log?.runs" :key="t" :value="t">{{ fmtTime(t) }}</option></select>
        <pre id="su-log" class="upd-log" tabindex="0" aria-label="Log of the run">{{ logText }}</pre>
      </details>
    </div>
  </div>
</template>
