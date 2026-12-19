'use strict';

// Runs a Kestrel UI app without a window and talks to it while it runs. The app
// reads input lines from standard input and writes its frames to descriptor 3:
// a JSON line, then the RGBA bytes of the rectangles that changed.

const { spawn } = require('child_process');

// Splits the byte stream into messages. Pixels go straight into one buffer per
// frame, because a full frame arrives in dozens of chunks.
class FrameReader {
  constructor(onMessage) {
    this.onMessage = onMessage;
    this.line = [];
    this.header = null;
    this.pixels = null;
    this.filled = 0;
  }

  push(chunk) {
    let at = 0;
    while (at < chunk.length) {
      if (this.header) {
        const count = Math.min(chunk.length - at, this.pixels.length - this.filled);
        this.pixels.set(chunk.subarray(at, at + count), this.filled);
        this.filled += count;
        at += count;
        if (this.filled === this.pixels.length) this.finish();
        continue;
      }
      const end = chunk.indexOf(10, at);
      if (end < 0) {
        this.line.push(chunk.subarray(at));
        return;
      }
      this.line.push(chunk.subarray(at, end));
      at = end + 1;
      this.header = JSON.parse(Buffer.concat(this.line).toString('utf8'));
      this.line = [];
      this.pixels = new Uint8Array(this.header.bytes || 0);
      this.filled = 0;
      if (!this.pixels.length) this.finish();
    }
  }

  finish() {
    const header = this.header;
    const pixels = this.pixels;
    this.header = this.pixels = null;
    this.onMessage(header, pixels);
  }
}

class LiveApp {
  // `onMessage(header, pixels)` gets every message, `onExit({ code, output, frames })` the end of a run
  // that nobody stopped, and `onOutput(text)` what the app prints.
  constructor({ binary, cwd, env, scale = 1, onMessage, onExit, onOutput, spawnImpl = spawn }) {
    this.binary = binary;
    this.frames = 0;
    this.stopped = false;
    this.output = '';
    const child = spawnImpl(binary, [], {
      cwd, stdio: ['pipe', 'pipe', 'pipe', 'pipe'],
      env: { ...env, KUI_HEADLESS: '1', KUI_LIVE: '3', KUI_HTTP_LIVE: '1', KUI_SCALE: String(Math.min(4, Math.max(1, scale))) }
    });
    this.child = child;
    const reader = new FrameReader((header, pixels) => {
      if (header.type === 'frame') this.frames++;
      if (!this.stopped) onMessage(header, pixels);
    });
    child.stdio[3].on('data', chunk => reader.push(chunk));
    child.stdio[3].on('error', () => {});
    child.stdin.on('error', () => {}); // The app may end while a line is on its way.
    const print = chunk => {
      this.output = (this.output + chunk).slice(-20000);
      if (onOutput && !this.stopped) onOutput(String(chunk));
    };
    child.stdout.on('data', print);
    child.stderr.on('data', print);
    const ended = (code, output) => {
      if (this.stopped) return;
      this.stopped = true;
      onExit({ code, output, frames: this.frames });
    };
    child.on('error', error => ended(1, String(error.message || error)));
    child.on('close', code => ended(code === null ? 1 : code, this.output.trim()));
  }

  send(...events) {
    if (this.stopped || !events.length) return;
    this.child.stdin.write(events.map(event => JSON.stringify(event)).join('\n') + '\n');
  }

  stop() {
    if (this.stopped) return;
    this.stopped = true;
    this.child.stdin.end();
    const child = this.child;
    const timer = setTimeout(() => child.kill('SIGKILL'), 2000);
    child.on('close', () => clearTimeout(timer));
  }
}

const REPLAY_FRAME_MS = 1000 / 60;
const LONGEST_PAUSE = 30; // frames

// The input that brought the app to its state. A rebuilt app runs it again at
// once, so the counter still counts 3 and the open page is still open.
class InputLog {
  constructor() {
    this.clear();
  }

  clear() {
    this.entries = [];
    this.pointer = null;
    this.pressed = false;
  }

  record(event, now = Date.now()) {
    if (event.type === 'pointer_leave' || event.type === 'blur') { this.pointer = null; return; }
    if (event.type === 'ime_preedit' || event.type === 'tree' || event.type === 'ack' || event.type === 'resize') return;
    if (event.type === 'pointer_move') {
      this.pointer = event;
      if (!this.pressed) return;
    }
    if (event.type === 'pointer_down') this.pressed = true;
    if (event.type === 'pointer_up') this.pressed = false;
    const last = this.entries[this.entries.length - 1];
    // One wheel gesture is dozens of events that add up to one distance.
    if (event.type === 'scroll' && last && last.event.type === 'scroll' && now - last.end < 100) {
      const sum = { ...last.event };
      for (const key of ['px', 'py']) sum[key] += event[key];
      last.event = { ...sum, ...wheelTicks(sum.px, sum.py) };
      last.end = now;
      return;
    }
    this.entries.push({ event, start: now, end: now });
  }

  // The events with the pauses between them, shortened, so a page that slides in
  // is in place before the next click.
  replay() {
    if (!this.entries.length && !this.pointer) return [];
    const lines = [{ type: 'replay' }];
    this.entries.forEach((entry, index) => {
      if (index > 0) {
        const pause = Math.round((entry.start - this.entries[index - 1].end) / REPLAY_FRAME_MS);
        lines.push({ type: 'wait', frames: Math.min(LONGEST_PAUSE, Math.max(1, pause)) });
      }
      lines.push(entry.event);
    });
    if (this.pointer) lines.push({ type: 'wait', frames: 1 }, this.pointer);
    lines.push({ type: 'replay_end' });
    return lines;
  }
}

// A wheel distance in the units the engine's script reads beside the pixels. It
// takes a whole number for a notch of a mouse wheel, so a distance never is one.
function wheelTicks(px, py) {
  const ticks = value => {
    const scaled = value / 10;
    return Number.isInteger(scaled) && scaled !== 0 ? scaled + 0.0001 : scaled;
  };
  return { dx: ticks(px), dy: ticks(py) };
}

module.exports = { FrameReader, LiveApp, InputLog, wheelTicks };
