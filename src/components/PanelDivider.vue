<script setup lang="ts">
import { shallowRef } from 'vue'

const props = defineProps<{ side: 'left' | 'right'; width: number; min: number; max: number; label: string }>()
const emit = defineEmits<{ resize: [width: number]; commit: [] }>()
const drag = shallowRef<{ pointerId: number; x: number; width: number } | null>(null)

function resize(width: number) {
  const next = Math.min(props.max, Math.max(props.min, Math.round(width)))
  if (next !== props.width) emit('resize', next)
}

function start(event: PointerEvent) {
  if (event.button !== 0 || drag.value) return
  const separator = event.currentTarget as HTMLElement
  separator.setPointerCapture(event.pointerId)
  separator.focus({ preventScroll: true })
  event.preventDefault()
  drag.value = { pointerId: event.pointerId, x: event.clientX, width: props.width }
}

function move(event: PointerEvent) {
  const start = drag.value
  if (start?.pointerId !== event.pointerId) return
  const change = event.clientX - start.x
  resize(start.width + (props.side === 'left' ? change : -change))
}

function end(event: PointerEvent) {
  if (drag.value?.pointerId !== event.pointerId) return
  drag.value = null
  emit('commit')
}

function onKeydown(event: KeyboardEvent) {
  let next: number
  switch (event.key) {
    case 'ArrowLeft': next = props.width + (props.side === 'left' ? -16 : 16); break
    case 'ArrowRight': next = props.width + (props.side === 'left' ? 16 : -16); break
    case 'Home': next = props.min; break
    case 'End': next = props.max; break
    default: return
  }
  event.preventDefault()
  resize(next)
  emit('commit')
}
</script>

<template>
  <div
    class="panel-divider"
    :class="['panel-divider-' + side, { 'is-dragging': drag }]"
    role="separator"
    tabindex="0"
    aria-orientation="vertical"
    :aria-label="label"
    :aria-valuemin="min"
    :aria-valuemax="max"
    :aria-valuenow="width"
    :title="label"
    @keydown="onKeydown"
    @pointerdown="start"
    @pointermove="move"
    @pointerup="end"
    @pointercancel="end"
    @lostpointercapture="end"
  />
</template>
