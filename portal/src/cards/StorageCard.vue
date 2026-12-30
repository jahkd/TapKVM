<script setup lang="ts">
import { computed, reactive, shallowRef, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import PageForm from '@/components/PageForm.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { NUMBER, limits } from '@/lib/field'
import { useLoad } from '@/lib/load'
import { storageMovesJournal } from '@/lib/pure.js'
import { can } from '@/lib/session'

const KEYS = ['flush_minutes', 'security_flush_seconds', 'journal_sync_minutes', 'journal_max_mb'] as const
const store = useLoad(() => api('/api/storage'), { perm: 'settings.view' })
const s = store.data
const auto = shallowRef(false)
const form = reactive({ flush_minutes: '' as number | '', security_flush_seconds: '' as number | '', journal_on_sd: false, journal_sync_minutes: '' as number | '', journal_max_mb: '' as number | '' })
const fill = (v: any) => { for (const k of KEYS) form[k] = v[k]; form.journal_on_sd = !!v.journal_on_sd }
watch(s, (v) => { auto.value = v.auto; fill(v.auto ? v.recommended : v.settings) })
// Without Automatic, the values that a person set before come back.
const setAuto = () => { if (s.value) fill(auto.value ? s.value.recommended : s.value.manual ?? s.value.settings) }
const attrs = (key: string) => ({ ...NUMBER, ...limits(s.value?.limits, key) })
const rows = computed<[string, unknown][]>(() => {
  const v = s.value
  return v ? [
    ['Database size', `${(v.db_bytes / 1e6).toFixed(1)} MB`], ['Database saves a day', `about ${v.estimate.db_saves_per_day} (≈ ${v.estimate.db_mb_per_day} MB written)`],
    ['System log writes a day', v.estimate.journal_syncs_per_day ? `about ${v.estimate.journal_syncs_per_day}` : 'none (kept in RAM)'],
  ] : []
})
async function save() {
  const next = { ...Object.fromEntries(KEYS.map((k) => [k, Number(form[k])])), journal_on_sd: form.journal_on_sd }
  if (storageMovesJournal(s.value.settings, s.value.auto, next, auto.value) && !can('system.manage')) {
    throw new Error('Where the system log is kept, and Automatic, are system settings: they need the system.manage permission. The database intervals can be saved on their own.')
  }
  await post('/api/storage', { auto: auto.value, ...next })
  toast('Storage settings saved')
  await store.load()
}
</script>

<template>
  <div class="card" data-section="storage">
    <h2>Storage: what stays in RAM, what goes to disk</h2>
    <HintText>TapKVM keeps its logs, audit trail and settings in RAM and saves them to the system disk with a check.<template #more>Fewer saves spare flash storage (SD card, eMMC). The limits keep both the disk and the audit trail safe.</template></HintText>
    <p v-if="store.state.value === 'failed'" class="muted">{{ store.error.value }}</p>
    <PageForm id="st-form" :submit="save">
      <label class="check"><input id="st-auto" v-model="auto" type="checkbox" @change="setAuto"> Automatic: recommended for this hardware</label>
      <p v-if="s" id="st-hw" class="muted small">Detected: {{ s.hardware_summary }}.</p>
      <ul id="st-why" class="muted small list-disc pl-5 mb-2"><li v-for="r in s?.reasons" :key="r">{{ r }}</li></ul>
      <fieldset id="st-manual" :disabled="auto">
        <label class="label" for="st-flush">Save logs and settings every (minutes)</label><input id="st-flush" v-model="form.flush_minutes" class="field w-full" required v-bind="attrs('flush_minutes')">
        <label class="label" for="st-sec">Save after a security change within (seconds)</label><input id="st-sec" v-model="form.security_flush_seconds" class="field w-full" required v-bind="attrs('security_flush_seconds')">
        <p class="muted small mt-1">Sign-ins, user and permission changes and other audited actions. Kept short so audit records survive a power cut.</p>
        <label class="check mt-3"><input id="st-journal" v-model="form.journal_on_sd" type="checkbox"> Keep the Linux system log on the system disk (survives reboots)</label>
        <div v-if="form.journal_on_sd" id="st-journal-opts" class="grid gap-2 @md:grid-cols-2">
          <div><label class="label" for="st-jsync">Write it every (minutes)</label><input id="st-jsync" v-model="form.journal_sync_minutes" class="field w-full" v-bind="attrs('journal_sync_minutes')"></div>
          <div><label class="label" for="st-jmax">At most (MB)</label><input id="st-jmax" v-model="form.journal_max_mb" class="field w-full" v-bind="attrs('journal_max_mb')"></div>
        </div>
        <p class="muted small mt-1">Off: the system log is in RAM and lost at reboot (TapKVM's own log and audit trail are saved either way). Changing this needs your password.</p>
      </fieldset>
      <KeyValues id="st-kv" class="mt-3" :rows="rows" />
      <p v-if="can('settings.manage')" class="mt-3 flex gap-2"><button class="btn btn-primary" type="submit" :disabled="!s">Save</button><button id="st-defaults" class="btn" type="button" :disabled="!s || auto" @click="fill(s.defaults)">Defaults</button></p>
    </PageForm>
  </div>
</template>
