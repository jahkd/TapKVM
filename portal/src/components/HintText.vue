<script setup lang="ts">
import { shallowRef, useId } from 'vue'

/** Short text with a "?" that opens the details. The id and the class of the caller go to the text. */
defineOptions({ inheritAttrs: false })
const open = shallowRef(false)
const id = useId()
</script>

<template>
  <p v-bind="$attrs" class="muted small mt-1"><slot /> <button type="button" class="hint-btn" :aria-controls="id" :aria-expanded="open" aria-label="More about this" @click="open = !open">?</button></p>
  <div v-show="open" :id="id" class="hint-detail"><slot name="more" /></div>
</template>
