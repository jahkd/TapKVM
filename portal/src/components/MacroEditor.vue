<script setup lang="ts">
import { nextTick, reactive, shallowRef, useTemplateRef } from 'vue'
import { api, post } from '@/lib/api'
import { confirmDialog, toast } from '@/lib/dialogs'
import { PLAIN } from '@/lib/field'
import { guard } from '@/lib/guard'
import { useLoad } from '@/lib/load'
import HintText from './HintText.vue'
import PageForm from './PageForm.vue'

// The editor shows only when the box says that this account can change macros.
const macros = useLoad(() => api('/api/kvm/macros').catch(() => ({ can_edit: false, macros: [] })), { perm: 'kvm.control' })
const picked = shallowRef('')
const form = reactive({ name: '', script: '' })
const nameField = useTemplateRef<HTMLInputElement>('nameField')
const show = () => {
  const m = macros.data.value?.macros?.find((x: any) => x.name === picked.value)
  Object.assign(form, { name: m?.name ?? '', script: m?.script ?? '' })
}
async function start() { picked.value = ''; show(); await nextTick(); nameField.value?.focus() }
async function save() {
  const name = form.name.trim()
  await post('/api/kvm/macros', { name, script: form.script })
  toast('Macro saved')
  await macros.load()
  picked.value = name
  show()
}
const remove = guard(async () => {
  if (!(await confirmDialog(`Delete the macro "${picked.value}"?`, { title: 'Delete macro', action: 'Delete', danger: true }))) return
  await api(`/api/kvm/macros/${encodeURIComponent(picked.value)}`, { method: 'DELETE' })
  toast('Macro deleted')
  await macros.load()
  picked.value = ''
  show()
})
</script>

<template>
  <div v-if="macros.data.value?.can_edit" id="kvm-macros" class="mt-4">
    <h3>Macros</h3>
    <HintText>Saved key sequences that anyone who may control can run from the Live preview.<template #more>One step per line: a key or combination (<code>Enter</code>, <code>F2</code>, <code>Ctrl+Alt+Delete</code>, <code>Win+R</code>), <code>type some text</code>, or <code>wait 500</code> (milliseconds). Lines starting with <code>#</code> are comments. <b>Do not put passwords in a macro</b>: everyone who may change these settings can read it.</template></HintText>
    <div class="row"><select id="kvm-macro-pick" v-model="picked" class="field flex-1" aria-label="Macro to edit" @change="show"><option value="">New macro…</option><option v-for="m in macros.data.value.macros" :key="m.name" :value="m.name">{{ m.name }}</option></select><button id="kvm-macro-new" class="btn btn-sm" type="button" @click="start">New</button><button id="kvm-macro-del" class="btn btn-sm" type="button" :disabled="!picked" @click="remove">Delete</button></div>
    <PageForm id="kvm-macro-form" class="mt-2" :submit="save">
      <label for="macro-name" class="label">Name</label><input id="macro-name" ref="nameField" v-model="form.name" class="field w-full" name="macro_name" maxlength="40" required pattern="[\p{L}\p{N} _.+\-]{1,40}" data-rule="Up to 40 letters, digits, spaces and - _ . +" v-bind="PLAIN">
      <label for="macro-script" class="label mt-2">Steps</label><textarea id="macro-script" v-model="form.script" class="field w-full font-mono" name="script" rows="7" maxlength="4000" required placeholder="Ctrl+Alt+Delete&#10;wait 500&#10;type admin&#10;Tab" v-bind="PLAIN" />
      <div class="row mt-2"><button class="btn btn-primary" type="submit">Save macro</button></div>
    </PageForm>
  </div>
</template>
