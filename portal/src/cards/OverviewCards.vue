<script setup lang="ts">
import { computed } from 'vue'
import KeyValues from '@/components/KeyValues.vue'
import StatusBar from '@/components/StatusBar.vue'
import { BACKGROUND, api } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { fmtMs, fmtTime } from '@/lib/format'
import { useLoad } from '@/lib/load'
import { notices } from '@/lib/notices'
import { accessCard, backupCard, controlCard, healthCard, jobsCard, updatesCard } from '@/lib/overview'
import { noticeView } from '@/lib/pure.js'
import { can } from '@/lib/session'
import { type Check, countOf, openOf } from '@/lib/soc2'
import { clock, status } from '@/lib/status'
import BellDialog from '@/components/BellDialog.vue'

// Each minute, and not as an action of the person: an idle sign-in still ends.
const every = () => 60_000
const quiet = (url: string) => (poll: boolean) => api(url, poll ? BACKGROUND : {})
const jobs = useLoad(quiet('/api/jobs'), { perm: 'settings.view', every })
const fw = useLoad(quiet('/api/firewall'), { perm: 'settings.view', every })
const tunnel = useLoad(quiet('/api/tunnel'), { perm: 'settings.view', every })
const kvm = useLoad(quiet('/api/kvm'), { perm: 'settings.view', every })
const health = useLoad(quiet('/api/health'), { perm: 'dashboard.view', every })
const trail = useLoad<any[]>(quiet('/api/audit?limit=6'), { perm: 'audit.view', every })
// The checks ask the whole system: once for each visit.
const report = useLoad(() => api('/api/compliance'), { perm: 'compliance.view' })

const list = computed<any[]>(() => jobs.data.value?.jobs ?? [])
const job = computed(() => (list.value.length ? jobsCard(list.value, clock.value / 1000, fmtTime) : null))
const updates = computed(() => (list.value.length ? updatesCard(list.value, status.value?.server?.version, fmtTime) : null))
const backup = computed(() => backupCard(list.value.find((j) => j.id === 'backup'), fmtTime))
const access = computed(() => accessCard(fw.data.value, tunnel.data.value))
const control = computed(() => (kvm.data.value ? controlCard(kvm.data.value) : null))
const condition = computed(() => (health.data.value ? healthCard(health.data.value, fmtTime) : null))
const checks = computed<Check[]>(() => report.data.value?.checks ?? [])
const counts = computed(() => countOf(checks.value))
const worst = computed(() => openOf(checks.value).slice(0, 3))
const alerts = computed(() => notices.value.slice(0, 5).map((n) => ({ n, v: noticeView(n, clock.value) })))
const TONE: Record<string, string> = { good: 'ok', bad: 'err', warn: 'warn' }
const showBell = () => openDialog(BellDialog, {}).catch(() => {})
</script>

<template>
  <div v-if="checks.length" id="dw-checks" class="card" data-section="security">
    <div class="row"><h2 class="!m-0">Security checks</h2><span class="flex-1" /><RouterLink class="small" to="/compliance/soc2">Details</RouterLink></div>
    <p class="big mt-2">{{ counts.pass }} of {{ checks.length }} OK</p>
    <StatusBar class="mt-2" :counts="counts" />
    <ul class="small mt-3 grid gap-1"><li v-for="c in worst" :key="c.id ?? c.title" class="flex items-start gap-2"><span class="chip shrink-0" :class="c.status === 'fail' ? 'err' : c.status === 'warn' ? 'warn' : ''">{{ c.status === 'fail' ? 'Fix' : c.status === 'warn' ? 'Check' : 'Unknown' }}</span><span>{{ c.title }}</span></li></ul>
  </div>
  <div v-if="access" id="dw-access" class="card" data-section="access">
    <div class="row"><h2 class="!m-0">Network protection</h2><span class="flex-1" /><span class="chip" :class="access.chip[1]">{{ access.chip[0] }}</span></div>
    <KeyValues class="mt-2" :rows="access.rows" /><p class="small mt-2"><RouterLink to="/settings/network">Network settings</RouterLink></p>
  </div>
  <div v-if="condition" id="dw-health" class="card" data-section="condition">
    <div class="row"><h2 class="!m-0">System health</h2><span class="flex-1" /><span class="chip" :class="condition.chip[1]">{{ condition.chip[0] }}</span></div>
    <KeyValues class="mt-2" :rows="condition.rows" /><p class="small mt-2"><RouterLink to="/system/health">All health checks</RouterLink></p>
  </div>
  <div v-if="control" id="dw-control" class="card" data-section="control">
    <div class="row"><h2 class="!m-0">Keyboard and mouse</h2><span class="flex-1" /><span class="chip" :class="control.chip[1]">{{ control.chip[0] }}</span></div>
    <KeyValues class="mt-2" :rows="control.rows" /><p class="small mt-2"><RouterLink to="/settings/remote">Remote control settings</RouterLink></p>
  </div>
  <div v-if="updates" id="dw-updates" class="card" data-section="updates">
    <div class="row"><h2 class="!m-0">Updates</h2><span class="flex-1" /><span class="chip" :class="updates.chip[1]">{{ updates.chip[0] }}</span></div>
    <KeyValues class="mt-2" :rows="updates.rows" /><p class="small mt-2"><RouterLink to="/system/maintenance">Update TapKVM</RouterLink></p>
  </div>
  <div v-if="backup" id="dw-backup" class="card" data-section="backup">
    <div class="row"><h2 class="!m-0">Backup</h2><span class="flex-1" /><span class="chip" :class="backup.chip[1]">{{ backup.chip[0] }}</span></div>
    <KeyValues class="mt-2" :rows="backup.rows" /><p class="small mt-2"><RouterLink to="/system/storage">Storage and backup</RouterLink></p>
  </div>
  <div v-if="job" id="dw-jobs" class="card" data-section="jobs">
    <div class="row"><h2 class="!m-0">Jobs</h2><span class="flex-1" /><span class="chip" :class="job.chip[1]">{{ job.chip[0] }}</span></div>
    <ul v-if="job.failed.length" class="small mt-2 grid gap-1"><li v-for="j in job.failed" :key="j.id"><b>{{ j.title }}</b>: {{ j.result }}</li></ul>
    <KeyValues class="mt-2" :rows="job.rows" /><p class="small mt-2"><RouterLink to="/system/jobs">All jobs</RouterLink></p>
  </div>
  <div id="dw-alerts" class="card" data-section="alerts">
    <div class="row"><h2 class="!m-0">Tasks and alerts</h2><span class="flex-1" /><button class="btn btn-sm" type="button" @click="showBell">Show all</button></div>
    <p v-if="!alerts.length" class="muted small mt-2">Nothing here.</p>
    <ul v-else class="small mt-2 grid gap-2"><li v-for="{ n, v } in alerts" :key="n.id" class="flex items-start gap-2"><span class="chip shrink-0" :class="TONE[v.tone]">{{ v.state }}</span><span>{{ n.title }} <span class="muted">{{ v.meta }}</span></span></li></ul>
  </div>
  <div v-if="can('audit.view') && trail.data.value" id="dw-trail" class="card" data-section="activity">
    <div class="row"><h2 class="!m-0">Last changes</h2><span class="flex-1" /><RouterLink class="small" to="/logs#audit">Audit trail</RouterLink></div>
    <ul class="small mt-2 grid gap-1"><li v-for="r in trail.data.value" :key="r.id" class="flex flex-wrap items-baseline gap-x-2"><span class="muted">{{ fmtMs(r.ts) }}</span><b>{{ r.actor }}</b><span class="font-mono">{{ r.action }}</span><span v-if="r.result !== 'ok'" class="chip">{{ r.result }}</span></li></ul>
  </div>
</template>
