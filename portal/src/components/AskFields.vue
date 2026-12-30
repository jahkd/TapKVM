<script setup lang="ts">
import { computed, reactive, shallowRef } from 'vue'
import type { AskOptions, Field } from '@/lib/ask-fields'
import { samePassword } from '@/lib/pure.js'
import AskDialog from './AskDialog.vue'

const { title, code, text, fields = [], action, check } = defineProps<AskOptions>()
const emit = defineEmits<{ done: [values: Record<string, any>]; close: [] }>()
const values = reactive<Record<string, any>>(Object.fromEntries(fields.map((f) => [f.name, f.value ?? (f.kind === 'check' ? false : '')])))
const shown = shallowRef(false)
const again = reactive<Record<string, string>>(Object.fromEntries(fields.filter((f) => f.repeat).map((f) => [f.name, ''])))
const secret = computed(() => fields.some((f) => f.kind === 'password'))
const visible = computed(() => fields.filter((f) => !f.when || f.when(values)))
const type = (f: Field) => (f.kind === 'password' ? (shown.value ? 'text' : 'password') : f.kind === 'number' ? 'number' : 'text')
const PLAIN = { autocomplete: 'off', autocapitalize: 'none', autocorrect: 'off', spellcheck: 'false' }
const attrs = (f: Field): any => ({ ...(f.kind === 'password' ? { 'autocomplete': 'new-password', 'data-lpignore': 'true', 'data-1p-ignore': '' } : PLAIN), ...f.attrs })
function test() {
  const wrong = visible.value.find((f) => f.repeat && !samePassword(values[f.name], again[f.name]))
  return wrong ? { name: `${wrong.name}2`, message: 'The two entries do not match' } : check?.(values) ?? null
}
</script>

<template>
  <AskDialog :action="action" :check="test" @done="emit('done', { ...values })" @close="emit('close')">
    <h2>{{ title }}<template v-if="code"> <span class="font-mono">{{ code }}</span></template></h2>
    <p v-if="text" class="muted">{{ text }}</p>
    <template v-for="f in visible" :key="f.name">
      <label v-if="f.kind === 'check'" class="check mt-2"><input v-model="values[f.name]" type="checkbox" :name="f.name"> {{ f.label }}</label>
      <template v-else>
        <label class="label" :for="`dlg-${f.name}`">{{ f.label }}</label>
        <select v-if="f.kind === 'select'" :id="`dlg-${f.name}`" v-model="values[f.name]" class="field w-full" :name="f.name"><option v-for="[v, t] in f.options" :key="v" :value="v">{{ t }}</option></select>
        <textarea v-else-if="f.kind === 'textarea'" :id="`dlg-${f.name}`" v-model="values[f.name]" class="field w-full font-mono text-xs" :name="f.name" rows="4" :required="f.required" v-bind="attrs(f)" />
        <input v-else :id="`dlg-${f.name}`" v-model="values[f.name]" class="field w-full" :class="{ 'font-mono': f.mono }" :name="f.name" :type="type(f)" :required="f.required" v-bind="attrs(f)">
        <template v-if="f.repeat"><label class="label" :for="`dlg-${f.name}2`">{{ f.repeat }}</label><input :id="`dlg-${f.name}2`" v-model="again[f.name]" class="field w-full" :name="`${f.name}2`" :type="type(f)" :required="f.required" v-bind="attrs({ ...f, attrs: {} })"></template>
      </template>
    </template>
    <label v-if="secret" class="check mt-1"><input v-model="shown" type="checkbox"> Show</label>
  </AskDialog>
</template>
