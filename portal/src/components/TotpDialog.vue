<script setup lang="ts">
import { shallowRef } from 'vue'
import { CODE } from '@/lib/field'
import AskDialog from './AskDialog.vue'
import QrCode from './QrCode.vue'

/** With `setup`, a person adds the box to an authenticator app. Without it, a code turns the authenticator off. */
const { setup } = defineProps<{ setup?: { qr_svg: string; secret: string } }>()
const emit = defineEmits<{ done: [code: string]; close: [] }>()
const code = shallowRef('')
</script>

<template>
  <AskDialog :action="setup ? 'Turn on' : 'Turn off'" @done="emit('done', code)" @close="emit('close')">
    <template v-if="setup">
      <h2>Set up an authenticator app</h2>
      <p class="muted">Scan with Google Authenticator, Aegis, 1Password, Bitwarden… or type the secret. Then enter the code it shows.</p>
      <div class="row gap-5 mt-3"><QrCode :svg="setup.qr_svg" label="QR code for the authenticator app" /><div class="secret small">{{ setup.secret }}</div></div>
      <label class="label" for="dtotp-code">6-digit code</label>
    </template>
    <template v-else>
      <h2>Turn off the authenticator</h2>
      <p class="muted">Enter a current code (or a recovery code) to confirm.</p>
      <label class="label" for="dtotp-code">Authenticator or recovery code</label>
    </template>
    <input id="dtotp-code" v-model="code" class="field w-full font-mono tracking-widest" name="code" :inputmode="setup ? 'numeric' : 'text'" :maxlength="setup ? 8 : 11" required v-bind="CODE">
  </AskDialog>
</template>
