<script setup lang="ts">
import { computed, reactive, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import TimeSyncDialog from '@/components/TimeSyncDialog.vue'
import { api, post } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { fmtTime } from '@/lib/format'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { uniqueList } from '@/lib/pure.js'
import { can } from '@/lib/session'

const manage = can('settings.manage')
const secs = (ms: number) => (ms / 1000).toFixed(1)
const clock = useLoad(async () => {
  const t0 = Date.now()
  const r = await api('/api/clock')
  const t1 = Date.now()
  // Above zero: the box is ahead of this browser.
  return { ...r, trip: t1 - t0, skew: r.status.now_ms - (t0 + t1) / 2 }
}, { perm: 'settings.view' })
const c = computed(() => clock.data.value?.status)
const rows = computed<[string, unknown][]>(() => {
  const r = clock.data.value, fix = c.value?.last_fix
  return r ? [
    ['Server time', new Date(c.value.now_ms).toLocaleString()], ['Difference to this browser', `${r.skew >= 0 ? '+' : ''}${secs(r.skew)} s (round trip ${r.trip} ms)`],
    ['Last correction', fix && `${fix.source}: ${secs(fix.delta_ms)} s at ${fmtTime(fix.at)}`], ['Last trusted time saved', r.last_good && fmtTime(r.last_good)],
  ] : []
})
const form = reactive({ ntp: '', https: '', https_enabled: false, browser_fix: false })
watch(clock.data, (r) => Object.assign(form, { ntp: uniqueList(r.ntp_servers).join(' '), https: uniqueList(r.https_sources).join(' '), https_enabled: r.https_enabled, browser_fix: r.browser_fix }))
const words = (v: string) => v.split(/[\s,]+/).filter(Boolean)
async function save() {
  await post('/api/clock/settings', { ntp_servers: words(form.ntp), https_sources: words(form.https), https_enabled: form.https_enabled, browser_fix: form.browser_fix })
  toast('Time settings saved')
  await clock.load()
}
const sync = guard(async () => {
  const result = await post('/api/clock/sync')
  void clock.load()
  await openDialog(TimeSyncDialog, { result }).catch(() => {})
})
const fromBrowser = guard(async () => {
  const r = await post('/api/clock/set', { client_time_ms: Date.now() })
  toast(`Clock corrected by ${secs(r.delta_ms)} s`)
  await clock.load()
})
</script>

<template>
  <div class="card" data-section="time">
    <div class="row"><h2 class="!m-0">Time</h2><span class="flex-1" /><span id="tm-chip" class="chip" :class="c && (c.trusted ? 'ok' : 'warn')">{{ !c ? '…' : !c.trusted ? 'not synchronised' : c.synced ? 'NTP synchronised' : 'corrected' }}</span></div>
    <p v-if="clock.state.value === 'failed'" class="muted">{{ clock.error.value }}</p>
    <KeyValues id="tm-kv" class="mt-2" :rows="rows" />
    <HintText>Many boards have no battery-backed clock.<template #more>TapKVM corrects it automatically: NTP (incl. servers your router announces), then HTTPS time from the sources below, never backwards after a power cut, and from an admin's browser at sign-in. A synchronised NTP clock is never overridden.</template></HintText>
    <div v-if="manage" class="row mt-2"><button id="tm-sync" class="btn btn-sm" type="button" @click="sync">Sync now</button><button v-if="c && !c.synced" id="tm-browser" class="btn btn-sm" type="button" @click="fromBrowser">Set clock from this browser</button></div>
    <PageForm id="tm-form" class="grid gap-x-4 @md:grid-cols-2 mt-2" :submit="save">
      <div><label class="label" for="tm-ntp">Extra NTP servers (your own, space-separated)</label><input id="tm-ntp" v-model="form.ntp" class="field w-full" placeholder="ntp.lan 192.168.1.1" v-bind="PLAIN"></div>
      <div><label class="label" for="tm-src">HTTPS time sources</label><input id="tm-src" v-model="form.https" class="field w-full" inputmode="url" v-bind="PLAIN"></div>
      <label class="check"><input id="tm-https" v-model="form.https_enabled" type="checkbox"> Use HTTPS time when NTP is unreachable</label>
      <label class="check"><input id="tm-browserfix" v-model="form.browser_fix" type="checkbox"> Correct the clock from an admin's browser at sign-in</label>
      <div v-if="manage" class="row mt-2 @md:col-span-2"><button id="tm-save" class="btn btn-primary" type="submit" :disabled="!c">Save</button></div>
    </PageForm>
  </div>
</template>
