<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useDocumentVisibility } from '@vueuse/core'
import { Activity } from '@lucide/vue'
import type { SpeedSnapshot } from '@/types'

const props = defineProps<{ profileId: string; revision: number }>()
const snapshot = ref<SpeedSnapshot | null>(null)
const failed = ref(false)
const visibility = useDocumentVisibility()
watch([() => props.profileId, visibility, () => props.revision], async ([id, visible], previous, onCleanup) => {
  if (id !== previous?.[0]) { snapshot.value = null; failed.value = false }
  if (visible !== 'visible') return
  let stopped = false
  onCleanup(() => { stopped = true })
  try {
    const data = await invoke<SpeedSnapshot | null>('profile_speed', { profileId: id })
    if (!stopped) { snapshot.value = data; failed.value = false }
  } catch {
    if (!stopped) failed.value = true
  }
}, { immediate: true })

const peak = computed(() => Math.max(1, ...(snapshot.value?.samples.map(s => s.charsPerSecond) ?? [])))
const points = computed(() => {
  const data = snapshot.value
  if (!data) return []
  return data.samples.map((s, i, items) => ({
    ordinal: data.total - items.length + i + 1,
    x: items.length === 1 ? 150 : 4 + 292 * i / (items.length - 1),
    y: 41 - 36 * s.charsPerSecond / peak.value,
    sample: s,
  }))
})
const latest = computed(() => snapshot.value?.samples.at(-1))
const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false })
const format = new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 1 })
function duration(ms: number) {
  return ms < 1000 ? format.format(ms) + ' ms' : format.format(ms / 1000) + ' 秒'
}
</script>

<template>
  <figure class="speed-chart">
    <figcaption>
      <span class="speed-title"><Activity aria-hidden="true"/>回复速度</span>
      <span v-if="snapshot && !failed" class="speed-average" title="单次速度为正文字符数除以从请求发往上游到完整回复的耗时；均速为图中各次速度的算术平均。">请求均速 <strong>{{ format.format(snapshot.average) }}</strong> 字符/秒</span>
    </figcaption>
    <template v-if="snapshot && latest && !failed">
      <div class="speed-plot">
        <div aria-hidden="true" class="speed-axis"><span>{{ format.format(peak) }}</span><span>0</span></div>
        <svg viewBox="0 0 300 46" preserveAspectRatio="none" role="img" :aria-label="'最近 ' + points.length + ' 次回复，按完成顺序排列，均速 ' + format.format(snapshot.average) + ' 字符/秒'">
          <path class="speed-grid" d="M0 5H300 M0 41H300"/>
          <polyline v-if="points.length > 1" :points="points.map(p => p.x + ',' + p.y).join(' ')"/>
          <g v-for="p in points" :key="p.ordinal">
            <title>第 {{ p.ordinal }} 次 · {{ clock.format(p.sample.completedAt) }} · {{ p.sample.chars }} 字符 / {{ duration(p.sample.elapsedMs) }} · {{ format.format(p.sample.charsPerSecond) }} 字符/秒</title>
            <circle :cx="p.x" :cy="p.y" r="2"/>
            <rect :x="p.x - Math.min(14, 146 / Math.max(1, points.length - 1))" y="0" :width="Math.min(28, 292 / Math.max(1, points.length - 1))" height="46" fill="transparent"/>
          </g>
        </svg>
      </div>
      <div class="speed-times"><span>最近 {{ points.length }} 次回复</span><span>上次 {{ duration(latest.elapsedMs) }} · {{ clock.format(latest.completedAt) }}</span></div>
    </template>
    <p v-else>{{ failed ? '暂时无法读取速度' : '暂无已完成的回复' }}</p>
  </figure>
</template>

<style scoped>
.speed-chart { margin: 18px 0 0; padding-top: 12px; border-top: 1px solid var(--border); }
figcaption, .speed-title, .speed-average, .speed-times { display: flex; align-items: center; }
figcaption, .speed-times { justify-content: space-between; flex-wrap: wrap; gap: 4px 10px; }
.speed-title { gap: 6px; font-size: 14px; font-weight: 600; }
.speed-title svg { width: 15px; height: 15px; color: var(--primary); }
.speed-average { gap: 4px; font-size: 12px; color: var(--muted-ink); }
.speed-average strong { color: var(--primary); font-size: 15px; font-variant-numeric: tabular-nums; }
.speed-plot { margin: 7px 0 2px; display: flex; gap: 6px; height: 46px; }
.speed-plot svg { flex: 1; min-width: 0; height: 100%; }
.speed-plot polyline { stroke: var(--primary); stroke-width: 2; stroke-linejoin: round; stroke-linecap: round; vector-effect: non-scaling-stroke; fill: none; }
.speed-plot circle { fill: var(--primary); }
.speed-grid { stroke: var(--border); fill: none; vector-effect: non-scaling-stroke; stroke-dasharray: 3 4; }
.speed-axis, .speed-times, p { color: var(--muted-ink); font-size: 12px; font-variant-numeric: tabular-nums; }
.speed-axis { display: flex; flex-direction: column; justify-content: space-between; text-align: right; line-height: 1; }
p { margin: 6px 0 0; }
</style>
