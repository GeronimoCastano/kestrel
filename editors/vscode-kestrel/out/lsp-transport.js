'use strict';

// Content-Length framed JSON-RPC, the framing the Language Server Protocol
// uses. This file has no editor dependency: it takes any readable stream and
// any writable stream, so a test can drive it without a compiler or VS Code.

const HEADER_END = Buffer.from('\r\n\r\n', 'ascii');
const ALT_HEADER_END = Buffer.from('\n\n', 'ascii');
const CONTENT_LENGTH = /(?:^|[\r\n])content-length[ \t]*:[ \t]*(\d+)/i;

class LspTransport {
  constructor(input, output) {
    this.input = input;
    this.output = output;
    this.buffer = Buffer.alloc(0);
    this.listeners = new Set();
    this.errors = new Set();
    this.disposed = false;
    this.onData = chunk => this.receive(chunk);
    this.handleError = error => this.fail(error);
    input.on('data', this.onData);
    input.on('error', this.handleError);
  }

  // One framed message, or the reason it is not one.
  fail(error) {
    for (const listener of [...this.errors]) listener(error);
  }

  receive(chunk) {
    if (this.disposed) return;
    this.buffer = this.buffer.length
      ? Buffer.concat([this.buffer, Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)])
      : (Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk));
    for (;;) {
      const crlf = this.buffer.indexOf(HEADER_END);
      const lf = this.buffer.indexOf(ALT_HEADER_END);
      const separator = crlf < 0 ? lf : lf < 0 ? crlf : Math.min(crlf, lf);
      if (separator < 0) return;
      const width = separator === crlf ? 4 : 2;
      const header = this.buffer.slice(0, separator).toString('ascii');
      const length = CONTENT_LENGTH.exec(header);
      const start = separator + width;
      if (!length) {
        this.buffer = this.buffer.slice(start);
        this.fail(new Error(`An LSP header has no Content-Length: ${header}`));
        continue;
      }
      const size = Number(length[1]);
      if (this.buffer.length < start + size) return;
      const body = this.buffer.slice(start, start + size);
      this.buffer = this.buffer.slice(start + size);
      let message;
      try {
        message = JSON.parse(body.toString('utf8'));
      } catch (error) {
        this.fail(new Error(`An LSP body is not JSON: ${error.message}`));
        continue;
      }
      for (const listener of [...this.listeners]) listener(message);
    }
  }

  send(message) {
    if (this.disposed) return false;
    const body = Buffer.from(JSON.stringify(message), 'utf8');
    const header = Buffer.from(`Content-Length: ${body.length}\r\n\r\n`, 'ascii');
    try {
      this.output.write(Buffer.concat([header, body]));
      return true;
    } catch (error) {
      this.fail(error);
      return false;
    }
  }

  onMessage(listener) {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  onError(listener) {
    this.errors.add(listener);
    return () => this.errors.delete(listener);
  }

  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.listeners.clear();
    this.errors.clear();
    if (this.input && typeof this.input.removeListener === 'function') {
      this.input.removeListener('data', this.onData);
      this.input.removeListener('error', this.handleError);
    }
  }
}

module.exports = { LspTransport };
