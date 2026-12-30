<script setup lang="ts">
import { computed, reactive, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import { withRisk } from '@/lib/actions'
import { BACKGROUND, api } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { fmtTime } from '@/lib/format'
import { useLoad } from '@/lib/load'
import { POLL_EVERY_MS, afPollNeeded } from '@/lib/pure.js'
import { can } from '@/lib/session'

// After a change, the status settles in seconds: the card looks again for a limited time.
let since = Date.now()
let fill = true
const forward = useLoad((poll) => { if (!poll) { since = Date.now(); fill = true } return api('/api/audit/forward', poll ? BACKGROUND : {}) }, { perm: 'settings.view', every: (r: any) => (afPollNeeded(r, Date.now() - since) ? POLL_EVERY_MS : null) })
const r = forward.data
const form = reactive({ target: '', tls_fingerprint: '' })
// A quiet look leaves the fields: a person can type in them.
watch(r, (v) => { if (fill) { fill = false; Object.assign(form, { target: v.target, tls_fingerprint: v.tls_fingerprint }) } })
const text = computed(() => {
  const s = r.value?.status
  return r.value?.target ? `sent ${s.sent}, waiting ${s.queued}, dropped ${s.dropped}${s.last_sent ? `, last ${fmtTime(s.last_sent)}` : ''}${s.last_error ? ` · ${s.last_error}` : ''}` : ''
})
async function save() {
  if (!form.target && !(await confirmDialog('Stop copying the audit trail to another machine? Entries stay on this device only.', { title: 'Turn off audit forwarding', action: 'Turn off', danger: true }))) return
  await withRisk('/api/audit/forward', { ...form })
  toast('Audit forwarding saved')
  await forward.load()
}
</script>

<template>
  <div class="card" data-section="audit-forwarding">
    <div class="row"><h2 class="!m-0">Audit trail forwarding</h2><span class="flex-1" /><span id="af-chip" class="chip" :class="r?.target && (r.status.last_error ? 'err' : 'ok')">{{ !r ? '…' : !r.target ? 'off' : r.status.last_error ? 'problem' : 'on' }}</span></div>
    <HintText>A copy of every audit entry on another machine (a syslog server or SIEM), so the record survives if this device is lost or tampered with.<template #more>RFC 5424 with the entry's fields and its chain hash. Sending never slows anything down: if the receiver is away, up to 1,000 entries wait, and further ones are counted as dropped (they stay in this device's audit trail).</template></HintText>
    <PageForm id="af-form" class="grid gap-x-4 mt-2" :submit="save">
      <div><label for="af-target" class="label">Send to</label><input id="af-target" v-model="form.target" class="field w-full font-mono" name="target" placeholder="tls://siem.example.com:6514, tcp://logs.lan:601, udp://logs.lan:514 or https://…" inputmode="url" v-bind="PLAIN"></div>
      <div><label for="af-tls_fingerprint" class="label">Pinned certificate (SHA-256, tls:// only, empty = the system's CA certificates)</label><input id="af-tls_fingerprint" v-model="form.tls_fingerprint" class="field w-full font-mono" name="tls_fingerprint" v-bind="PLAIN"></div>
      <div class="row mt-2"><button v-if="can('security.manage')" class="btn btn-primary" type="submit" :disabled="!r">Save</button><span id="af-status" class="muted small">{{ text }}</span></div>
    </PageForm>
  </div>
</template>
