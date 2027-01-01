<script setup lang="ts">
import { computed, shallowRef } from 'vue'
import { RouterLink } from 'vue-router'
import StatusBar from '@/components/StatusBar.vue'
import { download, ensureElevated } from '@/lib/actions'
import { api } from '@/lib/api'
import { fmtMs } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { fromOldLink } from '@/lib/pages'
import { can } from '@/lib/session'
import { type Check, byCriterion, countOf, openOf, statusOf } from '@/lib/soc2'

const WORDS = { pass: ['OK', 'ok'], warn: ['Check', 'warn'], fail: ['Fix', 'err'], unknown: ['Unknown', ''] } as const
const report = useLoad(() => api('/api/compliance'), { perm: 'compliance.view' })
const chain = useLoad(() => api('/api/audit/verify'), { perm: 'audit.view' })
const trail = useLoad<any[]>(() => api('/api/audit?limit=8'), { perm: 'audit.view' })
const checks = computed<Check[]>(() => report.data.value?.checks ?? [])
const counts = computed(() => countOf(checks.value))
const open = computed(() => openOf(checks.value))
const criteria = computed(() => byCriterion(checks.value))
const shown = shallowRef('')
const percent = computed(() => (checks.value.length ? Math.floor(counts.value.pass / checks.value.length * 100) : 0))
const refresh = () => { void report.load(); void chain.load(); void trail.load() }
const review = guard(async () => { await ensureElevated(); download('/api/access-review?format=csv') })
const note = computed(() => ({ loading: 'Loading…', locked: 'This page is locked. Refresh, then confirm with your code or password.', ready: '', denied: "Your account's permissions do not include the security checks.", failed: `Could not load the checks: ${report.error.value}` }[report.state.value]))
</script>

<template>
  <p v-if="note" id="s2-state" class="muted mb-3" role="status">{{ note }}</p>
  <div class="s2-grid">
    <div id="s2-score" class="card" data-section="score">
      <div class="row mb-2"><h2 class="m-0">Security checks</h2><span class="flex-1" /><button id="s2-refresh" class="btn btn-sm" type="button" @click="refresh">Refresh</button></div>
      <p class="text-4xl font-semibold">{{ percent }} %</p>
      <p class="muted small mb-3">{{ counts.pass }} of {{ checks.length }} checks are OK</p>
      <StatusBar :counts="counts" />
      <p class="mt-3 flex flex-wrap gap-1"><template v-for="(w, s) in WORDS" :key="s"><span v-if="counts[s]" class="chip" :class="w[1]">{{ counts[s] }} {{ w[0].toLowerCase() }}</span></template></p>
      <p class="muted small mt-3">{{ report.data.value?.note }}</p>
    </div>
    <div id="s2-open" class="card s2-wide" data-section="attention">
      <div class="row mb-2"><h2 class="m-0">Needs attention</h2><span class="flex-1" /><RouterLink class="btn btn-sm" to="/compliance/checks">All checks and fixes</RouterLink></div>
      <p v-if="checks.length && !open.length" class="muted">All checks are OK.</p>
      <ul class="grid gap-2">
        <li v-for="c in open.slice(0, 6)" :key="c.id ?? c.title" class="flex items-start gap-2">
          <span class="chip shrink-0" :class="WORDS[statusOf(c)][1]">{{ WORDS[statusOf(c)][0] }}</span>
          <span class="min-w-0 flex-1"><RouterLink :to="(c.link && fromOldLink('/', `#${c.link}`)) || '/compliance/checks'">{{ c.title }}</RouterLink> <span class="muted small">{{ c.criteria }}</span><span v-if="c.detail" class="muted small block">{{ c.detail }}</span></span>
        </li>
      </ul>
      <p v-if="open.length > 6" class="muted small mt-2">And {{ open.length - 6 }} more.</p>
    </div>
  </div>

  <div id="s2-criteria" class="card mt-4" data-section="criteria">
    <h2>Checks by criterion</h2>
    <div class="grid gap-3 @md:grid-cols-2 @4xl:grid-cols-3">
      <div v-for="k in criteria" :key="k.code" class="s2-criterion min-w-0 rounded-lg border border-neutral-200 p-3 dark:border-neutral-800">
        <div class="row mb-1"><span class="font-semibold">{{ k.code }}</span><span class="flex-1" /><span class="small" :class="k.counts.fail ? 'text-red-600 dark:text-red-400' : 'muted'">{{ k.counts.pass }} of {{ k.total }} OK</span></div>
        <p class="muted small mb-2">{{ k.name }}</p>
        <StatusBar :counts="k.counts" />
        <template v-if="k.open.length">
          <button class="link small mt-2" type="button" :aria-expanded="shown === k.code" @click="shown = shown === k.code ? '' : k.code">{{ shown === k.code ? 'Hide' : 'Show' }} {{ k.open.length }} to look at</button>
          <ul v-if="shown === k.code" class="small mt-1 grid gap-1"><li v-for="c in k.open" :key="c.id ?? c.title"><span class="chip" :class="WORDS[statusOf(c)][1]">{{ WORDS[statusOf(c)][0] }}</span> {{ c.title }}</li></ul>
        </template>
      </div>
    </div>
  </div>

  <div class="s2-grid mt-4">
    <div id="s2-evidence" class="card" data-section="evidence">
      <h2>Evidence</h2>
      <p v-if="chain.data.value" class="mb-3"><span id="s2-chain" class="chip" :class="chain.data.value.ok ? 'ok' : 'err'">{{ chain.data.value.ok ? 'Audit trail intact' : `Audit trail broken at #${chain.data.value.first_bad_id}` }}</span> <span class="muted small">{{ chain.data.value.rows }} entries</span></p>
      <div v-if="can('audit.view')" class="grid justify-items-start gap-2">
        <button id="s2-audit" class="btn btn-sm" type="button" @click="download('/api/audit/download')">Download audit trail (CSV)</button>
        <button v-if="can('users.view')" id="s2-review" class="btn btn-sm" type="button" @click="review">Download access review (CSV)</button>
      </div>
      <p v-else class="muted small">Your account's permissions do not include the audit trail.</p>
      <p class="muted small mt-3">Keep these files with the date of your review. TapKVM records each download.</p>
    </div>
    <div v-if="can('audit.view')" id="s2-recent" class="card s2-wide" data-section="recent">
      <div class="row mb-2"><h2 class="m-0">Latest audit entries</h2><span class="flex-1" /><RouterLink class="btn btn-sm" to="/logs">Logs &amp; audit</RouterLink></div>
      <ul class="grid gap-1.5">
        <li v-for="r in trail.data.value" :key="r.id" class="small flex flex-wrap items-baseline gap-x-2"><span class="muted">{{ fmtMs(r.ts) }}</span><span class="font-mono">{{ r.action }}</span><span>{{ r.actor }}</span><span class="muted min-w-0 break-words">{{ r.target }}</span><span v-if="r.result !== 'ok'" class="chip err">{{ r.result }}</span></li>
      </ul>
      <p v-if="trail.data.value && !trail.data.value.length" class="muted">No audit entries yet.</p>
    </div>
  </div>
</template>
