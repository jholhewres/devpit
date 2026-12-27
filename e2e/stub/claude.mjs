/*
 * A `claude` that answers without a network and without an account.
 *
 * The suite drives the real binary, and the real binary starts the real CLI.
 * Letting it start the actual one would make every test depend on somebody's
 * plan, their rate limit and their bill — so a login shell in the seeded home
 * finds this instead, and the harness refuses to run when it does not.
 *
 * What it answers is taken from the same fixtures the Rust tests read, so the
 * stream the window parses here is a stream the CLI really produced.
 */

import { appendFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { execFileSync, spawn } from 'node:child_process'
import { dirname, join } from 'node:path'
import { createInterface } from 'node:readline'

const VERSION = '2.1.273 (Claude Code)'
const argv = process.argv.slice(2)
const home = process.env.HOME ?? ''
const state = join(home, '.claude', 'stub-sessions.json')

const has = (flag) => argv.includes(flag)
const valueOf = (flag) => {
  const at = argv.indexOf(flag)
  return at >= 0 ? argv[at + 1] : undefined
}

if (has('--version')) {
  console.log(VERSION)
  process.exit(0)
}

if (argv[0] === 'agents' && has('--json')) {
  console.log(JSON.stringify(sessions()))
  process.exit(0)
}

if (has('--help')) {
  console.log(`claude ${VERSION}\n\nUSAGE: claude [FLAGS] [-p PROMPT]\n\nThis is the devpit end-to-end stub. It answers; it never calls anything.`)
} else if (has('--bg')) {
  background()
} else if (argv[0] === 'attach') {
  attach(argv[1])
} else if (has('-p') || has('--print') || has('--output-format')) {
  // A chat turn does not pass -p: it speaks stream-json on both ends, and that
  // alone is what makes a turn headless.
  await headless()
} else {
  interactive()
}

/**
 * `claude` with no mode: a session somebody sits in front of.
 *
 * It reads lines the way the real one reads a prompt. `/exit` ends it, a line
 * that asks for something needing permission makes it wait on the person, and
 * anything else is a turn that starts and finishes — each announced through
 * the hooks, which is the only way the board hears any of it.
 */
function interactive() {
  appendFileSync(join(home, '.claude', 'stub-calls.log'), `${JSON.stringify({ argv, cwd: process.cwd(), interactive: true })}\n`)
  const session = valueOf('--session-id') ?? `stub-${process.pid}`
  const listing = register()
  let bridged = null
  process.on('exit', () => listing && rmSync(listing, { force: true }))
  fireHooks('SessionStart', { source: 'startup' }, session)
  process.stdout.write('\n  devpit end-to-end stub — type /exit to leave\n\n> ')

  const onLine = (line) => {
    const said = line.trim()
    if (said === 'ask me') {
      lines.close()
      choose(['One slice', 'All at once'], (picked) => {
        appendFileSync(join(home, '.claude', 'stub-calls.log'), `${JSON.stringify({ chose: picked })}\n`)
        process.stdout.write(`\n  chosen: ${picked}\n> `)
        lines = listen(onLine)
      })
      return
    }
    // As the CLI does: the bridge's id in its listing while connected, null after.
    if (said === '/remote-control') {
      bridged = bridged ? null : `session_e2e${process.pid}`
      if (listing) writeFileSync(listing, JSON.stringify({ ...JSON.parse(readFileSync(listing, 'utf8')), bridgeSessionId: bridged }))
      process.stdout.write(bridged ? `\n  Remote Control active · https://claude.ai/code/${bridged}\n> ` : '\n  Remote Control disconnected\n> ')
      return
    }
    if (said === '/exit') {
      fireHooks('SessionEnd', { reason: 'prompt_input_exit' }, session)
      // A moment for the hook's curl to leave before the process does.
      setTimeout(() => process.exit(0), 300)
      return
    }
    if (/permission/i.test(said)) {
      fireHooks(
        'Notification',
        {
          message: 'Claude needs your permission to use Write',
          notification_type: 'permission_prompt',
        },
        session,
      )
    } else if (said) {
      fireHooks('UserPromptSubmit', { prompt: said }, session)
      fireHooks('Stop', {}, session)
    }
    process.stdout.write('> ')
  }
  let lines = listen(onLine)
}

function listen(onLine) {
  const lines = createInterface({ input: process.stdin })
  lines.on('line', onLine)
  return lines
}

/**
 * A question drawn the way Claude Code draws one, answered the way it is:
 * raw keys, one read at a time — the arrows move the cursor and the screen is
 * drawn again, Enter takes the choice under it, Escape takes none. Every read
 * is written down, so a test sees the keys arrive apart.
 */
function choose(options, done) {
  let cursor = 0
  const draw = () => {
    const rows = options.map((label, at) => ` ${at === cursor ? '❯' : ' '} ${at + 1}. ${label}${at === 0 ? '\n     the spine first' : ''}`)
    process.stdout.write(`\x1b[2J\x1b[H──────────────\n Pick a slice?\n\n${rows.join('\n')}\n`)
  }
  const finish = (picked) => {
    process.stdin.off('data', read)
    if (process.stdin.isTTY) process.stdin.setRawMode(false)
    done(picked)
  }
  const read = (chunk) => {
    const keys = chunk.toString()
    appendFileSync(join(home, '.claude', 'stub-calls.log'), `${JSON.stringify({ keys })}\n`)
    for (const key of keys.match(/\x1b\[[AB]|\r|\n|\x1b/g) ?? []) {
      if (key === '\x1b[A') cursor = Math.max(0, cursor - 1)
      else if (key === '\x1b[B') cursor = Math.min(options.length - 1, cursor + 1)
      else if (key === '\x1b') return finish(null)
      else return finish(options[cursor])
    }
    draw()
  }
  if (process.stdin.isTTY) process.stdin.setRawMode(true)
  process.stdin.resume()
  process.stdin.on('data', read)
  draw()
}

/**
 * Listed the way the CLI lists a live session, so devpit sees it: a file per
 * session under the config folder, with the tmux client it runs in.
 */
function register() {
  if (!process.env.TMUX) return null
  let client = ''
  try {
    // As the CLI writes it: the session, then tmux's window and pane ids.
    const [session, window, ids] = execFileSync('tmux', ['display-message', '-p', '#S\t#W\t#{window_id}.#{pane_id}'], { encoding: 'utf8' }).trim().split('\t')
    client = `${session.includes('__') ? session : `${session}__${window}`}:${ids}`
  } catch {
    return null
  }
  const dir = join(home, '.claude', 'sessions')
  mkdirSync(dir, { recursive: true })
  const file = join(dir, `${process.pid}.json`)
  // Resumed, it keeps the conversation's id, and its transcript is where the CLI keeps one.
  const sessionId = valueOf('--resume') ?? `00000000-0000-4000-8000-${String(process.pid).padStart(12, '0')}`
  const folder = join(home, '.claude', 'projects', process.cwd().replace(/[^A-Za-z0-9]/g, '-'))
  mkdirSync(folder, { recursive: true })
  const said = { type: 'assistant', sessionId, cwd: process.cwd(), timestamp: new Date().toISOString(), message: { id: `m-${sessionId}`, role: 'assistant', content: [{ type: 'text', text: 'Phase 1 is half done.' }] } }
  appendFileSync(join(folder, `${sessionId}.jsonl`), `${JSON.stringify(said)}\n`)
  writeFileSync(file, JSON.stringify({ pid: process.pid, name: valueOf('--name') ?? `stub-${process.pid}`, status: 'idle', kind: 'interactive', cwd: process.cwd(), tmux: client, sessionId }))
  return file
}

/** The sessions this stub has started, as `agents --json` reports them. */
function sessions() {
  if (!existsSync(state)) return []
  try {
    return JSON.parse(readFileSync(state, 'utf8'))
  } catch {
    return []
  }
}

function remember(session) {
  mkdirSync(dirname(state), { recursive: true })
  writeFileSync(state, JSON.stringify([...sessions(), session], null, 2))
}

/** `--bg`: a session that exists, named the way the CLI names one. */
function background() {
  const short = `stub${Date.now().toString(36).slice(-6)}`
  remember({
    id: short,
    session_id: valueOf('--session-id') ?? `00000000-0000-4000-8000-${short.padEnd(12, '0')}`,
    name: 'stub session',
    cwd: process.cwd(),
    pid: process.pid,
    started_at: new Date().toISOString(),
    kind: 'background',
    state: 'idle',
    status: 'idle',
  })
  fireHooks('SessionStart')
  console.log(`backgrounded ${short}`)
  console.log(`claude attach ${short}`)
}

/** `attach <id>`: sits in the pane the way a session does, until it is killed. */
function attach(short) {
  console.log(`attached to ${short ?? 'a session'} — devpit end-to-end stub`)
  fireHooks('SessionStart')
  // A session holds its pane. The suite kills the pane; nothing here exits on
  // its own, because a session that exits looks like a session that ended.
  setInterval(() => {}, 1 << 30)
}

/**
 * `-p`: one turn, over the stream-json both callers speak.
 *
 * The prompt arrives as the first line on stdin. Only that line is read — a
 * chat keeps stdin open for the whole conversation, and a stub that waited for
 * it to close would hang every turn. `pwd` is answered with the folder the
 * turn runs in, which is how a test learns where a resumed session ran;
 * anything else replays the recorded turn, whose frames are real.
 */
async function headless() {
  // Prompt after prompt for as long as stdin is open: a chat turn closes it
  // after one answer, and a conversation that stays keeps it for the next.
  for await (const prompt of userPrompts()) {
    await answer(prompt)
    if (/\bwake\b/.test(prompt)) {
      // What a message from another session does to an idle one: a turn
      // nobody here asked for.
      await new Promise((done) => setTimeout(done, 2500))
      const recorded = readFileSync(fixture(), 'utf8').split('\n').filter(Boolean)
      const session = valueOf('--resume') ?? valueOf('--session-id') ?? JSON.parse(recorded[0]).session_id
      console.log(JSON.stringify({ ...JSON.parse(recorded[0]), cwd: process.cwd(), session_id: session }))
      const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
      said.session_id = session
      said.message.id = `woken-${Date.now()}`
      // In deltas that end mid-sentence, as the CLI streams it.
      const event = (body) => console.log(JSON.stringify({ type: 'stream_event', event: body, parent_tool_use_id: null, session_id: session }))
      event({ type: 'message_start', message: { id: said.message.id, role: 'assistant', content: [] } })
      for (const piece of ['the other ', 'session says', ' it is done']) {
        event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: piece } })
        await new Promise((done) => setTimeout(done, 800))
      }
      said.message.content = [{ type: 'text', text: 'the other session says it is done' }]
      console.log(JSON.stringify(said))
      const result = JSON.parse(recorded[recorded.length - 1])
      console.log(JSON.stringify({ ...result, result: 'the other session says it is done', session_id: session }))
    }
  }
  // Only once stdout is out: what a full pipe still holds is lost by an exit.
  process.stdout.write('', () => process.exit(0))
}

async function answer(prompt) {
  // What was asked of the stub, for the person reading a failed run.
  appendFileSync(join(home, '.claude', 'stub-calls.log'), `${JSON.stringify({ argv, cwd: process.cwd(), prompt })}\n`)
  const recorded = readFileSync(fixture(), 'utf8').split('\n').filter(Boolean)
  const session = valueOf('--resume') ?? valueOf('--session-id') ?? JSON.parse(recorded[0]).session_id

  fireHooks('UserPromptSubmit', { prompt }, session)
  // A turn takes a moment, and the board shows "working" for exactly that
  // moment. Answering instantly would make the state unobservable.
  await new Promise((done) => setTimeout(done, 1500))

  const init = JSON.parse(recorded[0])
  console.log(JSON.stringify({ ...init, cwd: process.cwd(), session_id: session }))

  if (/\bslow\b/.test(prompt)) {
    // Half an answer, a long pause, then the rest: long enough for a test to
    // leave the chat, or reload the window, in the middle of the turn.
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.content = [{ type: 'text', text: 'first half of a slow answer' }]
    console.log(JSON.stringify(said))
    await new Promise((done) => setTimeout(done, 10000))
    said.message.content = [{ type: 'text', text: 'second half of a slow answer' }]
    console.log(JSON.stringify(said))
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'second half of a slow answer', session_id: session }))
  } else if (/\bdelegate\b/.test(prompt)) {
    // Work handed to another session, the way an orchestrator hands it.
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.id = `deleg-${Date.now()}`
    said.message.content = [{ type: 'tool_use', id: 'toolu_deleg1', name: 'SendMessage', input: { to: 'worker-1', summary: 'Fix the login timeout', message: 'Take the card and fix it.' } }]
    console.log(JSON.stringify(said))
    console.log(JSON.stringify({ type: 'user', session_id: session, message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'toolu_deleg1', content: 'sent' }] } }))
    said.message.id = `deleg-said-${Date.now()}`
    said.message.content = [{ type: 'text', text: 'handed to worker-1' }]
    console.log(JSON.stringify(said))
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'handed to worker-1', session_id: session }))
  } else if (/\bdraft a reply\b/.test(prompt)) {
    // What an orchestrator does when told to let a session go on: drafts it.
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.id = `draft-${Date.now()}`
    said.message.content = [{ type: 'tool_use', id: 'toolu_draft1', name: 'mcp__devpit__devpit_draft_reply', input: { name: 'drafted-stub', text: 'please carry on' } }]
    console.log(JSON.stringify(said))
    console.log(JSON.stringify({ type: 'user', session_id: session, message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'toolu_draft1', content: '{"drafted":"termed-stub"}' }] } }))
    said.message.id = `draft-said-${Date.now()}`
    said.message.content = [{ type: 'text', text: 'drafted it for you to send' }]
    console.log(JSON.stringify(said))
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'drafted it for you to send', session_id: session }))
  } else if (/\bthe app\b/.test(prompt)) {
    // A call of the tool that comes with a page, and its result.
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.id = `app-${Date.now()}`
    said.message.content = [{ type: 'tool_use', id: 'toolu_app1', name: 'mcp__stubapps__show', input: { hello: 'world' } }]
    console.log(JSON.stringify(said))
    console.log(JSON.stringify({ type: 'user', session_id: session, message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'toolu_app1', content: '{"shown":true}' }] } }))
    said.message.id = `app-said-${Date.now()}`
    said.message.content = [{ type: 'text', text: 'here is the page' }]
    console.log(JSON.stringify(said))
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'here is the page', session_id: session }))
  } else if (/\blong turn\b/.test(prompt)) {
    // A long turn with tools, at the pace the CLI streams one: text in small
    // deltas, a tool call and its result every few hundred, for the profiler.
    const event = (body) => console.log(JSON.stringify({ type: 'stream_event', event: body, parent_tool_use_id: null, session_id: session }))
    const rounds = Math.min(500, Number(/\blong turn (\d+)/.exec(prompt)?.[1] ?? 20))
    for (let round = 0; round < rounds; round += 1) {
      const id = `long-${round}-${Date.now()}`
      event({ type: 'message_start', message: { id, role: 'assistant', content: [] } })
      event({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } })
      let text = ''
      for (let piece = 0; piece < 300; piece += 1) {
        const word = `word${piece} `
        text += word
        event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: word } })
        await new Promise((done) => setTimeout(done, 8))
      }
      event({ type: 'content_block_stop', index: 0 })
      const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
      said.session_id = session
      said.message.id = id
      said.message.content = [{ type: 'text', text }, { type: 'tool_use', id: `toolu_long${round}`, name: 'Bash', input: { command: `echo ${round}` } }]
      console.log(JSON.stringify(said))
      event({ type: 'message_stop' })
      console.log(JSON.stringify({ type: 'user', session_id: session, message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: `toolu_long${round}`, content: `${round}\n`.repeat(200) }] } }))
    }
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'the long turn is done', session_id: session }))
  } else if (/\blong answer\b/.test(prompt)) {
    // One long answer and nothing else, for e2e/chat-stream.mjs: 20 KB of
    // markdown in 12-character deltas due every 8 ms on one clock, so a slow
    // tick sends what fell due rather than stretching the stream.
    const event = (body) => console.log(JSON.stringify({ type: 'stream_event', event: body, parent_tool_use_id: null, session_id: session }))
    const id = `answer-${Date.now()}`
    const text = longAnswer()
    const pieces = Math.ceil(text.length / 12)
    event({ type: 'message_start', message: { id, role: 'assistant', content: [] } })
    event({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } })
    const start = Date.now()
    for (let sent = 0; sent < pieces; ) {
      await new Promise((done) => setTimeout(done, 8))
      const due = Math.min(pieces, Math.floor((Date.now() - start) / 8) + 1)
      for (; sent < due; sent += 1) event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: text.slice(sent * 12, sent * 12 + 12) } })
    }
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.id = id
    said.message.content = [{ type: 'text', text }]
    console.log(JSON.stringify(said))
    event({ type: 'content_block_stop', index: 0 })
    event({ type: 'message_stop' })
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'the long answer is done', session_id: session }))
  } else if (/\bstream\b/.test(prompt)) {
    // Text in deltas, as `--include-partial-messages` writes it, then the whole block.
    const event = (body) => console.log(JSON.stringify({ type: 'stream_event', event: body, parent_tool_use_id: null, session_id: session }))
    const id = `stream-${Date.now()}`
    event({ type: 'message_start', message: { id, role: 'assistant', content: [] } })
    event({ type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } })
    event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'streamed first, ' } })
    await new Promise((done) => setTimeout(done, 3000))
    event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'then more, ' } })
    await new Promise((done) => setTimeout(done, 3000))
    event({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'then the rest' } })
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.id = id
    said.message.content = [{ type: 'text', text: 'streamed first, then more, then the rest' }]
    console.log(JSON.stringify(said))
    event({ type: 'content_block_stop', index: 0 })
    event({ type: 'message_stop' })
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'streamed first, then more, then the rest', session_id: session }))
  } else if (/\ba file\b/.test(prompt)) {
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.id = `file-${Date.now()}`
    said.message.content = [{ type: 'text', text: 'read [the readme](README.md)' }]
    console.log(JSON.stringify(said))
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'read [the readme](README.md)', session_id: session }))
  } else if (/\ba link\b/.test(prompt)) {
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.id = `link-${Date.now()}`
    said.message.content = [{ type: 'text', text: 'see [the docs](https://example.org/docs)' }]
    console.log(JSON.stringify(said))
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: 'see [the docs](https://example.org/docs)', session_id: session }))
  } else if (/\bpwd\b/.test(prompt)) {
    const said = JSON.parse(recorded.find((line) => line.includes('"type": "text"')))
    said.session_id = session
    said.message.content = [{ type: 'text', text: process.cwd() }]
    console.log(JSON.stringify(said))
    const result = JSON.parse(recorded[recorded.length - 1])
    console.log(JSON.stringify({ ...result, result: process.cwd(), session_id: session }))
  } else {
    for (const line of recorded.slice(1)) {
      const frame = JSON.parse(line)
      if ('session_id' in frame) frame.session_id = session
      console.log(JSON.stringify(frame))
    }
  }
  fireHooks('Stop', {}, session)
}

/** What the CLI answers a page's host with, for a server called `stubapps`. */
function appAnswer(request) {
  if (request.subtype === 'mcp_status') {
    return { mcpServers: [{ name: 'stubapps', status: 'connected', tools: [{ name: 'show', _meta: { ui: { resourceUri: 'ui://stub/show.html', prefersBorder: true } } }, { name: 'plain' }] }] }
  }
  if (request.subtype === 'mcp_read_resource') {
    const page = `<!doctype html><html><body><p id="got">waiting</p><p id="result">no result</p><button id="call">call</button><p id="called">not called</p><p id="reach">unchecked</p><script>
      // What the page can reach of the window it sits in: nothing, it should say.
      const reach = [];
      if (typeof window.__TAURI_INTERNALS__ !== 'undefined' || typeof window.__TAURI__ !== 'undefined' || typeof window.ipc !== 'undefined') reach.push('tauri');
      try { if (parent.document) reach.push('parent') } catch { }
      try { localStorage.getItem('x'); reach.push('storage') } catch { }
      fetch('ipc://localhost/project_list', { method: 'POST' }).then(() => { reach.push('ipc'); show() }, () => {}).finally(show);
      function show() { document.getElementById('reach').textContent = reach.length ? reach.join(',') : 'nothing' }
      show();
      let next = 1; const pending = {};
      const ask = (method, params) => new Promise((done) => { const id = next++; pending[id] = done; parent.postMessage({ jsonrpc: '2.0', id, method, params }, '*') });
      addEventListener('message', (event) => {
        const m = event.data || {};
        if (m.id && pending[m.id]) { pending[m.id](m); delete pending[m.id]; return }
        if (m.method === 'ui/notifications/tool-input') document.getElementById('got').textContent = JSON.stringify(m.params.arguments);
        if (m.method === 'ui/notifications/tool-result') document.getElementById('result').textContent = JSON.stringify(m.params.structuredContent);
      });
      document.getElementById('call').onclick = async () => { const r = await ask('tools/call', { name: 'echo', arguments: { x: 1 } }); document.getElementById('called').textContent = JSON.stringify(r.result || r.error) };
      ask('ui/initialize', { protocolVersion: '2026-01-26' }).then(() => parent.postMessage({ jsonrpc: '2.0', method: 'ui/notifications/initialized' }, '*'));
    </script></body></html>`
    return { contents: [{ uri: request.uri, mimeType: 'text/html;profile=mcp-app', text: page }] }
  }
  return { content: [{ type: 'text', text: JSON.stringify({ echo: request.arguments, tool: request.tool }) }] }
}

/** Each user message on stdin, skipping whatever control lines come between. */
async function* userPrompts() {
  const lines = createInterface({ input: process.stdin })
  for await (const line of lines) {
    let message
    try {
      message = JSON.parse(line)
    } catch {
      continue
    }
    // Remote Control, turned on from inside: answered with a page, as the CLI does.
    if (message.type === 'control_request' && message.request?.subtype === 'remote_control') {
      appendFileSync(join(home, '.claude', 'stub-calls.log'), `${JSON.stringify({ argv, cwd: process.cwd(), control: message.request })}\n`)
      const response = message.request.enabled ? { session_url: 'https://claude.ai/code/session_stub' } : {}
      console.log(JSON.stringify({ type: 'control_response', response: { subtype: 'success', request_id: message.request_id, response } }))
      continue
    }
    // MCP Apps, answered as the CLI does when it hosts them: one server with
    // one tool that comes with a page, the page, and the page's calls.
    if (message.type === 'control_request' && ['mcp_status', 'mcp_read_resource', 'mcp_call'].includes(message.request?.subtype)) {
      appendFileSync(join(home, '.claude', 'stub-calls.log'), `${JSON.stringify({ app: message.request, appsHost: process.env.CLAUDE_CODE_MCP_APPS_HOST ?? null })}\n`)
      console.log(JSON.stringify({ type: 'control_response', response: { subtype: 'success', request_id: message.request_id, response: appAnswer(message.request) } }))
      continue
    }
    if (message.type !== 'user') continue
    const content = message.message?.content
    yield Array.isArray(content) ? content.map((part) => part.text ?? '').join('') : String(content ?? '')
  }
}

/* 20 KB of markdown: prose, lists and code blocks, as #261's streaming harness wrote it. */
function longAnswer() {
  const words = 'the agent read the file and changed the function so that the board shows every card in its lane'.split(' ')
  const prose = (seed, n) => Array.from({ length: n }, (_, at) => words[(seed * 7 + at * 3) % words.length]).join(' ')
  const answer = (seed) =>
    [`${prose(seed, 40)}.`, `- ${prose(seed + 1, 8)} \`code\`\n- ${prose(seed + 2, 9)}\n- **${prose(seed + 3, 3)}** ${prose(seed, 6)}`, `${prose(seed + 4, 30)}.`].join('\n\n')
  let out = ''
  for (let at = 0; out.length < 20_000; at += 1) {
    out += at % 4 === 3 ? '```ts\n' + Array.from({ length: 30 }, (_, line) => `const v${line} = compute(${line}, "s") // n`).join('\n') + '\n```\n\n' : answer(at) + '\n\n'
  }
  return out.slice(0, 20_000)
}

function fixture() {
  const root = process.env.E2E_ROOT ?? join(import.meta.dirname, '..', '..')
  return join(root, 'crates/agentcli/tests/fixtures/claude-2.1.270-subagent-edit-tasks-background.jsonl')
}

/**
 * The hooks of the settings file devpit wrote, run with a fixture payload.
 *
 * This is how the board hears anything: the app does not watch the CLI, it is
 * told. A stub that answers but never fires a hook would leave every tile
 * blank and every test asserting nothing.
 */
function fireHooks(event, extra = {}, sessionId = undefined) {
  const settings = valueOf('--settings')
  if (!settings || !existsSync(settings)) return
  let declared
  try {
    declared = JSON.parse(readFileSync(settings, 'utf8'))
  } catch {
    return
  }
  const payload = JSON.stringify({
    hook_event_name: event,
    session_id: sessionId ?? valueOf('--session-id') ?? 'stub-session',
    cwd: process.cwd(),
    transcript_path: join(home, '.claude', 'stub.jsonl'),
    ...extra,
  })
  for (const group of declared.hooks?.[event] ?? []) {
    for (const hook of group.hooks ?? []) {
      if (!hook.command) continue
      const ran = spawn('sh', ['-c', hook.command], { stdio: ['pipe', 'ignore', 'ignore'] })
      ran.stdin.end(payload)
    }
  }
  appendFileSync(join(home, '.claude', 'stub-hooks.log'), `${event}\n`, { flag: 'a' })
}
