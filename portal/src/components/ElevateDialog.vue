<script setup lang="ts">
import { shallowRef } from 'vue'
import { session } from '@/lib/session'
import AskDialog from './AskDialog.vue'

const { minutes } = defineProps<{ minutes: number }>()
const emit = defineEmits<{ done: [answer: { code: string } | { password: string }]; close: [] }>()
const totp = session.totp
const value = shallowRef('')
</script>

<template>
  <AskDialog action="Unlock" @done="emit('done', totp ? { code: value } : { password: value })" @close="emit('close')">
    <template v-if="totp">
      <h2>Confirm with your authenticator</h2>
      <p class="muted">Enter the current 6-digit code (or a recovery code) to unlock serious actions for {{ minutes }} minutes.</p>
      <input v-model="value" class="field mt-2 w-full font-mono tracking-widest" name="code" autocomplete="one-time-code" maxlength="11" required aria-label="Authenticator or recovery code" autocapitalize="none" autocorrect="off" spellcheck="false">
    </template>
    <template v-else>
      <h2>Confirm with your password</h2>
      <p class="muted">Enter your password again to unlock serious actions for {{ minutes }} minutes.<br><span class="small">Tip: set up an authenticator app in Settings → Security.</span></p>
      <input type="text" name="username" autocomplete="username" :value="session.user" hidden readonly data-no-value>
      <input v-model="value" class="field mt-2 w-full" name="password" type="password" autocomplete="current-password" required aria-label="Your password">
    </template>
  </AskDialog>
</template>
