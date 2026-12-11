export interface Profile {
  id: string; name: string; baseUrl: string; apiKey: string; model: string;
  protocol: 'responses' | 'chat'; reasoning: string; forceModel: boolean; syncModelPrompt: boolean;
  proxyUrl: string; models: string[];
}
export interface Settings {
  schemaVersion: number; selectedId: string; port: number; lan: boolean;
  theme: 'light' | 'dark'; launchOnLogin: boolean; autoStartProxy: boolean; profiles: Profile[];
}
export interface Connection {
  id: number; client: string; method: string; path: string; profileName: string;
  model: string | null; startedAt: number;
  phase: 'receiving' | 'waiting' | 'streaming' | 'responding';
}
export interface RequestMetrics {
  active: number; total: number; revision: number; connections: Connection[];
}
export interface Status extends RequestMetrics {
  running: boolean; port: number;
  local: string; lan: string[]; model: string; profileId: string;
}
export interface HeaderPreset { name: string; value: string }
export interface RequestRewrite { profileId: string; path: string; target: string; headers: { name: string; before: string | null; after: string | null }[]; model: { before: unknown; after: unknown }; promptSync: string | null; reasoning: { before: unknown; after: unknown }; converted: boolean }
export interface LogEntry { id: number; time: string; level: string; message: string; detail: RequestRewrite | null }
export interface Bootstrap { settings: Settings; settingsPath: string; status: Status; logs: LogEntry[]; version: string; headerPreset: HeaderPreset[] }
export interface ProbeMetrics { firstMs: number; elapsedMs: number; chars: number }
export interface ReplySpeed { chars: number; firstMs: number; elapsedMs: number; charsPerSecond: number; completedAt: number }
export interface SpeedSnapshot { total: number; samples: ReplySpeed[]; averageFirstMs: number; average: number }
export interface UpdateInfo { available: boolean; message: string; version?: string; notes?: string }
export interface UpdateProgress {
  phase: 'preparing' | 'downloading' | 'verifying' | 'installing';
  downloadedBytes: number; totalBytes: number | null;
}
export type EngineEvent =
  | { kind: 'speedRecorded'; profileId: string }
  | { kind: 'log'; entry: LogEntry }
  | { kind: 'status'; status: Status }
  | ({ kind: 'metrics' } & RequestMetrics)
  | { kind: 'logsCleared' }
  | { kind: 'probe'; id: string; phase: 'delta' | 'raw' | 'request' | 'complete' | 'error'; text?: string; metrics?: ProbeMetrics };
