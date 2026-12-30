<script setup lang="ts">
import { computed } from 'vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import { api } from '@/lib/api'
import { useLoad } from '@/lib/load'

const trust = useLoad(() => api('/api/hardware-trust'), { perm: 'settings.view' })
const yes = (v: unknown) => (v ? 'yes' : 'no')
function deviceKey(k: any): string {
  switch (k.mode) {
    case 'tpm': return `Sealed by the TPM${k.marker?.manufacturer ? ` (${k.marker.manufacturer})` : ''}: the secrets open only in this device`
    case 'software': return k.tpm ? `A file only TapKVM can read. ${k.note || ''}` : 'A file only TapKVM can read (no TPM)'
    case 'mismatch': return k.problem || 'TPM hardware mismatch, recovery required'
    default: return '–'
  }
}
function clockChip(r: any): string {
  const name = `${r.rtc?.device} (${r.rtc?.name})`
  switch (r.state) {
    case 'none': return 'None'
    case 'unbound': return `${name}: ${r.reason}`
    case 'ok': return `${name}, ${r.drift_secs >= 0 ? '+' : ''}${r.drift_secs} s`
    case 'problem': return r.reason
    default: return '–'
  }
}
const rows = computed<[string, unknown][]>(() => {
  const h = trust.data.value
  if (!h) return []
  const k = h.key ?? {}, c = h.crypto ?? {}, s = h.system
  return [
    ['TPM', k.tpm ? `${k.tpm.name} · TPM ${k.tpm.version_major}.x · ${k.tpm.device}` : 'None'], ['Device key', deviceKey(k)], ['Hardware clock', clockChip(h.rtc ?? {})],
    ['Crypto instructions', `${c.arch}: AES ${yes(c.aes)}, SHA ${yes(c.sha)}`],
    ['System', s && `systemd ${yes(s.systemd)}, NetworkManager ${yes(s.network_manager)}, GNU tar ${yes(s.gnu_tar)}, ${s.mac}`],
    ['Missing', (h.system_problems ?? []).join(' · ')],
  ]
})
</script>

<template>
  <div class="card" data-section="hardware">
    <h2>Hardware trust</h2>
    <p v-if="trust.state.value === 'failed'" class="muted">{{ trust.error.value }}</p>
    <KeyValues id="hw-kv" :rows="rows" />
    <HintText>With a TPM 2.0 the key that encrypts authenticator secrets is sealed in it: the database and its key are useless on other hardware.<template #more>If that TPM is later removed, swapped or cleared, the secrets stay locked (never unprotected): put it back, restore an encrypted backup, or factory-reset (<code>sudo tapkvm-server factory-reset --yes</code>). A battery-backed clock keeps the time trusted while offline and gets the network time written back.</template></HintText>
  </div>
</template>
