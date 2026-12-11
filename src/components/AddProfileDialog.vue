<script setup lang="ts">
import { ref, watch } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { LoaderCircle, Plus } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Label } from '@/components/ui/label'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import type { Profile } from '@/types'

const props = defineProps<{ profiles: Profile[]; disabled: boolean }>()
const emit = defineEmits<{ add: [profile: Profile] }>()

function blankProfile(): Profile {
  return {
    id: '', name: '', baseUrl: '', apiKey: '', model: '', protocol: 'responses',
    reasoning: 'high', forceModel: true, syncModelPrompt: true, proxyUrl: '', models: [],
  }
}

const open = ref(false)
const source = ref('blank')
const draft = ref(blankProfile())
const pending = ref(false)
const error = ref('')

watch(open, value => {
  if (!value) return
  source.value = 'blank'
  draft.value = blankProfile()
  pending.value = false
  error.value = ''
})

watch(source, value => {
  const original = props.profiles.find(item => 'profile:' + item.id === value)
  draft.value = original
    ? { ...original, id: '', name: original.name + ' 副本', models: [...original.models] }
    : blankProfile()
  error.value = ''
})

async function add() {
  if (pending.value || props.disabled) return
  const current = draft.value
  const item: Profile = {
    ...current,
    id: crypto.randomUUID(),
    name: current.name.trim(),
    baseUrl: current.baseUrl.trim(),
    model: current.model.trim(),
    models: [...current.models],
  }
  pending.value = true
  error.value = ''
  try {
    await invoke('validate_profile', { profile: item })
    if (!open.value || draft.value !== current) return
    emit('add', item)
    open.value = false
  } catch (cause) {
    if (open.value && draft.value === current) error.value = cause instanceof Error ? cause.message : String(cause)
  } finally {
    if (draft.value === current) pending.value = false
  }
}
</script>

<template>
  <Dialog v-model:open="open">
    <DialogTrigger as-child>
      <Button variant="ghost" size="icon-sm" :disabled="disabled" aria-label="新增中转站" title="新增中转站"><Plus/></Button>
    </DialogTrigger>
    <DialogContent class="add-profile-dialog">
      <DialogHeader>
        <DialogTitle class="dialog-heading"><span class="dialog-icon"><Plus/></span>新增中转站</DialogTitle>
        <DialogDescription class="sr-only">选择空白配置或复制现有中转站，然后填写配置。</DialogDescription>
      </DialogHeader>
      <form class="add-profile-form" @submit.prevent="add">
        <div class="field">
          <Label for="add-profile-source">创建方式</Label>
          <Select v-model="source" :disabled="pending">
            <SelectTrigger id="add-profile-source"><SelectValue/></SelectTrigger>
            <SelectContent>
              <SelectItem value="blank">空白新建</SelectItem>
              <SelectItem v-for="item in profiles" :key="item.id" :value="'profile:' + item.id">复制「{{ item.name }}」</SelectItem>
            </SelectContent>
          </Select>
        </div>
        <div class="field-row two-columns">
          <div class="field">
            <Label for="add-profile-name">配置名称</Label>
            <Input id="add-profile-name" v-model="draft.name" :disabled="pending" required placeholder="例如 工作中转"/>
          </div>
          <div class="field">
            <Label for="add-profile-protocol">上游接口</Label>
            <Select v-model="draft.protocol" :disabled="pending">
              <SelectTrigger id="add-profile-protocol"><SelectValue/></SelectTrigger>
              <SelectContent>
                <SelectItem value="responses">Responses</SelectItem>
                <SelectItem value="chat">Chat Completions</SelectItem>
              </SelectContent>
            </Select>
          </div>
        </div>
        <div class="field">
          <Label for="add-profile-url">API 地址</Label>
          <Input id="add-profile-url" v-model="draft.baseUrl" :disabled="pending" required type="url" placeholder="https://api.example.com/v1" spellcheck="false"/>
        </div>
        <div class="field">
          <Label for="add-profile-key">上游密钥</Label>
          <Input id="add-profile-key" v-model="draft.apiKey" :disabled="pending" placeholder="上游免密钥时可留空" autocomplete="off" spellcheck="false"/>
        </div>
        <div class="field">
          <Label for="add-profile-model">目标模型</Label>
          <Input id="add-profile-model" v-model="draft.model" :disabled="pending" required placeholder="输入模型名称" spellcheck="false"/>
        </div>
        <p v-if="error" class="add-profile-error" role="alert">{{ error }}</p>
        <DialogFooter>
          <Button type="button" variant="outline" @click="open = false">取消</Button>
          <Button type="submit" :disabled="pending || disabled"><LoaderCircle v-if="pending" class="spin"/><Plus v-else/>添加</Button>
        </DialogFooter>
      </form>
    </DialogContent>
  </Dialog>
</template>
