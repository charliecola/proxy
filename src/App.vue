<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, reactive, ref, shallowReactive, watch } from 'vue'
import { Channel, invoke, isTauri } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { openPath, openUrl } from '@tauri-apps/plugin-opener'
import { useWindowSize } from '@vueuse/core'
import { ProgressIndicator, ProgressRoot } from 'reka-ui'
import { Activity, ArrowDownToLine, ArrowRight, ArrowUpRight, Check, CheckCheck, ChevronDown, ChevronRight, CircleHelp, Copy, ExternalLink, FolderOpen, Globe, GripVertical, Info, Link2, LoaderCircle, Maximize2, MessageSquareText, Minus, Moon, Network, PanelLeftClose, PanelLeftOpen, Play, Radio, RefreshCw, Save, Settings2, ShieldCheck, SlidersHorizontal, Square, Sun, Terminal, Trash2, X } from '@lucide/vue'
import AddProfileDialog from '@/components/AddProfileDialog.vue'
import BrandMark from '@/components/BrandMark.vue'
import PanelDivider from '@/components/PanelDivider.vue'
import ProfileSpeed from '@/components/ProfileSpeed.vue'
import StartupScreen from '@/components/StartupScreen.vue'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Switch } from '@/components/ui/switch'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog'
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs'
import { Textarea } from '@/components/ui/textarea'
import { Tooltip, TooltipContent, TooltipProvider, TooltipTrigger } from '@/components/ui/tooltip'
import type { Bootstrap, EngineEvent, HeaderPreset, LogEntry, ProbeMetrics, Profile, Settings, Status, UpdateInfo, UpdateProgress } from '@/types'

const settings = ref<Settings | null>(null)
const DEFAULT_PORT = 18765
const LOG_LIMIT = 600
const LAYOUT_KEY = 'proxy:panel-layout'
const LEFT_MIN = 168
const LEFT_MAX = 340
const RIGHT_MIN = 264
const RIGHT_MAX = 540
const COLLAPSED_WIDTH = 60
const CENTER_MIN = 380
// Reserve space for the main gutter, its scrollbar, and the gap between the cards.
const LAYOUT_GUTTER = 84
const { width: windowWidth } = useWindowSize()

function readPanelLayout() {
  const defaults = { leftWidth: 216, rightWidth: 360, leftCollapsed: false }
  try {
    const stored = JSON.parse(localStorage.getItem(LAYOUT_KEY) ?? '{}')
    return {
      leftWidth: Number.isFinite(stored.leftWidth) ? stored.leftWidth : defaults.leftWidth,
      rightWidth: Number.isFinite(stored.rightWidth) ? stored.rightWidth : defaults.rightWidth,
      leftCollapsed: stored.leftCollapsed === true,
    }
  } catch { return defaults }
}

const panels = reactive(readPanelLayout())
const leftMax = computed(() => Math.max(LEFT_MIN, Math.min(LEFT_MAX, windowWidth.value - LAYOUT_GUTTER - CENTER_MIN - RIGHT_MIN)))
const leftWidth = computed(() => panels.leftCollapsed ? COLLAPSED_WIDTH : Math.min(leftMax.value, Math.max(LEFT_MIN, panels.leftWidth)))
const rightMax = computed(() => Math.max(RIGHT_MIN, Math.min(RIGHT_MAX, windowWidth.value - leftWidth.value - LAYOUT_GUTTER - CENTER_MIN)))
const rightWidth = computed(() => Math.min(rightMax.value, Math.max(RIGHT_MIN, panels.rightWidth)))
function rememberPanels() {
  try { localStorage.setItem(LAYOUT_KEY, JSON.stringify(panels)) } catch { /* Layout can still be changed during this session. */ }
}
function toggleSidebar() {
  panels.leftCollapsed = !panels.leftCollapsed
  rememberPanels()
}

const status = ref<Status>({ running: false, active: 0, total: 0, revision: 0, connections: [], port: DEFAULT_PORT, local: '', lan: [], model: '', profileId: '' })
const connectionsOpen = ref(false)
const speedRevision = ref(0)
const connectionNow = ref(Date.now())
const connectionPhases = { receiving: '接收请求', waiting: '等待上游', streaming: '流式返回', responding: '接收响应' }
const logs = ref<LogEntry[]>([])
const settingsPath = ref('')
const version = ref('1.0.2')
const savedStamp = ref('')
const booted = ref(false)
const introDone = ref(false)
const startupError = ref('')
const theme = ref<'light' | 'dark'>('light')
const page = ref<'console' | 'logs'>('console')
const busy = ref(new Set<string>())
const notice = ref<{ message: string; error: boolean } | null>(null)
let noticeTimer: number | undefined
const draggedProfileId = ref<string | null>(null)
const dropTarget = ref<{ id: string; after: boolean } | null>(null)
const aboutOpen = ref(false)
const headersOpen = ref(false)
const headerPreset = ref<HeaderPreset[]>([])
const deleteOpen = ref(false)
const detail = ref<LogEntry | null>(null)
const logFilter = ref('')
const logViewport = ref<HTMLElement | null>(null)
const ip = ref('')
const ipMode = ref('')
const copied = ref('')
const updateInfo = ref<UpdateInfo | null>(null)
const updateProgress = ref<UpdateProgress | null>(null)
const updateError = ref('')
const updatePhases = { preparing: '准备下载', downloading: '正在下载', verifying: '校验文件', installing: '安装并重启' }
const updatePercent = computed(() => {
  const progress = updateProgress.value
  return progress?.totalBytes ? Math.min(100, Math.floor(progress.downloadedBytes / progress.totalBytes * 100)) : null
})
const updateStage = computed(() => updateError.value ? '更新失败' : updateProgress.value ? updatePhases[updateProgress.value.phase] : '')
const testOpen = ref(false)
const testTab = ref('answer')
function newTest() {
  return { id: '', profileId: '', profileName: '', model: '', prompt: '上海今天天气怎么样？如果你无法查询实时天气，请直接说明，不要编造天气数据。', answer: '', raw: '', request: '', state: 'idle' as 'idle' | 'running' | 'done' | 'error', error: '', metrics: null as ProbeMetrics | null }
}
const test = ref(newTest())
const testCharsPerSecond = computed(() => {
  const metrics = test.value.metrics
  return metrics && metrics.elapsedMs > 0 ? (metrics.chars * 1000 / metrics.elapsedMs).toFixed(1) : '—'
})
const runningTests = shallowReactive(new Map<string, ReturnType<typeof newTest>>())
let unlisten: UnlistenFn | undefined
const profile = computed(() => settings.value?.profiles.find(p => p.id === settings.value?.selectedId))
const selectedTest = computed(() => [...runningTests.values()].find(run => run.profileId === profile.value?.id))
const changing = computed(() => busy.value.has('apply') || busy.value.has('toggle'))
function stamp() { return settings.value ? JSON.stringify({ ...settings.value, theme: undefined }) : '' }
const dirty = computed(() => booted.value && stamp() !== savedStamp.value)
const launchOnLogin = computed({ get: () => settings.value?.launchOnLogin ?? false, set: (value: boolean) => { if (settings.value) settings.value.launchOnLogin = value } })
const autoStartProxy = computed({ get: () => settings.value?.autoStartProxy ?? false, set: (value: boolean) => { if (settings.value) settings.value.autoStartProxy = value } })
const forceReasoning = computed({ get: () => profile.value?.reasoning !== 'follow', set: (value: boolean) => { if (profile.value) profile.value.reasoning = value ? 'high' : 'follow' } })
const reasoningValue = computed({ get: () => profile.value?.reasoning === 'follow' ? 'high' : profile.value?.reasoning ?? 'high', set: (value: string) => { if (profile.value) profile.value.reasoning = value } })
const connectionMode = computed({ get: () => profile.value?.proxyUrl ? 'proxy' : 'direct', set: (value: string) => { if (profile.value) profile.value.proxyUrl = value === 'proxy' ? 'http://127.0.0.1:7890' : ''; ip.value = '' } })
const modelOptions = computed(() => [...new Set([...(profile.value?.models ?? []), profile.value?.model ?? ''].filter(Boolean))])
const localAddress = computed(() => status.value.running ? status.value.local : 'http://127.0.0.1:' + (settings.value?.port ?? DEFAULT_PORT) + '/v1')
const visibleLogs = computed(() => logs.value.filter(entry => !logFilter.value || entry.message.toLowerCase().includes(logFilter.value.toLowerCase())))
const recentRequest = computed(() => {
  for (let index = logs.value.length - 1; index >= 0; index--) {
    const rewrite = logs.value[index]?.detail
    if (rewrite?.profileId === profile.value?.id) return rewrite
  }
  return null
})
const headerRows = computed(() => recentRequest.value?.headers ?? headerPreset.value.map(header => ({ name: header.name, before: null, after: header.value })))
const headerPreview = computed(() => headerPreset.value.map(header => ({
  name: header.name,
  value: recentRequest.value ? recentRequest.value.headers.find(item => item.name === header.name)?.after ?? '未发送' : header.value,
})))
const editorDisabled = computed(() => changing.value || busy.value.has('save'))

function plain<T>(value: T): T { return JSON.parse(JSON.stringify(value)) as T }
function errorText(error: unknown) { return typeof error === 'string' ? error : error instanceof Error ? error.message : String(error) }
function dismissNotice() {
  window.clearTimeout(noticeTimer)
  noticeTimer = undefined
  notice.value = null
}
function notify(message: string, error = false) {
  window.clearTimeout(noticeTimer)
  notice.value = { message, error }
  noticeTimer = window.setTimeout(dismissNotice, error ? 6500 : 3500)
}
async function run(key: string, operation: () => Promise<void>) {
  if (busy.value.has(key)) return
  busy.value.add(key)
  try { await operation() } catch (error) { notify(errorText(error), true) } finally { busy.value.delete(key) }
}
async function save() {
  await run('save', async () => {
    if (!settings.value) return
    await invoke('save_settings', { settings: plain(settings.value) })
    savedStamp.value = stamp()
    notify(status.value.running ? '已保存；点击「应用」后用于新的请求。' : '配置已保存。')
  })
}
async function apply() {
  await run('apply', async () => {
    if (!settings.value) return
    updateStatus(await invoke<Status>('apply_settings', { settings: plain(settings.value) }))
    savedStamp.value = stamp()
    notify('配置已保存并应用。')
  })
}
async function toggle() {
  if (status.value.running) {
    await run('toggle', async () => { updateStatus(await invoke<Status>('stop_proxy')); notify('代理已停止。') })
  } else { await apply() }
}
function changePort(value: unknown) { if (settings.value) settings.value.port = Number(value) }
function selectProfile(id: string) { if (!changing.value && settings.value) { settings.value.selectedId = id; ip.value = '' } }
function addProfile(item: Profile) {
  if (!settings.value || editorDisabled.value) return
  settings.value.profiles.push(item)
  selectProfile(item.id)
  page.value = 'console'
}
function reorderProfile(id: string, target: string, after: boolean) {
  if (!settings.value || editorDisabled.value || id === target) return
  const profiles = settings.value.profiles
  const from = profiles.findIndex(item => item.id === id)
  const to = profiles.findIndex(item => item.id === target)
  if (from < 0 || to < 0) return
  const index = to + Number(after) - Number(from < to)
  if (index === from) return
  const item = profiles.splice(from, 1)[0]!
  profiles.splice(index, 0, item)
}
function moveProfileBy(id: string, step: -1 | 1) {
  const profiles = settings.value?.profiles
  if (!profiles) return
  const index = profiles.findIndex(item => item.id === id)
  const neighbor = profiles[index + step]
  if (index >= 0 && neighbor) reorderProfile(id, neighbor.id, step > 0)
}
function startProfileDrag(event: DragEvent, id: string) {
  const transfer = event.dataTransfer
  if (!transfer || editorDisabled.value) { event.preventDefault(); return }
  const grip = event.currentTarget as HTMLElement
  const row = grip.closest<HTMLElement>('.profile-row')
  if (row) {
    const bounds = row.getBoundingClientRect()
    transfer.setDragImage(row, event.clientX - bounds.left, event.clientY - bounds.top)
  }
  transfer.setData('text/plain', id)
  transfer.effectAllowed = 'move'
  draggedProfileId.value = id
}
function updateProfileDrop(event: DragEvent, id: string) {
  if (!draggedProfileId.value || editorDisabled.value) return
  if (draggedProfileId.value === id) { dropTarget.value = null; return }
  event.preventDefault()
  if (event.dataTransfer) event.dataTransfer.dropEffect = 'move'
  const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect()
  const after = event.clientY >= bounds.top + bounds.height / 2
  if (dropTarget.value?.id !== id || dropTarget.value.after !== after) dropTarget.value = { id, after }
}
function leaveProfileDrop(event: DragEvent, id: string) {
  const row = event.currentTarget as HTMLElement
  if (event.relatedTarget instanceof Node && row.contains(event.relatedTarget)) return
  if (dropTarget.value?.id === id) dropTarget.value = null
}
function endProfileDrag() {
  draggedProfileId.value = null
  dropTarget.value = null
}
function dropProfile(event: DragEvent, id: string) {
  const from = draggedProfileId.value
  if (!from) return
  event.preventDefault()
  const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect()
  reorderProfile(from, id, event.clientY >= bounds.top + bounds.height / 2)
  endProfileDrag()
}
function deleteProfile() {
  if (!settings.value || !profile.value || settings.value.profiles.length < 2) return
  if (status.value.running && status.value.profileId === profile.value.id) { notify('请先停止正在使用这份配置的代理。', true); return }
  settings.value.profiles = settings.value.profiles.filter(p => p.id !== profile.value?.id)
  settings.value.selectedId = settings.value.profiles[0]!.id; deleteOpen.value = false
}
async function refreshModels() {
  await run('models', async () => {
    if (!profile.value) return
    const selected = plain(profile.value)
    const models = await invoke<string[]>('fetch_models', { profile: selected })
    const target = settings.value?.profiles.find(p => p.id === selected.id)
    if (target) target.models = models
    notify(models.length ? '已拉取 ' + models.length + ' 个模型。' : '模型接口返回了空列表。')
  })
}
async function refreshIp() {
  await run('ip', async () => {
    if (!profile.value) return
    const selected = plain(profile.value)
    const result = await invoke<string>('fetch_ip', { profile: selected })
    if (profile.value.id === selected.id) { ip.value = result; ipMode.value = selected.proxyUrl ? 'HTTP 代理' : '直连' }
  })
}
async function copy(value: string, key: string) {
  try { await navigator.clipboard.writeText(value); copied.value = key; notify('已复制到剪贴板。') } catch (error) { notify('复制失败：' + errorText(error), true) }
}
async function clearLogs() { await run('clear', async () => { await invoke('clear_logs'); logs.value = [] }) }
async function startTest() {
  if (!profile.value) return
  if (selectedTest.value) { test.value = selectedTest.value; testOpen.value = true; return }
  const selected = plain(profile.value)
  const current = reactive(newTest())
  Object.assign(current, { id: crypto.randomUUID(), profileId: selected.id, profileName: selected.name, model: selected.model, prompt: test.value.prompt, state: 'running' })
  runningTests.set(current.id, current)
  test.value = current
  testOpen.value = true; testTab.value = 'answer'
  try {
    current.metrics = await invoke<ProbeMetrics>('probe_stream', { profile: selected, id: current.id, prompt: current.prompt })
    current.state = 'done'
  } catch (error) { current.error = errorText(error); current.state = 'error' }
  finally { runningTests.delete(current.id) }
}
function updateStatus(next: Status) {
  const { active, total, revision, connections } = status.value
  status.value = next.revision < revision ? { ...next, active, total, revision, connections } : next
}
function connectionDuration(startedAt: number) {
  const seconds = Math.floor(Math.max(0, connectionNow.value - startedAt) / 1000)
  const minutes = Math.floor(seconds / 60)
  return (minutes >= 60 ? Math.floor(minutes / 60) + ':' : '') + String(minutes % 60).padStart(2, '0') + ':' + String(seconds % 60).padStart(2, '0')
}
function receive(event: EngineEvent) {
  if (event.kind === 'status') updateStatus(event.status)
  else if (event.kind === 'speedRecorded') {
    if (event.profileId === profile.value?.id) speedRevision.value++
  }
  else if (event.kind === 'metrics') {
    if (event.revision < status.value.revision) return
    const { kind, ...metrics } = event
    Object.assign(status.value, metrics)
  }
  else if (event.kind === 'log') { logs.value.push(event.entry); if (logs.value.length > LOG_LIMIT) logs.value.splice(0, logs.value.length - LOG_LIMIT) }
  else if (event.kind === 'logsCleared') logs.value = []
  else if (event.kind === 'probe') {
    const current = runningTests.get(event.id) ?? (test.value.id === event.id ? test.value : undefined)
    if (!current) return
    if (event.phase === 'delta') current.answer += event.text ?? ''
    if (event.phase === 'raw') current.raw += event.text ?? ''
    if (event.phase === 'request') current.request = event.text ?? ''
  }
}
async function switchTheme(event: MouseEvent) {
  const next = theme.value === 'dark' ? 'light' : 'dark'
  const root = document.documentElement
  const activate = () => { theme.value = next; root.classList.toggle('dark', next === 'dark'); if (settings.value) settings.value.theme = next }
  const startTransition = (document as Document & { startViewTransition?: (callback: () => void) => { ready: Promise<void> } }).startViewTransition
  if (startTransition && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
    const transition = startTransition.call(document, activate)
    try {
      await transition.ready
      const x = event.clientX, y = event.clientY
      const radius = Math.hypot(Math.max(x, innerWidth - x), Math.max(y, innerHeight - y))
      root.animate({ clipPath: ['circle(0px at ' + x + 'px ' + y + 'px)', 'circle(' + radius + 'px at ' + x + 'px ' + y + 'px)'] }, { duration: 520, easing: 'cubic-bezier(.2,.7,.1,1)', pseudoElement: '::view-transition-new(root)' })
    } catch { activate() }
  } else activate()
  try { await invoke('save_theme', { theme: next }) } catch (error) { notify('主题保存失败：' + errorText(error), true) }
}
async function windowAction(action: 'minimize' | 'maximize' | 'close') {
  if (!isTauri()) return
  const window = getCurrentWindow()
  try { if (action === 'minimize') await window.minimize(); else if (action === 'maximize') await window.toggleMaximize(); else await window.close() } catch (error) { notify(errorText(error), true) }
}
function dragWindow(event: MouseEvent) {
  if (event.button === 0 && isTauri() && !(event.target as HTMLElement).closest('button')) void getCurrentWindow().startDragging()
}
async function checkUpdate() {
  await run('update', async () => {
    updateError.value = ''; updateProgress.value = null
    updateInfo.value = await invoke<UpdateInfo>('check_update')
  })
}
async function installUpdate() {
  if (status.value.active > 0) return
  await run('install', async () => {
    updateError.value = ''
    updateProgress.value = { phase: 'preparing', downloadedBytes: 0, totalBytes: null }
    const onProgress = new Channel<UpdateProgress>(progress => { updateProgress.value = progress })
    try { await invoke('install_update', { onProgress }) }
    catch (error) { updateError.value = errorText(error); throw error }
  })
}
function downloadSize(bytes: number) {
  if (bytes < 1024) return bytes + ' B'
  return bytes < 1024 * 1024 ? (bytes / 1024).toFixed(1) + ' KiB' : (bytes / (1024 * 1024)).toFixed(1) + ' MiB'
}
async function showConfig() {
  if (!settingsPath.value) return
  const directory = settingsPath.value.slice(0, Math.max(settingsPath.value.lastIndexOf('\\'), settingsPath.value.lastIndexOf('/')))
  await run('folder', async () => { await openPath(directory) })
}
onMounted(async () => {
  try {
    if (!isTauri()) throw new Error('请从「代理.exe」打开桌面应用。')
    unlisten = await listen<EngineEvent>('proxy:event', event => receive(event.payload))
    const result = await invoke<Bootstrap>('bootstrap')
    settings.value = result.settings; settingsPath.value = result.settingsPath; version.value = result.version
    headerPreset.value = result.headerPreset
    updateStatus(result.status); logs.value = result.logs; theme.value = result.settings.theme
    document.documentElement.classList.toggle('dark', theme.value === 'dark')
    savedStamp.value = stamp(); booted.value = true
  } catch (error) { startupError.value = errorText(error) }
})
watch(() => logs.value.at(-1)?.id, async () => { const element = logViewport.value; if (!element) return; const nearEnd = element.scrollHeight - element.scrollTop - element.clientHeight < 100; if (nearEnd) { await nextTick(); element.scrollTop = element.scrollHeight } })
watch(() => connectionsOpen.value && page.value === 'console' && status.value.active > 0, (enabled, _, onCleanup) => {
  if (!enabled) return
  connectionNow.value = Date.now()
  const timer = window.setInterval(() => { connectionNow.value = Date.now() }, 1000)
  onCleanup(() => window.clearInterval(timer))
})
onBeforeUnmount(() => {
  dismissNotice()
  unlisten?.()
})
</script>

<template>
  <TooltipProvider :delay-duration="350">
    <Transition name="startup">
      <StartupScreen v-if="(!booted || !introDone) && !startupError" :ready="booted" @complete="introDone = true"/>
    </Transition>

    <div v-if="startupError" class="startup-error"><BrandMark/><h1>暂时无法打开工作空间</h1><p>{{ startupError }}</p><Button @click="windowAction('close')">关闭窗口</Button></div>

    <div v-if="settings && profile" class="app-shell"
      :class="{ 'shell-ready': introDone, 'left-collapsed': panels.leftCollapsed }"
      :style="{ '--sidebar-width': leftWidth + 'px', '--rules-width': rightWidth + 'px' }">
      <header class="titlebar" @mousedown="dragWindow" @dblclick="windowAction('maximize')">
        <div class="titlebar-brand"><BrandMark/><span>代理</span><span class="titlebar-version">v{{ version }}</span></div>
        <div class="titlebar-workspace">
          <div class="page-title-group"><SlidersHorizontal v-if="page === 'console'"/><Terminal v-else/><h1>{{ page === 'console' ? '代理控制台' : '运行日志' }}</h1></div>
          <div class="titlebar-tools" @dblclick.stop>
            <span v-if="dirty" class="unsaved-indicator"><span/>有未保存的修改</span>
            <Tooltip><TooltipTrigger as-child><Button variant="ghost" size="icon" class="theme-toggle" :aria-label="theme === 'dark' ? '切换日间主题' : '切换夜间主题'" @click="switchTheme"><Sun v-if="theme === 'dark'"/><Moon v-else/></Button></TooltipTrigger><TooltipContent>{{ theme === 'dark' ? '日间主题' : '夜间主题' }}</TooltipContent></Tooltip>
          </div>
        </div>
        <div class="window-actions" @dblclick.stop>
          <button title="最小化" aria-label="最小化" @click="windowAction('minimize')"><Minus/></button>
          <button title="最大化" aria-label="最大化" @click="windowAction('maximize')"><Maximize2/></button>
          <button class="window-close" title="关闭到托盘" aria-label="关闭到托盘" @click="windowAction('close')"><X/></button>
        </div>
      </header>

      <aside id="profile-sidebar" class="sidebar" aria-label="工作空间">
        <div class="sidebar-heading">
          <span class="sidebar-section-label">工作空间</span>
          <Button class="panel-toggle" variant="ghost" size="icon-sm"
            :title="panels.leftCollapsed ? '展开左栏' : '收起左栏'" :aria-label="panels.leftCollapsed ? '展开左栏' : '收起左栏'"
            :aria-expanded="!panels.leftCollapsed" aria-controls="profile-sidebar" @click="toggleSidebar">
            <PanelLeftOpen v-if="panels.leftCollapsed"/><PanelLeftClose v-else/>
          </Button>
        </div>
        <button class="nav-link" :class="{ active: page === 'console' }" aria-label="代理控制台"
          :title="panels.leftCollapsed ? '代理控制台' : undefined" @click="page = 'console'"><SlidersHorizontal/><span>代理控制台</span><ChevronRight/></button>
        <button class="nav-link" :class="{ active: page === 'logs' }" aria-label="运行日志"
          :title="panels.leftCollapsed ? '运行日志' : undefined" @click="page = 'logs'"><Terminal/><span>运行日志</span><span class="nav-counter">{{ logs.length }}</span></button>
        <div class="sidebar-profile-header">
          <span class="sidebar-section-label">中转站</span>
          <AddProfileDialog :profiles="settings.profiles" :disabled="editorDisabled" @add="addProfile"/>
        </div>
        <div class="profile-list">
          <div v-for="item in settings.profiles" :key="item.id" class="profile-row"
            :class="{
              sortable: settings.profiles.length > 1 && !panels.leftCollapsed,
              'drag-source': item.id === draggedProfileId,
              'drop-before': dropTarget?.id === item.id && !dropTarget.after,
              'drop-after': dropTarget?.id === item.id && dropTarget.after,
            }" @dragover="updateProfileDrop($event, item.id)" @dragleave="leaveProfileDrop($event, item.id)" @drop="dropProfile($event, item.id)">
            <button class="profile-link" :class="{ selected: item.id === settings.selectedId }" :aria-label="item.name" :title="item.name"
              :disabled="editorDisabled" @click="selectProfile(item.id); page = 'console'">
              <span class="profile-avatar" aria-hidden="true">{{ Array.from(item.name.trim())[0] || '·' }}</span>
              <span class="profile-name">{{ item.name }}<small>{{ item.protocol === 'responses' ? 'Responses API' : 'Chat Completions' }}</small></span>
              <span v-if="status.running && status.profileId === item.id" class="live-dot"/><Check v-else-if="item.id === settings.selectedId" class="profile-check"/>
            </button>
            <button v-if="settings.profiles.length > 1 && !panels.leftCollapsed" type="button" class="profile-grip"
              :aria-label="'调整「' + item.name + '」的顺序'" title="拖动排序，或按 ↑ / ↓ 移动" :disabled="editorDisabled"
              :draggable="!editorDisabled" @dragstart="startProfileDrag($event, item.id)" @dragend="endProfileDrag"
              @keydown.up.prevent="moveProfileBy(item.id, -1)" @keydown.down.prevent="moveProfileBy(item.id, 1)"><GripVertical/></button>
          </div>
        </div>
        <div class="sidebar-bottom"><button class="nav-link about-link" aria-label="关于与更新"
          :title="panels.leftCollapsed ? '关于与更新' : undefined" @click="aboutOpen = true"><CircleHelp/><span>关于与更新</span><ArrowUpRight/></button></div>
        <PanelDivider v-if="!panels.leftCollapsed" side="left" label="拖动调整左栏宽度" :width="leftWidth"
          :min="LEFT_MIN" :max="leftMax" @resize="panels.leftWidth = $event" @commit="rememberPanels"/>
      </aside>

      <main class="main-content">
        <template v-if="page === 'console'">
          <section class="connection-banner" :class="{ online: status.running }">
            <div class="connection-summary">
            <div class="connection-symbol"><Radio v-if="status.running"/><Network v-else/></div>
            <div class="connection-heading"><div class="connection-title">{{ status.running ? '代理正在运行' : '代理未启动' }}<span class="status-pill" :class="{ connected: status.running }"><i/>{{ status.running ? '运行中' : '未启动' }}</span></div></div>
            <div class="connection-stats"><Button variant="ghost" class="connection-toggle" :class="{ expanded: connectionsOpen }" :aria-expanded="connectionsOpen" aria-controls="active-connections" @click="connectionsOpen = !connectionsOpen"><strong>{{ status.active }}</strong><span>活跃连接<ChevronDown/></span></Button><div><strong>{{ status.total }}</strong><span>累计请求</span></div></div>
            </div>
            <Transition name="connections">
              <div v-if="connectionsOpen" id="active-connections" class="connections-panel" role="region" aria-label="活跃连接">
                <div class="connections-clip"><div class="connections-body">
                  <div v-if="!status.connections.length" class="connections-empty"><Network/><span>暂无活跃连接</span></div>
                  <div v-else class="connections-scroll">
                    <table class="connections-table">
                      <thead><tr><th>请求</th><th>来源 IP / 端口</th><th>中转 / 模型</th><th>状态</th><th>用时</th></tr></thead>
                      <tbody><tr v-for="connection in status.connections" :key="connection.id">
                        <td><div class="connection-request"><span>#{{ connection.id }}</span><span>{{ connection.method }}</span></div><code :title="connection.path">{{ connection.path }}</code></td>
                        <td><code :title="connection.client">{{ connection.client }}</code></td>
                        <td><span class="connection-profile" :title="connection.profileName">{{ connection.profileName }}</span><code :title="connection.model ?? ''">{{ connection.model ?? '—' }}</code></td>
                        <td><span class="connection-phase" :class="connection.phase"><i/>{{ connectionPhases[connection.phase] }}</span></td>
                        <td class="connection-duration">{{ connectionDuration(connection.startedAt) }}</td>
                      </tr></tbody>
                    </table>
                  </div>
                </div></div>
              </div>
            </Transition>
            <div class="control-toolbar">
              <div class="primary-actions">
                <Button class="launch-button" :class="{ 'stop-button': status.running }" :disabled="editorDisabled" @click="toggle"><LoaderCircle v-if="changing" class="spin"/><Square v-else-if="status.running" class="stop-symbol"/><Play v-else class="play-symbol"/>{{ changing ? '处理中' : status.running ? '停止代理' : '启动代理' }}</Button>
                <Button variant="outline" :disabled="editorDisabled" @click="apply"><LoaderCircle v-if="busy.has('apply')" class="spin"/><Check v-else/>应用</Button>
                <Button variant="outline" :disabled="editorDisabled" @click="save"><LoaderCircle v-if="busy.has('save')" class="spin"/><Save v-else/>仅保存</Button>
              </div>
              <span class="apply-hint">应用会同时保存配置</span>
            </div>
          </section>

          <div class="editor-grid">
            <section class="surface provider-card">
              <div class="section-heading provider-heading">
                <span class="section-icon"><Link2/></span><h2>中转配置</h2>
                <Button class="probe-action" variant="outline" size="sm" @click="startTest"><LoaderCircle v-if="selectedTest" class="spin"/><MessageSquareText v-else/>{{ selectedTest ? '查看测试' : '测试流式回复' }}</Button>
                <Tooltip><TooltipTrigger as-child><Button class="delete-profile" variant="ghost" size="icon-sm" aria-label="删除当前中转" :disabled="settings.profiles.length < 2 || editorDisabled" @click="deleteOpen = true"><Trash2/></Button></TooltipTrigger><TooltipContent>删除当前中转</TooltipContent></Tooltip>
              </div>
              <div class="field-row two-columns"><div class="field"><Label for="profile-name">配置名称</Label><Input id="profile-name" v-model="profile.name" :disabled="editorDisabled" placeholder="为中转站起个名字"/></div><div class="field"><Label>上游接口</Label><Select v-model="profile.protocol" :disabled="editorDisabled"><SelectTrigger class="full-width" aria-label="上游接口"><SelectValue/></SelectTrigger><SelectContent><SelectItem value="responses">Responses</SelectItem><SelectItem value="chat">Chat Completions</SelectItem></SelectContent></Select></div></div>
              <div class="field"><Label for="base-url">API 地址<span>含接口前缀，例如 /v1</span></Label><Input id="base-url" v-model="profile.baseUrl" :disabled="editorDisabled" class="mono-input" placeholder="https://api.example.com/v1" spellcheck="false"/></div>
              <div class="field"><Label for="api-key">上游密钥<span>仅保存到本机 JSON</span></Label><Input id="api-key" v-model="profile.apiKey" :disabled="editorDisabled" class="mono-input api-key" type="text" placeholder="填写上游 API Key；上游免密钥时可留空" autocomplete="off" spellcheck="false"/></div>
              <div class="model-field field"><Label for="target-model">目标模型<span>{{ profile.models.length ? profile.models.length + ' 个远端模型' : '支持手动填写' }}</span></Label><div class="model-row"><div class="model-input-wrap"><Input id="target-model" v-model="profile.model" :disabled="editorDisabled" class="mono-input" placeholder="输入或选择模型"/><Select v-model="profile.model" :disabled="editorDisabled || !modelOptions.length"><SelectTrigger class="model-picker-trigger" aria-label="选择远端模型"><span class="sr-only">远端模型</span></SelectTrigger><SelectContent class="model-menu"><SelectItem v-for="model in modelOptions" :key="model" :value="model">{{ model }}</SelectItem></SelectContent></Select></div><Button variant="outline" :disabled="busy.has('models') || editorDisabled" @click="refreshModels"><LoaderCircle v-if="busy.has('models')" class="spin"/><ArrowDownToLine v-else/>拉取模型</Button></div></div>
              <ProfileSpeed :profile-id="profile.id" :revision="speedRevision"/>
            </section>

            <section class="surface rules-card" aria-label="请求规则">
              <PanelDivider side="right" label="拖动调整右栏宽度" :width="rightWidth"
                :min="RIGHT_MIN" :max="rightMax" @resize="panels.rightWidth = $event" @commit="rememberPanels"/>
              <div class="section-heading">
                <span class="section-icon"><Settings2/></span><h2>请求规则</h2>
              </div>
              <div class="rules-body">
              <div class="rule-block"><div class="rule-title"><Label for="override-model">覆盖客户端模型</Label><Switch id="override-model" v-model="profile.forceModel" :disabled="editorDisabled"/></div><p>{{ profile.forceModel ? '所有请求统一使用左侧的目标模型。' : '保留客户端模型；未传时使用左侧模型。' }}</p><div class="rule-foot"><span class="rule-state" :class="{ enabled: profile.forceModel }">{{ profile.forceModel ? '已开启覆盖' : '跟随客户端' }}</span><ArrowRight/><code>{{ profile.forceModel ? profile.model : 'client.model' }}</code></div>
                <div class="rule-title prompt-sync"><Label for="sync-model-prompt">同步模型提示词</Label><Switch id="sync-model-prompt" v-model="profile.syncModelPrompt" :disabled="editorDisabled || !profile.forceModel"/></div>
              </div>
              <div class="rule-block"><div class="rule-title"><Label for="override-reasoning">覆盖推理强度</Label><Switch id="override-reasoning" v-model="forceReasoning" :disabled="editorDisabled"/></div><p>{{ forceReasoning ? '将请求中的推理强度替换为下方设置。' : '保留客户端请求中的推理强度。' }}</p><Select v-model="reasoningValue" :disabled="!forceReasoning || editorDisabled"><SelectTrigger class="full-width" aria-label="推理强度"><SelectValue/></SelectTrigger><SelectContent><SelectItem v-for="effort in ['none','minimal','low','medium','high','xhigh','max','ultra']" :key="effort" :value="effort">{{ effort }}</SelectItem></SelectContent></Select><span class="field-hint">原样传递，实际支持范围取决于上游模型。</span></div>
              <div class="header-preset"><div class="header-preset-heading"><ShieldCheck/><strong>请求头</strong><Button variant="ghost" size="sm" @click="headersOpen = true">查看对照<ChevronRight/></Button></div><dl class="header-preset-values"><div v-for="header in headerPreview" :key="header.name"><dt>{{ header.name }}</dt><dd :title="header.value">{{ header.value }}</dd></div></dl></div>
              </div>
            </section>

            <section class="surface network-card"><div class="network-item"><Label>连接方式</Label><Select v-model="connectionMode" :disabled="editorDisabled"><SelectTrigger class="full-width" aria-label="连接方式"><SelectValue/></SelectTrigger><SelectContent><SelectItem value="direct">直接连接</SelectItem><SelectItem value="proxy">HTTP 代理</SelectItem></SelectContent></Select></div><div class="network-item port-field"><Label for="listen-port">监听端口</Label><Input id="listen-port" :model-value="settings.port" type="number" min="1024" max="65535" :disabled="editorDisabled" @update:model-value="changePort"/></div><div class="network-item access-field"><Label for="lan-access">允许所有 IP 访问</Label><div class="access-toggle"><Switch id="lan-access" v-model="settings.lan" :disabled="editorDisabled"/><span>{{ settings.lan ? '0.0.0.0' : '仅本机' }}</span></div></div><div class="network-item ip-field"><Label>出口 IP<span v-if="ipMode">{{ ipMode }}</span></Label><div class="ip-value"><span :class="{ muted: !ip }">{{ busy.has('ip') ? '正在查询…' : ip || '尚未查询' }}</span><Button variant="ghost" size="sm" :disabled="busy.has('ip') || editorDisabled" @click="refreshIp"><LoaderCircle v-if="busy.has('ip')" class="spin"/><Globe v-else/>查询</Button></div></div><div v-if="connectionMode === 'proxy'" class="proxy-address-field field"><Label for="outbound-proxy">HTTP 代理地址</Label><Input id="outbound-proxy" v-model="profile.proxyUrl" class="mono-input" placeholder="http://127.0.0.1:7890" :disabled="editorDisabled"/></div><div class="startup-options"><div class="rule-title"><Label for="launch-on-login">开机启动</Label><Switch id="launch-on-login" v-model="launchOnLogin" :disabled="editorDisabled"/></div><div class="rule-title"><Label for="auto-start-proxy">启动软件时开启代理</Label><Switch id="auto-start-proxy" v-model="autoStartProxy" :disabled="editorDisabled"/></div></div></section>
          </div>

          <div class="address-bar"><Link2/><span class="address-label">本机</span><code>{{ localAddress }}</code><button class="inline-copy" aria-label="复制本机地址" @click="copy(localAddress,'local')"><CheckCheck v-if="copied === 'local'"/><Copy v-else/></button><template v-if="settings?.lan"><span class="address-divider"/><span class="address-label">局域网</span><code class="lan-code">{{ status.running ? status.lan[0] || '未检测到局域网地址' : '启动后显示' }}</code><button v-if="status.running && status.lan[0]" class="inline-copy" aria-label="复制局域网地址" @click="copy(status.lan[0]!,'lan')"><CheckCheck v-if="copied === 'lan'"/><Copy v-else/></button></template><span class="key-free">客户端无需 API Key</span></div>
        </template>

        <section class="surface logs-card" :class="{ 'logs-expanded': page === 'logs' }"><div class="logs-heading"><div><Terminal/><h2>运行日志</h2><span class="log-live-label"><i/>实时</span></div><div><Input v-if="page === 'logs'" v-model="logFilter" class="log-search" placeholder="搜索日志内容" aria-label="搜索日志"/><Button variant="ghost" size="sm" :disabled="busy.has('clear') || !logs.length" @click="clearLogs"><Trash2/>清理日志</Button></div></div><div ref="logViewport" class="log-viewport"><div v-if="!visibleLogs.length" class="logs-empty"><Terminal/><span>{{ logFilter ? '没有匹配的日志' : '日志已清空，新的请求将在这里显示' }}</span></div><button v-for="entry in visibleLogs" :key="entry.id" class="log-line" :class="[{ 'has-detail': !!entry.detail }, entry.level]" :disabled="!entry.detail" @click="detail = entry"><time>{{ entry.time }}</time><span class="log-level">{{ entry.level === 'success' ? '完成' : entry.level === 'error' ? '错误' : '信息' }}</span><span class="log-message">{{ entry.message }}</span><span v-if="entry.detail" class="log-detail-link">查看改写<ChevronRight/></span></button></div><footer class="log-footer"><span><span class="tiny-dot"/>本地服务 · {{ status.running ? '监听中' : '已停止' }}</span><span>{{ logs.length }} / {{ LOG_LIMIT }} 条<span class="footer-dot">·</span>超出自动移除最早记录</span></footer></section>
      </main>
    </div>

    <Transition name="notification"><div v-if="notice" class="notification" :class="{ error: notice.error }" role="status"><Info v-if="notice.error"/><Check v-else/><span>{{ notice.message }}</span><button aria-label="关闭提示" @click="dismissNotice"><X/></button></div></Transition>

    <Dialog v-model:open="testOpen"><DialogContent class="test-dialog"><DialogHeader><DialogTitle class="dialog-heading"><span class="dialog-icon"><MessageSquareText/></span>流式测试<span class="dialog-heading-note">真实请求</span></DialogTitle><DialogDescription class="probe-target">测试中转：{{ test.profileName }} · 模型：{{ test.model }}</DialogDescription></DialogHeader><div class="test-prompt"><Label for="test-question">测试问题</Label><Textarea id="test-question" v-model="test.prompt" :disabled="test.state === 'running'" rows="2"/></div><div class="test-status" :class="test.state"><span><LoaderCircle v-if="test.state === 'running'" class="spin"/><CheckCheck v-else-if="test.state === 'done'"/><Info v-else/>{{ test.state === 'running' ? '请求已发出，等待并持续接收上游数据…' : test.state === 'done' ? '已收到正文和完整的流式结束标记' : test.error || '准备测试' }}</span><small v-if="test.metrics">首字 {{ test.metrics.firstMs }} ms · {{ testCharsPerSecond }} 字符/秒 · 共 {{ (test.metrics.elapsedMs / 1000).toFixed(1) }} s</small></div><Tabs v-model="testTab" class="test-tabs"><TabsList><TabsTrigger value="answer">回答内容</TabsTrigger><TabsTrigger value="request">请求改写</TabsTrigger><TabsTrigger value="raw">原始响应</TabsTrigger></TabsList><TabsContent value="answer"><div class="test-output answer-output"><div v-if="!test.answer && test.state === 'running'" class="waiting-answer"><span/><span/><span/></div><template v-else>{{ test.answer || test.error || '还没有回答内容。' }}</template><span v-if="test.answer && test.state === 'running'" class="stream-cursor"/></div></TabsContent><TabsContent value="request"><pre class="test-output">{{ test.request || '请求准备好后会在这里展示。' }}</pre></TabsContent><TabsContent value="raw"><pre class="test-output">{{ test.raw || '上游返回后会在这里展示 HTTP 状态、响应头和原始正文。' }}</pre></TabsContent></Tabs><DialogFooter class="test-footer"><span v-if="test.metrics">{{ test.metrics.chars }} 字符</span><Button variant="outline" @click="copy(testTab === 'raw' ? test.raw : testTab === 'request' ? test.request : test.answer, 'test')"><Copy/>复制内容</Button><Button :disabled="test.state === 'running'" @click="startTest"><RefreshCw/>再次测试</Button></DialogFooter></DialogContent></Dialog>

    <Dialog v-model:open="headersOpen"><DialogContent class="headers-dialog"><DialogHeader><DialogTitle>请求头对照</DialogTitle><DialogDescription>Codex 请求保留原始标识；其他客户端使用默认桌面标识。</DialogDescription></DialogHeader><div class="header-context"><span>{{ profile?.name }}</span><code v-if="recentRequest">最近请求 {{ recentRequest.path }}</code><span v-else>尚无当前中转的请求记录</span></div><div class="header-table-scroll"><table class="header-table"><thead><tr><th>字段</th><th>客户端原始值</th><th>{{ recentRequest ? '实际发送到上游' : '兼容默认值' }}</th></tr></thead><tbody><tr v-for="header in headerRows" :key="header.name"><td><code>{{ header.name }}</code></td><td><code>{{ recentRequest ? header.before ?? '未发送' : '暂无请求' }}</code></td><td><code>{{ header.after ?? '未发送' }}</code></td></tr></tbody></table></div><div class="authorization-rule"><code>Authorization</code><span>{{ profile?.apiKey ? '使用当前中转密钥（Bearer）' : '未配置上游密钥，不发送' }}</span></div><p class="header-auth-note">客户端密钥与 Cookie 会移除，上游密钥不写入日志。</p><DialogFooter><Button variant="outline" @click="headersOpen = false">关闭</Button></DialogFooter></DialogContent></Dialog>

    <Dialog v-model:open="deleteOpen"><DialogContent><DialogHeader><DialogTitle>删除这份中转配置？</DialogTitle><DialogDescription>将移除「{{ profile?.name }}」，点击保存或应用后写入配置文件。</DialogDescription></DialogHeader><DialogFooter><Button variant="outline" @click="deleteOpen = false">取消</Button><Button variant="destructive" @click="deleteProfile">删除配置</Button></DialogFooter></DialogContent></Dialog>

    <Dialog :open="!!detail" @update:open="value => { if (!value) detail = null }"><DialogContent class="rewrite-dialog"><DialogHeader><DialogTitle>请求改写详情</DialogTitle><DialogDescription>{{ detail?.time }} · {{ detail?.message }}<template v-if="detail?.detail?.promptSync"> · 提示词：{{ detail.detail.promptSync }}</template></DialogDescription></DialogHeader><pre class="rewrite-content">{{ JSON.stringify(detail?.detail, null, 2) }}</pre><DialogFooter><Button variant="outline" @click="copy(JSON.stringify(detail?.detail, null, 2),'detail')"><Copy/>复制详情</Button></DialogFooter></DialogContent></Dialog>

    <Dialog v-model:open="aboutOpen">
      <DialogContent class="about-dialog">
        <DialogHeader><DialogTitle class="sr-only">关于代理</DialogTitle><DialogDescription class="sr-only">版本信息、本地配置与软件更新</DialogDescription></DialogHeader>
        <div class="about-brand"><BrandMark/><h2>代理</h2><span class="about-version">VERSION {{ version }} <span>·</span> WINDOWS x64</span></div>
        <div class="about-stack"><span>Rust</span><span>Tauri 2</span><span>Vue 3</span><span>shadcn-vue</span></div>
        <div class="about-config"><FolderOpen/><div><strong>配置保存在本机</strong><code>{{ settingsPath }}</code></div><Button variant="ghost" size="icon-sm" aria-label="打开配置目录" @click="showConfig"><ArrowUpRight/></Button></div>
        <div v-if="updateInfo && !updateProgress" class="update-message" role="status">{{ updateInfo.message }}</div>
        <div v-if="updateProgress" class="update-progress" :class="{ error: updateError }" :aria-busy="busy.has('install')">
          <div class="update-progress-heading"><span role="status"><Info v-if="updateError"/><LoaderCircle v-else class="spin"/>{{ updateStage }}</span><strong v-if="updatePercent !== null">{{ updatePercent }}<small>%</small></strong></div>
          <ProgressRoot class="update-progress-track" :model-value="updatePercent" :max="100" :get-value-label="() => '更新文件下载进度'">
            <ProgressIndicator class="update-progress-fill" :style="updatePercent === null ? undefined : { width: updatePercent + '%' }"/>
          </ProgressRoot>
          <div class="update-progress-size"><span>{{ downloadSize(updateProgress.downloadedBytes) }}<template v-if="updateProgress.totalBytes"> / {{ downloadSize(updateProgress.totalBytes) }}</template></span><span v-if="updateInfo?.version">v{{ updateInfo.version }}</span></div>
          <p v-if="updateError" class="update-error" role="alert">{{ updateError }}</p>
        </div>
        <p v-if="updateInfo?.available && status.active > 0 && !busy.has('install')" class="update-waiting" role="status"><Info/>还有 {{ status.active }} 个活跃请求，结束后即可安装更新。</p>
        <div class="about-actions">
          <Button variant="outline" @click="openUrl('https://github.com/charliecola/proxy')"><ExternalLink/>GitHub 源码</Button>
          <Button v-if="updateInfo?.available" :disabled="busy.has('install') || status.active > 0" @click="installUpdate"><LoaderCircle v-if="busy.has('install')" class="spin"/><RefreshCw v-else-if="updateError"/><ArrowDownToLine v-else/>{{ busy.has('install') ? updateStage : status.active > 0 ? '等待请求结束' : updateError ? '重试更新' : '安装更新' }}</Button>
          <Button v-else :disabled="busy.has('update')" @click="checkUpdate"><LoaderCircle v-if="busy.has('update')" class="spin"/><RefreshCw v-else/>{{ busy.has('update') ? '检查中' : '检查更新' }}</Button>
        </div>
        <p class="about-bottom">更新时保留本地 JSON 配置。</p>
      </DialogContent>
    </Dialog>
  </TooltipProvider>
</template>
