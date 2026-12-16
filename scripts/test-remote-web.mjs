#!/usr/bin/env node
/**
 * LiteTerm 远程 Web 前端无头回归与 A/B 对照测试脚本（零外部依赖，Node 22+）。
 *
 * 用法：
 *   node scripts/test-remote-web.mjs              # 对当前 assets/remote/app.js 执行全部回归测试
 *   node scripts/test-remote-web.mjs --ab fc1d616 # 与指定旧 commit 做逐项 A/B 对比
 */

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(__dirname, "..");

class FakeClassList {
  constructor() {
    this._set = new Set();
  }
  add(...names) {
    for (const n of names) if (n) this._set.add(n);
  }
  remove(...names) {
    for (const n of names) this._set.delete(n);
  }
  toggle(name, force) {
    if (force === undefined) {
      if (this._set.has(name)) {
        this._set.delete(name);
        return false;
      }
      this._set.add(name);
      return true;
    }
    if (force) this._set.add(name);
    else this._set.delete(name);
    return Boolean(force);
  }
  contains(name) {
    return this._set.has(name);
  }
}

class FakeElement {
  constructor(tagName = "div", id = "") {
    this.tagName = tagName.toUpperCase();
    this.id = id;
    this.className = "";
    this.classList = new FakeClassList();
    this.style = {
      display: "",
      setProperty(k, v) {
        this[k] = String(v);
      },
      removeProperty(k) {
        delete this[k];
      },
    };
    this.dataset = {};
    this.attributes = new Map();
    this.children = [];
    this.parentNode = null;
    this.hidden = false;
    this.disabled = false;
    this.value = "";
    this.textContent = "";
    this.placeholder = "";
    this.title = "";
    this.scrollTop = 0;
    this.scrollLeft = 0;
    this.scrollHeight = 600;
    this.clientHeight = 600;
    this.clientWidth = 800;
    this.offsetParent = {};
    this.selectionStart = 0;
    this.open = false;
    this._listeners = new Map();
    this._rect = { left: 0, top: 0, width: 800, height: 600, right: 800, bottom: 600 };
  }
  setAttribute(k, v) {
    this.attributes.set(k, String(v));
  }
  getAttribute(k) {
    return this.attributes.get(k) ?? null;
  }
  appendChild(child) {
    if (!child) return child;
    if (child.tagName === "#FRAGMENT") {
      for (const c of child.children) this.appendChild(c);
      child.children = [];
      return child;
    }
    child.parentNode = this;
    this.children.push(child);
    return child;
  }
  append(...nodes) {
    for (const n of nodes) this.appendChild(n);
  }
  replaceChildren(...nodes) {
    for (const c of this.children) c.parentNode = null;
    this.children = [];
    for (const n of nodes) this.appendChild(n);
  }
  addEventListener(type, fn, opts = false) {
    const capture = typeof opts === "boolean" ? opts : Boolean(opts && opts.capture);
    if (!this._listeners.has(type)) this._listeners.set(type, []);
    this._listeners.get(type).push({ fn, capture });
  }
  removeEventListener(type, fn, opts = false) {
    const capture = typeof opts === "boolean" ? opts : Boolean(opts && opts.capture);
    const list = this._listeners.get(type);
    if (!list) return;
    this._listeners.set(
      type,
      list.filter((entry) => !(entry.fn === fn && entry.capture === capture)),
    );
  }
  dispatchEvent(event) {
    const pathChain = [];
    let cur = this;
    while (cur) {
      pathChain.push(cur);
      cur = cur.parentNode;
    }
    event.target = event.target || this;
    event.defaultPrevented = false;
    event._stopped = false;
    event.preventDefault = () => {
      event.defaultPrevented = true;
    };
    event.stopPropagation = () => {
      event._stopped = true;
    };

    // 1) Capture phase: root -> target
    for (let i = pathChain.length - 1; i >= 0; i -= 1) {
      if (event._stopped) break;
      const node = pathChain[i];
      const list = node._listeners.get(event.type) || [];
      for (const entry of list) {
        if (entry.capture) {
          event.currentTarget = node;
          entry.fn(event);
          if (event._stopped) break;
        }
      }
    }
    // 2) Bubble phase: target -> root
    for (let i = 0; i < pathChain.length; i += 1) {
      if (event._stopped) break;
      const node = pathChain[i];
      const list = node._listeners.get(event.type) || [];
      for (const entry of list) {
        if (!entry.capture) {
          event.currentTarget = node;
          entry.fn(event);
          if (event._stopped) break;
        }
      }
    }
    return !event.defaultPrevented;
  }
  querySelector(selector) {
    if (selector.startsWith(".")) {
      const cls = selector.slice(1);
      for (const c of this.children) {
        if (c.className.split(/\s+/).includes(cls) || c.classList.contains(cls)) return c;
        const found = c.querySelector(selector);
        if (found) return found;
      }
    }
    return null;
  }
  querySelectorAll(selector) {
    const out = [];
    const visit = (node) => {
      for (const c of node.children) {
        if (selector.startsWith(".") && (c.className.split(/\s+/).includes(selector.slice(1)) || c.classList.contains(selector.slice(1)))) {
          out.push(c);
        } else if (selector.startsWith("details") && c.tagName === "DETAILS") {
          out.push(c);
        }
        visit(c);
      }
    };
    visit(this);
    return out;
  }
  contains(node) {
    let cur = node;
    while (cur) {
      if (cur === this) return true;
      cur = cur.parentNode;
    }
    return false;
  }
  closest() {
    return null;
  }
  focus() {
    if (this._ownerDocument) this._ownerDocument.activeElement = this;
  }
  blur() {
    if (this._ownerDocument && this._ownerDocument.activeElement === this) {
      this._ownerDocument.activeElement = this._ownerDocument.body;
    }
  }
  setSelectionRange(start) {
    this.selectionStart = start;
  }
  getBoundingClientRect() {
    return this._rect;
  }
  scrollIntoView() {}
  collectPlainText() {
    if (this.tagName === "#TEXT") return this.textContent;
    if (this.children.length === 0) return this.textContent;
    return this.children.map((c) => c.collectPlainText()).join("");
  }
}

function makeFakeCell(ch = " ", width = 1, attrs = {}) {
  return {
    getChars: () => ch,
    getWidth: () => width,
    isAttributeDefault: () => !attrs.fg && !attrs.bg && !attrs.bold,
    isInverse: () => false,
    isFgDefault: () => !attrs.fg,
    isFgRGB: () => false,
    isFgPalette: () => Boolean(attrs.fg),
    getFgColor: () => attrs.fg || 0,
    isBgDefault: () => !attrs.bg,
    isBgRGB: () => false,
    isBgPalette: () => Boolean(attrs.bg),
    getBgColor: () => attrs.bg || 0,
    isBold: () => Boolean(attrs.bold),
    isDim: () => false,
    isItalic: () => false,
    getUnderlineStyle: () => 0,
  };
}

function makeFakeLine(text, { cols = 10, isWrapped = false, cellOverrides = null } = {}) {
  const cells = [];
  for (let i = 0; i < cols; i += 1) {
    if (cellOverrides && cellOverrides[i]) {
      cells.push(cellOverrides[i]);
    } else if (i < text.length) {
      cells.push(makeFakeCell(text[i], 1));
    } else {
      cells.push(makeFakeCell("", 1));
    }
  }
  return {
    isWrapped,
    getCell(col) {
      return cells[col] || makeFakeCell("", 1);
    },
    translateToString(trimRight = false) {
      const s = cells.map((c) => c.getChars() || " ").join("");
      return trimRight ? s.replace(/\s+$/, "") : s;
    },
  };
}

function createSandbox(appSource, opts = {}) {
  const innerWidth = opts.innerWidth ?? 1920;
  const innerHeight = opts.innerHeight ?? 900;
  const pointerFine = opts.pointerFine ?? true;
  const pointerCoarse = opts.pointerCoarse ?? false;
  const maxTouchPoints = opts.maxTouchPoints ?? 0;
  const orientationType = opts.orientationType ?? "landscape-primary";

  const elementsById = new Map();
  const doc = new FakeElement("#DOCUMENT");
  const body = new FakeElement("body");
  body._ownerDocument = doc;
  doc.body = body;
  doc.activeElement = body;
  doc.hidden = false;
  doc.createElement = (tag) => {
    const el = new FakeElement(tag);
    el._ownerDocument = doc;
    return el;
  };
  doc.createTextNode = (txt) => {
    const el = new FakeElement("#TEXT");
    el.textContent = String(txt ?? "");
    return el;
  };
  doc.createDocumentFragment = () => new FakeElement("#FRAGMENT");
  doc.querySelector = (selector) => {
    if (selector.startsWith("#")) {
      const id = selector.slice(1);
      if (!elementsById.has(id)) {
        const tag = id === "prompt-input" ? "textarea" : id === "agent-session-select" ? "select" : "div";
        const el = new FakeElement(tag, id);
        el._ownerDocument = doc;
        body.appendChild(el);
        elementsById.set(id, el);
      }
      return elementsById.get(id);
    }
    return body.querySelector(selector);
  };
  doc.querySelectorAll = (selector) => body.querySelectorAll(selector);

  // 预设常用结构元素，确保 screenStage 在 screen 内部（还原真实事件冒泡链）
  const screenEl = doc.querySelector("#screen");
  const stageEl = doc.querySelector("#screen-stage");
  screenEl.appendChild(stageEl);
  const appViewEl = doc.querySelector("#app");
  appViewEl.style.display = "grid";
  const loginViewEl = doc.querySelector("#login");
  loginViewEl.style.display = "none";

  const storageMap = new Map();
  const localStorage = {
    getItem: (k) => (storageMap.has(k) ? storageMap.get(k) : null),
    setItem: (k, v) => storageMap.set(k, String(v)),
    removeItem: (k) => storageMap.delete(k),
  };

  let nowMs = 1000;
  const performance = { now: () => nowMs };
  const sentWrites = [];
  const apiHandlers = opts.apiHandlers || {};

  class FakeTerminal {
    constructor(cfg = {}) {
      this.cols = cfg.cols || 80;
      this.rows = cfg.rows || 24;
      this.options = { fontSize: cfg.fontSize || 14 };
      this.modes = { mouseTrackingMode: "none", applicationCursorKeysMode: false };
      this.textarea = doc.createElement("textarea");
      this.textarea.className = "xterm-helper-textarea";
      this._customKeyHandler = null;
      this._scrollHandlers = [];
      this._writes = [];
      this._resetCount = 0;
      this._selection = "";
      this._core = {
        _renderService: {
          dimensions: { css: { cell: { width: 8, height: 18 } } },
        },
      };
      this.buffer = {
        active: {
          type: "normal",
          baseY: 0,
          viewportY: 0,
          cursorX: 0,
          cursorY: 0,
          length: 1,
          getNullCell: () => null,
          getLine: () => makeFakeLine("", { cols: this.cols }),
        },
      };
    }
    open(container) {
      const root = doc.createElement("div");
      root.className = "xterm";
      const xtermScreen = doc.createElement("div");
      xtermScreen.className = "xterm-screen";
      const viewport = doc.createElement("div");
      viewport.className = "xterm-viewport";
      root.append(viewport, xtermScreen, this.textarea);
      container.appendChild(root);
      this.element = root;
      // 还原真实 xterm.min.js：在 .xterm 子元素冒泡阶段拦截鼠标追踪/无 scrollback 时的 wheel 并 stopPropagation！
      root.addEventListener("wheel", (e) => {
        if (this.modes.mouseTrackingMode !== "none" || this.buffer.active.type === "alternate") {
          e.preventDefault();
          e.stopPropagation();
        }
      });
    }
    attachCustomKeyEventHandler(fn) {
      this._customKeyHandler = fn;
    }
    onScroll(fn) {
      this._scrollHandlers.push(fn);
    }
    onSelectionChange() {}
    clearSelection() {
      this._selection = "";
    }
    write(data, cb) {
      this._writes.push(data);
      if (typeof cb === "function") cb();
    }
    reset() {
      this._resetCount += 1;
      this._writes = [];
    }
    resize(c, r) {
      this.cols = c;
      this.rows = r;
    }
    scrollLines(delta) {
      const buf = this.buffer.active;
      buf.viewportY = Math.max(0, Math.min(buf.baseY, buf.viewportY + delta));
    }
    scrollToTop() {
      this.buffer.active.viewportY = 0;
    }
    scrollToBottom() {
      this.buffer.active.viewportY = this.buffer.active.baseY;
    }
    hasSelection() {
      return Boolean(this._selection);
    }
    getSelection() {
      return this._selection;
    }
    focus() {
      this.textarea.focus();
    }
  }

  class FakeWebSocket {
    constructor(url) {
      this.url = url;
      this.readyState = 1;
      this.sent = [];
    }
    send(data) {
      this.sent.push(data);
      try {
        const parsed = JSON.parse(data);
        if (parsed.type === "write" && typeof parsed.data === "string") {
          sentWrites.push(parsed.data);
        }
      } catch (_e) {}
    }
    close() {
      this.readyState = 3;
    }
  }
  FakeWebSocket.OPEN = 1;

  const pendingTimers = [];
  const sandbox = {
    console,
    Math,
    Number,
    String,
    Boolean,
    Array,
    Object,
    Set,
    Map,
    Date,
    RegExp,
    Error,
    Promise,
    JSON,
    URLSearchParams,
    TextEncoder,
    TextDecoder,
    encodeURIComponent,
    decodeURIComponent,
    document: doc,
    location: { pathname: "/", protocol: "http:", host: "127.0.0.1:19530" },
    navigator: { maxTouchPoints },
    localStorage,
    performance,
    Terminal: FakeTerminal,
    WebSocket: FakeWebSocket,
    innerWidth,
    innerHeight,
    screen: { orientation: { type: orientationType } },
    visualViewport: { width: innerWidth, height: innerHeight, addEventListener() {} },
    matchMedia: (query) => ({
      matches:
        (query.includes("pointer: fine") && pointerFine)
        || (query.includes("pointer: coarse") && pointerCoarse),
      addEventListener() {},
    }),
    addEventListener() {},
    confirm: () => true,
    getSelection: () => ({ isCollapsed: true, rangeCount: 0, removeAllRanges() {} }),
    requestAnimationFrame: (fn) => {
      pendingTimers.push(fn);
      return pendingTimers.length;
    },
    cancelAnimationFrame: () => {},
    setTimeout: (fn, ms) => {
      const handle = { fn, ms, cleared: false };
      pendingTimers.push(handle);
      return handle;
    },
    clearTimeout: (handle) => {
      if (handle && typeof handle === "object") handle.cleared = true;
    },
    setInterval: () => ({ cleared: false }),
    clearInterval: () => {},
    fetch: async (url, fetchOpts = {}) => {
      for (const [pattern, handler] of Object.entries(apiHandlers)) {
        if (String(url).includes(pattern)) {
          return handler(String(url), fetchOpts);
        }
      }
      // 阻止启动 enter() 自动弹登录或抛异常
      return {
        ok: false,
        status: 500,
        statusText: "mock-disabled",
        text: async () => JSON.stringify({ error: "mock" }),
      };
    },
  };
  sandbox.window = sandbox;
  sandbox.globalThis = sandbox;

  const ctx = vm.createContext(sandbox);
  vm.runInContext(appSource, ctx, { filename: "assets/remote/app.js" });

  // 辅助：拉取并操作 sandbox 内部顶层 let/function 状态
  const evalIn = (code) => vm.runInContext(code, ctx);
  // 取消 enter() 的异步失败把 appView 隐藏成 loginView 的副作用
  evalIn(`appView.style.display = "grid"; loginView.style.display = "none";`);

  return {
    ctx,
    doc,
    sandbox,
    evalIn,
    sentWrites,
    storageMap,
    advanceNow(delta) {
      nowMs += delta;
    },
    flushWrites() {
      evalIn(`flush();`);
    },
  };
}

function defineTestCases() {
  return [
    {
      name: "1. PC 备选屏/鼠标模式滚轮转发不被 xterm.js 吞掉",
      run(source) {
        const env = createSandbox(source);
        env.evalIn(`
          ensureTerminal();
          activeSocket = new WebSocket("ws://mock");
          currentTab = "tab-1";
          readerMode = false;
          remoteSgrMouse = true;
          term.modes.mouseTrackingMode = "normal";
          term.buffer.active.type = "alternate";
          screen.scrollTop = 0;
          screen.scrollHeight = 600;
          screen.clientHeight = 600;
        `);
        const xtermRoot = env.evalIn(`term.element`);
        const wheelEv = { type: "wheel", deltaY: 60, deltaMode: 0, clientX: 40, clientY: 40 };
        xtermRoot.dispatchEvent(wheelEv);
        env.flushWrites();
        assert.ok(
          env.sentWrites.some((s) => s.includes("\u001b[<65;")),
          `期望收到 SGR 滚轮下翻序列，实际写入=${JSON.stringify(env.sentWrites)}`,
        );
      },
    },
    {
      name: "2. 触控屏笔记本与横屏平板不被误判为 mobile-portrait",
      run(source) {
        const laptop = createSandbox(source, {
          innerWidth: 1536,
          innerHeight: 820,
          pointerFine: true,
          pointerCoarse: false,
          maxTouchPoints: 10,
          orientationType: "landscape-primary",
        });
        assert.equal(laptop.evalIn(`detectLayoutMode()`), "desktop", "触控屏笔记本应判定为 desktop");

        const tablet = createSandbox(source, {
          innerWidth: 1180,
          innerHeight: 820,
          pointerFine: false,
          pointerCoarse: true,
          maxTouchPoints: 5,
          orientationType: "landscape-primary",
        });
        assert.equal(tablet.evalIn(`detectLayoutMode()`), "desktop", "宽屏横屏平板应判定为 desktop");

        const phone = createSandbox(source, {
          innerWidth: 390,
          innerHeight: 844,
          pointerFine: false,
          pointerCoarse: true,
          maxTouchPoints: 5,
          orientationType: "portrait-primary",
        });
        assert.equal(phone.evalIn(`detectLayoutMode()`), "mobile-portrait", "手机竖屏应判定为 mobile-portrait");
      },
    },
    {
      name: "3. 桌面端 Ctrl+- 仅缩字号不向终端误发 \\x1f（Ctrl+Shift+_ 仍发）",
      run(source) {
        const env = createSandbox(source);
        env.evalIn(`
          ensureTerminal();
          activeSocket = new WebSocket("ws://mock");
          currentTab = "tab-1";
          userFontSize = 14;
          term.options.fontSize = 14;
        `);
        const minusEv = {
          type: "keydown",
          key: "-",
          ctrlKey: true,
          shiftKey: false,
          altKey: false,
          metaKey: false,
          preventDefault() {},
          stopPropagation() {},
        };
        env.evalIn(`term._customKeyHandler`)(minusEv);
        env.flushWrites();
        assert.equal(env.sentWrites.length, 0, `Ctrl+- 不得向终端发 \\x1f，实际=${JSON.stringify(env.sentWrites)}`);
        assert.equal(env.evalIn(`userFontSize`), 13, "Ctrl+- 应将字号从 14 缩小到 13");

        const undoEv = {
          type: "keydown",
          key: "_",
          ctrlKey: true,
          shiftKey: true,
          altKey: false,
          metaKey: false,
          preventDefault() {},
          stopPropagation() {},
        };
        env.evalIn(`term._customKeyHandler`)(undoEv);
        env.flushWrites();
        assert.deepEqual(env.sentWrites, ["\u001f"], "Ctrl+Shift+_ 应继续发送 \\x1f");
      },
    },
    {
      name: "4. 流式视图与复制浮层保留软折行行尾空格",
      run(source) {
        const env = createSandbox(source);
        env.evalIn(`ensureTerminal(); term.cols = 6;`);
        const lines = [
          makeFakeLine("hello ", { cols: 6, isWrapped: false }),
          makeFakeLine("world", { cols: 6, isWrapped: true }),
        ];
        env.evalIn(`
          term.buffer.active.length = 2;
          term.buffer.active.getLine = (i) => __lines[i];
        `.replace("__lines", "globalThis.__testLines"));
        env.sandbox.__testLines = lines;
        const plain = env.evalIn(`buildColoredBufferFragment(0, 2, { includeCursor: false }).plainText`);
        assert.equal(plain, "hello world", `软折行行尾空格不得被吞掉，实际=${JSON.stringify(plain)}`);
      },
    },
    {
      name: "5. 流式视图在 6 行以上原地更新时不再漏刷 DOM",
      run(source) {
        const env = createSandbox(source);
        env.evalIn(`
          ensureTerminal();
          readerMode = true;
          remoteCursorVisible = false;
        `);
        const lines = [];
        for (let i = 0; i < 10; i += 1) {
          lines.push(makeFakeLine(`line-${i}`, { cols: 20, isWrapped: false }));
        }
        env.sandbox.__testLines = lines;
        env.evalIn(`
          term.cols = 20;
          term.buffer.active.length = 10;
          term.buffer.active.getLine = (i) => globalThis.__testLines[i];
          renderReaderNow(true);
        `);
        // 修改第 0 行（距底部 10 行，超过末尾 6 行采样窗口）并触发一次正常写入
        lines[0] = makeFakeLine("UPDATED-TOP-ROW", { cols: 20, isWrapped: false });
        env.evalIn(`writeToTermAsync("x"); renderReaderNow(false);`);
        const rendered = env.doc.querySelector("#reader-text").collectPlainText();
        assert.ok(rendered.includes("UPDATED-TOP-ROW"), `第 0 行原地更新必须刷新到 DOM，实际=${rendered}`);
      },
    },
    {
      name: "6. 普通屏带 scrollback 开鼠标模式时手机向下滑对称转发滚轮 UP",
      run(source) {
        const env = createSandbox(source);
        env.evalIn(`
          ensureTerminal();
          activeSocket = new WebSocket("ws://mock");
          currentTab = "tab-1";
          remoteSgrMouse = true;
          term.modes.mouseTrackingMode = "normal";
          term.buffer.active.type = "normal";
          term.buffer.active.baseY = 50;
          term.buffer.active.viewportY = 50;
          screen.scrollTop = 0;
          screen.scrollHeight = 600;
          screen.clientHeight = 600;
        `);
        env.evalIn(`scrollTerminalByPixels(-40, { carryPx: 0, touchCol: 10, touchRow: 5 });`);
        env.flushWrites();
        assert.ok(
          env.sentWrites.some((s) => s.includes("\u001b[<64;")),
          `鼠标模式下向下滑应转发滚轮 UP(\\x1b[<64;)，实际写入=${JSON.stringify(env.sentWrites)}`,
        );
      },
    },
    {
      name: "7. 双指捏合 2→1 指抬手时不因旧坐标触发跳滚",
      run(source) {
        const env = createSandbox(source);
        env.evalIn(`
          ensureTerminal();
          term.buffer.active.baseY = 100;
          term.buffer.active.viewportY = 50;
          screen.scrollTop = 0;
          screen.scrollHeight = 600;
          screen.clientHeight = 600;
        `);
        const screenEl = env.doc.querySelector("#screen");
        // 先记录一次单指旧坐标（startY = 500, lastY = 500）
        screenEl.dispatchEvent({ type: "touchstart", touches: [{ clientX: 100, clientY: 500 }] });
        // 进入双指捏合
        screenEl.dispatchEvent({
          type: "touchstart",
          touches: [{ clientX: 100, clientY: 200 }, { clientX: 200, clientY: 200 }],
        });
        // 松开 1 根手指（还剩 1 指在 y=200）
        screenEl.dispatchEvent({ type: "touchend", touches: [{ clientX: 100, clientY: 200 }] });
        // 剩余单指轻微移动：若 pinchActive 被提前清掉，会和旧 lastY=500 产生 +310px 向下跳滚！
        screenEl.dispatchEvent({ type: "touchmove", touches: [{ clientX: 100, clientY: 190 }] });
        assert.equal(env.evalIn(`term.buffer.active.viewportY`), 50, "2→1 指过渡期间不得发生跳滚");
      },
    },
    {
      name: "8. 传统 X10 鼠标模式坐标 >=96 限制为 7-bit ASCII，跨分片 CSI 私有模式不丢",
      run(source) {
        const env = createSandbox(source);
        env.evalIn(`
          ensureTerminal();
          activeSocket = new WebSocket("ws://mock");
          currentTab = "tab-1";
          remoteSgrMouse = false;
          term.cols = 300;
          term.rows = 100;
          term.modes.mouseTrackingMode = "normal";
          sendTerminalWheel(1, 120, 10);
          sendTerminalWheel(1, 240, 10);
        `);
        env.flushWrites();
        const combined = env.sentWrites.join("");
        assert.ok(!combined.includes("\u001b[<"), `未开启 ?1006h 时不得发出 SGR 序列，实际=${JSON.stringify(combined)}`);
        for (let i = 0; i < combined.length; i += 1) {
          assert.ok(combined.charCodeAt(i) <= 127, `X10 坐标字节必须 <= 127，发现 U+${combined.charCodeAt(i).toString(16)}`);
        }
        // 分片 CSI ?1006h 测试
        env.evalIn(`
          remoteSgrMouse = false;
          updateTerminalModesFromAnsi("hello\\u001b[?10");
          updateTerminalModesFromAnsi("06hworld");
        `);
        assert.equal(env.evalIn(`remoteSgrMouse`), true, "跨分片 \\x1b[?1006h 必须正确识别");
      },
    },
    {
      name: "9. setSyncPtyMode(true, false) 不泄露持久化 userPinnedView=true",
      run(source) {
        const env = createSandbox(source, {
          innerWidth: 390,
          innerHeight: 844,
          pointerFine: false,
          pointerCoarse: true,
          maxTouchPoints: 5,
          orientationType: "portrait-primary",
        });
        env.evalIn(`
          ensureTerminal();
          readerMode = true;
          uiPrefs["mobile-portrait"].userPinnedView = false;
          setSyncPtyMode(true, false);
        `);
        assert.equal(
          env.evalIn(`uiPrefs["mobile-portrait"].userPinnedView`),
          false,
          "persist=false 时不得污染 userPinnedView=true",
        );
      },
    },
    {
      name: "10. loadOlderHistory() 请求期间新到 WS 输出不丢失（自动按 cursor 重放）",
      async run(source) {
        let resolveSnap;
        const snapPromise = new Promise((r) => {
          resolveSnap = r;
        });
        const env = createSandbox(source, {
          apiHandlers: {
            "/snapshot": async () => ({
              ok: true,
              status: 200,
              statusText: "OK",
              text: async () => JSON.stringify(await snapPromise),
            }),
          },
        });
        env.evalIn(`
          ensureTerminal();
          currentTab = "tab-1";
          remoteHistoryIncluded = 100;
          remoteHistoryTotal = 500;
          readerMode = false;
        `);
        const loadP = env.evalIn(`loadOlderHistory()`);
        // 模拟 HTTP 快照在途期间，WS 推来一条更新的 cursor=200 输出
        env.evalIn(`enqueueOutput(generation, { stream_id: 1, cursor: 200, data: "LIVE-AFTER-SNAP" });`);
        resolveSnap({
          cols: 80,
          rows: 24,
          stream_id: 1,
          cursor: 150,
          history_included: 300,
          history_total: 500,
          ansi: "OLD-HISTORY-SNAP",
          text: "",
        });
        await loadP;
        // 等待 drainTerminalPump 写完
        await new Promise((r) => setTimeout(r, 10));
        const writes = env.evalIn(`term._writes`);
        assert.ok(
          writes.includes("OLD-HISTORY-SNAP") && writes.includes("LIVE-AFTER-SNAP"),
          `期望同时写入快照与在途 WS 新输出，实际=${JSON.stringify(writes)}`,
        );
      },
    },
    {
      name: "11. Agent 视图：0 事件推进偏移、409 保留停止按钮、中断加载重置按钮、IME 保护",
      bOnly: true,
      async run(source) {
        let pollPayload = {
          provider: "agy",
          conversation_id: "conv-1",
          file_size: 2048,
          start_offset: 512,
          next_offset: 1024,
          has_older: true,
          reset: false,
          running: false,
          events: [],
        };
        const env = createSandbox(source, {
          apiHandlers: {
            "/agy/transcript": async () => ({
              ok: true,
              status: 200,
              statusText: "OK",
              text: async () => JSON.stringify(pollPayload),
            }),
            "/agy/send": async () => ({
              ok: false,
              status: 409,
              statusText: "Conflict",
              text: async () => JSON.stringify({ error: "该会话正在执行上一条消息" }),
            }),
          },
        });
        env.evalIn(`
          currentTab = "tab-1";
          agentViewActive = true;
          agentSendMode = "direct";
          agentConversationId = "conv-1";
          agentNextOffset = 512;
        `);
        // 1) 0 事件元数据响应必须推进 agentNextOffset
        await env.evalIn(`pollAgentTranscriptOnce()`);
        assert.equal(env.evalIn(`agentNextOffset`), 1024, "0 事件轮询也必须推进 agentNextOffset");

        // 2) /agy/send 返回 409 Conflict 必须保留 agentRunning=true 与停止按钮可见
        await env.evalIn(`sendAgentDirectPrompt("继续")`);
        assert.equal(env.evalIn(`agentRunning`), true, "409 冲突不得清掉 agentRunning");
        assert.equal(env.doc.querySelector("#agent-stop").hidden, false, "409 冲突不得隐藏停止按钮");

        // 3) 中途打断 loadOlderAgentTranscript 后按钮恢复可用
        env.evalIn(`
          agentHasOlder = true;
          agentLoadingOlder = true;
          agentLoadOlderButton.disabled = true;
          agentLoadOlderButton.textContent = "加载中…";
          setAgentView(false);
        `);
        assert.equal(env.doc.querySelector("#agent-load-older").disabled, false, "中断后必须恢复按钮可用");
        assert.equal(env.doc.querySelector("#agent-load-older").textContent, "↑ 更早", "中断后必须恢复按钮文案");

        // 4) 中文 IME 组合输入期间斜杠菜单不得吞掉 ArrowDown
        env.evalIn(`
          agentViewActive = true;
          agentSlashOpen = true;
          agentSlashMatches = [{ name: "a" }, { name: "b" }];
          agentSlashSelectedIdx = 0;
        `);
        const imeEv = { type: "keydown", key: "ArrowDown", isComposing: true, keyCode: 229 };
        env.doc.querySelector("#prompt-input").dispatchEvent(imeEv);
        assert.equal(env.evalIn(`agentSlashSelectedIdx`), 0, "IME 组合期间 ArrowDown 不得移动斜杠菜单选区");
      },
    },
  ];
}

async function runSuite(source, label, includeBOnly) {
  const cases = defineTestCases().filter((c) => includeBOnly || !c.bOnly);
  const results = [];
  for (const tc of cases) {
    try {
      await tc.run(source);
      results.push({ name: tc.name, ok: true, detail: "PASS" });
    } catch (err) {
      results.push({ name: tc.name, ok: false, detail: err && err.message ? err.message : String(err) });
    }
  }
  return { label, results };
}

async function main() {
  const args = process.argv.slice(2);
  const abIdx = args.indexOf("--ab");
  const currentSource = fs.readFileSync(path.join(repoRoot, "assets/remote/app.js"), "utf8");

  if (abIdx >= 0) {
    const baseRef = args[abIdx + 1] || "fc1d616";
    const baseSource = execFileSync("git", ["show", `${baseRef}:assets/remote/app.js`], {
      cwd: repoRoot,
      encoding: "utf8",
      maxBuffer: 16 * 1024 * 1024,
    });
    const groupA = await runSuite(baseSource, `A 组 (${baseRef})`, false);
    const groupB = await runSuite(currentSource, "B 组 (当前工作区)", true);

    console.log(`\n=== Remote Web A/B 对照测试 (${baseRef} vs HEAD) ===\n`);
    for (let i = 0; i < groupB.results.length; i += 1) {
      const b = groupB.results[i];
      const a = groupA.results[i];
      const aTag = a ? (a.ok ? "PASS" : "FAIL") : "N/A(新增)";
      const bTag = b.ok ? "PASS" : "FAIL";
      console.log(`[A:${aTag} -> B:${bTag}] ${b.name}`);
      if (a && !a.ok) console.log(`   A 失败原因: ${a.detail}`);
      if (!b.ok) console.log(`   B 失败原因: ${b.detail}`);
    }
    const bFailed = groupB.results.filter((r) => !r.ok);
    const aFailed = groupA.results.filter((r) => !r.ok);
    console.log(`\n汇总: A 组暴露旧缺陷 ${aFailed.length}/${groupA.results.length} 项；B 组通过 ${groupB.results.length - bFailed.length}/${groupB.results.length} 项。`);
    if (bFailed.length > 0) process.exit(1);
    return;
  }

  const suite = await runSuite(currentSource, "当前工作区", true);
  let failed = 0;
  for (const r of suite.results) {
    console.log(`${r.ok ? "PASS" : "FAIL"}  ${r.name}`);
    if (!r.ok) {
      failed += 1;
      console.log(`      ${r.detail}`);
    }
  }
  console.log(`\nRemote Web 回归测试: ${suite.results.length - failed}/${suite.results.length} 通过`);
  if (failed > 0) process.exit(1);
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
