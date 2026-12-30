<script setup lang="ts">
import { computed } from 'vue'
import HintText from '@/components/HintText.vue'
import KeyValues from '@/components/KeyValues.vue'
import RecoveryCodes from '@/components/RecoveryCodes.vue'
import TotpDialog from '@/components/TotpDialog.vue'
import { ensureElevated } from '@/lib/actions'
import { api, post } from '@/lib/api'
import { openDialog } from '@/lib/ask'
import { confirmDialog, toast } from '@/lib/dialogs'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import { session } from '@/lib/session'

/** The person's own account: each account of the page has it. */
const me = useLoad(() => api('/api/session'))
const on = computed(() => !!me.data.value?.totp_enabled)
const showCodes = (codes: string[]) => openDialog(RecoveryCodes, { codes }).catch(() => {})
const setUp = guard(async () => {
  const code = await openDialog<string>(TotpDialog, { setup: await post('/api/me/totp/setup') })
  const r = await post('/api/me/totp/enable', { code })
  toast('Authenticator enabled. You need a code at sign-in.')
  void me.load()
  if (r.recovery_codes) await showCodes(r.recovery_codes)
})
const turnOff = guard(async () => {
  await ensureElevated() // the same code can then confirm the step
  await post('/api/me/totp/disable', { code: await openDialog<string>(TotpDialog, {}) })
  toast('Authenticator turned off')
  await me.load()
})
const newCodes = guard(async () => {
  if (!(await confirmDialog('Your current recovery codes stop working as soon as the new ones are made. Store the new ones before closing the dialog that shows them.', { title: 'Make new recovery codes', action: 'Make new codes', danger: true, check: true, checkLabel: 'I understand the current codes stop working' }))) return
  const r = await post('/api/me/totp/recovery-codes')
  void me.load()
  await showCodes(r.recovery_codes)
})
</script>

<template>
  <div class="card" data-section="account">
    <h2>Security</h2>
    <KeyValues id="sec-kv" :rows="[['Signed in as', session.user], ['Authenticator (TOTP)', me.data.value && (on ? 'on' : 'off')], ['Recovery codes left', on ? me.data.value.recovery_codes_left : null]]" />
    <div v-if="me.data.value" class="row mt-3">
      <button v-if="!on" id="totp-setup" class="btn btn-primary" type="button" @click="setUp">Set up authenticator…</button>
      <template v-else><button id="totp-off" class="btn btn-danger" type="button" @click="turnOff">Turn off authenticator…</button><button id="totp-codes" class="btn" type="button" @click="newCodes">New recovery codes…</button></template>
    </div>
    <HintText>With an authenticator app (TOTP), sign-in and serious actions need a 6-digit code.<template #more>If you lose it: <code>sudo tapkvm-server admin totp reset &lt;user&gt;</code> on the device. One-time <b>recovery codes</b> (shown when you turn the authenticator on) work in place of a code.</template></HintText>
  </div>
</template>
