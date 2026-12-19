'use strict';

// The preview page. It draws the rectangles an app sends on a canvas, and sends
// the app the pointer, the wheel and the keyboard as a window would.

(() => {
  const vscode = acquireVsCodeApi();
  const byId = id => document.getElementById(id);
  const stage = byId('stage'), screen = byId('screen'), canvas = byId('app'), keys = byId('keys');
  const nodes = byId('nodes'), status = byId('status'), size = byId('size'), inspect = byId('inspect');
  const problem = byId('problem');
  const context = canvas.getContext('2d', { alpha: false, desynchronized: true });
  const mac = /Mac/.test(navigator.platform);
  let points = null; // the app's size in its own units
  let own = null; // the size the app opened with
  let shown = 1; // how much the canvas is scaled down to fit

  const send = event => vscode.postMessage({ type: 'input', event });

  // ---- Frames

  function fit() {
    if (!points) return;
    const fill = size.value === 'fill';
    const margin = fill ? 0 : 24;
    const room = [stage.clientWidth - 2 * margin, stage.clientHeight - 2 * margin];
    shown = Math.max(0.05, Math.min(1, room[0] / points[0], room[1] / points[1]));
    canvas.style.width = `${points[0] * shown}px`;
    canvas.style.height = `${points[1] * shown}px`;
    screen.classList.toggle('fill', fill);
  }

  function draw({ header, pixels }) {
    if (canvas.width !== header.width || canvas.height !== header.height) {
      canvas.width = header.width;
      canvas.height = header.height;
    }
    const bytes = pixels instanceof Uint8Array ? pixels : new Uint8Array(pixels);
    let at = bytes.byteOffset;
    for (const [x, y, width, height] of header.rects) {
      context.putImageData(new ImageData(new Uint8ClampedArray(bytes.buffer, at, width * height * 4), width, height), x, y);
      at += width * height * 4;
    }
    vscode.postMessage({ type: 'input', event: { type: 'ack' } });
    screen.style.cursor = header.cursor;
    if (!points || points[0] !== header.size[0] || points[1] !== header.size[1]) {
      points = header.size;
      if (!own) own = points;
      screen.hidden = false;
      fit();
    }
  }

  // ---- Size

  function wanted() {
    if (size.value === 'fill') return [stage.clientWidth, stage.clientHeight];
    if (size.value === 'app') return own;
    return size.value.split('x').map(Number);
  }

  function resize() {
    const next = wanted();
    if (next && points && (next[0] !== points[0] || next[1] !== points[1]))
      vscode.postMessage({ type: 'resize', width: next[0], height: next[1] });
    fit();
  }

  size.addEventListener('change', resize);
  new ResizeObserver(resize).observe(stage);

  // ---- Pointer

  // SDL's modifier bits, as a window reports them.
  const mods = event => (event.shiftKey ? 0x1 : 0) | (event.ctrlKey ? 0x40 : 0) |
    (event.altKey ? 0x100 : 0) | (event.metaKey ? 0x400 : 0);
  const place = event => {
    const box = canvas.getBoundingClientRect();
    return { x: (event.clientX - box.left) / shown, y: (event.clientY - box.top) / shown };
  };
  let moved = null, wheel = null, scheduled = false;

  // A mouse can report a thousand moves a second. The app gets the newest one per frame.
  function flush() {
    scheduled = false;
    if (moved) send({ type: 'pointer_move', ...moved });
    if (wheel) send({ type: 'scroll', ...wheel });
    moved = wheel = null;
  }
  function soon() {
    if (!scheduled) { scheduled = true; requestAnimationFrame(flush); }
  }

  keys.addEventListener('pointermove', event => {
    moved = { ...place(event), mods: mods(event) };
    soon();
  });
  keys.addEventListener('pointerdown', event => {
    if (event.button !== 0) return;
    flush();
    keys.setPointerCapture(event.pointerId);
    send({ type: 'pointer_down', ...place(event), mods: mods(event), clicks: clicks(event) });
  });
  keys.addEventListener('pointerup', event => {
    if (event.button !== 0) return;
    flush();
    send({ type: 'pointer_up', ...place(event), mods: mods(event) });
  });
  keys.addEventListener('pointercancel', () => send({ type: 'pointer_cancel' }));
  keys.addEventListener('pointerleave', () => {
    flush();
    send({ type: 'pointer_leave' });
  });
  keys.addEventListener('contextmenu', event => {
    event.preventDefault();
    send({ type: 'context_menu', ...place(event) });
  });
  keys.addEventListener('wheel', event => {
    event.preventDefault();
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? points[1] : 1;
    const at = place(event);
    wheel = { ...at, px: (wheel ? wheel.px : 0) - event.deltaX * unit, py: (wheel ? wheel.py : 0) - event.deltaY * unit };
    soon();
  }, { passive: false });

  // pointerdown does not count clicks, so a double click is counted here.
  let last = { time: 0, x: 0, y: 0, count: 0 };
  function clicks(event) {
    const near = Math.hypot(event.clientX - last.x, event.clientY - last.y) < 5 && event.timeStamp - last.time < 500;
    last = { time: event.timeStamp, x: event.clientX, y: event.clientY, count: near ? last.count + 1 : 1 };
    return last.count;
  }

  // ---- Keyboard

  const NAMED = { Backspace: 8, Tab: 9, Enter: 13, Escape: 27, Delete: 127 };
  // SDL numbers the other keys by their place on the keyboard, with bit 30 set.
  const PLACED = { CapsLock: 0x39, PrintScreen: 0x46, Insert: 0x49, Home: 0x4a, PageUp: 0x4b, End: 0x4d, PageDown: 0x4e,
    ArrowRight: 0x4f, ArrowLeft: 0x50, ArrowDown: 0x51, ArrowUp: 0x52, Control: 0xe0, Shift: 0xe1, Alt: 0xe2, Meta: 0xe3 };
  function keyCode(event) {
    if (NAMED[event.key]) return NAMED[event.key];
    if (PLACED[event.key]) return PLACED[event.key] + 0x40000000;
    const f = /^F(\d+)$/.exec(event.key);
    if (f && f[1] <= 12) return 0x40000000 + 0x39 + Number(f[1]);
    const letter = /^(?:Key|Digit)(.)$/.exec(event.code);
    if (letter && (event.altKey || event.ctrlKey || event.metaKey)) return letter[1].toLowerCase().charCodeAt(0);
    return event.key.length === 1 ? event.key.toLowerCase().codePointAt(0) : 0;
  }

  // With Command or Control held, only editing keys belong to the app. The rest stay with VS Code, so
  // the command palette and the other shortcuts work while the preview has the keyboard.
  const EDITING = new Set(['a', 'c', 'v', 'x', 'z', 'y', 'backspace', 'delete', 'enter', 'arrowleft', 'arrowright',
    'arrowup', 'arrowdown', 'home', 'end', 'meta', 'control', 'shift', 'alt']);
  const forApp = event => !(mac ? event.metaKey : event.ctrlKey) || EDITING.has(event.key.toLowerCase());

  keys.addEventListener('keydown', event => {
    if (event.isComposing || event.key === 'Dead' || !forApp(event)) return;
    const key = keyCode(event);
    if (!key) return;
    event.stopPropagation();
    const command = event.ctrlKey || event.metaKey;
    if (event.key.length > 1 || command) event.preventDefault(); // The rest becomes text in "input".
    send({ type: 'key', key, mods: mods(event) });
  });
  keys.addEventListener('keyup', event => {
    if (event.isComposing || event.key === 'Dead' || !forApp(event)) return;
    const key = keyCode(event);
    if (key) send({ type: 'key_up', key, mods: mods(event) });
  });
  keys.addEventListener('input', event => {
    if (event.isComposing) return;
    if (keys.value) send({ type: 'text', text: keys.value });
    keys.value = '';
  });
  keys.addEventListener('compositionupdate', event =>
    send({ type: 'ime_preedit', text: event.data, caret: event.data.length }));
  keys.addEventListener('compositionend', event => {
    send({ type: 'ime_commit', text: event.data });
    keys.value = '';
  });
  keys.addEventListener('blur', () => send({ type: 'blur' }));

  // ---- Inspect

  function drawNodes(list) {
    nodes.replaceChildren(...list.map(node => {
      const box = document.createElement('button');
      const [x, y, width, height] = node.frame;
      box.type = 'button';
      box.title = [node.role, node.label && `“${node.label}”`, node.key && `key ${node.key}`].filter(Boolean).join(' · ');
      Object.assign(box.style, { left: `${x * shown}px`, top: `${y * shown}px`, width: `${width * shown}px`, height: `${height * shown}px` });
      box.addEventListener('click', () => vscode.postMessage({ type: 'reveal', node }));
      return box;
    }));
  }
  inspect.addEventListener('click', () => {
    const on = inspect.getAttribute('aria-pressed') !== 'true';
    inspect.setAttribute('aria-pressed', String(on));
    if (!on) nodes.replaceChildren();
    vscode.postMessage({ type: 'inspect', on });
  });

  byId('restart').addEventListener('click', () => vscode.postMessage({ type: 'restart' }));

  // ---- Messages

  window.addEventListener('message', ({ data }) => {
    if (data.type === 'frame') draw(data);
    else if (data.type === 'nodes') { if (inspect.getAttribute('aria-pressed') === 'true') drawNodes(data.nodes); }
    else if (data.type === 'status') {
      status.textContent = data.text;
      status.dataset.state = data.state;
    } else if (data.type === 'problem') {
      problem.hidden = !data.title;
      problem.querySelector('h2').textContent = data.title || '';
      problem.querySelector('pre').textContent = data.text || '';
      fit();
    }
  });

  const ready = () => vscode.postMessage({ type: 'ready', scale: window.devicePixelRatio });
  // Another display or another zoom level needs the pixels at another scale.
  (function watchScale() {
    matchMedia(`(resolution: ${window.devicePixelRatio}dppx)`).addEventListener('change', () => { ready(); watchScale(); }, { once: true });
  })();
  ready();
})();
