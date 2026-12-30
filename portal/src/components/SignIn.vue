<script setup lang="ts">
import { nextTick, onMounted, shallowRef, useTemplateRef } from 'vue'
import { ApiError, rawApi } from '@/lib/api'
import { cleanUsername } from '@/lib/pure.js'
import { applySession, startSession } from '@/lib/session'
import PageForm from './PageForm.vue'

const { problem = '' } = defineProps<{ problem?: string }>()
const HINT = '123456 or a recovery code'
const username = shallowRef('')
const password = shallowRef('')
const code = shallowRef('')
const codeHint = shallowRef(HINT)
const needsCode = shallowRef(false)
const error = shallowRef(problem)
const nameField = useTemplateRef<HTMLInputElement>('nameField')
const codeField = useTemplateRef<HTMLInputElement>('codeField')
onMounted(() => nameField.value?.focus())

async function signIn() {
  codeHint.value = HINT
  error.value = ''
  try {
    // The time of this browser lets the box check a code while its own clock is wrong (D40).
    const body: Record<string, unknown> = { username: cleanUsername(username.value), password: password.value, client_time_ms: Date.now() }
    if (code.value) body.totp = code.value
    const r = await rawApi('/api/login', { method: 'POST', body })
    applySession({ ...r, elevated_secs: 0 })
    startSession()
  } catch (e) {
    error.value = (e as Error).message
    const why = e instanceof ApiError ? e.code : undefined
    // With the device key locked, a recovery code goes in the same field (D140).
    if (why !== 'totp_required' && why !== 'device_key_locked' && why !== 'totp_unreadable') return
    needsCode.value = true
    if (why !== 'totp_required') codeHint.value = 'recovery code'
    await nextTick()
    codeField.value?.focus()
  }
}
</script>

<template>
  <section class="flex min-h-screen items-center justify-center p-4">
    <PageForm id="login-form" v-slot="{ busy }" class="card w-full max-w-sm" :submit="signIn">
      <div class="mb-3 flex items-center gap-2"><img class="brand-mark" src="/logo.svg" alt="" width="24" height="24"><h1>Sign in</h1></div>
      <label class="label" for="lu">Username</label>
      <input id="lu" ref="nameField" v-model="username" class="field w-full" name="username" type="text" autocomplete="username" required autocapitalize="none" autocorrect="off" spellcheck="false">
      <label class="label" for="lp">Password</label>
      <input id="lp" v-model="password" class="field w-full" name="password" type="password" autocomplete="current-password" required>
      <div v-if="needsCode">
        <label class="label" for="lt">Authenticator code</label>
        <input id="lt" ref="codeField" v-model="code" class="field w-full font-mono tracking-widest" name="otp" autocomplete="one-time-code" maxlength="11" :placeholder="codeHint" autocapitalize="none" autocorrect="off" spellcheck="false">
      </div>
      <p v-if="error" class="mt-2 text-red-600" role="alert">{{ error }}</p>
      <p class="mt-4"><button class="btn btn-primary" type="submit" :disabled="busy">{{ busy ? 'Signing in…' : 'Sign in' }}</button></p>
      <p class="muted small mt-3">Forgot your password or lost your authenticator? Ask your administrator, or see the TapKVM user guide.</p>
    </PageForm>
  </section>
</template>
