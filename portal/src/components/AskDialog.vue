<script setup lang="ts">
import { nextTick, onMounted, useTemplateRef } from 'vue'
import { fieldList } from '@/lib/forms.js'
import { firstFocusable } from '@/lib/pure.js'
import ModalDialog from './ModalDialog.vue'
import PageForm from './PageForm.vue'

/** A question with fields. The caller keeps the values: `done` says that they are checked. */
const { action = 'OK', check } = defineProps<{ action?: string; check?: () => { name: string; message: string } | null }>()
const emit = defineEmits<{ done: []; close: [] }>()
const body = useTemplateRef<HTMLElement>('body')
onMounted(async () => {
  await nextTick()
  const all = [...(body.value?.querySelectorAll<HTMLInputElement>('input, textarea, select') ?? [])]
  all[firstFocusable(fieldList(all))]?.focus()
})
</script>

<template>
  <ModalDialog v-slot="{ close }" @close="emit('close')">
    <PageForm :submit="() => emit('done')" :check="check">
      <div ref="body"><slot /></div>
      <div class="row mt-4 justify-end">
        <button class="btn" type="button" @click="close">Close</button>
        <button class="btn btn-primary" type="submit">{{ action }}</button>
      </div>
    </PageForm>
  </ModalDialog>
</template>
