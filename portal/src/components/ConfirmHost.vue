<script setup lang="ts">
import { nextTick, useTemplateRef, watch } from 'vue'
import { confirmState } from '@/lib/dialogs'
import ModalDialog from './ModalDialog.vue'

const cancel = useTemplateRef<HTMLButtonElement>('cancel')
const ok = useTemplateRef<HTMLButtonElement>('ok')
// A step that is hard to undo starts on Cancel.
watch(confirmState, async (s) => {
  if (!s) return
  await nextTick()
  ;(s.danger ? cancel : ok).value?.focus()
})
</script>

<template>
  <ModalDialog v-if="confirmState" :key="confirmState.message" class="confirm" aria-labelledby="confirm-title" aria-describedby="confirm-msg" @close="confirmState?.answer(false)">
    <form @submit.prevent="confirmState.answer(true)">
      <h2 id="confirm-title" class="confirm-title">{{ confirmState.title }}</h2>
      <p id="confirm-msg" class="confirm-msg">{{ confirmState.message }}</p>
      <label v-if="confirmState.check || confirmState.option" class="check mt-4">
        <input id="confirm-check" v-model="confirmState.ticked" type="checkbox"> <span>{{ confirmState.option || confirmState.checkLabel }}</span>
      </label>
      <div class="confirm-actions">
        <button ref="cancel" class="btn" type="button" @click="confirmState.answer(false)">Cancel</button>
        <button ref="ok" class="btn" :class="confirmState.danger ? 'btn-destructive' : 'btn-primary'" type="submit" :disabled="confirmState.check && !confirmState.ticked">{{ confirmState.action }}</button>
      </div>
    </form>
  </ModalDialog>
</template>
