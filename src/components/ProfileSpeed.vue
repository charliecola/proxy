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

const latest = computed(() => snapshot.value?.samples.at(-1))
const clock = new Intl.DateTimeFormat('zh-CN', { hour: '2-digit', minute: '2-digit', second: '2-digit', hour12: false })
const format = new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 1 })
function duration(ms: number) {
  return ms < 1000 ? format.format(ms) + ' ms' : format.format(ms / 1000) + ' 秒'
}
function wordSpeed(value: number) {
  return format.format(value) + ' 字符/秒'
}

const plots = computed(() => {
  const data = snapshot.value
  const last = latest.value
  if (!data || !last) return []
  return [
    {
      key: 'firstMs' as const,
      label: '首字耗时',
      hint: '从请求发往上游到收到第一段可见正文。非流式回复按整段正文到达计。',
      average: duration(data.averageFirstMs),
      last: duration(last.firstMs),
      format: duration,
    },
    {
      key: 'charsPerSecond' as const,
      label: '完成平均字速',
      hint: '每次回复的字符数除以从请求发出到回复完成的总耗时，再取最近回复的平均。',
      average: wordSpeed(data.average),
      last: wordSpeed(last.charsPerSecond),
      format: wordSpeed,
    },
  ].map(plot => {
    const peak = Math.max(1, ...data.samples.map(sample => sample[plot.key]))
    const points = data.samples.map((sample, index, items) => ({
      ordinal: data.total - items.length + index + 1,
      x: items.length === 1 ? 100 : 4 + 192 * index / (items.length - 1),
      y: 32 - 28 * sample[plot.key] / peak,
      value: plot.format(sample[plot.key]),
      time: clock.format(sample.completedAt),
    }))
    return { ...plot, points, hitWidth: Math.min(26, 192 / Math.max(1, points.length - 1)) }
  })
})
</script>

<template>
  <figure class="speed-chart">
    <figcaption>
      <span class="speed-title"><Activity aria-hidden="true"/>回复速度</span>
      <span v-if="snapshot && latest && !failed" class="speed-sample-count">最近 {{ snapshot.samples.length }} 次</span>
    </figcaption>
    <div v-if="plots.length && !failed" class="speed-plots">
      <div v-for="plot in plots" :key="plot.key" class="speed-plot" :class="{ latency: plot.key === 'firstMs' }">
        <div class="speed-value" :title="plot.hint"><span>{{ plot.label }}</span><strong>{{ plot.average }}</strong></div>
        <svg viewBox="0 0 200 36" preserveAspectRatio="none" role="img" :aria-label="plot.label + '趋势，按回复完成顺序排列'">
          <path class="speed-grid" d="M0 4H200 M0 32H200"/>
          <polyline v-if="plot.points.length > 1" :points="plot.points.map(point => point.x + ',' + point.y).join(' ')"/>
          <g v-for="point in plot.points" :key="point.ordinal">
            <title>第 {{ point.ordinal }} 次 · {{ point.time }} · {{ point.value }}</title>
            <circle :cx="point.x" :cy="point.y" r="2"/>
            <rect :x="point.x - plot.hitWidth / 2" y="0" :width="plot.hitWidth" height="36" fill="transparent"/>
          </g>
        </svg>
        <span class="speed-latest">上次 {{ plot.last }}</span>
      </div>
    </div>
    <p v-else>{{ failed ? '暂时无法读取速度' : '暂无已完成的回复' }}</p>
  </figure>
</template>

<style scoped>
.speed-chart { margin: 18px 0 0; padding-top: 12px; border-top: 1px solid var(--border); }
figcaption, .speed-title, .speed-value { display: flex; align-items: center; }
figcaption { justify-content: space-between; gap: 8px; }
.speed-title { gap: 6px; font-size: 14px; font-weight: 600; }
.speed-title svg { width: 15px; height: 15px; color: var(--primary); }
.speed-plots { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; margin-top: 8px; }
.speed-plot { --curve: var(--primary); display: grid; gap: 5px; padding: 8px 9px; background: var(--field); border: 1px solid var(--border); border-radius: 8px; }
.speed-plot.latency { --curve: var(--subtle-ink); }
.speed-value { justify-content: space-between; flex-wrap: wrap; gap: 2px 7px; font-size: 12px; color: var(--subtle-ink); }
.speed-value strong { color: var(--ink); font-size: 14px; font-variant-numeric: tabular-nums; white-space: nowrap; }
.speed-plot svg { width: 100%; height: 36px; }
.speed-plot polyline { stroke: var(--curve); stroke-width: 1.7; stroke-linejoin: round; stroke-linecap: round; vector-effect: non-scaling-stroke; fill: none; }
.speed-plot circle { fill: var(--curve); }
.speed-grid { stroke: var(--border); fill: none; vector-effect: non-scaling-stroke; stroke-dasharray: 3 4; }
.speed-sample-count, .speed-latest, p { color: var(--muted-ink); font-size: 12px; font-variant-numeric: tabular-nums; }
p { margin: 6px 0 0; }
</style>
