'use strict';

const http = require('node:http');
const https = require('node:https');
const readline = require('node:readline');
const os = require('node:os');
const { isIP } = require('node:net');
const { randomUUID } = require('node:crypto');
const { Transform } = require('node:stream');
const { StringDecoder } = require('node:string_decoder');
const { HttpProxyAgent } = require('http-proxy-agent');
const { HttpsProxyAgent } = require('https-proxy-agent');
const { createChatRequest, respondChat, keepChatStreamAlive, endChatStreamError } = require('./xingchi-chat.cjs');

const UA = 'Codex Desktop/0.167.1 (Windows 10.0.26300; x86_64) dumb (codex_exec; 0.167.1)';
const CODEX_APP_VERSION = '26.1120.6357';
const routes = new Map([['/v1/models', 'GET'], ['/v1/responses', 'POST'], ['/v1/chat/completions', 'POST']]);
const blockedHeaders = new Set(['host', 'connection', 'keep-alive', 'proxy-authenticate', 'proxy-authorization', 'proxy-connection', 'te', 'trailer', 'transfer-encoding', 'upgrade', 'authorization', 'x-api-key', 'x-goog-api-key', 'content-length', 'cookie', 'forwarded', 'x-proxy-probe-id']);
const efforts = new Set(['follow', 'none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max']);
let server = null, live = null, active = 0, total = 0, serial = 0;
const sockets = new Set(), requests = new Set(), diagnostics = new Set();
const probeTokens = new Map();

function emit(value) { process.stdout.write(JSON.stringify(value) + '\n'); }
function log(message) { emit({ event: 'log', message }); }
function errorText(error) {
  const code = error.code ?? '';
  return ({ EADDRINUSE: '端口已被占用，请停止原代理或更换端口。', EACCES: '没有权限使用该端口。', ENOTFOUND: '域名解析失败。', ECONNREFUSED: '连接被拒绝，请检查中转地址或出站代理。', ETIMEDOUT: '连接超时。', ECONNRESET: '远端关闭了连接。', CERT_HAS_EXPIRED: '远端证书已过期。', UNABLE_TO_VERIFY_LEAF_SIGNATURE: '远端证书验证失败。' })[code] ?? (error.publicMessage || '请求失败，请检查连接或稍后重试。');
}
function invalid(message) { const error = new Error(message); error.publicMessage = message; return error; }
function addressList(port) {
  const all = [];
  const interfaces = Object.entries(os.networkInterfaces()).sort(([a], [b]) => Number(/vethernet|virtual|vmware|mihomo|wintun/i.test(a)) - Number(/vethernet|virtual|vmware|mihomo|wintun/i.test(b)));
  for (const [, entries] of interfaces) for (const entry of entries ?? []) {
    if (entry.family === 'IPv4' && !entry.internal && !entry.address.startsWith('169.254.') && !/^198\.(18|19)\./.test(entry.address)) all.push(`http://${entry.address}:${port}/v1`);
  }
  return [...new Set(all)];
}
function status() {
  emit({ event: 'status', running: Boolean(server?.listening), active, total, port: live?.port ?? 18765, local: live ? `http://127.0.0.1:${live.port}/v1` : '', lan: live?.bind === '0.0.0.0' ? addressList(live.port) : [], model: live?.model ?? '', forceModel: live?.forceModel ?? false, reasoning: live?.reasoning ?? 'follow' });
}
function configOf(raw) {
  const base = new URL(raw.baseUrl);
  if (!['https:', 'http:'].includes(base.protocol) || base.username || base.password || base.search || base.hash) throw invalid('中转地址必须是 HTTP(S) 地址，不能含密码、查询参数或片段。');
  base.pathname = base.pathname.replace(/\/+$/, '') || '/v1';
  if (!['responses', 'chat'].includes(raw.protocol)) throw invalid('请选择上游接口类型。');
  if (!Number.isInteger(raw.port) || raw.port < 1024 || raw.port > 65535) throw invalid('端口范围为 1024–65535。');
  if (!['0.0.0.0', '127.0.0.1'].includes(raw.bind)) throw invalid('监听地址无效。');
  if (typeof raw.model !== 'string' || !raw.model.trim() || raw.model.length > 256) throw invalid('请填写或拉取一个模型。');
  if (!efforts.has(raw.reasoning)) throw invalid('推理强度无效。');
  let proxy;
  if (raw.proxyUrl) {
    proxy = new URL(raw.proxyUrl);
    if (!['http:', 'https:'].includes(proxy.protocol) || proxy.username || proxy.password || proxy.search || proxy.hash || proxy.pathname !== '/') throw invalid('出站代理需为不含账号密码的 HTTP(S) 地址，例如 http://127.0.0.1:7890。');
  }
  const agents = proxy
    ? { 'http:': new HttpProxyAgent(proxy), 'https:': new HttpsProxyAgent(proxy) }
    : { 'http:': new http.Agent({ keepAlive: true }), 'https:': new https.Agent({ keepAlive: true }) };
  return { ...raw, baseUrl: base.href.replace(/\/$/, ''), model: raw.model.trim(), agents };
}
function dispose(config) { for (const agent of Object.values(config.agents)) agent.destroy(); }
function target(config, endpoint) { return new URL(config.baseUrl + endpoint); }
function headersFor(config, input = {}) {
  const headers = {};
  const connectionNames = new Set(String(input.connection ?? '').toLowerCase().split(',').map(x => x.trim()));
  for (const [name, value] of Object.entries(input)) {
    if (!blockedHeaders.has(name) && !connectionNames.has(name) && !name.startsWith('x-forwarded-')) headers[name] = value;
  }
  if (config.apiKey) headers.authorization = 'Bearer ' + config.apiKey;
  headers['user-agent'] = UA;
  headers.originator = 'Codex Desktop';
  headers['x-codex-app-version'] = CODEX_APP_VERSION;
  headers['accept-encoding'] = 'identity';
  return headers;
}
function jsonError(res, code, message) {
  if (res.destroyed || res.writableEnded) return;
  if (res.headersSent) return endChatStreamError(res, message);
  res.writeHead(code, { 'content-type': 'application/json; charset=utf-8' });
  res.end(JSON.stringify({ error: { message } }));
}
function openRequest(config, url, options, onResponse, collection = requests) {
  const req = (url.protocol === 'https:' ? https : http).request(url, { ...options, agent: config.agents[url.protocol] }, onResponse);
  collection.add(req);
  req.once('close', () => collection.delete(req));
  return req;
}
function captureProbeResponse(upstream, id) {
  const headers = [];
  for (let i = 0; i < upstream.rawHeaders.length; i += 2) {
    if (!['set-cookie', 'authorization', 'proxy-authorization'].includes(upstream.rawHeaders[i].toLowerCase())) headers.push(upstream.rawHeaders[i] + ': ' + upstream.rawHeaders[i + 1]);
  }
  emit({ event:'probe_raw', id, text:`HTTP/${upstream.httpVersion} ${upstream.statusCode} ${upstream.statusMessage}\r\n${headers.join('\r\n')}\r\n\r\n` });
  const decoder = new StringDecoder('utf8'); let size = 0, truncated = false;
  const tap = new Transform({
    transform(chunk, encoding, callback) {
      if (!truncated) {
        const remaining = 1024 * 1024 - size, kept = chunk.subarray(0, Math.max(0, remaining));
        size += kept.length; const text = decoder.write(kept);
        if (text) emit({ event:'probe_raw', id, text });
        if (kept.length < chunk.length) {
          truncated = true;
          emit({ event:'probe_raw', id, text:decoder.end() + '\r\n\r\n[原始响应超过 1 MiB，后续内容不再展示；请求继续正常转发。]' });
        }
      }
      callback(null, chunk);
    },
    flush(callback) { const text = truncated ? '' : decoder.end(); if (text) emit({ event:'probe_raw', id, text }); callback(); }
  });
  upstream.once('error', error => tap.destroy(error));
  tap.once('close', () => { if (!upstream.complete) upstream.destroy(); });
  upstream.pipe(tap);
  return tap;
}
async function readBody(req) {
  const chunks = []; let size = 0;
  for await (const chunk of req) {
    size += chunk.length;
    if (size > 16 * 1024 * 1024) throw invalid('请求正文超过 16 MiB。');
    chunks.push(chunk);
  }
  let data;
  try { data = JSON.parse(Buffer.concat(chunks)); } catch { throw invalid('请求正文必须是 JSON。'); }
  if (!data || typeof data !== 'object' || Array.isArray(data)) throw invalid('请求正文必须是 JSON 对象。');
  return data;
}
async function relay(req, res) {
  const config = live, id = ++serial, began = performance.now();
  const probeToken = req.headers['x-proxy-probe-id'];
  const probeId = req.socket.remoteAddress === '127.0.0.1' ? probeTokens.get(probeToken) : undefined;
  if (probeId !== undefined) probeTokens.delete(probeToken);
  if (!config) return jsonError(res, 503, '代理未启动。');
  if (req.headers.origin !== undefined) return jsonError(res, 403, '请通过 API 客户端访问。');
  if (!routes.has(req.url)) return jsonError(res, 404, 'Unsupported endpoint: ' + new URL(req.url, 'http://localhost').pathname);
  if (routes.get(req.url) !== req.method) return jsonError(res, 405, 'Method not allowed');
  if (req.url === '/v1/responses' && config.protocol === 'chat') return jsonError(res, 400, '当前中转配置为 Chat Completions，请使用 /v1/chat/completions。');
  active++; total++; status();
  log(`#${id} ${req.method} ${req.url}`);
  res.once('close', () => {
    active--; status();
    log(`#${id} ${res.writableFinished ? '结束' : '客户端断开'} · ${(performance.now() - began).toFixed(0)} ms`);
  });
  try {
    let body, options, streaming = false;
    let endpoint = req.url.slice(3);
    if (req.method === 'POST') {
      let data = await readBody(req);
      if (res.destroyed) return;
      if (config.forceModel || !data.model) data.model = config.model;
      if (req.url === '/v1/chat/completions' && config.protocol === 'responses') {
        const converted = createChatRequest(data, config.model);
        data = converted.payload; options = converted.options; endpoint = '/responses';
      }
      if (config.reasoning !== 'follow') {
        if (config.protocol === 'responses') data.reasoning = { ...data.reasoning, effort: config.reasoning };
        else data.reasoning_effort = config.reasoning;
      }
      if (config.protocol === 'responses') { data.stream ??= true; data.store ??= false; }
      streaming = options ? options.stream : data.stream === true;
      body = Buffer.from(JSON.stringify(data));
    }
    const headers = headersFor(config, req.headers);
    const headerChanges = [];
    for (const [name, label] of [['user-agent', 'User-Agent'], ['originator', 'originator'], ['x-codex-app-version', 'x-codex-app-version']]) {
      const original = req.headers[name];
      const change = original === undefined ? '已补充' : original === headers[name] ? '保持不变' : '已替换';
      const comparison = `${label} · ${change}\n    原始：${original === undefined ? '（客户端未携带）' : original}\n    转发：${headers[name]}`;
      headerChanges.push(comparison); log(`#${id} 请求头 ${comparison}`);
    }
    if (body) { headers['content-type'] = 'application/json'; headers['content-length'] = body.length; }
    if (options || streaming) headers.accept = 'text/event-stream';
    if (probeId !== undefined) emit({ event:'probe_request', id:probeId, text:`${req.method} ${target(config, endpoint).href}\r\n\r\n${headerChanges.join('\r\n\r\n')}\r\n\r\n发送正文：\r\n${body ? JSON.stringify(JSON.parse(body), null, 2) : '（无）'}` });
    const outgoing = openRequest(config, target(config, endpoint), { method: req.method, headers }, upstream => {
      clearTimeout(headerTimer);
      log(`#${id} 上游 HTTP ${upstream.statusCode} · ${(performance.now() - began).toFixed(0)} ms`);
      if (res.destroyed) { upstream.destroy(); return; }
      const response = probeId === undefined ? upstream : captureProbeResponse(upstream, probeId);
      response.on('error', () => jsonError(res, 502, '上游连接中断。'));
      if (options && upstream.statusCode === 200) {
        respondChat(response, res, options, stage => {
          if (stage === 'chat_first_output') log(`#${id} 开始输出 · ${(performance.now() - began).toFixed(0)} ms`);
          if (stage === 'chat_stream_finished') log(`#${id} 流式输出完成`);
          if (stage === 'chat_stream_error') log(`#${id} 上游流未完整结束`);
        }).catch(() => jsonError(res, 502, '上游响应格式异常。'));
        return;
      }
      if (res.headersSent && upstream.statusCode >= 400) {
        endChatStreamError(res, `上游返回 HTTP ${upstream.statusCode}`);
        if (probeId === undefined) upstream.destroy(); else response.resume();
        return;
      }
      if (!res.headersSent) {
        const responseHeaders = {};
        for (const [name, value] of Object.entries(upstream.headers)) if (!blockedHeaders.has(name) && name !== 'set-cookie') responseHeaders[name] = value;
        res.writeHead(upstream.statusCode, responseHeaders); res.flushHeaders();
      }
      response.pipe(res);
    });
    const headerTimer = setTimeout(() => outgoing.destroy(invalid('等待上游响应超过 180 秒。')), 180000);
    outgoing.setTimeout(180000, () => outgoing.destroy(invalid('上游连续 180 秒未返回数据。')));
    outgoing.once('close', () => clearTimeout(headerTimer));
    outgoing.on('error', error => {
      const message = errorText(error); log(`#${id} ${message}`); jsonError(res, 502, message);
    });
    res.once('close', () => { if (!res.writableFinished) outgoing.destroy(); });
    if (streaming) keepChatStreamAlive(res);
    outgoing.end(body);
  } catch (error) { jsonError(res, 400, error.publicMessage || error.message); }
}
async function stop() {
  if (!server) return;
  const closing = server; server = null;
  for (const req of requests) req.destroy();
  for (const socket of sockets) socket.destroy();
  await new Promise(resolve => closing.close(resolve));
  sockets.clear();
  if (live) dispose(live);
  live = null; status(); log('代理已停止。');
}
async function start(raw) {
  const config = configOf(raw);
  await stop();
  const next = http.createServer((req, res) => { relay(req, res).catch(() => jsonError(res, 500, '代理内部错误。')); });
  next.on('connection', socket => { sockets.add(socket); socket.on('close', () => sockets.delete(socket)); });
  next.on('clientError', (_, socket) => socket.destroy());
  try {
    await new Promise((resolve, reject) => {
      next.once('error', reject);
      next.listen(config.port, config.bind, () => { next.removeListener('error', reject); resolve(); });
    });
  } catch (error) { dispose(config); throw error; }
  live = config; server = next;
  server.on('error', error => log(errorText(error)));
  status(); log(`代理已启动 · ${config.bind}:${config.port} · 模型 ${config.model}`);
}
async function getJson(raw, endpoint, isIp = false) {
  const config = configOf(raw);
  try {
    return await new Promise((resolve, reject) => {
      const url = isIp ? new URL('https://api.ipify.org?format=json') : target(config, endpoint);
      const req = openRequest(config, url, { method:'GET', headers: isIp ? { accept:'application/json', 'accept-encoding':'identity' } : { ...headersFor(config), accept:'application/json' } }, res => {
        let size = 0; const chunks = [];
        res.on('data', chunk => { size += chunk.length; if (size > 4 * 1024 * 1024) req.destroy(invalid('远端数据过大。')); else chunks.push(chunk); });
        res.on('error', reject);
        res.on('end', () => {
          if (res.statusCode !== 200) { reject(invalid(`远端返回 HTTP ${res.statusCode}`)); return; }
          try { resolve(JSON.parse(Buffer.concat(chunks))); } catch { reject(invalid('远端没有返回有效 JSON。')); }
        });
      }, diagnostics);
      const timer = setTimeout(() => req.destroy(invalid('远端请求超过 20 秒。')), 20000);
      req.on('close', () => clearTimeout(timer)); req.on('error', reject); req.end();
    });
  } finally { dispose(config); }
}
async function probe(id, config) {
  if (!server?.listening) throw invalid('请先启动代理。');
  if (typeof config?.prompt !== 'string' || !config.prompt.trim() || config.prompt.length > 2000) throw invalid('测试问题不能为空，且不能超过 2000 字。');
  const startTime = performance.now();
  const token = randomUUID(); probeTokens.set(token, id);
  const body = Buffer.from(JSON.stringify({ model: live.model, stream: true, messages: [{ role:'user', content:config.prompt }] }));
  return new Promise((resolve, reject) => {
    const req = http.request({ host:'127.0.0.1', port:live.port, path:'/v1/chat/completions', method:'POST', headers:{ 'content-type':'application/json', 'content-length':body.length, 'x-proxy-probe-id':token } }, res => {
      if (res.statusCode !== 200) { res.resume(); reject(invalid(`测试请求返回 HTTP ${res.statusCode}`)); return; }
      res.setEncoding('utf8'); let buffer = '', done = false, finish = false, firstMs = null, count = 0;
      res.on('data', chunk => {
        buffer += chunk;
        if (buffer.length > 1024 * 1024) { req.destroy(invalid('测试响应过大。')); return; }
        let match;
        while ((match = /\r?\n\r?\n/.exec(buffer))) {
          const block = buffer.slice(0, match.index); buffer = buffer.slice(match.index + match[0].length);
          const data = block.split(/\r?\n/).filter(x => x.startsWith('data:')).map(x => x.slice(5).trimStart()).join('\n');
          if (!data) continue;
          if (data === '[DONE]') { done = true; continue; }
          try {
            const event = JSON.parse(data);
            if (event.error) { req.destroy(invalid(typeof event.error.message === 'string' ? event.error.message : '上游返回错误，测试未完成。')); return; }
            const choice = event.choices?.[0];
            if (choice?.delta?.content) {
              firstMs ??= Math.round(performance.now() - startTime); count += choice.delta.content.length;
              emit({event:'probe_delta', id, text:choice.delta.content});
            }
            if (choice?.finish_reason) finish = true;
          } catch { req.destroy(invalid('流式数据格式异常。')); return; }
        }
      });
      res.on('error', reject);
      res.on('end', () => done && finish && count > 0 ? resolve({ firstMs, elapsedMs:Math.round(performance.now() - startTime), chars:count }) : reject(invalid('未收到正文及完整的流式结束标记。')));
    });
    diagnostics.add(req); req.once('close', () => diagnostics.delete(req));
    const timer = setTimeout(() => req.destroy(invalid('测试等待 90 秒仍未完成。')), 90000);
    req.on('close', () => { clearTimeout(timer); probeTokens.delete(token); }); req.on('error', reject); req.end(body);
  });
}

let changes = Promise.resolve();
async function command(message) {
  const { id, op, config } = message;
  try {
    let result = {};
    if (op === 'start' || op === 'stop' || op === 'stop-if-idle') {
      const mutation = changes.then(() => {
        if (op === 'stop-if-idle' && active > 0) throw invalid('仍有请求正在回答，请结束后再点击安装更新。');
        return op === 'start' ? start(config) : stop();
      });
      changes = mutation.catch(() => {}); await mutation;
    } else if (op === 'models') {
      const body = await getJson(config, '/models');
      if (!Array.isArray(body.data)) throw invalid('模型接口没有返回 data 数组。');
      result.models = [...new Set(body.data.map(item => item.id).filter(id => typeof id === 'string' && id.length <= 256))].sort();
    } else if (op === 'ip') {
      const body = await getJson(config, null, true);
      if (!isIP(body.ip)) throw invalid('出口 IP 查询返回格式异常。');
      result.ip = body.ip;
    } else if (op === 'probe') result = await probe(id, config);
    else throw invalid('未知操作。');
    emit({ id, ok:true, result });
  } catch (error) { emit({ id, ok:false, error:errorText(error) }); }
}
const input = readline.createInterface({ input:process.stdin, crlfDelay:Infinity });
let firstLine = true;
input.on('line', line => {
  // .NET Framework's redirected stdin writes a UTF-8 BOM before the first command.
  if (firstLine) { firstLine = false; if (line.charCodeAt(0) === 0xFEFF) line = line.slice(1); }
  if (line.length > 1024 * 1024) return;
  try { command(JSON.parse(line)).catch(() => {}); } catch { emit({ event:'log', message:'控制命令格式错误。' }); }
});
input.once('close', () => { for (const req of diagnostics) req.destroy(); stop().finally(() => process.exit()); });
process.on('uncaughtException', () => { emit({event:'fatal', message:'代理服务出现异常，请重新启动。'}); process.exit(1); });
process.on('unhandledRejection', () => { emit({event:'fatal', message:'代理服务出现异常，请重新启动。'}); process.exit(1); });
emit({event:'ready'});
