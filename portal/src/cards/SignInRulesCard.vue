<script setup lang="ts">
import { reactive, watch } from 'vue'
import HintText from '@/components/HintText.vue'
import PageForm from '@/components/PageForm.vue'
import { api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'
import { NUMBER } from '@/lib/field'
import { useLoad } from '@/lib/load'
import { can } from '@/lib/session'

const rules = useLoad(() => api('/api/sign-in-rules'), { perm: 'settings.view' })
const form = reactive({ require_totp: false, password_min_length: 8 })
watch(rules.data, (r) => Object.assign(form, { require_totp: !!r.require_totp, password_min_length: r.password_min_length }))
async function save() {
  await post('/api/sign-in-rules', { ...form })
  toast('Sign-in rules saved')
  await rules.load()
}
</script>

<template>
  <div class="card" data-section="rules">
    <h2>Sign-in rules</h2>
    <PageForm id="sr-form" :submit="save">
      <label class="flex items-start gap-2"><input id="sr-totp" v-model="form.require_totp" type="checkbox" class="mt-1"><span><b>Authenticator needed</b> for accounts that can make serious changes<br><span class="muted small">People without one can still sign in and set it up (Your account, above), but make no serious change until they have. Nobody can turn theirs off while this is on.</span></span></label>
      <div class="mt-3 max-w-xs"><label class="label" for="sr-min">Shortest password (characters)</label><input id="sr-min" v-model="form.password_min_length" class="field w-full" min="8" max="64" required data-setting="auth.password_min_length" v-bind="NUMBER"></div>
      <HintText>Common passwords, board defaults (raspberry, orangepi…), passwords containing the user name and runs like 12345678 are refused unless you confirm the risk.<template #more>Length: the shortest password above up to 128 characters. Applies to new and changed passwords. Needs your password.</template></HintText>
      <p v-if="can('security.manage')" class="mt-3"><button class="btn btn-primary" type="submit" :disabled="!rules.data.value">Save</button></p>
    </PageForm>
  </div>
</template>
