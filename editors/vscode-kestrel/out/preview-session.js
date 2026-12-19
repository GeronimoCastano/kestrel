'use strict';

// One preview: it builds the app, keeps it running, and swaps in each rebuilt
// app once that app has reached the state of the old one. It knows nothing of
// VS Code, so a test can drive it with any page.

const { LiveApp, InputLog, wheelTicks } = require('./live-app');
const { PreviewBuilder, flattenTree } = require('./preview');

const OLD_LIBRARY = 'This Kestrel UI has no live preview. Update Kestrel UI and open the preview again.';

class PreviewSession {
  constructor({ post, reveal, log, ...build }) {
    this.post = post;
    this.reveal = reveal;
    this.log = log;
    this.env = build.env;
    this.root = build.root;
    this.builder = new PreviewBuilder(build);
    this.input = new InputLog();
    this.binary = null;
    this.app = null; // the app on screen
    this.next = null; // the rebuilt app that is catching up
    this.scale = 0; // unknown until the page is there
    this.size = null; // the size the page asked for, if it did
    this.visible = true;
    this.heldAnswers = 0;
    this.inspecting = false;
    this.treeAsked = false;
    this.disposed = false;
  }

  async rebuild() {
    this.status('busy', this.app ? 'Rebuilding' : 'Building');
    const running = [this.app, this.next].filter(Boolean).map(app => app.binary);
    const built = await this.builder.build(running);
    if (!built || this.disposed) return;
    if (!built.built) {
      this.problem('The build failed', built.output.trim() || 'The compiler gave no message.');
      return;
    }
    this.binary = built.binary;
    this.start();
  }

  // Runs the newest build. The old app stays on screen until the new one has caught up.
  start() {
    if (!this.binary || !this.scale || this.disposed) return;
    if (this.next) this.next.stop();
    const replay = this.input.replay();
    const size = this.size ? [{ type: 'resize', width: this.size[0], height: this.size[1] }] : [];
    let caughtUp = !replay.length;
    const app = this.next = new LiveApp({
      binary: this.binary, cwd: this.root, env: this.env, scale: this.scale, onOutput: this.log,
      onMessage: (header, pixels) => {
        if (header.type === 'replayed') caughtUp = true;
        else if (header.type === 'frame' && !caughtUp) app.send({ type: 'ack' });
        else if (header.type === 'frame') this.frame(app, header, pixels);
        else if (header.type === 'tree') this.tree(app, header.tree);
      },
      onExit: result => this.ended(app, result)
    });
    app.send(...size, ...replay);
  }

  frame(app, header, pixels) {
    if (app === this.next) {
      if (this.app) this.app.stop();
      this.app = app;
      this.next = null;
      this.heldAnswers = 0;
      this.treeAsked = false;
      this.post({ type: 'problem' });
      this.status('live', 'Live');
    }
    if (app !== this.app) return;
    this.post({ type: 'frame', header, pixels });
    if (this.inspecting) this.askForTree();
  }

  askForTree() {
    if (this.treeAsked || !this.app) return;
    this.treeAsked = true;
    this.app.send({ type: 'tree' });
  }

  tree(app, tree) {
    if (app !== this.app) return;
    this.treeAsked = false;
    this.post({ type: 'nodes', nodes: flattenTree(tree) });
  }

  ended(app, { code, output, frames }) {
    if (app === this.next) this.next = null;
    else if (app === this.app) this.app = null;
    else return;
    if (code !== 0) this.problem('The app stopped', output || `It ended with code ${code}.`);
    else if (!frames) this.problem('No live preview', OLD_LIBRARY);
    else this.status('ended', 'The app closed');
  }

  receive(message) {
    if (!message || typeof message !== 'object') return;
    if (message.type === 'ready') {
      const changed = this.scale !== message.scale;
      this.scale = message.scale;
      if (changed) this.start();
    } else if (message.type === 'input') this.forward(message.event);
    else if (message.type === 'resize') {
      this.size = [Math.round(message.width), Math.round(message.height)];
      const event = { type: 'resize', width: this.size[0], height: this.size[1] };
      if (this.app) this.app.send(event);
      if (this.next) this.next.send(event);
    } else if (message.type === 'restart') {
      this.input.clear();
      if (this.binary) this.start();
      else this.rebuild();
    } else if (message.type === 'inspect') {
      this.inspecting = message.on;
      this.treeAsked = false;
      if (message.on) this.askForTree();
    } else if (message.type === 'reveal') this.reveal(message.node);
  }

  forward(event) {
    if (event.type === 'ack') {
      if (this.visible) { if (this.app) this.app.send(event); }
      else this.heldAnswers++;
      return;
    }
    if (event.type === 'scroll') event = { ...event, ...wheelTicks(event.px, event.py) };
    this.input.record(event);
    if (this.app) this.app.send(event);
  }

  // A hidden app gets no answers to its frames, so it stops drawing them at full speed.
  setVisible(visible) {
    this.visible = visible;
    if (!visible || !this.app) return;
    for (; this.heldAnswers > 0; this.heldAnswers--) this.app.send({ type: 'ack' });
  }

  status(state, text) {
    this.post({ type: 'status', state, text });
  }

  problem(title, text) {
    this.post({ type: 'problem', title, text });
    this.status('problem', title);
  }

  dispose() {
    this.disposed = true;
    this.builder.dispose();
    if (this.next) this.next.stop();
    if (this.app) this.app.stop();
  }
}

module.exports = { PreviewSession };
