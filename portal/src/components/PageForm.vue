<script setup lang="ts">
import { shallowRef, useTemplateRef } from 'vue'
import { toast } from '@/lib/dialogs'
import { checkForm, clearFieldError, fieldError, formError } from '@/lib/forms.js'
import { isQuiet } from '@/lib/guard'

/** The one way a form is sent: the fields are checked first, and each error stands under its field. */
const { submit, check } = defineProps<{
  submit: (form: HTMLFormElement) => unknown
  /** One more check that the fields cannot express. */
  check?: () => { name: string; message: string } | null
}>()
const form = useTemplateRef<HTMLFormElement>('form')
const busy = shallowRef(false)

async function send() {
  const f = form.value
  if (!f || busy.value || !checkForm(f)) return
  const bad = check?.()
  if (bad) { fieldError(f, bad.name, bad.message); return }
  busy.value = true
  try {
    await submit(f)
  } catch (e) {
    if (!isQuiet(e) && !formError(f, e)) toast((e as Error).message, true)
  } finally {
    busy.value = false
  }
}
const clear = (e: Event) => clearFieldError(e.target)
</script>

<template>
  <form ref="form" novalidate @submit.prevent="send" @input="clear" @change="clear"><slot :busy="busy" /></form>
</template>
