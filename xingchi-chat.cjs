'use strict';

const { randomUUID } = require('node:crypto');
const { Readable } = require('node:stream');
const { StringDecoder } = require('node:string_decoder');

function createChatRequest(chat, defaultModel) {
  if (!Array.isArray(chat.messages) || chat.messages.length === 0) {
    throw new Error('messages must be a non-empty array');
  }
  if (chat.n != null && chat.n !== 1) throw new Error('Only n=1 is supported by the Responses upstream');

  const input = [];
  for (const message of chat.messages) {
    if (message.role === 'tool') {
      if (typeof message.tool_call_id !== 'string') throw new Error('Tool messages require tool_call_id');
      const output = typeof message.content === 'string' ? message.content : textParts(message.content);
      input.push({ type: 'function_call_output', call_id: message.tool_call_id, output });
      continue;
    }
    if (!['system', 'developer', 'user', 'assistant'].includes(message.role)) {
      throw new Error(`Unsupported message role: ${message.role}`);
    }
    if (message.content != null || !message.tool_calls?.length) {
      let content = message.content ?? '';
      if (Array.isArray(content)) {
        content = content.map(part => {
          if (part.type === 'text' && typeof part.text === 'string') return { type: 'input_text', text: part.text };
          if (part.type === 'image_url' && typeof part.image_url?.url === 'string') {
            const image = { type: 'input_image', image_url: part.image_url.url };
            if (part.image_url.detail != null) image.detail = part.image_url.detail;
            return image;
          }
          throw new Error(`Unsupported Chat message content type: ${part.type}`);
        });
      } else if (typeof content !== 'string') {
        throw new Error('Message content must be a string or content array');
      }
      input.push({ role: message.role, content });
    }
    for (const call of message.tool_calls ?? []) {
      if (message.role !== 'assistant' || call.type !== 'function') throw new Error('Only assistant function tool calls are supported');
      input.push({ type: 'function_call', call_id: call.id, name: call.function.name, arguments: call.function.arguments });
    }
  }

  const payload = { model: chat.model ?? defaultModel, input, stream: true, store: chat.store ?? false };
  const shared = ['temperature', 'top_p', 'parallel_tool_calls', 'metadata', 'user', 'service_tier', 'safety_identifier', 'prompt_cache_key'];
  const mapped = ['model', 'messages', 'stream', 'stream_options', 'store', 'max_tokens', 'max_completion_tokens', 'tools', 'tool_choice', 'response_format', 'reasoning_effort', 'verbosity', 'n'];
  const allowed = new Set([...shared, ...mapped, 'frequency_penalty', 'presence_penalty', 'logprobs']);
  for (const field of Object.keys(chat)) {
    if (!allowed.has(field)) throw new Error(`Unsupported Chat Completions parameter: ${field}`);
  }
  for (const field of ['frequency_penalty', 'presence_penalty']) {
    if (chat[field] != null && chat[field] !== 0) throw new Error(`The Responses upstream does not support ${field}`);
  }
  if (chat.logprobs) throw new Error('Chat logprobs conversion is not supported');
  for (const field of shared) if (chat[field] != null) payload[field] = chat[field];
  const maxTokens = chat.max_completion_tokens ?? chat.max_tokens;
  if (maxTokens != null) payload.max_output_tokens = maxTokens;
  if (chat.reasoning_effort != null) payload.reasoning = { effort: chat.reasoning_effort };
  if (chat.verbosity != null) payload.text = { verbosity: chat.verbosity };

  if (chat.tools != null) {
    payload.tools = chat.tools.map(tool => {
      if (tool.type !== 'function' || typeof tool.function?.name !== 'string') throw new Error('Only function tools are supported');
      return { type: 'function', ...tool.function };
    });
  }
  if (chat.tool_choice != null) {
    payload.tool_choice = typeof chat.tool_choice === 'string' ? chat.tool_choice : { type: 'function', name: chat.tool_choice.function.name };
  }
  if (chat.response_format != null) {
    const format = chat.response_format.type === 'json_schema'
      ? { type: 'json_schema', ...chat.response_format.json_schema }
      : chat.response_format;
    payload.text = { ...payload.text, format };
  }
  return { payload, options: { stream: chat.stream === true, includeUsage: chat.stream_options?.include_usage === true, model: payload.model } };
}

function textParts(content) {
  if (!Array.isArray(content) || content.some(part => part.type !== 'text' || typeof part.text !== 'string')) {
    throw new Error('Tool message content must be text');
  }
  return content.map(part => part.text).join('');
}

async function* responseEvents(upstream) {
  const decoder = new StringDecoder('utf8');
  let buffer = '';
  function parse(frame) {
    const data = frame.split(/\r?\n/).filter(line => line.startsWith('data:')).map(line => line.slice(5).trimStart()).join('\n');
    return data && data !== '[DONE]' ? JSON.parse(data) : null;
  }
  for await (const chunk of upstream) {
    buffer += decoder.write(chunk);
    let separator;
    while ((separator = /\r?\n\r?\n/.exec(buffer))) {
      const event = parse(buffer.slice(0, separator.index));
      buffer = buffer.slice(separator.index + separator[0].length);
      if (event) yield event;
    }
  }
  buffer += decoder.end();
  if (buffer.trim()) {
    const event = parse(buffer);
    if (event) yield event;
  }
}

function checkEvent(event) {
  if (event.type === 'error' || event.type === 'response.failed') {
    throw new Error(event.response?.error?.message ?? event.error?.message ?? event.message ?? 'The Responses upstream failed');
  }
}

function usageOf(response) {
  if (!response.usage) return undefined;
  const usage = {
    prompt_tokens: response.usage.input_tokens,
    completion_tokens: response.usage.output_tokens,
    total_tokens: response.usage.total_tokens,
  };
  if (response.usage.input_tokens_details?.cached_tokens != null) {
    usage.prompt_tokens_details = { cached_tokens: response.usage.input_tokens_details.cached_tokens };
  }
  if (response.usage.output_tokens_details?.reasoning_tokens != null) {
    usage.completion_tokens_details = { reasoning_tokens: response.usage.output_tokens_details.reasoning_tokens };
  }
  return usage;
}

function finishReason(response) {
  if (response.status === 'incomplete') return response.incomplete_details?.reason === 'content_filter' ? 'content_filter' : 'length';
  return response.output?.some(item => item.type === 'function_call') ? 'tool_calls' : 'stop';
}

function completionOf(response) {
  let content = '';
  let refusal = '';
  const calls = [];
  for (const item of response.output ?? []) {
    if (item.type === 'message') {
      for (const part of item.content ?? []) {
        if (part.type === 'output_text') content += part.text;
        if (part.type === 'refusal') refusal += part.refusal;
      }
    }
    if (item.type === 'function_call') calls.push({ id: item.call_id, type: 'function', function: { name: item.name, arguments: item.arguments } });
  }
  const message = { role: 'assistant', content: content || (calls.length || refusal ? null : '') };
  if (refusal) message.refusal = refusal;
  if (calls.length) message.tool_calls = calls;
  return {
    id: response.id, object: 'chat.completion', created: response.created_at, model: response.model,
    choices: [{ index: 0, message, finish_reason: finishReason(response), logprobs: null }],
    usage: usageOf(response),
  };
}

function frame(value) { return `data: ${JSON.stringify(value)}\n\n`; }

function beginChatStream(res) {
  if (res.headersSent) return;
  res.writeHead(200, { 'content-type': 'text/event-stream; charset=utf-8', 'cache-control': 'no-cache' });
  res.flushHeaders();
}

function keepChatStreamAlive(res, note) {
  let sentKeepAlive = false;
  const timer = setInterval(() => {
    if (res.destroyed || res.writableEnded || res.writableNeedDrain) return;
    beginChatStream(res);
    res.write(': keep-alive\n\n');
    if (!sentKeepAlive) {
      sentKeepAlive = true;
      note?.('chat_keep_alive');
    }
  }, 5000);
  timer.unref();
  res.once('close', () => clearInterval(timer));
}

function endChatStreamError(res, message) {
  if (!res.destroyed && !res.writableEnded) res.end(frame({ error: { type: 'upstream_error', message } }));
}

async function* chatChunks(upstream, options, note) {
  let metadata = { id: `chatcmpl-${randomUUID()}`, object: 'chat.completion.chunk', created: Math.floor(Date.now() / 1000), model: options.model };
  let started = false;
  let completed = false;
  let sawEvent = false;
  const calls = new Map();
  function chunk(delta, finish = null) {
    return frame({ ...metadata, choices: [{ index: 0, delta, finish_reason: finish, logprobs: null }] });
  }
  function* start(kind) {
    if (!started) {
      started = true;
      if (kind) note?.('chat_first_output', { kind });
      yield chunk({ role: 'assistant', content: '' });
    }
  }
  for await (const event of responseEvents(upstream)) {
    if (!sawEvent) {
      sawEvent = true;
      note?.('upstream_first_event');
    }
    checkEvent(event);
    if (event.type === 'response.created') {
      metadata = { ...metadata, id: event.response.id, created: event.response.created_at, model: event.response.model };
    } else if (event.type === 'response.output_text.delta') {
      yield* start('text');
      yield chunk({ content: event.delta });
    } else if (event.type === 'response.refusal.delta') {
      yield* start('refusal');
      yield chunk({ refusal: event.delta });
    } else if (event.type === 'response.output_item.added' && event.item.type === 'function_call') {
      const index = calls.size;
      calls.set(event.item.id, index);
      yield* start('tool_call');
      yield chunk({ tool_calls: [{ index, id: event.item.call_id, type: 'function', function: { name: event.item.name, arguments: event.item.arguments ?? '' } }] });
    } else if (event.type === 'response.function_call_arguments.delta') {
      const index = calls.get(event.item_id);
      if (index === undefined) throw new Error('Received function arguments without a function call');
      yield chunk({ tool_calls: [{ index, function: { arguments: event.delta } }] });
    } else if (event.type === 'response.completed' || event.type === 'response.incomplete') {
      completed = true;
      yield* start();
      yield chunk({}, finishReason(event.response));
      if (options.includeUsage) yield frame({ ...metadata, choices: [], usage: usageOf(event.response) });
      yield 'data: [DONE]\n\n';
    }
  }
  if (!completed) throw new Error('The Responses upstream ended before completing the response');
}

async function respondChat(upstream, res, options, note) {
  if (options.stream) {
    beginChatStream(res);
    const stream = Readable.from(chatChunks(upstream, options, note), { objectMode: false });
    if (note) stream.once('end', () => note('chat_stream_finished'));
    stream.on('error', error => {
      note?.('chat_stream_error');
      endChatStreamError(res, error.message);
    });
    res.on('close', () => stream.destroy());
    stream.pipe(res);
    return;
  }
  let response;
  for await (const event of responseEvents(upstream)) {
    checkEvent(event);
    if (event.type === 'response.completed' || event.type === 'response.incomplete') response = event.response;
  }
  if (!response) throw new Error('The Responses upstream ended before completing the response');
  if (!res.destroyed) {
    res.writeHead(200, { 'content-type': 'application/json; charset=utf-8' });
    res.end(JSON.stringify(completionOf(response)));
  }
}

module.exports = { createChatRequest, respondChat, keepChatStreamAlive, endChatStreamError };
