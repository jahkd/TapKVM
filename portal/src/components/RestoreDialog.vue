<script setup lang="ts">
import { computed, shallowRef } from 'vue'
import { fmtTime } from '@/lib/format'
import AskDialog from './AskDialog.vue'

/** Step 2 of a restore (D108): what the checked backup holds, and what this device keeps. */
const { plan } = defineProps<{ plan: any }>()
const emit = defineEmits<{ done: [identity: 'keep' | 'backup']; close: [] }>()
const identity = shallowRef<'keep' | 'backup'>(plan.default_identity === 'backup' ? 'backup' : 'keep')
const facts = computed<[string, string][]>(() => {
  const r = plan.report ?? {}
  return [
    ['Made', `${r.created ? fmtTime(r.created) : 'unknown date'}${r.version ? `, TapKVM ${r.version}` : ''}${r.kind ? ` (${r.kind})` : ''}`],
    ['Where', [r.host, r.board, r.os].filter(Boolean).join(' · ') || 'not recorded (older backup)'],
    ['Encrypted', r.encrypted ? 'yes' : 'no (older plain backup)'],
    ['Linux accounts', r.linux_accounts?.length ? r.linux_accounts.join(', ') : 'none recorded'],
    ['Wi-Fi profiles', String(r.wifi_profiles ?? 0)],
  ]
})
</script>

<template>
  <AskDialog action="Restore" @done="emit('done', identity)" @close="emit('close')">
    <h2>Restore this backup?</h2>
    <table class="small mt-2"><tbody><tr v-for="[k, v] in facts" :key="k"><th class="pr-3 text-left align-top">{{ k }}</th><td>{{ v }}</td></tr></tbody></table>
    <template v-if="plan.report?.warnings?.length || plan.warnings?.length"><p class="mt-3"><strong>Note</strong></p><ul class="small list-disc pl-5"><li v-for="w in plan.report?.warnings ?? plan.warnings" :key="w">{{ w }}</li></ul></template>
    <template v-if="plan.report?.kept_settings?.length"><p class="mt-3"><strong>Kept from this device</strong> (they describe its hardware)</p><ul class="small list-disc pl-5"><li v-for="k in plan.report.kept_settings" :key="k.key"><code>{{ k.key }}</code>: kept as {{ k.kept ?? 'default' }} (backup: {{ k.backup ?? '-' }})</li></ul></template>
    <p class="muted small mt-3">Settings, Wi-Fi networks, the certificate and the audit trail come from the backup.</p>
    <p class="muted small mt-1">Everyone is signed out and every paired app pairs again. If the service does not come back within 90 s, everything is put back.</p>
    <fieldset class="mt-3">
      <legend class="font-semibold">Accounts</legend>
      <label class="check"><input v-model="identity" type="radio" name="identity" value="keep"> Keep this device's accounts, second factors and hostname (recommended)</label>
      <label class="check"><input v-model="identity" type="radio" name="identity" value="backup"> Use the backup's accounts, hostname and Linux accounts{{ plan.fresh_install ? ' (this looks like a fresh install)' : '' }}</label>
    </fieldset>
    <label class="check mt-2"><input type="checkbox" name="sure" required> I understand the service restarts</label>
  </AskDialog>
</template>
