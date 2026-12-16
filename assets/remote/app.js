const loginView = document.querySelector("#login");
const appView = document.querySelector("#app");
const loginForm = document.querySelector("#login-form");
const loginError = document.querySelector("#login-error");
const statusLine = document.querySelector("#status");
const notice = document.querySelector("#notice");
const tabList = document.querySelector("#tabs");
const instanceSelect = document.querySelector("#instance-select");
const screen = document.querySelector("#screen");
const screenStage = document.querySelector("#screen-stage");
const readerView = document.querySelector("#reader");
const readerText = document.querySelector("#reader-text");
const readerInfo = document.querySelector("#reader-info");
const readerAltBanner = document.querySelector("#reader-alt-banner");
const readerToTermButton = document.querySelector("#reader-to-term");
const readerLoadMoreButton = document.querySelector("#reader-load-more");
const screenLoadMoreButton = document.querySelector("#screen-load-more");
const altTuiBanner = document.querySelector("#alt-tui-banner");
const altOpenAgentButton = document.querySelector("#alt-open-agent");
const altSyncPtyButton = document.querySelector("#alt-sync-pty");
const altFitWidthButton = document.querySelector("#alt-fit-width");
const altBannerCloseButton = document.querySelector("#alt-banner-close");
const copySheet = document.querySelector("#copy-sheet");
const copySheetInfo = document.querySelector("#copy-sheet-info");
const copySheetText = document.querySelector("#copy-sheet-text");
const copySheetSelectedButton = document.querySelector("#copy-sheet-selected");
const copySheetAllButton = document.querySelector("#copy-sheet-all");
const copySheetCloseButton = document.querySelector("#copy-sheet-close");
const toggleAgentButton = document.querySelector("#toggle-agent");
const agentView = document.querySelector("#agent-view");
const agentProvidersBar = document.querySelector("#agent-providers");
const agentSessionSelect = document.querySelector("#agent-session-select");
const agentRouteModeButton = document.querySelector("#agent-route-mode");
const agentStopButton = document.querySelector("#agent-stop");
const agentLoadOlderButton = document.querySelector("#agent-load-older");
const agentRefreshButton = document.querySelector("#agent-refresh");
const agentExitButton = document.querySelector("#agent-exit");
const agentStatus = document.querySelector("#agent-status");
const agentRunBanner = document.querySelector("#agent-run-banner");
const agentMessages = document.querySelector("#agent-messages");
const agentSlashMenu = document.querySelector("#agent-slash-menu");
const agentSlashTitle = document.querySelector("#agent-slash-title");
const agentSlashList = document.querySelector("#agent-slash-list");
const agentSlashCloseButton = document.querySelector("#agent-slash-close");
const agentJumpBottomButton = document.querySelector("#agent-jump-bottom");
const toggleSidebarButton = document.querySelector("#toggle-sidebar");
const toggleReaderButton = document.querySelector("#toggle-reader");
const toggleFitButton = document.querySelector("#toggle-fit");
const toggleSyncPtyButton = document.querySelector("#toggle-sync-pty");
const headerUploadButton = document.querySelector("#header-upload");
const toggleDockButton = document.querySelector("#toggle-dock");
const toggleImmersiveButton = document.querySelector("#toggle-immersive");
const exitImmersiveButton = document.querySelector("#exit-immersive");
const toggleToolsButton = document.querySelector("#toggle-tools");
const toolsBar = document.querySelector("#tools");
const footerEl = document.querySelector("footer");
const touchDock = document.querySelector("#touch-dock");
const landscapeBar = document.querySelector("#landscape-bar");
const landscapeQuick = document.querySelector("#landscape-quick");
const landscapeUploadButton = document.querySelector("#landscape-upload");
const expandLandscapeDockButton = document.querySelector("#expand-landscape-dock");
const collapseLandscapeDockButton = document.querySelector("#collapse-landscape-dock");
const fontDecButton = document.querySelector("#font-dec");
const fontIncButton = document.querySelector("#font-inc");
const fontResetButton = document.querySelector("#font-reset");
const fontLabel = document.querySelector("#font-label");
const promptInput = document.querySelector("#prompt-input");
const promptSend = document.querySelector("#prompt-send");
const promptPaste = document.querySelector("#prompt-paste");
const promptImage = document.querySelector("#prompt-image");
const imageFileInput = document.querySelector("#image-file-input");
const mainArea = document.querySelector("main");
const jumpBottom = document.querySelector("#jump-bottom");
const keys = document.querySelector("#keys");
const symbolsBar = document.querySelector("#symbols");

const LANDSCAPE_QUICK_KEYS = [
  ["Esc", "\u001b"],
  ["Tab", "\t"],
  ["^C", "\u0003"],
  ["↑", "\u001b[A"],
  ["↓", "\u001b[B"],
  ["←", "\u001b[D"],
  ["→", "\u001b[C"],
  ["↵", "\r"],
];

const KEYS = [
  ["Esc", "\u001b"],
  ["Tab", "\t"],
  ["Ctrl+C", "\u0003"],
  ["↑", "\u001b[A"],
  ["↓", "\u001b[B"],
  ["←", "\u001b[D"],
  ["→", "\u001b[C"],
  ["Home", "\u001b[H"],
  ["End", "\u001b[F"],
  ["Enter", "\r"],
  ["y", "y"],
  ["n", "n"],
  ["清行", "\u0015"],
  ["Ctrl+D", "\u0004"],
  ["Ctrl+Z", "\u001a"],
  ["Ctrl+L", "\u000c"],
];

const SYMBOLS = [
  "/", "-", "_", "@", ":", "=", "+", "~", ".", "|",
  ">", "<", "*", "$", "&", "\"", "'", "`", "\\", "?",
  "#", ";", "(", ")", "[", "]", "{", "}",
];

const MAX_PENDING_OUTPUT_CHARS = 256 * 1024;
const MAX_WRITE_CHUNK_CHARS = 64 * 1024;
const AUTO_RESYNC_COOLDOWN_MS = 800;
const STAGE_WIDTH_SYNC_INTERVAL_MS = 250;
const VISIBILITY_WAKE_TIMEOUT_MS = 4000;
const IMAGE_CHUNK_RAW_BYTES = 24 * 1024;
const IMAGE_WINDOW_SIZE = 4;
const IMAGE_DIRECT_PASS_MAX_BYTES = 1536 * 1024;
const IMAGE_MAX_UPLOAD_BYTES = 20 * 1024 * 1024;
const IMAGE_MAX_DIMENSION = 2048;
const IMAGE_ACK_TIMEOUT_MS = 25000;
const IMAGE_COMMIT_TIMEOUT_MS = 50000;

let term = null;
let generation = 0;
let knownTabs = [];
let savedGroups = [];
const expandedGroups = new Set();
let currentTab = null;
let currentPane = null;
let cursor = null;
let streamId = null;
let turn = Promise.resolve();
let inFlightWrite = Promise.resolve();
let pendingSnapshot = null;
let pendingResize = null;
let pendingOutputChunks = [];
let pendingOutputChars = 0;
let pendingOutputMeta = null;
let pumpRunning = false;
let postWriteLayoutFrame = 0;
let stageWidthTimer = null;
let lastStageWidthSyncAt = 0;
let hiddenOutputSkipped = false;
let lastAutoResyncAt = 0;
let autoResyncTimer = null;
let wakeHealthTimer = null;
let pending = "";
let flushTimer = null;
let tabsTimer = null;
let activeSocket = null;
let activeImageUpload = null;
let uploadBatchRunning = false;
let reconnectTimer = null;
let remoteSizeSynced = false;
let manualSizeOverride = false;
let remoteBracketedPaste = false;
let readerMode = false;
let readerTimer = null;
let lastSnapshotText = null;
let wsSupported = true;
let activeInstancePid = null;
let availableInstances = [];

// ---------------------------------------------------------------------------
// 三态响应式布局（desktop / mobile-portrait / mobile-landscape）与按形态独立记忆
// ---------------------------------------------------------------------------
const UI_PREFS_STORAGE_KEY = "liteterm.remote.ui.v1";
const DEFAULT_UI_PREFS = {
  desktop: {
    view: "terminal",
    fit: false,
    syncPty: false,
    fontSize: 14,
    sidebarCollapsed: false,
    dockOpen: false,
  },
  "mobile-portrait": {
    view: "reader",
    userPinnedView: false,
    fit: false,
    syncPty: false,
    fontSize: 13,
  },
  "mobile-landscape": {
    view: "terminal",
    userPinnedView: false,
    fit: true,
    syncPty: false,
    fontSize: 12,
    landscapeDockOpen: false,
    immersive: false,
  },
};

function loadUiPrefs() {
  const result = {
    desktop: { ...DEFAULT_UI_PREFS.desktop },
    "mobile-portrait": { ...DEFAULT_UI_PREFS["mobile-portrait"] },
    "mobile-landscape": { ...DEFAULT_UI_PREFS["mobile-landscape"] },
  };
  try {
    const raw = window.localStorage.getItem(UI_PREFS_STORAGE_KEY);
    if (!raw) return result;
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return result;
    for (const key of Object.keys(result)) {
      const savedGroup = parsed[key];
      if (!savedGroup || typeof savedGroup !== "object") continue;
      for (const prop of Object.keys(DEFAULT_UI_PREFS[key])) {
        if (Object.prototype.hasOwnProperty.call(savedGroup, prop)) {
          result[key][prop] = savedGroup[prop];
        }
      }
    }
  } catch (_error) {}
  return result;
}

const uiPrefs = loadUiPrefs();
function saveUiPrefs() {
  try {
    window.localStorage.setItem(UI_PREFS_STORAGE_KEY, JSON.stringify(uiPrefs));
  } catch (_error) {}
}

function isLandscapeOrientation() {
  if (window.screen && window.screen.orientation && typeof window.screen.orientation.type === "string") {
    return window.screen.orientation.type.startsWith("landscape");
  }
  if (typeof window.orientation === "number") {
    return Math.abs(window.orientation) === 90;
  }
  return window.innerWidth > window.innerHeight;
}

function detectLayoutMode() {
  const vv = window.visualViewport;
  const width = window.innerWidth || (vv ? vv.width : 1024);
  const height = window.innerHeight || (vv ? vv.height : 768);
  const hasFinePointer = window.matchMedia("(pointer: fine)").matches;
  const coarse = window.matchMedia("(pointer: coarse)").matches
    || (!hasFinePointer && (navigator.maxTouchPoints || 0) > 0 && Math.min(width, height) <= 560);
  const landscape = isLandscapeOrientation();
  // 手机竖屏弹出软键盘时 innerHeight 会变矮，但 screen.orientation 仍为 portrait，避免误判为横屏。
  if (landscape && ((coarse && height <= 560) || (!coarse && height <= 440 && width <= 960))) {
    return "mobile-landscape";
  }
  if (width <= 820 || (coarse && !hasFinePointer && !landscape && width <= 900)) {
    return "mobile-portrait";
  }
  return "desktop";
}

let currentLayoutMode = detectLayoutMode();
let fitWidthEnabled = false;
let syncPtyEnabled = false;
let userFontSize = 14;
let lastContentCols = 0;
let autoReaderSuspendedForAlt = false;
let lastSyncedPtyCols = 0;
let lastSyncedPtyRows = 0;
let lastSentSyncPtyAt = 0;
let syncPtyTimer = null;
let lastReaderSignature = "";
let terminalWriteSeq = 0;
let ansiModeTail = "";
let remoteHistoryIncluded = 0;
let remoteHistoryTotal = 0;
let historyByteCapReached = false;
let loadingMoreHistory = false;
let historyLoadInFlightBuffer = null;
let historyLoadBufferChars = 0;
let historyLoadBufferOverflow = false;
let historyLoadPendingResize = null;
let readerRenderCap = 4000;
let altBannerDismissed = false;
let copySheetPlainText = "";
let baselineViewportHeight = Math.max(window.innerHeight || 0, window.visualViewport ? window.visualViewport.height : 0);

function isMobileLayout() {
  return currentLayoutMode !== "desktop";
}

function currentModePrefs() {
  return uiPrefs[currentLayoutMode] || uiPrefs.desktop;
}

function clampFontSize(size) {
  const clamped = Math.max(7.5, Math.min(24, Number(size) || 14));
  return Math.round(clamped * 2) / 2;
}

function focusTerminalInput() {
  if (!term) return;
  const field = term.textarea;
  if (field && typeof field.focus === "function") {
    try {
      field.focus({ preventScroll: true });
    } catch (_error) {
      field.focus();
    }
    return;
  }
  term.focus();
}

function setDrawer(open) {
  const narrow = isMobileLayout();
  const shown = Boolean(open && narrow);
  document.body.classList.toggle("drawer-open", shown);
  document.querySelector("#drawer-backdrop").hidden = !shown;
  document.querySelector("#open-drawer").setAttribute("aria-expanded", shown ? "true" : "false");
  if (shown) {
    refreshTabs().catch((error) => {
      if (error.status !== 401) setStatus(error.message);
    });
  }
}

function updateDrawerButton() {
  const button = document.querySelector("#open-drawer");
  const tab = knownTabs.find((item) => item.id === currentTab);
  button.textContent = tab && tab.label ? tab.label : "标签";
}

function updateFooterVisibility() {
  if (!footerEl) return;
  const anyVisible = (landscapeBar && !landscapeBar.hidden)
    || (touchDock && !touchDock.hidden)
    || (toolsBar && !toolsBar.hidden);
  footerEl.classList.toggle("footer-hidden", !anyVisible);
}

function applySidebarCollapsed(collapsed, persist = true) {
  const on = Boolean(collapsed) && currentLayoutMode === "desktop";
  document.body.classList.toggle("sidebar-collapsed", on);
  if (toggleSidebarButton) {
    toggleSidebarButton.setAttribute("aria-expanded", on ? "false" : "true");
    toggleSidebarButton.classList.toggle("on", on);
  }
  if (persist && currentLayoutMode === "desktop") {
    uiPrefs.desktop.sidebarCollapsed = Boolean(collapsed);
    saveUiPrefs();
  }
}

function applyDesktopDockOpen(open, persist = true) {
  if (currentLayoutMode !== "desktop") return;
  const shown = Boolean(open);
  if (touchDock) touchDock.hidden = !shown;
  if (landscapeBar) landscapeBar.hidden = true;
  if (toggleDockButton) {
    toggleDockButton.classList.toggle("on", shown);
    toggleDockButton.setAttribute("aria-expanded", shown ? "true" : "false");
  }
  if (persist) {
    uiPrefs.desktop.dockOpen = shown;
    saveUiPrefs();
  }
  updateFooterVisibility();
}

function applyLandscapeDockOpen(open, persist = true) {
  if (currentLayoutMode !== "mobile-landscape") return;
  const shown = Boolean(open);
  if (touchDock) touchDock.hidden = !shown;
  if (landscapeBar) landscapeBar.hidden = shown;
  if (persist) {
    uiPrefs["mobile-landscape"].landscapeDockOpen = shown;
    saveUiPrefs();
  }
  updateFooterVisibility();
}

function applyImmersiveLandscape(enabled, persist = true) {
  const on = Boolean(enabled) && currentLayoutMode === "mobile-landscape";
  document.body.classList.toggle("immersive-landscape", on);
  if (toggleImmersiveButton) {
    toggleImmersiveButton.classList.toggle("on", on);
    toggleImmersiveButton.setAttribute("aria-pressed", on ? "true" : "false");
  }
  if (exitImmersiveButton) {
    exitImmersiveButton.hidden = !on;
  }
  if (persist && currentLayoutMode === "mobile-landscape") {
    uiPrefs["mobile-landscape"].immersive = Boolean(enabled);
    saveUiPrefs();
  }
}

function updateDisplayButtons() {
  if (toggleFitButton) {
    toggleFitButton.classList.toggle("on", fitWidthEnabled && !syncPtyEnabled && !readerMode);
    toggleFitButton.setAttribute("aria-pressed", fitWidthEnabled ? "true" : "false");
  }
  if (toggleSyncPtyButton) {
    toggleSyncPtyButton.classList.toggle("on", syncPtyEnabled);
    toggleSyncPtyButton.setAttribute("aria-pressed", syncPtyEnabled ? "true" : "false");
  }
  if (fontLabel) {
    const shownSize = term && term.options && term.options.fontSize ? term.options.fontSize : userFontSize;
    fontLabel.textContent = `${Number(shownSize).toFixed(shownSize % 1 ? 1 : 0)}px`;
  }
}

function updateTerminalFontSize(nextSize) {
  const safe = clampFontSize(nextSize);
  if (!term) {
    updateDisplayButtons();
    return false;
  }
  const prev = Number(term.options.fontSize) || 14;
  if (Math.abs(prev - safe) < 0.24) {
    updateDisplayButtons();
    return false;
  }
  term.options.fontSize = safe;
  updateDisplayButtons();
  return true;
}

function computeSmartFitFontSize() {
  if (!term || !screen || screen.clientWidth <= 0) return userFontSize;
  const availWidth = Math.max(180, screen.clientWidth - 16);
  const currentFont = Number(term.options.fontSize) || 14;
  const liveCellWidth = cellWidthPx();
  const aspectRatio = (liveCellWidth > 2 && currentFont > 4) ? (liveCellWidth / currentFont) : 0.6;
  const buf = term.buffer && term.buffer.active;
  const isAlt = Boolean(buf && buf.type === "alternate");
  let targetCols = Math.max(20, term.cols || 80);
  // 非全屏 TUI 且宿主机超宽（>140列）但实际输出较窄时，按有效内容列宽适配，避免右侧大片空白把字缩成蚂蚁。
  if (!isAlt && targetCols > 140 && lastContentCols > 0 && lastContentCols < targetCols - 12) {
    targetCols = Math.max(80, Math.min(targetCols, lastContentCols + 2));
  }
  let minFont = 7.5;
  if (currentLayoutMode === "desktop") {
    minFont = 9;
  } else if (currentLayoutMode === "mobile-landscape") {
    minFont = 8;
  }
  const maxFont = currentLayoutMode === "desktop" ? Math.max(14, userFontSize) : Math.max(13, userFontSize);
  const raw = availWidth / (targetCols * aspectRatio);
  const stepped = Math.floor(raw * 2) / 2;
  return Math.max(minFont, Math.min(maxFont, stepped));
}

function applySmartFitIfNeeded() {
  if (!term || readerMode) {
    updateDisplayButtons();
    return;
  }
  if (syncPtyEnabled || !fitWidthEnabled) {
    if (updateTerminalFontSize(userFontSize)) {
      syncStageWidth();
      syncStageHeight();
    }
    return;
  }
  const nextFont = computeSmartFitFontSize();
  if (updateTerminalFontSize(nextFont)) {
    syncStageWidth();
    syncStageHeight();
  }
}

function computeViewportPtyGrid() {
  if (!term || !screen || screen.clientWidth <= 0 || screen.clientHeight <= 0) return null;
  const cw = cellWidthPx();
  const ch = cellHeightPx();
  if (!cw || !ch) return null;
  const availW = Math.max(160, screen.clientWidth - 16);
  const availH = Math.max(96, screen.clientHeight - 14);
  const cols = Math.max(24, Math.min(400, Math.floor(availW / cw)));
  const rows = Math.max(8, Math.min(200, Math.floor(availH / ch)));
  return { cols, rows };
}

function sendPtyResizeSyncNow(force = false) {
  if (syncPtyTimer) {
    clearTimeout(syncPtyTimer);
    syncPtyTimer = null;
  }
  if (!syncPtyEnabled || !term || !activeSocket || activeSocket.readyState !== WebSocket.OPEN) return;
  if (readerMode) return;
  updateTerminalFontSize(userFontSize);
  const grid = computeViewportPtyGrid();
  if (!grid) return;
  if (!force && grid.cols === lastSyncedPtyCols && grid.rows === lastSyncedPtyRows && term.cols === grid.cols && term.rows === grid.rows) {
    return;
  }
  lastSyncedPtyCols = grid.cols;
  lastSyncedPtyRows = grid.rows;
  lastSentSyncPtyAt = performance.now();
  try {
    activeSocket.send(JSON.stringify({ type: "resize", cols: grid.cols, rows: grid.rows }));
  } catch (_error) {}
}

function schedulePtyResizeSync(force = false) {
  if (!syncPtyEnabled) return;
  if (syncPtyTimer) clearTimeout(syncPtyTimer);
  syncPtyTimer = setTimeout(() => {
    syncPtyTimer = null;
    sendPtyResizeSyncNow(force);
  }, force ? 40 : 140);
}

function setSyncPtyMode(enabled, persist = true) {
  const next = Boolean(enabled);
  const changed = next !== syncPtyEnabled;
  syncPtyEnabled = next;
  if (persist) {
    currentModePrefs().syncPty = next;
    saveUiPrefs();
  }
  if (next) {
    manualSizeOverride = false;
    autoReaderSuspendedForAlt = false;
    if (readerMode) {
      setReaderMode(false, { userAction: persist });
    }
    updateTerminalFontSize(userFontSize);
    lastSyncedPtyCols = 0;
    lastSyncedPtyRows = 0;
    schedulePtyResizeSync(true);
    if (changed) setStatus("已开启尺寸同步：终端列宽将贴合当前屏幕，断开后自动还原桌面尺寸");
  } else {
    if (syncPtyTimer) {
      clearTimeout(syncPtyTimer);
      syncPtyTimer = null;
    }
    lastSyncedPtyCols = 0;
    lastSyncedPtyRows = 0;
    if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
      try {
        activeSocket.send(JSON.stringify({ type: "release_resize" }));
      } catch (_error) {}
    }
    applySmartFitIfNeeded();
    if (changed) setStatus("已关闭尺寸同步，桌面端将恢复原始尺寸");
  }
  updateDisplayButtons();
  updateAltTuiBanner();
  updateHistoryControls();
}

function setFitWidthMode(enabled, persist = true) {
  const next = Boolean(enabled);
  fitWidthEnabled = next;
  if (persist) {
    currentModePrefs().fit = next;
    saveUiPrefs();
  }
  if (next && readerMode) {
    setReaderMode(false, { userAction: true });
  }
  if (next && syncPtyEnabled) {
    setSyncPtyMode(false, persist);
  }
  applySmartFitIfNeeded();
  updateDisplayButtons();
  if (term && !readerMode && stickToBottom) revealCursor();
}

function setUserFontSize(nextSize, persist = true) {
  userFontSize = clampFontSize(nextSize);
  if (persist) {
    currentModePrefs().fontSize = userFontSize;
    saveUiPrefs();
  }
  if (readerText) {
    readerText.style.fontSize = `${userFontSize}px`;
  }
  if (fitWidthEnabled && !syncPtyEnabled && !readerMode) {
    fitWidthEnabled = false;
    if (persist) {
      currentModePrefs().fit = false;
      saveUiPrefs();
    }
  }
  if (updateTerminalFontSize(userFontSize)) {
    syncStageWidth();
    syncStageHeight();
  }
  if (syncPtyEnabled) {
    schedulePtyResizeSync(true);
  }
  updateDisplayButtons();
  updateAltTuiBanner();
  updateHistoryControls();
}

function applyLayoutMode(nextMode, force = false) {
  const mode = nextMode || detectLayoutMode();
  const changed = mode !== currentLayoutMode;
  if (!changed && !force) return;
  currentLayoutMode = mode;
  document.body.dataset.layout = mode;
  if (mode === "desktop") {
    setDrawer(false);
    document.body.classList.remove("kbd-open");
    applyImmersiveLandscape(false, false);
    applySidebarCollapsed(uiPrefs.desktop.sidebarCollapsed, false);
    applyDesktopDockOpen(uiPrefs.desktop.dockOpen, false);
  } else if (mode === "mobile-landscape") {
    document.body.classList.remove("sidebar-collapsed");
    document.body.classList.remove("kbd-open");
    applyImmersiveLandscape(uiPrefs["mobile-landscape"].immersive, false);
    applyLandscapeDockOpen(uiPrefs["mobile-landscape"].landscapeDockOpen, false);
  } else {
    document.body.classList.remove("sidebar-collapsed");
    applyImmersiveLandscape(false, false);
    if (landscapeBar) landscapeBar.hidden = true;
    if (touchDock) touchDock.hidden = false;
    updateFooterVisibility();
  }

  const prefs = currentModePrefs();
  userFontSize = clampFontSize(prefs.fontSize);
  if (readerText) {
    readerText.style.fontSize = `${userFontSize}px`;
  }
  fitWidthEnabled = Boolean(prefs.fit);
  const wantSyncPty = Boolean(prefs.syncPty);
  if (wantSyncPty !== syncPtyEnabled) {
    setSyncPtyMode(wantSyncPty, false);
  } else if (wantSyncPty) {
    schedulePtyResizeSync(true);
  }

  autoReaderSuspendedForAlt = false;
  const wantReader = prefs.view === "reader" && !syncPtyEnabled;
  if (wantReader !== readerMode) {
    setReaderMode(wantReader, { userAction: false });
  }
  applySmartFitIfNeeded();
  updateDisplayButtons();
  updateAltTuiBanner();
  updateHistoryControls();
}


function setStatus(text) {
  statusLine.textContent = text;
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function clearWakeHealthTimer() {
  if (wakeHealthTimer) {
    clearTimeout(wakeHealthTimer);
    wakeHealthTimer = null;
  }
}

function cancelPostWriteLayout() {
  if (postWriteLayoutFrame) {
    cancelAnimationFrame(postWriteLayoutFrame);
    postWriteLayoutFrame = 0;
  }
  if (stageWidthTimer) {
    clearTimeout(stageWidthTimer);
    stageWidthTimer = null;
  }
}

function clearAutoResyncTimer() {
  if (autoResyncTimer) {
    clearTimeout(autoResyncTimer);
    autoResyncTimer = null;
  }
}

function resetTerminalQueue() {
  clearWakeHealthTimer();
  clearAutoResyncTimer();
  cancelPostWriteLayout();
  pendingSnapshot = null;
  pendingResize = null;
  pendingOutputChunks = [];
  pendingOutputChars = 0;
  pendingOutputMeta = null;
  hiddenOutputSkipped = false;
}

function abortActiveImageUpload(reason) {
  if (!activeImageUpload) return;
  const current = activeImageUpload;
  activeImageUpload = null;
  if (typeof current.abort === "function") {
    current.abort(reason || "上传已取消");
  }
}

function closeActiveSocket() {
  abortActiveImageUpload("终端连接已切换或关闭");
  resetTerminalQueue();
  if (syncPtyTimer) {
    clearTimeout(syncPtyTimer);
    syncPtyTimer = null;
  }
  if (reconnectTimer) {
    clearTimeout(reconnectTimer);
    reconnectTimer = null;
  }
  if (activeSocket) {
    const sock = activeSocket;
    activeSocket = null;
    sock.onopen = null;
    sock.onmessage = null;
    sock.onerror = null;
    sock.onclose = null;
    try {
      sock.close();
    } catch (_error) {}
  }
}

function handleUnauthorized(message = "登录已失效，请重新输入口令") {
  generation += 1;
  closeActiveSocket();
  if (tabsTimer) {
    clearInterval(tabsTimer);
    tabsTimer = null;
  }
  if (flushTimer) {
    clearTimeout(flushTimer);
    flushTimer = null;
  }
  if (stageHeightFrame) {
    cancelAnimationFrame(stageHeightFrame);
    stageHeightFrame = 0;
  }
  clearTerminalInputBuffer();
  serialScanGen += 1;
  detectedSerialPorts = [];
  selectedSerialPort = null;
  if (serialForm) serialForm.hidden = true;
  pending = "";
  historyLoadInFlightBuffer = null;
  historyLoadBufferChars = 0;
  historyLoadBufferOverflow = false;
  historyLoadPendingResize = null;
  ansiModeTail = "";
  setAgentView(false);
  resetAgentTranscriptState();
  setDrawer(false);
  appView.style.display = "none";
  loginView.style.display = "grid";
  loginError.textContent = message;
  const password = document.querySelector("#password");
  if (password) password.focus();
}

const BASE_PATH = (() => {
  const path = location.pathname || "/";
  if (path === "/") return "";
  return path.endsWith("/") ? path.slice(0, -1) : path.replace(/\/[^/]*$/, "");
})();

function endpoint(path) {
  if (!path.startsWith("/")) return `${BASE_PATH}/${path}`;
  return `${BASE_PATH}${path}`;
}

async function api(path, options = {}) {
  const response = await fetch(endpoint(path), {
    ...options,
    headers: { ...(options.headers || {}) },
  });
  const text = await response.text();
  let body = null;
  if (text) {
    try {
      body = JSON.parse(text);
    } catch (_error) {
      body = { error: text };
    }
  }
  if (!response.ok) {
    const message = body && body.error ? body.error : response.statusText;
    const error = new Error(message);
    error.status = response.status;
    if (response.status === 401 && path !== "/login" && appView.style.display !== "none") {
      handleUnauthorized();
    }
    throw error;
  }
  return body;
}

function ensureTerminal() {
  if (term) return;
  const cols = Number(document.querySelector("#cols").value) || 200;
  const rows = Number(document.querySelector("#rows").value) || 50;
  term = new Terminal({
    cols,
    rows,
    fontSize: userFontSize,
    fontFamily: '"DejaVu Sans Mono", "Noto Sans Mono CJK SC", "Noto Sans Mono", monospace',
    cursorBlink: true,
    convertEol: false,
    disableStdin: true,
    scrollback: 10000,
    // 与桌面端 SEMANTIC_SELECTION_DELIMITERS 保持一致：将 @ 作为分词边界，保留 ASCII `:`。
    wordSeparator: ",;│`|&\"' ()[]{}<>@\t（）【】「」『』《》〈〉，。；：",
    theme: {
      background: "#0c0e13",
      foreground: "#ebe6dc",
      cursor: "#e0a45a",
    },
  });
  term.open(screenStage || screen);
  // disableStdin 让 xterm 不再把颜色、光标、型号查询的应答写进会话。
  // 键盘和安卓输入法通过 shadow diff（termSyncedValue）增量同步，避免中途清空 textarea 触发安卓 InputConnection 失步重放。
  const field = term.textarea;
  field.setAttribute("autocorrect", "off");
  field.setAttribute("autocapitalize", "off");
  field.setAttribute("autocomplete", "off");
  field.setAttribute("spellcheck", "false");
  field.setAttribute("enterkeyhint", "send");
  field.setAttribute("data-gramm", "false");
  let lastComposition = 0;
  let lastFallbackCommitText = "";
  let lastFallbackCommitAt = 0;
  let lastMiddleClickAt = 0;
  let rightClickTouchedField = false;
  termComposing = false;
  termSyncedValue = "";

  function sendDirect(text) {
    if (!text) return;
    enqueue(text);
    revealCursor();
  }

  function sendPasteText(raw) {
    if (!raw) return;
    const normalized = raw.replace(/\r\n/g, "\n");
    const hasNewline = normalized.includes("\n") || normalized.includes("\r");
    const payload = hasNewline && remoteBracketedPaste
      ? `\u001b[200~${normalized.replace(/\u001b\[20[01]~/g, "")}\u001b[201~`
      : normalized.replace(/\n/g, "\r");
    resetFieldBuffer();
    sendDirect(payload);
  }

  function resetFieldBuffer() {
    if (!field || termComposing) return;
    if (field.value) field.value = "";
    termSyncedValue = "";
    rightClickTouchedField = false;
  }

  function syncFieldDiff(forceReset = false) {
    if (!field || termComposing) return false;
    const rawNext = field.value || "";
    const prevChars = Array.from(termSyncedValue);
    const nextChars = Array.from(rawNext);
    let prefix = 0;
    const limit = Math.min(prevChars.length, nextChars.length);
    while (prefix < limit && prevChars[prefix] === nextChars[prefix]) {
      prefix += 1;
    }
    const delCount = prevChars.length - prefix;
    const added = nextChars.slice(prefix).join("").replace(/\r\n/g, "\r").replace(/\n/g, "\r");
    termSyncedValue = rawNext;
    let payload = "";
    if (delCount > 0) payload += "\u007f".repeat(delCount);
    if (added) payload += added;
    if (payload) {
      sendDirect(payload);
    }
    if (forceReset || /[\s\r\n]$/.test(rawNext) || rawNext.length >= 64) {
      resetFieldBuffer();
    }
    return payload.length > 0;
  }

  clearTerminalInputBuffer = resetFieldBuffer;

  term.attachCustomKeyEventHandler((event) => {
    if (agentViewActive && agentSendMode === "direct") return false;
    if (event.type !== "keydown") return false;
    if (event.isComposing || event.key === "Process" || event.keyCode === 229 || event.key === "Unidentified") {
      return false;
    }
    if (event.ctrlKey && event.shiftKey && !event.altKey && !event.metaKey) {
      const lower = (event.key || "").toLowerCase();
      if (lower === "c" && term.hasSelection()) {
        const selected = term.getSelection();
        if (selected) {
          event.preventDefault();
          copyTextToClipboard(selected);
        }
        return false;
      }
      if (lower === "v") {
        // 放行浏览器原生 Ctrl+Shift+V，触发 screen 的 paste 事件。
        return false;
      }
    }
    if (handleDesktopFontShortcut(event)) {
      event.stopPropagation();
      return false;
    }
    const data = encodeKey(event);
    if (data !== null && data !== undefined) {
      if (data === "\r" && performance.now() - lastComposition < 80) {
        event.preventDefault();
        return false;
      }
      // 阻止默认插入，避免桌面端 keydown 与后续 input 对同一按键重复发送。
      event.preventDefault();
      if (rightClickTouchedField) {
        resetFieldBuffer();
      } else if (field.value !== termSyncedValue) {
        syncFieldDiff(false);
      }
      if (data === "\u007f") {
        // 若阴影缓冲已有字符，一并裁掉末尾一字保持与终端同步。
        if (termSyncedValue) {
          const chars = Array.from(termSyncedValue);
          chars.pop();
          termSyncedValue = chars.join("");
          field.value = termSyncedValue;
        }
        sendDirect("\u007f");
      } else {
        resetFieldBuffer();
        sendDirect(data);
      }
    }
    return false;
  });

  field.addEventListener("compositionstart", () => {
    if (rightClickTouchedField) {
      resetFieldBuffer();
    }
    termComposing = true;
    field.dataset.composing = "1";
    revealCursor();
  });

  field.addEventListener("compositionend", (event) => {
    termComposing = false;
    delete field.dataset.composing;
    lastComposition = performance.now();
    const committedData = (event.data || "").replace(/\r\n/g, "\r").replace(/\n/g, "\r");
    if (field.value !== termSyncedValue) {
      syncFieldDiff(false);
      if (committedData) {
        lastFallbackCommitText = committedData;
        lastFallbackCommitAt = performance.now();
      }
      return;
    }
    // 少数定制键盘在 compositionend 时已先清空 field.value，仅在 event.data 携带提交文本。
    if (committedData && !termSyncedValue) {
      lastFallbackCommitText = committedData;
      lastFallbackCommitAt = performance.now();
      sendDirect(committedData);
    }
  });

  field.addEventListener("input", (event) => {
    const type = event.inputType || "";
    if (type === "insertFromPaste" && lastMiddleClickAt > 0 && performance.now() - lastMiddleClickAt < 180) {
      resetFieldBuffer();
      return;
    }
    if (termComposing || field.dataset.composing || type === "insertCompositionText" || type === "deleteCompositionText") {
      return;
    }
    if (type === "insertLineBreak" || type === "insertParagraph") {
      const endsWithBreak = /[\r\n]$/.test(field.value || "");
      syncFieldDiff(true);
      if (!endsWithBreak) {
        sendDirect("\r");
      }
      return;
    }
    if (type === "deleteContentBackward") {
      if (termSyncedValue.length > 0 || field.value.length > 0) {
        if (!syncFieldDiff(false)) {
          sendDirect("\u007f");
        }
      } else {
        sendDirect("\u007f");
      }
      return;
    }
    if (type === "insertFromPaste") {
      // 兜底：部分系统/输入法剪贴板（如 Win+V）可能绕过 paste 事件直接发 insertFromPaste；
      // 不可因残留的 termSyncedValue 吞掉粘贴内容，也不可保留旧阴影缓冲干扰后续输入。
      rightClickTouchedField = false;
      if (field.value !== termSyncedValue) {
        syncFieldDiff(false);
        resetFieldBuffer();
        return;
      }
      const rawPaste = (event.data || "").replace(/\r\n/g, "\n");
      if (rawPaste) {
        sendPasteText(rawPaste);
      }
      return;
    }
    if (field.value !== termSyncedValue) {
      syncFieldDiff(false);
      return;
    }
    // field.value 非空且等于 termSyncedValue 时，说明内容已在 compositionend 同步过，忽略后续补发的 input。
    if (field.value || termSyncedValue) {
      return;
    }
    // 仅在 field.value 与 termSyncedValue 均为空时，处理“未写入 textarea、仅通过 event.data 传值”的键盘路径。
    const rawData = (event.data || "").replace(/\r\n/g, "\r").replace(/\n/g, "\r");
    if (
      rawData
      && (
        type === "insertText"
        || type === "insertFromDrop"
        || type === ""
      )
    ) {
      if (rawData === lastFallbackCommitText && performance.now() - lastFallbackCommitAt < 200) {
        lastFallbackCommitText = "";
        return;
      }
      sendDirect(rawData);
    }
  });

  field.addEventListener("blur", () => {
    termComposing = false;
    delete field.dataset.composing;
    resetFieldBuffer();
  });
  let mouseDownPos = null;
  let lastSelectedText = "";
  let middleClickPasting = false;

  term.onSelectionChange(() => {
    if (!term || !term.hasSelection()) return;
    const selected = term.getSelection();
    if (selected) {
      lastSelectedText = selected;
    }
  });

  async function pasteFromMiddleClick() {
    if (middleClickPasting) return;
    middleClickPasting = true;
    try {
      const activeSelection = term && term.hasSelection() ? term.getSelection() : "";
      if (activeSelection) {
        lastSelectedText = activeSelection;
        sendPasteText(activeSelection);
        term.focus();
        return;
      }
      let clipText = "";
      if (navigator.clipboard && typeof navigator.clipboard.readText === "function") {
        try {
          clipText = await navigator.clipboard.readText();
        } catch (_error) {
          // 未授予剪贴板读取权限或非安全上下文时回退到最近一次终端选区。
        }
      }
      const text = clipText || lastSelectedText;
      if (text) {
        sendPasteText(text);
      }
      term.focus();
    } finally {
      middleClickPasting = false;
    }
  }

  // 捕获阶段拦截滚轮中键：阻止 Windows Chrome 自动滚动与 Linux Chrome 原生中键重复粘贴，
  // 对齐 Terminator 选中即复制 + 中键粘贴行为。
  screen.addEventListener("mousedown", (event) => {
    if (event.button === 1) {
      event.preventDefault();
      event.stopPropagation();
      lastMiddleClickAt = performance.now();
      pasteFromMiddleClick();
      return;
    }
    if (event.button === 0) {
      if (rightClickTouchedField) {
        resetFieldBuffer();
      }
      mouseDownPos = { x: event.clientX, y: event.clientY };
    }
  }, { capture: true });
  screen.addEventListener("mouseup", (event) => {
    if (event.button === 1) {
      event.preventDefault();
      event.stopPropagation();
      lastMiddleClickAt = performance.now();
    }
  }, { capture: true });
  screen.addEventListener("auxclick", (event) => {
    if (event.button === 1) {
      event.preventDefault();
      event.stopPropagation();
      lastMiddleClickAt = performance.now();
    }
  }, { capture: true });
  screen.addEventListener("mouseup", (event) => {
    if (event.button !== 0) return;
    const selected = term && term.hasSelection() ? term.getSelection() : "";
    if (selected) {
      lastSelectedText = selected;
      // 仅使用异步 Clipboard API 静默同步系统剪贴板，避免 execCommand 抢焦点破坏选区高亮。
      if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
        navigator.clipboard.writeText(selected).catch(() => {});
      }
    }
    if (!mouseDownPos) return;
    const dx = Math.abs(event.clientX - mouseDownPos.x);
    const dy = Math.abs(event.clientY - mouseDownPos.y);
    mouseDownPos = null;
    if (dx < 8 && dy < 8) {
      term.focus();
    }
  });
  installTouchScroll();
  term.onScroll(() => {
    scheduleStageHeightSync();
  });
  const viewport = term.element && term.element.querySelector(".xterm-viewport");
  if (viewport) {
    viewport.addEventListener("wheel", () => {
      requestAnimationFrame(syncStickToBottom);
    }, { passive: true });
  }
  screen.addEventListener("wheel", (event) => {
    if (!readerMode && term && event.deltaY !== 0) {
      const buf = term.buffer && term.buffer.active;
      const inAppScrollMode = isRemoteMouseModeActive() || Boolean(buf && buf.type === "alternate");
      if (inAppScrollMode) {
        const maxOuterTop = Math.max(0, screen.scrollHeight - screen.clientHeight);
        const outerCanScroll = (event.deltaY < 0 && screen.scrollTop > 0)
          || (event.deltaY > 0 && screen.scrollTop < maxOuterTop - 1);
        if (outerCanScroll) {
          // 捕获阶段阻止事件继续下发给 xterm.js（其内部会 preventDefault 阻断外层 #screen 滚动），
          // 保留浏览器原生外层滚动。
          event.stopPropagation();
          requestAnimationFrame(syncStickToBottom);
          return;
        }
        const ch = cellHeightPx();
        let rawLines = event.deltaY / Math.max(12, ch);
        if (event.deltaMode === 1) {
          rawLines = event.deltaY;
        } else if (event.deltaMode === 2) {
          rawLines = event.deltaY * Math.max(1, term.rows);
        }
        const steps = rawLines > 0
          ? Math.max(1, Math.min(8, Math.round(rawLines)))
          : -Math.max(1, Math.min(8, Math.round(-rawLines)));
        const cellPos = clientPointToTermCell(event.clientX, event.clientY);
        if (sendTerminalWheel(steps, cellPos.col, cellPos.row)) {
          event.preventDefault();
          event.stopPropagation();
          return;
        }
      }
    }
    requestAnimationFrame(syncStickToBottom);
  }, { passive: false, capture: true });
  // 右键菜单前同步并清空阴影缓冲：xterm 内部 rightClickHandler 会覆写 field.value = selectionText，
  // 若不先清空 termSyncedValue，后续输入/粘贴做 diff 时会误发退格删除已输入文字。
  screen.addEventListener("contextmenu", () => {
    if (termComposing) return;
    if (!rightClickTouchedField && field.value !== termSyncedValue) {
      syncFieldDiff(false);
    }
    resetFieldBuffer();
    rightClickTouchedField = true;
  }, { capture: true });
  function consumeScreenPaste(event) {
    event.preventDefault();
    event.stopPropagation();
    event.stopImmediatePropagation();
  }
  // 必须在捕获阶段拦截 paste：xterm.min.js 直接在 term.textarea 上绑定了冒泡阶段
  // handlePasteEvent（内部会调用 stopPropagation 并把 textarea.value 置空），
  // 冒泡阶段监听永远收不到粘贴事件，且 textarea.value 被置空后与残留的 termSyncedValue
  // 失步，导致粘贴时误删已有文字或被 input 过滤器吞掉。
  screen.addEventListener("paste", (event) => {
    consumeScreenPaste(event);
    // Linux X11 Chromium 在中键释放后仍可能对聚焦 textarea 补发一次原生 paste，去重忽略。
    if (lastMiddleClickAt > 0 && performance.now() - lastMiddleClickAt < 180) {
      resetFieldBuffer();
      return;
    }
    const pastedFiles = extractClipboardFiles(event.clipboardData);
    if (pastedFiles.length > 0) {
      resetFieldBuffer();
      uploadFiles(pastedFiles);
      return;
    }
    const text = event.clipboardData && event.clipboardData.getData("text");
    if (!text) {
      resetFieldBuffer();
      return;
    }
    sendPasteText(text);
  }, { capture: true });
  fitRows();
  applySmartFitIfNeeded();
  updateDisplayButtons();
  term.focus();
}

let stickToBottom = true;
let remoteCursorVisible = true;
let remoteAppCursor = false;
let remoteMouseMode = false;
let remoteSgrMouse = false;
let touchMomentumFrame = 0;
let stageHeightFrame = 0;
let termComposing = false;
let termSyncedValue = "";
let clearTerminalInputBuffer = () => {};
const MIN_ADAPTIVE_ROWS = 4;

function cellHeightPx() {
  const cell = term && term._core && term._core._renderService && term._core._renderService.dimensions.css.cell;
  return cell && cell.height ? cell.height : 16;
}

function cellWidthPx() {
  const cell = term && term._core && term._core._renderService && term._core._renderService.dimensions.css.cell;
  return cell && cell.width ? cell.width : 8.4;
}

function isCellVisible(cell) {
  if (!cell || cell.getWidth() === 0) return false;
  const ch = cell.getChars();
  return (ch !== "" && ch !== " ")
    || (typeof cell.isBgDefault === "function" && !cell.isBgDefault())
    || (typeof cell.isInverse === "function" && cell.isInverse());
}

function syncStageWidth() {
  if (stageWidthTimer) {
    clearTimeout(stageWidthTimer);
    stageWidthTimer = null;
  }
  lastStageWidthSyncAt = performance.now();
  if (!term || !screenStage) return;
  const buf = term.buffer && term.buffer.active;
  const cw = cellWidthPx();
  const minWidth = Math.max(0, screen.clientWidth - 12);
  if (!buf) {
    screenStage.style.width = `${minWidth}px`;
    return;
  }
  const reusableCell = buf.getNullCell ? buf.getNullCell() : null;
  let maxCols = Math.min(term.cols, (buf.cursorX || 0) + 2);
  // 扫描最近最多 400 行（含当前可视区）找实际可见内容的最右列。
  const start = Math.max(0, buf.length - 400);
  for (let row = start; row < buf.length; row += 1) {
    const line = buf.getLine(row);
    if (!line) continue;
    let lineEnd = 0;
    for (let col = term.cols - 1; col >= maxCols; col -= 1) {
      const cell = reusableCell ? line.getCell(col, reusableCell) : line.getCell(col);
      if (isCellVisible(cell)) {
        lineEnd = col + cell.getWidth();
        break;
      }
    }
    if (lineEnd > maxCols) maxCols = lineEnd;
    if (maxCols >= term.cols) break;
  }
  const paddedCols = Math.min(term.cols, maxCols + 3);
  lastContentCols = paddedCols;
  if (fitWidthEnabled && !syncPtyEnabled && !readerMode) {
    const idealFont = computeSmartFitFontSize();
    if (Math.abs((Number(term.options.fontSize) || 14) - idealFont) >= 0.5) {
      updateTerminalFontSize(idealFont);
    }
  }
  const activeCw = cellWidthPx();
  const contentWidth = Math.ceil(paddedCols * activeCw);
  const finalWidth = Math.max(minWidth, contentWidth);
  screenStage.style.width = `${finalWidth}px`;
  if (!readerMode && screen.clientWidth > 0) {
    const maxScrollLeft = Math.max(0, screen.scrollWidth - screen.clientWidth);
    if (screen.scrollLeft > maxScrollLeft) {
      screen.scrollLeft = maxScrollLeft;
    }
  }
}

function isTerminalLineVisible(line, cols, reusableCell) {
  if (!line) return false;
  if (line.translateToString(true).length > 0) return true;
  for (let col = cols - 1; col >= 0; col -= 1) {
    const cell = reusableCell ? line.getCell(col, reusableCell) : line.getCell(col);
    if (isCellVisible(cell)) return true;
  }
  return false;
}

function syncStageHeight() {
  if (!term || !screenStage) return;
  const buf = term.buffer && term.buffer.active;
  const resetToFull = () => {
    screenStage.style.height = "";
    screenStage.style.removeProperty("--stage-height");
  };
  // 备选屏幕（vim/htop/tmux 等全屏 TUI）或用户上翻历史回滚区时，恢复完整高度避免裁切。
  if (!buf || buf.type === "alternate" || buf.viewportY < buf.baseY) {
    resetToFull();
    if (screenStage.scrollTop) screenStage.scrollTop = 0;
    return;
  }
  const totalRows = Math.max(1, term.rows || 1);
  const reusableCell = buf.getNullCell ? buf.getNullCell() : null;
  let lastVisibleRow = -1;
  for (let row = totalRows - 1; row >= 0; row -= 1) {
    const line = buf.getLine(buf.baseY + row);
    if (isTerminalLineVisible(line, term.cols, reusableCell)) {
      lastVisibleRow = row;
      break;
    }
  }
  const cursorRow = typeof buf.cursorY === "number" ? buf.cursorY : 0;
  const contentRows = Math.max(lastVisibleRow + 1, cursorRow + 1);
  const usedRows = Math.min(totalRows, Math.max(MIN_ADAPTIVE_ROWS, contentRows + 1));
  if (usedRows >= totalRows) {
    resetToFull();
  } else {
    const ch = cellHeightPx();
    const xtermScreen = term.element && term.element.querySelector(".xterm-screen");
    const fullHeight = xtermScreen && xtermScreen.offsetHeight
      ? xtermScreen.offsetHeight
      : Math.ceil(totalRows * ch);
    const targetHeight = Math.ceil(usedRows * ch) + 4;
    if (fullHeight > 0 && targetHeight >= fullHeight) {
      resetToFull();
    } else {
      screenStage.style.height = `${targetHeight}px`;
      screenStage.style.setProperty("--stage-height", `${targetHeight}px`);
    }
  }
  if (screenStage.scrollTop) screenStage.scrollTop = 0;
  if (!readerMode && screen.clientHeight > 0) {
    const maxScrollTop = Math.max(0, screen.scrollHeight - screen.clientHeight);
    if (screen.scrollTop > maxScrollTop) {
      screen.scrollTop = maxScrollTop;
    }
  }
}

function scheduleStageHeightSync() {
  if (stageHeightFrame) return;
  stageHeightFrame = requestAnimationFrame(() => {
    stageHeightFrame = 0;
    syncStageHeight();
    // 仅同步状态，不在此处调用 alignScreenToLivePosition，避免鼠标滚轮上翻回滚区时被抢先拉回底部。
    syncStickToBottom();
  });
}

function scheduleStageWidthSync() {
  if (!term || document.hidden) return;
  const elapsed = performance.now() - lastStageWidthSyncAt;
  if (elapsed >= STAGE_WIDTH_SYNC_INTERVAL_MS) {
    syncStageWidth();
    return;
  }
  if (stageWidthTimer) return;
  stageWidthTimer = setTimeout(() => {
    stageWidthTimer = null;
    if (!term || document.hidden) return;
    syncStageWidth();
  }, Math.max(16, STAGE_WIDTH_SYNC_INTERVAL_MS - elapsed));
}

function schedulePostWriteLayout() {
  if (postWriteLayoutFrame || document.hidden) return;
  postWriteLayoutFrame = requestAnimationFrame(() => {
    postWriteLayoutFrame = 0;
    if (!term || document.hidden) return;
    handleAlternateScreenAutoSwitch();
    scheduleStageWidthSync();
    syncStageHeight();
    if (readerMode) {
      scheduleReaderUpdate();
    } else if (stickToBottom) {
      alignScreenToLivePosition();
      updateJumpBottomButton();
    } else {
      syncStickToBottom();
    }
  });
}

function updateJumpBottomButton() {
  if (!jumpBottom) return;
  jumpBottom.hidden = stickToBottom;
}

function isCursorInScreenViewport(buf) {
  const ch = cellHeightPx();
  const cursorY = (buf && typeof buf.cursorY === "number") ? buf.cursorY : 0;
  const cursorTop = 6 + cursorY * ch;
  const cursorBottom = cursorTop + ch;
  const viewTop = screen.scrollTop;
  const viewBottom = viewTop + screen.clientHeight;
  return cursorBottom >= viewTop - ch && cursorTop <= viewBottom + ch;
}

function updateTerminalModesFromAnsi(chunk) {
  if (!chunk) return;
  const combined = ansiModeTail ? `${ansiModeTail}${chunk}` : chunk;
  ansiModeTail = "";
  // 保留末尾可能被 WS 分片截断的 ESC / CSI ?... 未完整序列，留待下次拼接解析。
  const tailMatch = /\u001b(?:\[(?:\?[0-9;]*)?)?$/.exec(combined);
  let body = combined;
  if (tailMatch && tailMatch[0].length <= 32) {
    ansiModeTail = tailMatch[0];
    body = combined.slice(0, tailMatch.index);
  }
  if (!body) return;
  // 终端硬重置（RIS）会关闭鼠标追踪与应用光标模式，恢复默认可见光标。
  const risIdx = body.lastIndexOf("\u001bc");
  const scan = risIdx >= 0 ? body.slice(risIdx + 2) : body;
  if (risIdx >= 0) {
    remoteCursorVisible = true;
    remoteAppCursor = false;
    remoteMouseMode = false;
    remoteSgrMouse = false;
  }
  if (!scan.includes("\u001b[?")) return;
  // 解析单参数与多参数组合 CSI 私有模式（如 \x1b[?1000;1006h / \x1b[?1000;1006l）。
  const decModePattern = /\u001b\[\?([0-9;]+)([hl])/g;
  let match = decModePattern.exec(scan);
  while (match !== null) {
    const enabled = match[2] === "h";
    const params = match[1].split(";");
    for (const rawParam of params) {
      const code = Number(rawParam);
      if (code === 25) {
        remoteCursorVisible = enabled;
      } else if (code === 1) {
        remoteAppCursor = enabled;
      } else if (code === 1000 || code === 1002 || code === 1003) {
        remoteMouseMode = enabled;
      } else if (code === 1006) {
        remoteSgrMouse = enabled;
      }
    }
    match = decModePattern.exec(scan);
  }
}

function isRemoteMouseModeActive() {
  // 优先以 xterm.js 解析器自身的 mouseTrackingMode 为准，避免组合关闭序列导致状态粘滞。
  if (term && term.modes && typeof term.modes.mouseTrackingMode === "string") {
    return term.modes.mouseTrackingMode !== "none";
  }
  return remoteMouseMode;
}

function clientPointToTermCell(clientX, clientY) {
  if (!term) return { col: 1, row: 1 };
  const target = (term.element && term.element.querySelector(".xterm-screen")) || screenStage || screen;
  const rect = target.getBoundingClientRect();
  const cw = Math.max(4, cellWidthPx());
  const ch = Math.max(8, cellHeightPx());
  const col = Math.max(1, Math.min(term.cols || 80, Math.floor((clientX - rect.left) / cw) + 1));
  const row = Math.max(1, Math.min(term.rows || 24, Math.floor((clientY - rect.top) / ch) + 1));
  return { col, row };
}

function sendTerminalWheel(stepLines, col, row) {
  if (!term || !stepLines) return false;
  const count = Math.min(8, Math.abs(stepLines));
  if (count === 0) return false;
  const up = stepLines < 0;
  const c = Math.max(1, Math.min(term.cols || 80, col || Math.max(1, Math.floor((term.cols || 80) / 2))));
  const r = Math.max(1, Math.min(term.rows || 24, row || Math.max(1, Math.floor((term.rows || 24) / 2))));
  if (isRemoteMouseModeActive()) {
    const btn = up ? 64 : 65;
    let seq = "";
    if (remoteSgrMouse) {
      const unit = `\u001b[<${btn};${c};${r}M`;
      seq = unit.repeat(count);
    } else {
      // 传统 X10 鼠标模式经 UTF-8 传输时仅支持 7-bit ASCII（32 + coord <= 127，即 coord <= 95），
      // 绝不能编码出 >127 的多字节 UTF-8 或在未开启 ?1006h 时强发 SGR 序列。
      const safeC = Math.min(95, c);
      const safeR = Math.min(95, r);
      const unit = `\u001b[M${String.fromCharCode(32 + btn)}${String.fromCharCode(32 + safeC)}${String.fromCharCode(32 + safeR)}`;
      seq = unit.repeat(count);
    }
    enqueue(seq);
    return true;
  }
  const buf = term.buffer && term.buffer.active;
  if (buf && buf.type === "alternate") {
    const appCursor = (term && term.modes && typeof term.modes.applicationCursorKeysMode === "boolean")
      ? term.modes.applicationCursorKeysMode
      : remoteAppCursor;
    let unit = "\u001b[B";
    if (up) {
      unit = appCursor ? "\u001bOA" : "\u001b[A";
    } else if (appCursor) {
      unit = "\u001bOB";
    }
    enqueue(unit.repeat(count));
    return true;
  }
  return false;
}

function syncStickToBottom() {
  if (readerMode && readerText) {
    const gap = readerText.scrollHeight - readerText.scrollTop - readerText.clientHeight;
    stickToBottom = gap <= 16;
    updateJumpBottomButton();
    updateHistoryControls();
    return;
  }
  if (!term || screen.clientHeight <= 0) return;
  const buf = term.buffer && term.buffer.active;
  if (buf && buf.type === "alternate") {
    stickToBottom = remoteCursorVisible
      ? isCursorInScreenViewport(buf)
      : (screen.scrollHeight - screen.scrollTop - screen.clientHeight) <= 8;
    updateJumpBottomButton();
    return;
  }
  const termAtBottom = !buf || buf.viewportY >= buf.baseY;
  const screenGap = screen.scrollHeight - screen.scrollTop - screen.clientHeight;
  let screenAligned = screenGap <= 8;
  if (!screenAligned && termAtBottom && buf && remoteCursorVisible) {
    // 仅当真实光标可见时，普通缓冲区 TUI 光标位于末页之上才按光标视口判定跟随；
    // agy 等隐藏硬件光标并在底部自绘输入框的 TUI 必须以画面底部为准。
    const ch = cellHeightPx();
    const cursorY = typeof buf.cursorY === "number" ? buf.cursorY : 0;
    const cursorBottom = 6 + (cursorY + 1) * ch;
    if (cursorBottom < screen.scrollHeight - screen.clientHeight + ch) {
      screenAligned = isCursorInScreenViewport(buf);
    }
  }
  stickToBottom = termAtBottom && screenAligned;
  updateJumpBottomButton();
  updateHistoryControls();
}

function scrollTerminalByPixels(deltaY, state) {
  if (!term || !deltaY) return false;
  let remaining = deltaY;
  let moved = false;

  // deltaY < 0: 手指向下滑，想看更上面的旧输出（先滚 #screen 到顶，再滚 xterm scrollback 往上）
  // deltaY > 0: 手指向上滑，想看更下面的新输出（先滚 xterm scrollback 往下，再滚 #screen 到底）
  if (remaining < 0 && screen.scrollTop > 0) {
    const nextTop = Math.max(0, screen.scrollTop + remaining);
    const consumed = nextTop - screen.scrollTop;
    if (consumed !== 0) {
      screen.scrollTop = nextTop;
      remaining -= consumed;
      moved = true;
    }
  }

  if (remaining !== 0) {
    const buf = term.buffer && term.buffer.active;
    const maxOuterTop = Math.max(0, screen.scrollHeight - screen.clientHeight);
    const outerCanScrollDown = remaining > 0 && screen.scrollTop < maxOuterTop - 1;
    const preferRemoteWheel = Boolean(
      buf
      && (buf.type === "alternate" || (isRemoteMouseModeActive() && buf.viewportY >= buf.baseY))
      && !outerCanScrollDown,
    );
    const canScrollTerm =
      buf && ((remaining < 0 && buf.viewportY > 0) || (remaining > 0 && buf.viewportY < buf.baseY));
    if (preferRemoteWheel) {
      // agy / tmux / vim / less 等全屏备选屏或鼠标追踪程序内部自己维护历史滚动：
      // 优先将手机触屏上下滑转为 SGR 滚轮事件（或备选屏方向键），确保普通屏带历史回滚时上下滑对称。
      const stepPx = Math.max(14, cellHeightPx() * 1.25);
      state.carryPx += remaining;
      const lines = state.carryPx > 0
        ? Math.floor(state.carryPx / stepPx)
        : Math.ceil(state.carryPx / stepPx);
      if (lines !== 0) {
        const midCol = state.touchCol || Math.max(1, Math.floor((term.cols || 80) / 2));
        const midRow = state.touchRow || Math.max(1, Math.floor((term.rows || 24) / 2));
        if (sendTerminalWheel(lines, midCol, midRow)) {
          state.carryPx -= lines * stepPx;
          moved = true;
          remaining = 0;
        }
      } else {
        moved = true;
        remaining = 0;
      }
    } else if (canScrollTerm) {
      const ch = cellHeightPx();
      state.carryPx += remaining;
      const lines = state.carryPx > 0 ? Math.floor(state.carryPx / ch) : Math.ceil(state.carryPx / ch);
      if (lines !== 0) {
        const beforeY = buf.viewportY;
        term.scrollLines(lines);
        const actualLines = buf.viewportY - beforeY;
        state.carryPx -= actualLines * ch;
        if (actualLines !== 0) {
          syncStageHeight();
          moved = true;
          remaining = 0;
        }
      } else {
        moved = true;
        remaining = 0;
      }
    } else {
      state.carryPx = 0;
    }
  }

  const maxScreenTop = Math.max(0, screen.scrollHeight - screen.clientHeight);
  if (remaining > 0 && screen.scrollTop < maxScreenTop) {
    const nextTop = Math.min(maxScreenTop, screen.scrollTop + remaining);
    if (nextTop !== screen.scrollTop) {
      screen.scrollTop = nextTop;
      moved = true;
    }
  }

  syncStickToBottom();
  return moved;
}

function installTouchScroll() {
  let startX = 0;
  let startY = 0;
  let lastY = 0;
  let lastTime = 0;
  let velocity = 0;
  let axis = null; // null | "x" | "y"
  let moved = false;
  let pinchStartDist = 0;
  let pinchStartFont = 14;
  let pinchActive = false;
  let longPressTimer = null;
  let longPressFired = false;
  const LONG_PRESS_COPY_MS = 450;
  const scrollState = { carryPx: 0 };

  function clearLongPress() {
    if (longPressTimer) {
      clearTimeout(longPressTimer);
      longPressTimer = null;
    }
  }

  function touchDistance(t1, t2) {
    const dx = t1.clientX - t2.clientX;
    const dy = t1.clientY - t2.clientY;
    return Math.hypot(dx, dy);
  }

  function stopMomentum() {
    if (touchMomentumFrame) {
      cancelAnimationFrame(touchMomentumFrame);
      touchMomentumFrame = 0;
    }
  }

  screen.addEventListener("touchstart", (event) => {
    stopMomentum();
    clearLongPress();
    longPressFired = false;
    if (event.touches.length === 2) {
      pinchActive = true;
      moved = true;
      axis = null;
      pinchStartDist = Math.max(10, touchDistance(event.touches[0], event.touches[1]));
      pinchStartFont = (term && term.options && term.options.fontSize) ? Number(term.options.fontSize) : userFontSize;
      return;
    }
    if (event.touches.length !== 1) {
      axis = null;
      pinchActive = false;
      return;
    }
    pinchActive = false;
    const touch = event.touches[0];
    startX = touch.clientX;
    startY = touch.clientY;
    lastY = touch.clientY;
    lastTime = performance.now();
    velocity = 0;
    axis = null;
    moved = false;
    scrollState.carryPx = 0;
    const cellPos = clientPointToTermCell(touch.clientX, touch.clientY);
    scrollState.touchCol = cellPos.col;
    scrollState.touchRow = cellPos.row;
    if (isMobileLayout() && !readerMode && copySheet && copySheet.hidden) {
      const targetRow = cellPos.row;
      longPressTimer = setTimeout(() => {
        longPressTimer = null;
        if (moved || pinchActive || readerMode || !term) return;
        longPressFired = true;
        moved = true;
        axis = null;
        stopMomentum();
        if (typeof navigator.vibrate === "function") {
          try {
            navigator.vibrate(18);
          } catch (_error) {}
        }
        if (term.textarea && typeof term.textarea.blur === "function") {
          term.textarea.blur();
        }
        openCopySheet(targetRow);
      }, LONG_PRESS_COPY_MS);
    }
  }, { passive: true });

  screen.addEventListener("touchmove", (event) => {
    if (pinchActive) {
      clearLongPress();
      if (event.touches.length === 2) {
        event.preventDefault();
        const dist = touchDistance(event.touches[0], event.touches[1]);
        if (pinchStartDist > 0) {
          const nextFont = clampFontSize(pinchStartFont * (dist / pinchStartDist));
          if (Math.abs(nextFont - ((term && term.options && term.options.fontSize) || userFontSize)) >= 0.5) {
            setUserFontSize(nextFont, true);
          }
        }
      }
      // 双指捏合过程中即便先松开一根手指，也继续忽略剩余单指移动直到全部抬手，避免旧坐标跳滚。
      return;
    }
    if (event.touches.length !== 1) {
      clearLongPress();
      return;
    }
    const touch = event.touches[0];
    const totalDx = touch.clientX - startX;
    const totalDy = touch.clientY - startY;
    if (!moved && (Math.abs(totalDx) > 8 || Math.abs(totalDy) > 8)) {
      moved = true;
      clearLongPress();
    }
    if (axis === null && (Math.abs(totalDx) > 6 || Math.abs(totalDy) > 6)) {
      axis = Math.abs(totalDy) >= Math.abs(totalDx) ? "y" : "x";
    }
    if (axis !== "y") return;
    event.preventDefault();
    const now = performance.now();
    const stepDeltaY = lastY - touch.clientY;
    const dt = Math.max(1, now - lastTime);
    velocity = velocity * 0.4 + (stepDeltaY / dt) * 0.6;
    lastY = touch.clientY;
    lastTime = now;
    scrollTerminalByPixels(stepDeltaY, scrollState);
  }, { passive: false });

  screen.addEventListener("touchend", (event) => {
    clearLongPress();
    if (longPressFired) {
      if (event.touches.length === 0) {
        longPressFired = false;
      }
      return;
    }
    if (pinchActive) {
      if (event.touches.length === 0) {
        pinchActive = false;
      }
      return;
    }
    if (!moved) {
      // 纯轻点（非滑动）同步聚焦隐藏输入框弹起手机软键盘，且不把已翻上去的历史画面弹回底部。
      focusTerminalInput();
      return;
    }
    if (axis !== "y") return;
    let v = velocity;
    if (Math.abs(v) < 0.08) return;
    let prev = performance.now();
    const step = (now) => {
      const dt = Math.min(32, Math.max(1, now - prev));
      prev = now;
      const movedFrame = scrollTerminalByPixels(v * dt, scrollState);
      v *= Math.pow(0.92, dt / 16);
      if (movedFrame && Math.abs(v) >= 0.04) {
        touchMomentumFrame = requestAnimationFrame(step);
      } else {
        touchMomentumFrame = 0;
      }
    };
    touchMomentumFrame = requestAnimationFrame(step);
  }, { passive: true });

  screen.addEventListener("click", () => {
    if (moved || longPressFired || (copySheet && !copySheet.hidden)) return;
    if (term && typeof term.hasSelection === "function" && term.hasSelection()) return;
    focusTerminalInput();
  });

  screen.addEventListener("touchcancel", () => {
    clearLongPress();
    longPressFired = false;
    stopMomentum();
    axis = null;
    pinchActive = false;
  }, { passive: true });
}

function scrollScreenToCursor(buf) {
  const ch = cellHeightPx();
  const cw = cellWidthPx();
  const cursorY = (buf && typeof buf.cursorY === "number") ? buf.cursorY : 0;
  const cursorX = (buf && typeof buf.cursorX === "number") ? buf.cursorX : 0;
  const paddingTop = 6;
  const cursorTop = paddingTop + cursorY * ch;
  const cursorBottom = cursorTop + ch;
  const viewTop = screen.scrollTop;
  const viewBottom = viewTop + screen.clientHeight;
  const maxTop = Math.max(0, screen.scrollHeight - screen.clientHeight);
  let targetTop = viewTop;
  if (cursorBottom > viewBottom - ch) {
    targetTop = cursorBottom + ch - screen.clientHeight;
  } else if (cursorTop < viewTop + ch) {
    targetTop = cursorTop - ch;
  }
  screen.scrollTop = Math.max(0, Math.min(maxTop, Math.round(targetTop)));

  // 横向内容超出可视宽时，温和跟随光标水平位置，避免打字超出屏幕右缘。
  if (screen.scrollWidth > screen.clientWidth + 4) {
    const cursorLeft = 6 + cursorX * cw;
    const cursorRight = cursorLeft + cw * 2;
    const viewLeft = screen.scrollLeft;
    const viewRight = viewLeft + screen.clientWidth;
    const maxLeft = Math.max(0, screen.scrollWidth - screen.clientWidth);
    let targetLeft = viewLeft;
    if (cursorRight > viewRight - 24) {
      targetLeft = cursorRight + 32 - screen.clientWidth;
    } else if (cursorLeft < viewLeft + 18) {
      targetLeft = cursorLeft - 24;
    }
    if (targetLeft !== viewLeft) {
      screen.scrollLeft = Math.max(0, Math.min(maxLeft, Math.round(targetLeft)));
    }
  }
}

function alignScreenToLivePosition() {
  if (!term || typeof term.scrollToBottom !== "function") return;
  const buf = term.buffer && term.buffer.active;
  if (buf && buf.type === "alternate") {
    syncStageHeight();
    if (remoteCursorVisible) {
      scrollScreenToCursor(buf);
    } else {
      screen.scrollTop = Math.max(0, screen.scrollHeight - screen.clientHeight);
    }
    return;
  }
  term.scrollToBottom();
  syncStageHeight();
  const maxTop = Math.max(0, screen.scrollHeight - screen.clientHeight);
  if (maxTop <= 0) {
    screen.scrollTop = 0;
    return;
  }
  // 隐藏硬件光标的 TUI（如 agy/Ink）常把真实光标停在顶部、底部自绘输入框，此时必须滚到底部。
  if (!remoteCursorVisible) {
    screen.scrollTop = maxTop;
    return;
  }
  const ch = cellHeightPx();
  const cursorY = (buf && typeof buf.cursorY === "number") ? buf.cursorY : 0;
  const cursorBottom = 6 + (cursorY + 1) * ch;
  if (cursorBottom < screen.scrollHeight - screen.clientHeight + ch) {
    scrollScreenToCursor(buf);
  } else {
    screen.scrollTop = maxTop;
  }
}

function revealCursor() {
  stickToBottom = true;
  updateJumpBottomButton();
  if (readerMode && readerText) {
    readerText.scrollTop = readerText.scrollHeight;
    requestAnimationFrame(() => {
      if (readerMode && stickToBottom && readerText) {
        readerText.scrollTop = readerText.scrollHeight;
        updateJumpBottomButton();
      }
    });
    return;
  }
  if (!term || typeof term.scrollToBottom !== "function") return;
  alignScreenToLivePosition();
  requestAnimationFrame(() => {
    if (!term || !stickToBottom || readerMode) return;
    alignScreenToLivePosition();
    updateJumpBottomButton();
  });
}

function extractTerminalText() {
  if (!term || !term.buffer || !term.buffer.active) {
    return lastSnapshotText || "";
  }
  const buf = term.buffer.active;
  const lines = [];
  for (let idx = 0; idx < buf.length; idx += 1) {
    const line = buf.getLine(idx);
    if (!line) continue;
    const content = line.translateToString(true);
    if (line.isWrapped && lines.length > 0) {
      lines[lines.length - 1] += content;
    } else {
      lines.push(content);
    }
  }
  while (lines.length > 0 && lines[lines.length - 1] === "") {
    lines.pop();
  }
  return lines.join("\n");
}

const ANSI_256_PALETTE = (() => {
  const base16 = [
    "#181b22", "#e06c75", "#98c379", "#e5c07b",
    "#61afef", "#c678dd", "#56b6c2", "#dcdfe4",
    "#5c6370", "#f48771", "#b5e890", "#f3d48f",
    "#82c4ff", "#df9bf5", "#76d6e1", "#ffffff",
  ];
  const palette = base16.slice();
  const steps = [0, 95, 135, 175, 215, 255];
  for (let r = 0; r < 6; r += 1) {
    for (let g = 0; g < 6; g += 1) {
      for (let b = 0; b < 6; b += 1) {
        palette.push(`rgb(${steps[r]},${steps[g]},${steps[b]})`);
      }
    }
  }
  for (let i = 0; i < 24; i += 1) {
    const v = 8 + i * 10;
    palette.push(`rgb(${v},${v},${v})`);
  }
  return palette;
})();

const READER_MAX_RENDER_LINES = 10000;
const INITIAL_HISTORY_LINES = 1000;
const HISTORY_LOAD_STEP = 2000;

function hasMoreRemoteHistory() {
  if (!historyByteCapReached && remoteHistoryTotal > remoteHistoryIncluded) return true;
  if (readerMode && term && term.buffer && term.buffer.active && term.buffer.active.length > readerRenderCap) {
    return true;
  }
  return false;
}

function updateAltTuiBanner() {
  if (!altTuiBanner) return;
  const isAlt = Boolean(term && term.buffer && term.buffer.active && term.buffer.active.type === "alternate");
  const shouldShow = isMobileLayout() && !readerMode && isAlt && !syncPtyEnabled && !altBannerDismissed;
  altTuiBanner.hidden = !shouldShow;
}

function updateHistoryControls() {
  const isAlt = Boolean(term && term.buffer && term.buffer.active && term.buffer.active.type === "alternate");
  const moreAvailable = !isAlt && hasMoreRemoteHistory();
  let label = "↑ 展开更早历史";
  if (loadingMoreHistory) {
    label = "正在加载更早历史…";
  } else if (remoteHistoryTotal > remoteHistoryIncluded) {
    label = `↑ 更早历史 (${remoteHistoryIncluded}/${remoteHistoryTotal})`;
  }
  if (readerLoadMoreButton) {
    readerLoadMoreButton.hidden = !readerMode || !moreAvailable;
    readerLoadMoreButton.disabled = loadingMoreHistory;
    readerLoadMoreButton.textContent = label;
  }
  if (screenLoadMoreButton) {
    const atTop = Boolean(
      !readerMode
      && term
      && term.buffer
      && term.buffer.active
      && term.buffer.active.viewportY <= 2
      && screen.scrollTop <= 16,
    );
    screenLoadMoreButton.hidden = !moreAvailable || !atTop;
    screenLoadMoreButton.disabled = loadingMoreHistory;
    screenLoadMoreButton.textContent = label;
  }
}

async function loadOlderHistory() {
  if (loadingMoreHistory || !currentTab || !term) return;
  const buf = term.buffer && term.buffer.active;
  // 若 xterm 本地已有更多行但流式视图尚未展开，先直接扩大本地渲染上限。
  if (readerMode && buf && buf.length > readerRenderCap && remoteHistoryTotal <= remoteHistoryIncluded) {
    readerRenderCap = Math.min(READER_MAX_RENDER_LINES, readerRenderCap + HISTORY_LOAD_STEP);
    lastReaderSignature = "";
    renderReaderNow(true);
    updateHistoryControls();
    return;
  }
  if (remoteHistoryTotal <= remoteHistoryIncluded) {
    updateHistoryControls();
    return;
  }
  const gen = generation;
  const prevIncluded = remoteHistoryIncluded;
  const targetLines = Math.min(
    READER_MAX_RENDER_LINES,
    Math.max(remoteHistoryIncluded + HISTORY_LOAD_STEP, 2000),
    remoteHistoryTotal,
  );
  loadingMoreHistory = true;
  historyLoadInFlightBuffer = [];
  historyLoadBufferChars = 0;
  historyLoadBufferOverflow = false;
  historyLoadPendingResize = null;
  updateHistoryControls();
  try {
    const params = new URLSearchParams();
    if (currentPane) params.set("pane_id", currentPane);
    params.set("history_lines", String(targetLines));
    params.set("compact", "true");
    const prevScrollHeight = readerMode && readerText ? readerText.scrollHeight : 0;
    const prevScrollTop = readerMode && readerText ? readerText.scrollTop : 0;
    const snap = await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/snapshot?${params}`);
    if (gen !== generation || !term) return;
    const buffered = historyLoadInFlightBuffer || [];
    const bufferedResize = historyLoadPendingResize;
    const overflowed = historyLoadBufferOverflow;
    historyLoadInFlightBuffer = null;
    historyLoadBufferChars = 0;
    historyLoadBufferOverflow = false;
    historyLoadPendingResize = null;
    const replayChunks = buffered.filter((item) => (
      item
      && item.data
      && (item.stream_id === undefined || snap.stream_id === undefined || item.stream_id === snap.stream_id)
      && (typeof item.cursor !== "number" || typeof snap.cursor !== "number" || item.cursor > snap.cursor)
    ));
    const included = typeof snap.history_included === "number" ? snap.history_included : remoteHistoryIncluded;
    if (readerRenderCap < included + 200) {
      readerRenderCap = Math.min(READER_MAX_RENDER_LINES, included + 500);
    }
    // 统一走 enqueueSnapshot / drainTerminalPump 串行落盘，并重放在请求期间到达的新 WS 分片，防止丢输出或画面失步。
    enqueueSnapshot(gen, {
      ...snap,
      _historyLoad: {
        prevIncluded,
        targetLines,
        prevScrollHeight,
        prevScrollTop,
        replayChunks,
        replayResize: bufferedResize,
        overflowed,
      },
    });
  } catch (error) {
    if (error && error.status !== 401) {
      setStatus(`加载更早历史失败：${error.message || "未知错误"}`);
    }
  } finally {
    historyLoadInFlightBuffer = null;
    historyLoadBufferChars = 0;
    historyLoadBufferOverflow = false;
    historyLoadPendingResize = null;
    loadingMoreHistory = false;
    updateHistoryControls();
  }
}

function cellColorCss(isDefault, isRgb, isPalette, value) {
  if (isDefault) return null;
  if (isRgb) {
    const hex = (value >>> 0).toString(16).padStart(6, "0").slice(-6);
    return `#${hex}`;
  }
  if (isPalette) {
    return ANSI_256_PALETTE[value & 255] || null;
  }
  return null;
}

function cellStyleInfo(cell) {
  if (!cell || (typeof cell.isAttributeDefault === "function" && cell.isAttributeDefault())) {
    return { key: "", fg: null, bg: null, bold: false, dim: false, italic: false, underline: false };
  }
  const inverse = typeof cell.isInverse === "function" && Boolean(cell.isInverse());
  let fg = cellColorCss(
    typeof cell.isFgDefault === "function" ? cell.isFgDefault() : true,
    typeof cell.isFgRGB === "function" ? cell.isFgRGB() : false,
    typeof cell.isFgPalette === "function" ? cell.isFgPalette() : false,
    typeof cell.getFgColor === "function" ? cell.getFgColor() : 0,
  );
  let bg = cellColorCss(
    typeof cell.isBgDefault === "function" ? cell.isBgDefault() : true,
    typeof cell.isBgRGB === "function" ? cell.isBgRGB() : false,
    typeof cell.isBgPalette === "function" ? cell.isBgPalette() : false,
    typeof cell.getBgColor === "function" ? cell.getBgColor() : 0,
  );
  if (inverse) {
    const nextFg = bg || "#0c0e13";
    const nextBg = fg || "#ebe6dc";
    fg = nextFg;
    bg = nextBg;
  }
  const bold = typeof cell.isBold === "function" && Boolean(cell.isBold());
  const dim = typeof cell.isDim === "function" && Boolean(cell.isDim());
  const italic = typeof cell.isItalic === "function" && Boolean(cell.isItalic());
  const underline = typeof cell.getUnderlineStyle === "function" && cell.getUnderlineStyle() > 0;
  if (!fg && !bg && !bold && !dim && !italic && !underline) {
    return { key: "", fg: null, bg: null, bold: false, dim: false, italic: false, underline: false };
  }
  const key = `${fg || ""}|${bg || ""}|${bold ? 1 : 0}${dim ? 1 : 0}${italic ? 1 : 0}${underline ? 1 : 0}`;
  return { key, fg, bg, bold, dim, italic, underline };
}

function updateReaderAltBanner() {
  if (!readerAltBanner) return;
  const isAlt = Boolean(term && term.buffer && term.buffer.active && term.buffer.active.type === "alternate");
  readerAltBanner.hidden = !readerMode || !isAlt;
}

function handleAlternateScreenAutoSwitch() {
  if (!term || !term.buffer || !term.buffer.active) return;
  const isAlt = term.buffer.active.type === "alternate";
  const prefs = currentModePrefs();
  if (isAlt) {
    // 手机竖屏默认自动进入流式视图；遇到 vim/htop/tmux 等全屏 TUI 时自动让位给真终端，退出后自动恢复。
    if (readerMode && !prefs.userPinnedView) {
      autoReaderSuspendedForAlt = true;
      setReaderMode(false, { userAction: false });
      if (!syncPtyEnabled) {
        applySmartFitIfNeeded();
      }
      updateAltTuiBanner();
      updateHistoryControls();
      return;
    }
  } else if (autoReaderSuspendedForAlt) {
    autoReaderSuspendedForAlt = false;
    if (!readerMode && !syncPtyEnabled && prefs.view === "reader" && !prefs.userPinnedView) {
      setReaderMode(true, { userAction: false });
      updateAltTuiBanner();
      updateHistoryControls();
      return;
    }
  }
  updateReaderAltBanner();
  updateAltTuiBanner();
  updateHistoryControls();
}

function buildColoredBufferFragment(startIdx, endIdx, options = {}) {
  const includeCursor = Boolean(options.includeCursor);
  const focusBufRow = typeof options.focusBufRow === "number" ? options.focusBufRow : -1;
  const frag = document.createDocumentFragment();
  if (!term || !term.buffer || !term.buffer.active) {
    const fallback = lastSnapshotText || "（当前暂无可见输出）";
    const div = document.createElement("div");
    div.className = "rd-line";
    div.textContent = fallback;
    frag.appendChild(div);
    return {
      frag,
      lineCount: fallback ? fallback.split("\n").length : 0,
      sig: `txt:${fallback.length}:${fallback.slice(-48)}`,
      plainText: fallback,
      focusLineEl: null,
    };
  }
  const buf = term.buffer.active;
  const totalBufLines = buf.length;
  const clampedStart = Math.max(0, Math.min(totalBufLines, startIdx));
  const clampedEnd = Math.max(clampedStart, Math.min(totalBufLines, endIdx));
  const reusableCell = buf.getNullCell ? buf.getNullCell() : null;
  const cursorBufRow = includeCursor && remoteCursorVisible ? (buf.baseY + (buf.cursorY || 0)) : -1;
  const cursorCol = includeCursor && remoteCursorVisible ? Math.max(0, Math.min(term.cols - 1, buf.cursorX || 0)) : -1;
  const logicalLines = [];

  for (let idx = clampedStart; idx < clampedEnd; idx += 1) {
    const line = buf.getLine(idx);
    if (!line) continue;
    const isWrapped = Boolean(line.isWrapped) && logicalLines.length > 0;
    const entry = isWrapped
      ? logicalLines[logicalLines.length - 1]
      : { runs: [], plain: "", hasCursor: false, isFocused: false };
    if (!isWrapped) logicalLines.push(entry);

    if (idx === focusBufRow) entry.isFocused = true;
    const rowHasCursor = idx === cursorBufRow && cursorCol >= 0;
    if (rowHasCursor) entry.hasCursor = true;

    let lastCol = -1;
    const nextLine = idx + 1 < clampedEnd ? buf.getLine(idx + 1) : null;
    const nextLineWrapped = Boolean(nextLine && nextLine.isWrapped);
    if (nextLineWrapped) {
      // 下一行是当前行的软折行续行：保留行尾空格防止拼接后单词粘连，仅跳过末列宽字符折行占位格。
      lastCol = term.cols - 1;
      if (lastCol >= 0) {
        const endCell = reusableCell ? line.getCell(lastCol, reusableCell) : line.getCell(lastCol);
        const nextFirst = nextLine.getCell(0);
        if (endCell && !endCell.getChars() && nextFirst && nextFirst.getWidth() === 2) {
          lastCol -= 1;
        }
      }
    } else {
      for (let col = term.cols - 1; col >= 0; col -= 1) {
        const cell = reusableCell ? line.getCell(col, reusableCell) : line.getCell(col);
        if (isCellVisible(cell)) {
          lastCol = col;
          break;
        }
      }
    }
    if (rowHasCursor && cursorCol > lastCol) {
      lastCol = cursorCol;
    }
    if (lastCol < 0) continue;

    let activeKey = null;
    let activeStyle = null;
    let activeText = "";
    const flushRun = () => {
      if (!activeText) return;
      const lastRun = entry.runs.length > 0 ? entry.runs[entry.runs.length - 1] : null;
      if (lastRun && !lastRun.isCursor && !activeStyle.isCursor && lastRun.style.key === activeStyle.key) {
        lastRun.text += activeText;
      } else {
        entry.runs.push({ style: activeStyle, text: activeText, isCursor: Boolean(activeStyle.isCursor) });
      }
      entry.plain += activeText;
      activeText = "";
    };

    for (let col = 0; col <= lastCol; col += 1) {
      const cell = reusableCell ? line.getCell(col, reusableCell) : line.getCell(col);
      if (!cell || cell.getWidth() === 0) {
        if (rowHasCursor && col === cursorCol) {
          flushRun();
          entry.runs.push({ style: { key: "cursor", isCursor: true }, text: " ", isCursor: true });
          entry.plain += " ";
          activeKey = null;
          activeStyle = null;
        }
        continue;
      }
      const ch = cell.getChars() || " ";
      if (rowHasCursor && col === cursorCol) {
        flushRun();
        entry.runs.push({ style: { key: "cursor", isCursor: true }, text: ch, isCursor: true });
        entry.plain += ch;
        activeKey = null;
        activeStyle = null;
        continue;
      }
      const style = cellStyleInfo(cell);
      if (activeKey === null || style.key !== activeKey) {
        flushRun();
        activeKey = style.key;
        activeStyle = style;
      }
      activeText += ch;
    }
    flushRun();
  }

  while (
    logicalLines.length > 0
    && logicalLines[logicalLines.length - 1].runs.length === 0
    && !logicalLines[logicalLines.length - 1].hasCursor
  ) {
    logicalLines.pop();
  }

  if (logicalLines.length === 0) {
    const empty = document.createElement("div");
    empty.className = "rd-line";
    empty.textContent = "（当前暂无可见输出）";
    frag.appendChild(empty);
    return { frag, lineCount: 0, sig: "empty", plainText: "", focusLineEl: null };
  }

  let tailSample = "";
  const sampleStart = Math.max(0, logicalLines.length - 6);
  for (let i = sampleStart; i < logicalLines.length; i += 1) {
    tailSample += `${logicalLines[i].plain}\n`;
  }
  const sig = `${buf.type}:${totalBufLines}:${logicalLines.length}:${buf.cursorX}:${buf.cursorY}:${remoteCursorVisible ? 1 : 0}:${tailSample}`;

  let focusLineEl = null;
  const plainLines = [];
  for (const entry of logicalLines) {
    plainLines.push(entry.plain);
    const lineEl = document.createElement("div");
    lineEl.className = entry.isFocused ? "rd-line rd-line-focus" : "rd-line";
    if (entry.isFocused && !focusLineEl) focusLineEl = lineEl;
    if (entry.runs.length === 0) {
      lineEl.appendChild(document.createElement("br"));
    } else {
      for (const run of entry.runs) {
        if (run.isCursor) {
          const cursorSpan = document.createElement("span");
          cursorSpan.className = "rd-cursor";
          cursorSpan.textContent = run.text || " ";
          lineEl.appendChild(cursorSpan);
        } else if (!run.style.key) {
          lineEl.appendChild(document.createTextNode(run.text));
        } else {
          const span = document.createElement("span");
          if (run.style.fg) span.style.color = run.style.fg;
          if (run.style.bg) span.style.backgroundColor = run.style.bg;
          if (run.style.bold) span.style.fontWeight = "600";
          if (run.style.dim) span.style.opacity = "0.72";
          if (run.style.italic) span.style.fontStyle = "italic";
          if (run.style.underline) span.style.textDecoration = "underline";
          span.textContent = run.text;
          lineEl.appendChild(span);
        }
      }
    }
    frag.appendChild(lineEl);
  }
  return { frag, lineCount: logicalLines.length, sig, plainText: plainLines.join("\n"), focusLineEl };
}

function buildColoredReaderFragment() {
  if (!term || !term.buffer || !term.buffer.active) {
    return buildColoredBufferFragment(0, 0, { includeCursor: true });
  }
  const totalBufLines = term.buffer.active.length;
  const startIdx = Math.max(0, totalBufLines - readerRenderCap);
  return buildColoredBufferFragment(startIdx, totalBufLines, { includeCursor: true });
}

function closeCopySheet() {
  if (!copySheet || copySheet.hidden) return;
  copySheet.hidden = true;
  copySheetPlainText = "";
  if (window.getSelection) {
    try {
      window.getSelection().removeAllRanges();
    } catch (_error) {}
  }
}

function openCopySheet(tappedRow) {
  if (!copySheet || !copySheetText || !term || !term.buffer || !term.buffer.active) return;
  const buf = term.buffer.active;
  const isAlt = buf.type === "alternate";
  const rows = Math.max(1, term.rows || 24);
  const startIdx = isAlt ? buf.baseY : Math.max(0, buf.viewportY - 80);
  const endIdx = isAlt ? Math.min(buf.length, buf.baseY + rows) : Math.min(buf.length, buf.viewportY + rows + 20);
  const rowOffset = Math.max(0, Math.min(rows - 1, (Number(tappedRow) || 1) - 1));
  const focusBufRow = (isAlt ? buf.baseY : buf.viewportY) + rowOffset;

  const { frag, lineCount, plainText, focusLineEl } = buildColoredBufferFragment(startIdx, endIdx, {
    includeCursor: false,
    focusBufRow,
  });
  copySheetPlainText = plainText;
  copySheetText.style.fontSize = `${Math.max(13, Math.min(16, userFontSize))}px`;
  copySheetText.replaceChildren(frag);
  if (copySheetInfo) {
    const modeTag = isAlt ? "全屏快照" : "屏幕快照";
    copySheetInfo.textContent = `${modeTag} · ${lineCount} 行（长按拖蓝点自由选词）`;
  }
  copySheet.hidden = false;
  requestAnimationFrame(() => {
    if (focusLineEl && typeof focusLineEl.scrollIntoView === "function") {
      focusLineEl.scrollIntoView({ block: "center" });
    } else {
      copySheetText.scrollTop = copySheetText.scrollHeight;
    }
  });
}

function renderReaderNow(force = false) {
  if (!readerMode || !readerText) return;
  updateReaderAltBanner();
  // 用户正在长按选词复制时暂缓重写 DOM，避免选区被打断。
  if (!force) {
    const sel = window.getSelection ? window.getSelection() : null;
    if (sel && !sel.isCollapsed && sel.anchorNode && readerText.contains(sel.anchorNode)) {
      return;
    }
  }
  const prevTop = readerText.scrollTop;
  const wasAtBottom = stickToBottom;
  const activeBuf = term && term.buffer ? term.buffer.active : null;
  const cursorFlag = remoteCursorVisible ? 1 : 0;
  let fastSig;
  if (activeBuf) {
    fastSig = `seq:${terminalWriteSeq}:${readerRenderCap}:${activeBuf.type}:${activeBuf.length}:${activeBuf.cursorX}:${activeBuf.cursorY}:${cursorFlag}`;
  } else {
    const snapLen = lastSnapshotText ? lastSnapshotText.length : 0;
    fastSig = `seq:${terminalWriteSeq}:fallback:${snapLen}`;
  }
  if (!force && fastSig === lastReaderSignature) {
    syncStickToBottom();
    return;
  }
  const { frag, lineCount } = buildColoredReaderFragment();
  lastReaderSignature = fastSig;
  readerText.replaceChildren(frag);
  if (readerInfo) {
    readerInfo.textContent = `彩色流式 · ${lineCount} 行（点屏幕直接输入，长按复制）`;
  }
  if (wasAtBottom) {
    readerText.scrollTop = readerText.scrollHeight;
  } else {
    readerText.scrollTop = prevTop;
  }
  syncStickToBottom();
}

function scheduleReaderUpdate() {
  if (!readerMode) return;
  if (readerTimer) return;
  readerTimer = setTimeout(() => {
    readerTimer = null;
    renderReaderNow();
  }, 45);
}

function setReaderMode(enabled, options = {}) {
  const userAction = options.userAction !== false;
  closeCopySheet();
  readerMode = Boolean(enabled);
  if (userAction) {
    autoReaderSuspendedForAlt = false;
    const prefs = currentModePrefs();
    prefs.view = readerMode ? "reader" : "terminal";
    prefs.userPinnedView = true;
    saveUiPrefs();
  }
  if (mainArea) mainArea.classList.toggle("reader-active", readerMode);
  if (screen) {
    screen.hidden = false;
    screen.setAttribute("aria-hidden", readerMode ? "true" : "false");
  }
  if (readerView) readerView.hidden = !readerMode;
  if (toggleReaderButton) {
    toggleReaderButton.classList.toggle("on", readerMode);
    toggleReaderButton.setAttribute("aria-pressed", readerMode ? "true" : "false");
    toggleReaderButton.textContent = readerMode ? "终端" : "流式";
  }
  if (readerMode) {
    if (syncPtyEnabled && userAction) {
      setSyncPtyMode(false, true);
    }
    stickToBottom = true;
    lastReaderSignature = "";
    renderReaderNow(true);
  } else {
    if (readerTimer) {
      clearTimeout(readerTimer);
      readerTimer = null;
    }
    updateReaderAltBanner();
    if (term) {
      applySmartFitIfNeeded();
      syncStageWidth();
      syncStageHeight();
      if (syncPtyEnabled) {
        schedulePtyResizeSync(true);
      }
      if (stickToBottom) revealCursor();
      else syncStickToBottom();
    }
  }
  updateDisplayButtons();
  updateAltTuiBanner();
  updateHistoryControls();
}

function autoResizePrompt() {
  if (!promptInput) return;
  promptInput.style.height = "auto";
  const next = Math.min(112, Math.max(38, promptInput.scrollHeight));
  promptInput.style.height = `${next}px`;
}

function submitPrompt(withEnter) {
  if (!promptInput) return;
  const raw = promptInput.value.replace(/\r\n/g, "\n").replace(/\r/g, "\n");
  if (agentViewActive && agentSendMode === "direct") {
    if (!withEnter) return;
    const trimmed = raw.trim();
    if (!trimmed) return;
    if (!currentTab || !agentConversationId) {
      setStatus(`请先选择一个 ${agentProviderLabel()} 会话`);
      return;
    }
    promptInput.value = "";
    autoResizePrompt();
    closeAgentSlashMenu();
    sendAgentDirectPrompt(trimmed);
    return;
  }
  if (!raw) {
    if (withEnter) {
      enqueue("\r");
      revealCursor();
      if (agentViewActive) scheduleAgentPoll(450);
    }
    return;
  }
  const hasNewline = raw.includes("\n");
  const sanitized = raw.replace(/\u001b\[20[01]~/g, "");
  const useBracketed = (hasNewline || agentViewActive) && remoteBracketedPaste;
  const payload = useBracketed ? `\u001b[200~${sanitized}\u001b[201~` : raw;
  promptInput.value = "";
  autoResizePrompt();
  closeAgentSlashMenu();
  if (withEnter) {
    if (agentViewActive) {
      agentOptimisticText = raw.trim();
      agentOptimisticSentAt = Date.now();
      renderAgentMessages(true);
    }
    if (hasNewline || useBracketed) {
      enqueue(payload);
      // 多行或粘贴块发完稍等 60ms 再发回车，避免 Claude/agy 等 TUI 将回车吞进粘贴块。
      setTimeout(() => {
        enqueue("\r");
        revealCursor();
        if (agentViewActive) scheduleAgentPoll(400);
      }, 60);
    } else {
      enqueue(`${payload}\r`);
      revealCursor();
      if (agentViewActive) scheduleAgentPoll(400);
    }
  } else {
    enqueue(payload);
    revealCursor();
  }
}

async function copyTextToClipboard(text) {
  if (navigator.clipboard && typeof navigator.clipboard.writeText === "function") {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch (_error) {
      // HTTP 环境下回退到 execCommand。
    }
  }
  const box = document.createElement("textarea");
  box.value = text;
  box.setAttribute("readonly", "");
  box.style.position = "fixed";
  box.style.top = "-9999px";
  document.body.appendChild(box);
  box.select();
  let ok = false;
  try {
    ok = document.execCommand("copy");
  } catch (_error) {
    ok = false;
  }
  box.remove();
  return ok;
}

function pinVisibleArea() {
  const app = document.querySelector("#app");
  if (!app) return;
  const nextMode = detectLayoutMode();
  if (nextMode !== currentLayoutMode) {
    baselineViewportHeight = Math.max(window.innerHeight || 0, window.visualViewport ? window.visualViewport.height : 0);
    applyLayoutMode(nextMode);
  }
  const mobile = isMobileLayout();
  if (!mobile || app.style.display === "none") {
    app.style.position = "";
    app.style.top = "";
    app.style.left = "";
    app.style.right = "";
    app.style.height = "";
    app.style.width = "";
    document.body.classList.remove("kbd-open");
    if (term) {
      applySmartFitIfNeeded();
      if (!remoteSizeSynced && !manualSizeOverride) fitRows();
      syncStageWidth();
      syncStageHeight();
      if (syncPtyEnabled) schedulePtyResizeSync(false);
    }
    return;
  }
  const viewport = window.visualViewport;
  const height = viewport ? viewport.height : window.innerHeight;
  const offset = viewport ? viewport.offsetTop : 0;
  if (height > baselineViewportHeight) {
    baselineViewportHeight = height;
  }
  const kbdLikelyOpen = currentLayoutMode === "mobile-portrait"
    && baselineViewportHeight > 480
    && (baselineViewportHeight - height) > 140;
  document.body.classList.toggle("kbd-open", kbdLikelyOpen);

  app.style.position = "fixed";
  app.style.left = "0";
  app.style.right = "0";
  app.style.width = "100%";
  app.style.top = `${Math.max(0, offset)}px`;
  app.style.height = `${Math.max(120, Math.round(height))}px`;
  if (window.scrollX || window.scrollY) window.scrollTo(0, 0);
  if (term) {
    applySmartFitIfNeeded();
    if (!remoteSizeSynced && !manualSizeOverride) fitRows();
    syncStageWidth();
    syncStageHeight();
    if (syncPtyEnabled) schedulePtyResizeSync(false);
    if (stickToBottom) revealCursor();
    else syncStickToBottom();
  }
}

function applyRemoteSize(cols, rows) {
  if (!term) return;
  const safeCols = Math.max(20, Math.min(400, Number(cols) || term.cols));
  const safeRows = Math.max(5, Math.min(200, Number(rows) || term.rows));
  remoteSizeSynced = true;
  if (manualSizeOverride) return;
  if (term.cols !== safeCols || term.rows !== safeRows) {
    term.resize(safeCols, safeRows);
    terminalWriteSeq += 1;
  }
  document.querySelector("#cols").value = String(safeCols);
  document.querySelector("#rows").value = String(safeRows);
  applySmartFitIfNeeded();
  syncStageWidth();
  syncStageHeight();
}

function fitRows() {
  if (remoteSizeSynced || manualSizeOverride) return;
  const cell = term._core && term._core._renderService && term._core._renderService.dimensions.css.cell;
  if (!cell || !cell.height) return;
  const rows = Math.max(10, Math.min(200, Math.floor(screen.clientHeight / cell.height)));
  if (rows !== term.rows) term.resize(term.cols, rows);
  document.querySelector("#rows").value = String(term.rows);
  syncStageHeight();
}

function encodeKey(event) {
  if (event.metaKey || event.isComposing || event.key === "Process") return null;
  const key = event.key;
  const shift = Boolean(event.shiftKey);
  const alt = Boolean(event.altKey);
  const ctrl = Boolean(event.ctrlKey);
  const modNum = 1 + (shift ? 1 : 0) + (alt ? 2 : 0) + (ctrl ? 4 : 0);

  if (key === "Backspace") {
    if (alt && ctrl) return "\u001b\u0008";
    if (alt) return "\u001b\u007f";
    if (ctrl) return "\u0008";
    return "\u007f";
  }
  if (key === "Enter") {
    return alt && !ctrl ? "\u001b\r" : "\r";
  }
  if (key === "Tab") {
    if (alt) return null;
    if (shift && !ctrl) return "\u001b[Z";
    return "\t";
  }
  if (key === "Escape") {
    return alt && !ctrl ? "\u001b\u001b" : "\u001b";
  }

  const cursorMap = {
    ArrowUp: "A",
    ArrowDown: "B",
    ArrowRight: "C",
    ArrowLeft: "D",
    Home: "H",
    End: "F",
  };
  if (cursorMap[key]) {
    const code = cursorMap[key];
    if (modNum > 1) return `\u001b[1;${modNum}${code}`;
    return remoteAppCursor ? `\u001bO${code}` : `\u001b[${code}`;
  }

  const tildeMap = {
    Insert: 2,
    Delete: 3,
    PageUp: 5,
    PageDown: 6,
    F5: 15,
    F6: 17,
    F7: 18,
    F8: 19,
    F9: 20,
    F10: 21,
    F11: 23,
    F12: 24,
  };
  if (tildeMap[key] !== undefined) {
    const code = tildeMap[key];
    return modNum > 1 ? `\u001b[${code};${modNum}~` : `\u001b[${code}~`;
  }

  const ss3Map = { F1: "P", F2: "Q", F3: "R", F4: "S" };
  if (ss3Map[key]) {
    const code = ss3Map[key];
    return modNum > 1 ? `\u001b[1;${modNum}${code}` : `\u001bO${code}`;
  }

  if (ctrl && !alt && key.length === 1) {
    const lower = key.toLowerCase();
    if (shift && (lower === "c" || lower === "v")) return null;
    if (key === " " || key === "@") return "\u0000";
    if (lower >= "a" && lower <= "z") {
      return String.fromCharCode(lower.charCodeAt(0) - 96);
    }
    if (key === "[") return "\u001b";
    if (key === "\\") return "\u001c";
    if (key === "]") return "\u001d";
    if (key === "^" || key === "6") return "\u001e";
    if (key === "_" || key === "-" || key === "/") return "\u001f";
    return null;
  }
  if (alt && !ctrl && key.length === 1) return `\u001b${key}`;
  if (ctrl || alt) return null;
  if (key.length === 1) return key;
  return null;
}

function writeToTermAsync(data) {
  const promise = new Promise((resolve) => {
    if (!term || !data) {
      resolve();
      return;
    }
    terminalWriteSeq += 1;
    term.write(data, resolve);
  });
  inFlightWrite = promise;
  return promise;
}

function sendSocketJson(payload) {
  if (!activeSocket || activeSocket.readyState !== WebSocket.OPEN) return false;
  try {
    activeSocket.send(JSON.stringify(payload));
    return true;
  } catch (_error) {
    return false;
  }
}

function requestSocketResync(historyLines = INITIAL_HISTORY_LINES) {
  return sendSocketJson({ type: "resync", history_lines: historyLines });
}

function sendVisibilityState(visible, resync = false, historyLines = INITIAL_HISTORY_LINES) {
  if (!visible) {
    return sendSocketJson({ type: "visibility", visible: false });
  }
  return sendSocketJson({
    type: "visibility",
    visible: true,
    resync: Boolean(resync),
    history_lines: historyLines,
  });
}

function armWakeHealthCheck(gen, sock) {
  clearWakeHealthTimer();
  wakeHealthTimer = setTimeout(() => {
    wakeHealthTimer = null;
    if (gen !== generation || activeSocket !== sock || document.hidden) return;
    setStatus("检测到长时间后台后连接无响应，正在自动重连…");
    connectWebSocket(gen, 0);
  }, VISIBILITY_WAKE_TIMEOUT_MS);
}

function enqueueSnapshot(gen, msg) {
  if (gen !== generation) return;
  // 新快照完整替代此前所有未写入的旧输出与旧快照，彻底消除后台切回后重放过期日志。
  clearAutoResyncTimer();
  pendingSnapshot = msg;
  pendingResize = null;
  pendingOutputChunks = [];
  pendingOutputChars = 0;
  pendingOutputMeta = null;
  hiddenOutputSkipped = false;
  if (!document.hidden) {
    kickTerminalPump(gen);
  }
}

function enqueueResize(gen, cols, rows) {
  if (gen !== generation) return;
  if (historyLoadInFlightBuffer !== null) {
    historyLoadPendingResize = { cols, rows };
  }
  if (document.hidden) {
    hiddenOutputSkipped = true;
    return;
  }
  pendingResize = { cols, rows };
  kickTerminalPump(gen);
}

function enqueueOutput(gen, msg) {
  if (gen !== generation) return;
  if (historyLoadInFlightBuffer !== null && msg.data) {
    if (historyLoadBufferChars + msg.data.length <= MAX_PENDING_OUTPUT_CHARS) {
      historyLoadInFlightBuffer.push({
        data: msg.data,
        stream_id: msg.stream_id,
        cursor: msg.cursor,
      });
      historyLoadBufferChars += msg.data.length;
    } else {
      historyLoadBufferOverflow = true;
    }
  }
  if (document.hidden) {
    // 后台标签页期间不再将输出积压进 JS 队列或 xterm WriteBuffer，切回前台时由 snapshot 一次性对齐。
    hiddenOutputSkipped = true;
    if (msg.stream_id !== undefined) streamId = msg.stream_id;
    if (msg.cursor !== undefined) cursor = msg.cursor;
    return;
  }
  if (msg.data) {
    pendingOutputChunks.push(msg.data);
    pendingOutputChars += msg.data.length;
  }
  pendingOutputMeta = { stream_id: msg.stream_id, cursor: msg.cursor };

  // 若前台持续高刷屏导致本地积压超过上限，立即丢弃过期过渡帧并请求最新紧凑快照，避免越积越慢。
  if (pendingOutputChars > MAX_PENDING_OUTPUT_CHARS) {
    pendingOutputChunks = [];
    pendingOutputChars = 0;
    pendingOutputMeta = null;
    const now = performance.now();
    const elapsed = now - lastAutoResyncAt;
    if (elapsed >= AUTO_RESYNC_COOLDOWN_MS) {
      clearAutoResyncTimer();
      lastAutoResyncAt = now;
      requestSocketResync(500);
    } else if (!autoResyncTimer) {
      autoResyncTimer = setTimeout(() => {
        autoResyncTimer = null;
        if (gen !== generation || document.hidden) return;
        lastAutoResyncAt = performance.now();
        requestSocketResync(500);
      }, Math.max(16, AUTO_RESYNC_COOLDOWN_MS - elapsed));
    }
    return;
  }
  kickTerminalPump(gen);
}

function takeOutputBatch() {
  if (pendingOutputChunks.length === 0) return "";
  if (pendingOutputChars <= MAX_WRITE_CHUNK_CHARS) {
    const batch = pendingOutputChunks.join("");
    pendingOutputChunks = [];
    pendingOutputChars = 0;
    return batch;
  }
  const taken = [];
  let takenChars = 0;
  while (pendingOutputChunks.length > 0 && takenChars < MAX_WRITE_CHUNK_CHARS) {
    const piece = pendingOutputChunks[0];
    if (takenChars > 0 && takenChars + piece.length > MAX_WRITE_CHUNK_CHARS) break;
    pendingOutputChunks.shift();
    pendingOutputChars = Math.max(0, pendingOutputChars - piece.length);
    taken.push(piece);
    takenChars += piece.length;
  }
  return taken.join("");
}

function kickTerminalPump(gen) {
  if (pumpRunning || gen !== generation || document.hidden) return;
  pumpRunning = true;
  drainTerminalPump(gen).catch(() => {}).finally(() => {
    pumpRunning = false;
    if (
      gen === generation
      && !document.hidden
      && (pendingSnapshot || pendingResize || pendingOutputChunks.length > 0)
    ) {
      kickTerminalPump(gen);
    }
  });
}

async function drainTerminalPump(gen) {
  await inFlightWrite;
  while (gen === generation && !document.hidden) {
    if (pendingSnapshot) {
      const msg = pendingSnapshot;
      pendingSnapshot = null;
      remoteBracketedPaste = Boolean(msg.bracketed_paste);
      remoteCursorVisible = msg.cursor_visible !== false;
      remoteAppCursor = Boolean(msg.app_cursor);
      remoteMouseMode = Boolean(msg.mouse_mode);
      remoteSgrMouse = Boolean(msg.sgr_mouse);
      lastSnapshotText = typeof msg.text === "string" ? msg.text : null;
      if (typeof msg.history_included === "number") remoteHistoryIncluded = msg.history_included;
      if (typeof msg.history_total === "number") remoteHistoryTotal = msg.history_total;
      const historyLoad = msg._historyLoad || null;
      if (historyLoad) {
        stickToBottom = false;
      } else {
        historyByteCapReached = false;
      }
      ansiModeTail = "";
      applyRemoteSize(msg.cols, msg.rows);
      term.reset();
      terminalWriteSeq += 1;
      if (msg.ansi) {
        await writeToTermAsync(msg.ansi);
      }
      if (gen !== generation) return;
      if (typeof msg.stream_id === "number") streamId = msg.stream_id;
      if (typeof msg.cursor === "number") cursor = msg.cursor;
      if (historyLoad) {
        if (historyLoad.replayResize) {
          applyRemoteSize(historyLoad.replayResize.cols, historyLoad.replayResize.rows);
        }
        if (Array.isArray(historyLoad.replayChunks) && historyLoad.replayChunks.length > 0) {
          let replayText = "";
          let lastReplayMeta = null;
          for (const piece of historyLoad.replayChunks) {
            replayText += piece.data;
            lastReplayMeta = piece;
          }
          if (replayText) {
            updateTerminalModesFromAnsi(replayText);
            await writeToTermAsync(replayText);
            if (gen !== generation) return;
          }
          if (lastReplayMeta) {
            if (typeof lastReplayMeta.stream_id === "number") streamId = lastReplayMeta.stream_id;
            if (typeof lastReplayMeta.cursor === "number") cursor = lastReplayMeta.cursor;
          }
        }
        if (historyLoad.overflowed) {
          requestSocketResync(Math.max(INITIAL_HISTORY_LINES, remoteHistoryIncluded));
        }
      }
      if (pendingSnapshot) continue;
      syncStageWidth();
      syncStageHeight();
      handleAlternateScreenAutoSwitch();
      if (syncPtyEnabled && !readerMode && !historyLoad) {
        schedulePtyResizeSync(true);
      }
      if (historyLoad) {
        if (remoteHistoryIncluded < historyLoad.targetLines && remoteHistoryIncluded <= historyLoad.prevIncluded) {
          historyByteCapReached = true;
        }
        if (readerMode && readerText) {
          lastReaderSignature = "";
          renderReaderNow(true);
          const deltaHeight = Math.max(0, readerText.scrollHeight - historyLoad.prevScrollHeight);
          readerText.scrollTop = Math.max(0, historyLoad.prevScrollTop + deltaHeight);
        } else {
          term.scrollToTop();
          screen.scrollTop = 0;
        }
        syncStickToBottom();
        updateHistoryControls();
        if (remoteHistoryIncluded < historyLoad.targetLines && remoteHistoryIncluded < remoteHistoryTotal) {
          setStatus(`受单次传输上限保护，已加载最近 ${remoteHistoryIncluded}/${remoteHistoryTotal} 行历史`);
        } else {
          setStatus(`已加载更早历史（当前 ${remoteHistoryIncluded}/${remoteHistoryTotal} 行）`);
        }
      } else {
        if (readerMode) renderReaderNow(true);
        else if (stickToBottom) revealCursor();
        else syncStickToBottom();
        const syncTag = syncPtyEnabled ? " · 同步尺寸" : "";
        setStatus(`已连接 ${currentTab.slice(0, 8)} · ${term.cols}×${term.rows}${syncTag}`);
      }
      continue;
    }

    if (pendingResize) {
      const nextSize = pendingResize;
      pendingResize = null;
      let desktopReclaimed = false;
      if (
        syncPtyEnabled
        && !document.hidden
        && lastSyncedPtyCols > 0
        && (nextSize.cols !== lastSyncedPtyCols || nextSize.rows !== lastSyncedPtyRows)
        && (performance.now() - lastSentSyncPtyAt > 700)
      ) {
        // 桌面端已主动夺回满屏宽度（如点击“恢复桌面宽度”或开始在桌面打字）：
        // 仅暂停本次同步状态，不写回覆盖偏好，避免手机与桌面来回互抢尺寸。
        syncPtyEnabled = false;
        lastSyncedPtyCols = 0;
        lastSyncedPtyRows = 0;
        if (syncPtyTimer) {
          clearTimeout(syncPtyTimer);
          syncPtyTimer = null;
        }
        desktopReclaimed = true;
      }
      applyRemoteSize(nextSize.cols, nextSize.rows);
      updateDisplayButtons();
      updateAltTuiBanner();
      if (!readerMode && stickToBottom) revealCursor();
      else syncStickToBottom();
      if (desktopReclaimed) {
        setStatus(`桌面端已恢复尺寸 · ${term.cols}×${term.rows}（可随时再点「同步」）`);
      } else {
        const syncTag = syncPtyEnabled ? " · 同步尺寸" : "";
        setStatus(`已连接 ${currentTab.slice(0, 8)} · ${term.cols}×${term.rows}${syncTag}`);
      }
      continue;
    }

    if (pendingOutputChunks.length > 0) {
      const batch = takeOutputBatch();
      const meta = pendingOutputMeta;
      if (pendingOutputChunks.length === 0) {
        pendingOutputMeta = null;
      }
      if (batch) {
        updateTerminalModesFromAnsi(batch);
        await writeToTermAsync(batch);
      }
      if (gen !== generation) return;
      if (meta) {
        streamId = meta.stream_id;
        cursor = meta.cursor;
      }
      if (pendingSnapshot) continue;
      schedulePostWriteLayout();
      continue;
    }

    break;
  }
}

async function selectPane(tabId, paneId) {
  currentTab = tabId;
  currentPane = paneId;
  generation += 1;
  const gen = generation;
  closeActiveSocket();
  closeCopySheet();
  resetAgentTranscriptState();
  remoteSizeSynced = false;
  manualSizeOverride = false;
  lastSyncedPtyCols = 0;
  lastSyncedPtyRows = 0;
  lastContentCols = 0;
  lastReaderSignature = "";
  terminalWriteSeq += 1;
  ansiModeTail = "";
  remoteHistoryIncluded = 0;
  remoteHistoryTotal = 0;
  historyByteCapReached = false;
  loadingMoreHistory = false;
  historyLoadInFlightBuffer = null;
  historyLoadBufferChars = 0;
  historyLoadBufferOverflow = false;
  historyLoadPendingResize = null;
  readerRenderCap = 4000;
  altBannerDismissed = false;
  autoReaderSuspendedForAlt = false;
  remoteBracketedPaste = false;
  remoteCursorVisible = true;
  remoteAppCursor = false;
  remoteMouseMode = false;
  remoteSgrMouse = false;
  lastSnapshotText = null;
  stickToBottom = true;
  updateJumpBottomButton();
  ensureTerminal();
  highlight();
  if (isMobileLayout()) setDrawer(false);
  setStatus("正在连接终端…");
  await inFlightWrite;
  if (gen !== generation) return;
  cursor = null;
  streamId = null;
  clearTerminalInputBuffer();
  term.reset();
  syncStageWidth();
  syncStageHeight();
  screen.scrollTop = 0;
  if (!agentViewActive) {
    term.focus();
  } else if (!isMobileLayout() && promptInput) {
    promptInput.focus();
  }
  if (wsSupported && typeof WebSocket === "function") {
    connectWebSocket(gen, 0);
  } else {
    await startPollingFallback(gen);
  }
  if (agentViewActive) {
    loadAgentSessions(true).catch(() => {});
    loadAgentCommands(true).catch(() => {});
  }
}

function wsUrlForCurrentPane() {
  const protocol = location.protocol === "https:" ? "wss:" : "ws:";
  const params = new URLSearchParams();
  if (currentPane) params.set("pane_id", currentPane);
  params.set("history_lines", String(INITIAL_HISTORY_LINES));
  return `${protocol}//${location.host}${endpoint(`/api/v1/tabs/${encodeURIComponent(currentTab)}/ws`)}?${params}`;
}

function connectWebSocket(gen, attempt) {
  if (gen !== generation || !currentTab) return;
  closeActiveSocket();
  let receivedSnapshot = false;
  let sock;
  try {
    sock = new WebSocket(wsUrlForCurrentPane());
  } catch (_error) {
    wsSupported = false;
    startPollingFallback(gen);
    return;
  }
  activeSocket = sock;
  sock.onopen = () => {
    if (gen !== generation || activeSocket !== sock) return;
    clearWakeHealthTimer();
    if (document.hidden) {
      sendVisibilityState(false, false);
    }
    setStatus("已建立实时通道，正在同步画面…");
  };
  sock.onmessage = (event) => {
    if (gen !== generation || activeSocket !== sock) return;
    clearWakeHealthTimer();
    let msg;
    try {
      msg = JSON.parse(event.data);
    } catch (_error) {
      return;
    }
    if (msg.type === "pong") {
      return;
    }
    if (msg.type === "snapshot") {
      receivedSnapshot = true;
      attempt = 0;
      enqueueSnapshot(gen, msg);
      return;
    }
    if (msg.type === "output") {
      enqueueOutput(gen, msg);
      return;
    }
    if (msg.type === "resize") {
      enqueueResize(gen, msg.cols, msg.rows);
      return;
    }
    if (msg.type === "resize_ack") {
      if (msg.synced && msg.cols && msg.rows) {
        enqueueResize(gen, msg.cols, msg.rows);
      }
      updateDisplayButtons();
      return;
    }
    if (msg.type === "image_ack") {
      if (activeImageUpload && activeImageUpload.sock === sock && activeImageUpload.uploadId === msg.upload_id) {
        activeImageUpload.onAck(msg.next_index);
      }
      return;
    }
    if (msg.type === "image_uploaded") {
      if (activeImageUpload && activeImageUpload.sock === sock && activeImageUpload.uploadId === msg.upload_id) {
        activeImageUpload.onUploaded(msg.path || "");
      }
      return;
    }
    if (msg.type === "image_error") {
      if (activeImageUpload && activeImageUpload.sock === sock && (!msg.upload_id || activeImageUpload.uploadId === msg.upload_id)) {
        activeImageUpload.onError(msg.error || "图片上传失败");
      }
      return;
    }
    if (msg.type === "closed") {
      abortActiveImageUpload(msg.reason || "终端会话已结束");
      setStatus(msg.reason || "终端会话已结束");
      return;
    }
    if (msg.type === "error") {
      setStatus(`错误：${msg.error || msg.code || "未知错误"}`);
    }
  };
  sock.onerror = () => {
    // 关闭事件里统一处理重连或降级。
  };
  sock.onclose = async () => {
    if (activeImageUpload && activeImageUpload.sock === sock) {
      abortActiveImageUpload("实时连接已断开");
    }
    if (activeSocket === sock) {
      clearWakeHealthTimer();
      activeSocket = null;
    }
    if (gen !== generation) return;
    let waitingForReady = false;
    if (!receivedSnapshot) {
      // 探测是会话尚未就绪、登录失效，还是正在连旧版无 WS/snapshot 的 LiteTerm。
      try {
        const probeParams = new URLSearchParams();
        if (currentPane) probeParams.set("pane_id", currentPane);
        probeParams.set("history_lines", "1");
        await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/snapshot?${probeParams}`);
      } catch (error) {
        if (gen !== generation) return;
        if (error.status === 401) return;
        if (error.status === 404 && String(error.message).includes("endpoint not found")) {
          wsSupported = false;
          setStatus("后端未开启 WebSocket，已自动降级为轮询模式");
          startPollingFallback(gen);
          return;
        }
        if (error.status === 403) {
          wsSupported = false;
          setStatus("代理未开放 WebSocket，已自动降级为轮询模式");
          startPollingFallback(gen);
          return;
        }
        if (error.status === 404 && String(error.message || "").includes("没有终端面板")) {
          setStatus("该标签页仅支持桌面端查看，请切换到其他终端标签");
          return;
        }
        if (error.status === 404) {
          // 新建 SSH/本地标签尚未建立完输出流，属于正常启动等待。
          waitingForReady = true;
        }
      }
    }
    const delay = waitingForReady
      ? Math.min(1500, 400 + attempt * 200)
      : Math.min(5000, 800 * Math.pow(1.6, Math.min(attempt, 5)));
    setStatus(
      waitingForReady
        ? "终端正在建立连接，等待输出就绪…"
        : `连接已断开，${(delay / 1000).toFixed(1)} 秒后自动重连…`,
    );
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null;
      connectWebSocket(gen, attempt + 1);
    }, delay);
  };
}

async function startPollingFallback(gen) {
  if (gen !== generation) return;
  try {
    await catchUp(gen);
  } catch (error) {
    if (gen !== generation) return;
    setStatus(error.status === 404 ? "终端还在启动，继续等待输出…" : error.message);
  }
  if (gen !== generation) return;
  fitRows();
  if (!agentViewActive) {
    term.focus();
  }
  loop(gen);
}

function highlight() {
  for (const button of tabList.querySelectorAll("button[data-tab]")) {
    const sameTab = button.dataset.tab === currentTab;
    const samePane = button.dataset.pane === (currentPane || "");
    const on = sameTab && (button.classList.contains("tab-title") || samePane);
    button.classList.toggle("on", on);
  }
  updateDrawerButton();
}

function paneList(tab) {
  if (Array.isArray(tab.panes) && tab.panes.length) return tab.panes;
  return [{ id: tab.active_pane_id || "", active: true }];
}

function renderTabs(tabs) {
  knownTabs = tabs;
  tabList.replaceChildren();
  for (const tab of tabs) {
    const panes = paneList(tab);
    const activePane = panes.find((pane) => pane.active) || panes[0];
    const block = document.createElement("div");
    block.className = "tab-block";
    const head = document.createElement("div");
    head.className = "tab-head";
    const title = document.createElement("button");
    title.type = "button";
    title.className = "tab-title";
    title.dataset.tab = tab.id;
    title.dataset.pane = activePane.id || "";
    title.textContent = `${tab.label || tab.id} · ${tab.type || "local"}`;
    title.addEventListener("click", () => {
      selectPane(tab.id, activePane.id || null).catch((error) => setStatus(error.message));
    });
    const close = document.createElement("button");
    close.type = "button";
    close.className = "tab-close";
    close.textContent = "关闭";
    close.addEventListener("click", () => {
      closeTab(tab).catch((error) => setStatus(error.message));
    });
    head.append(title, close);
    block.append(head);
    if (panes.length > 1) {
      for (const pane of panes) {
        const button = document.createElement("button");
        button.type = "button";
        button.dataset.tab = tab.id;
        button.dataset.pane = pane.id || "";
        button.textContent = pane.active ? "当前分屏" : "分屏";
        button.addEventListener("click", () => {
          selectPane(tab.id, pane.id || null).catch((error) => setStatus(error.message));
        });
        block.append(button);
      }
    }
    tabList.append(block);
  }
  highlight();
}

async function closeTab(tab) {
  const label = tab.label || tab.id;
  const accepted = window.confirm(`关闭标签「${label}」？桌面 LiteTerm 里这个标签和其中的分屏会一起结束。`);
  if (!accepted) return;
  await api(`/api/v1/tabs/${encodeURIComponent(tab.id)}`, { method: "DELETE" });
  if (currentTab === tab.id) {
    generation += 1;
    closeActiveSocket();
    currentTab = null;
    currentPane = null;
    resetAgentTranscriptState();
    if (agentViewActive) renderAgentMessages(true);
    if (term) {
      term.reset();
      syncStageWidth();
      syncStageHeight();
    }
  }
  await refreshTabs();
  setStatus(`已关闭 ${label}`);
}

function renderSaved() {
  const saved = document.querySelector("#saved-ssh");
  const query = document.querySelector("#saved-filter").value.trim().toLowerCase();
  saved.replaceChildren();
  let shown = 0;
  for (const group of savedGroups) {
    const hosts = group.hosts.filter((host) => {
      const text = `${host.label} ${host.user} ${host.host} ${host.port} ${group.label}`.toLowerCase();
      return !query || text.includes(query);
    });
    if (!hosts.length) continue;
    const open = Boolean(query) || expandedGroups.has(group.id);
    const header = document.createElement("button");
    header.type = "button";
    header.className = "saved-group";
    header.setAttribute("aria-expanded", open ? "true" : "false");
    const mark = document.createElement("span");
    mark.className = "chevron";
    mark.textContent = open ? "▾" : "▸";
    const name = document.createElement("span");
    name.className = "saved-name";
    name.textContent = group.label;
    const count = document.createElement("span");
    count.className = "saved-count";
    count.textContent = String(hosts.length);
    header.append(mark, name, count);
    header.addEventListener("click", () => {
      if (query) return;
      if (expandedGroups.has(group.id)) expandedGroups.delete(group.id);
      else expandedGroups.add(group.id);
      renderSaved();
    });
    const list = document.createElement("div");
    list.className = "saved-hosts";
    list.hidden = !open;
    for (const host of hosts) {
      const button = document.createElement("button");
      button.type = "button";
      const suffix = host.proxy_jump ? " · 跳板未支持" : "";
      button.textContent = `${host.label}  ${host.user}@${host.host}:${host.port}${suffix}`;
      button.title = button.textContent;
      button.addEventListener("click", () => {
        openSaved(group.id, host).catch((error) => setStatus(error.message));
      });
      list.append(button);
      shown += 1;
    }
    saved.append(header, list);
  }
  if (!shown) {
    const empty = document.createElement("div");
    empty.className = "saved-empty";
    empty.textContent = savedGroups.length ? "没有匹配的书签" : "没有已保存的 SSH";
    saved.append(empty);
  }
}

async function loadSaved() {
  const payload = await api("/api/v1/saved-ssh");
  savedGroups = payload.groups || [];
  renderSaved();
}

async function openSaved(groupId, host) {
  setStatus(`正在打开 ${host.label}…`);
  try {
    const opened = await api("/api/v1/saved-ssh/open", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ group: groupId, host: host.id }),
    });
    await refreshTabs();
    await selectOpened(opened.id);
  } catch (error) {
    if (String(error.message).includes("密码")) {
      document.querySelector("#ssh-form").hidden = false;
      document.querySelector("#ssh-host").value = host.host;
      document.querySelector("#ssh-user").value = host.user;
      document.querySelector("#ssh-port").value = String(host.port);
      document.querySelector("#ssh-error").textContent = "这本书签没有已保存的密码，请填写后连接";
    }
    setStatus(error.message);
  }
}

async function selectOpened(tabId) {
  const tab = knownTabs.find((item) => item.id === tabId);
  if (!tab) {
    setStatus("标签已创建，列表里还没有它");
    return;
  }
  const pane = paneList(tab).find((item) => item.active) || paneList(tab)[0];
  await selectPane(tab.id, pane ? pane.id : null);
}

function isRemoteTerminalTab(tab) {
  const kind = String((tab && tab.type) || "local").toLowerCase();
  return kind === "local" || kind === "ssh" || kind === "serial";
}

async function refreshTabs() {
  const rawTabs = await api("/api/v1/tabs");
  const tabs = Array.isArray(rawTabs) ? rawTabs.filter(isRemoteTerminalTab) : [];
  renderTabs(tabs);
  const stillExists = currentTab && tabs.some((item) => item.id === currentTab);
  if (currentTab && !stillExists) {
    generation += 1;
    closeActiveSocket();
    currentTab = null;
    currentPane = null;
    resetAgentTranscriptState();
    if (agentViewActive) renderAgentMessages(true);
    if (term) {
      term.reset();
      syncStageWidth();
      syncStageHeight();
    }
  }
  if (!currentTab && tabs.length) {
    const first = tabs[0];
    const pane = (first.panes || []).find((item) => item.active) || (first.panes || [])[0];
    await selectPane(first.id, pane ? pane.id : first.active_pane_id || null);
  }
}

function afterTurn(job) {
  const run = turn.then(job, job);
  turn = run.then(() => undefined, () => undefined);
  return run;
}

async function catchUp(gen) {
  return afterTurn(async () => {
    if (!currentTab || gen !== generation) return;
    for (let step = 0; step < 24; step += 1) {
      if (gen !== generation) return;
      const params = new URLSearchParams();
      params.set("raw", "true");
      params.set("limit", "262144");
      if (currentPane) params.set("pane_id", currentPane);
      if (cursor !== null) params.set("cursor", String(cursor));
      if (streamId !== null) params.set("stream_id", String(streamId));
      const body = await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/read?${params}`);
      if (gen !== generation) return;
      const switched = streamId !== null && body.stream_id !== streamId;
      const fellBehind = cursor !== null && body.truncated;
      if (switched || fellBehind) term.reset();
      if (body.data) {
        await new Promise((resolve) => term.write(body.data, resolve));
        syncStageWidth();
        syncStageHeight();
        if (readerMode) scheduleReaderUpdate();
        else if (stickToBottom) revealCursor();
        else syncStickToBottom();
      }
      if (gen !== generation) return;
      cursor = body.cursor;
      streamId = body.stream_id;
      const bytes = new TextEncoder().encode(body.data || "").length;
      if (bytes < 200000) break;
    }
    if (gen === generation) setStatus(`已连接 ${currentTab.slice(0, 8)} · 实时跟随`);
  });
}

async function loop(gen) {
  while (gen === generation) {
    await sleep(document.hidden ? 1200 : 300);
    if (gen !== generation) return;
    try {
      await catchUp(gen);
    } catch (error) {
      if (gen !== generation) return;
      setStatus(error.status === 404 ? "终端还在启动，继续等待输出…" : error.message);
      await sleep(error.status === 404 ? 400 : 1000);
    }
  }
}

function enqueue(data) {
  pending += data;
  if (!flushTimer) flushTimer = setTimeout(flush, 40);
}

async function flush() {
  flushTimer = null;
  if (!pending || !currentTab) return;
  const data = pending;
  pending = "";
  if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
    try {
      activeSocket.send(JSON.stringify({ type: "write", data }));
      return;
    } catch (_error) {
      // 发送异常时回退 HTTP /write。
    }
  }
  const params = new URLSearchParams();
  if (currentPane) params.set("pane_id", currentPane);
  try {
    await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/write?${params}`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ data }),
    });
  } catch (error) {
    if (error.status !== 401) setStatus(`写入失败：${error.message}`);
  }
}

const REPEATABLE_KEYS = new Set(["↑", "↓", "←", "→"]);

for (const [label, data] of KEYS) {
  const button = document.createElement("button");
  button.type = "button";
  button.tabIndex = -1;
  button.textContent = label;
  const repeatable = REPEATABLE_KEYS.has(label);
  let repeatDelay = null;
  let repeatInterval = null;
  let lastTouchAt = 0;

  const stopRepeat = () => {
    if (repeatDelay) {
      clearTimeout(repeatDelay);
      repeatDelay = null;
    }
    if (repeatInterval) {
      clearInterval(repeatInterval);
      repeatInterval = null;
    }
    button.classList.remove("pressed");
  };

  const triggerKey = () => {
    if (agentViewActive && agentSlashOpen) {
      if (handleAgentSlashKey(data)) return;
    }
    if (agentViewActive && agentSendMode === "direct") {
      if (handleAgentDirectKey(data)) return;
    }
    clearTerminalInputBuffer();
    enqueue(data);
    revealCursor();
    if (agentViewActive) {
      scheduleAgentPoll(450);
    }
  };

  // 阻止浏览器默认聚焦转移，确保手机软键盘不会在点击虚拟按键时收起。
  button.addEventListener("touchstart", (event) => {
    event.preventDefault();
    lastTouchAt = performance.now();
    stopRepeat();
    button.classList.add("pressed");
    triggerKey();
    if (repeatable) {
      repeatDelay = setTimeout(() => {
        repeatInterval = setInterval(triggerKey, 70);
      }, 350);
    }
  }, { passive: false });

  button.addEventListener("touchend", (event) => {
    event.preventDefault();
    stopRepeat();
  }, { passive: false });

  button.addEventListener("touchcancel", stopRepeat, { passive: true });

  button.addEventListener("mousedown", (event) => {
    event.preventDefault();
    if (performance.now() - lastTouchAt < 500) return;
    stopRepeat();
    button.classList.add("pressed");
    triggerKey();
    if (repeatable) {
      repeatDelay = setTimeout(() => {
        repeatInterval = setInterval(triggerKey, 70);
      }, 350);
    }
  });

  button.addEventListener("mouseup", stopRepeat);
  button.addEventListener("mouseleave", stopRepeat);
  button.addEventListener("click", (event) => {
    // 触摸和鼠标已在 touchstart/mousedown 发送，仅保留键盘回车辅助点击路径。
    if (event.detail !== 0 || performance.now() - lastTouchAt < 500) return;
    triggerKey();
  });

  keys.appendChild(button);
}

function findEditableTarget() {
  const active = document.activeElement;
  if (!active || active === document.body) return null;
  if (term && active === term.textarea) return null;
  if (!appView || !appView.contains(active)) return null;
  if (active.disabled || active.readOnly) return null;
  // 排除已隐藏或位于收起抽屉中的输入框，避免符号误注入不可见控件。
  if (active.offsetParent === null) return null;
  if (isMobileLayout() && !document.body.classList.contains("drawer-open") && active.closest("#drawer")) {
    return null;
  }
  if (active.tagName === "TEXTAREA") return active;
  if (active.tagName === "INPUT") {
    const type = (active.type || "text").toLowerCase();
    if (type === "text" || type === "search" || type === "url" || type === "password" || type === "tel") {
      return active;
    }
  }
  return null;
}

function injectSymbol(symbol) {
  let target = findEditableTarget();
  if (!target && agentViewActive && promptInput && promptInput.offsetParent !== null) {
    target = promptInput;
  }
  if (target) {
    const start = typeof target.selectionStart === "number" ? target.selectionStart : target.value.length;
    const end = typeof target.selectionEnd === "number" ? target.selectionEnd : start;
    let inserted = false;
    if (typeof target.setRangeText === "function") {
      try {
        target.setRangeText(symbol, start, end, "end");
        inserted = true;
      } catch (_error) {
        inserted = false;
      }
    }
    if (!inserted) {
      target.value = `${target.value.slice(0, start)}${symbol}${target.value.slice(end)}`;
      const caret = start + symbol.length;
      if (typeof target.setSelectionRange === "function") {
        try {
          target.setSelectionRange(caret, caret);
        } catch (_error) {}
      }
    }
    target.dispatchEvent(new Event("input", { bubbles: true }));
    return;
  }
  clearTerminalInputBuffer();
  enqueue(symbol);
  revealCursor();
}

if (symbolsBar) {
  for (const symbol of SYMBOLS) {
    const button = document.createElement("button");
    button.type = "button";
    button.tabIndex = -1;
    button.textContent = symbol;
    button.setAttribute("aria-label", `输入符号 ${symbol}`);
    let touchStartX = 0;
    let touchStartY = 0;
    let touchActive = false;
    let touchMoved = false;
    let lastTouchAt = 0;

    const clearPressed = () => {
      button.classList.remove("pressed");
    };

    // touchstart 保持 passive，保证在符号栏按钮上直接左右滑动流畅；
    // 仅在单指纯轻点（未滑动）的 touchend 阻止默认聚焦转移，确保手机软键盘不收起。
    button.addEventListener("touchstart", (event) => {
      lastTouchAt = performance.now();
      if (event.touches.length !== 1) {
        touchActive = false;
        touchMoved = true;
        clearPressed();
        return;
      }
      const touch = event.touches[0];
      touchStartX = touch.clientX;
      touchStartY = touch.clientY;
      touchActive = true;
      touchMoved = false;
      button.classList.add("pressed");
    }, { passive: true });

    button.addEventListener("touchmove", (event) => {
      if (!touchActive || touchMoved) return;
      if (event.touches.length !== 1) {
        touchActive = false;
        touchMoved = true;
        clearPressed();
        return;
      }
      const touch = event.touches[0];
      if (Math.abs(touch.clientX - touchStartX) > 8 || Math.abs(touch.clientY - touchStartY) > 8) {
        touchMoved = true;
        clearPressed();
      }
    }, { passive: true });

    button.addEventListener("touchend", (event) => {
      const shouldInject = touchActive && !touchMoved && event.cancelable;
      touchActive = false;
      lastTouchAt = performance.now();
      clearPressed();
      if (!shouldInject) return;
      event.preventDefault();
      injectSymbol(symbol);
    }, { passive: false });

    button.addEventListener("touchcancel", () => {
      touchActive = false;
      touchMoved = true;
      lastTouchAt = performance.now();
      clearPressed();
    }, { passive: true });

    button.addEventListener("mousedown", (event) => {
      if (event.button !== 0) return;
      event.preventDefault();
      if (performance.now() - lastTouchAt < 500) return;
      button.classList.add("pressed");
      injectSymbol(symbol);
    });

    button.addEventListener("mouseup", clearPressed);
    button.addEventListener("mouseleave", clearPressed);
    button.addEventListener("click", (event) => {
      if (event.detail !== 0 || performance.now() - lastTouchAt < 500) return;
      injectSymbol(symbol);
    });

    symbolsBar.appendChild(button);
  }
}

document.querySelector("#open-local").addEventListener("click", () => {
  setStatus("正在打开本地终端…");
  api("/api/v1/tabs/local", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
  }).then(async (opened) => {
    await refreshTabs();
    await selectOpened(opened.id);
  }).catch((error) => setStatus(error.message));
});

const openSerialButton = document.querySelector("#open-serial");
const serialForm = document.querySelector("#serial-form");
const serialPortsList = document.querySelector("#serial-ports");
const serialDeviceInput = document.querySelector("#serial-device");
const serialBaudSelect = document.querySelector("#serial-baud");
const serialErrorLine = document.querySelector("#serial-error");
const serialRefreshButton = document.querySelector("#serial-refresh");
const serialCancelButton = document.querySelector("#serial-cancel");
const serialSubmitButton = serialForm ? serialForm.querySelector("button[type='submit']") : null;
let detectedSerialPorts = [];
let selectedSerialPort = null;
let serialScanGen = 0;
let serialSubmitting = false;

document.querySelector("#open-ssh").addEventListener("click", () => {
  if (serialForm) serialForm.hidden = true;
  document.querySelector("#ssh-form").hidden = false;
  document.querySelector("#ssh-host").focus();
});

function highlightSelectedSerialPort() {
  if (!serialPortsList) return;
  const currentPath = serialDeviceInput ? serialDeviceInput.value.trim() : "";
  for (const button of serialPortsList.querySelectorAll("button.serial-port-btn")) {
    button.classList.toggle("on", button.dataset.path === currentPath);
  }
}

function renderSerialPorts(ports) {
  if (!serialPortsList) return;
  serialPortsList.replaceChildren();
  if (!Array.isArray(ports) || ports.length === 0) {
    const empty = document.createElement("div");
    empty.className = "saved-empty";
    empty.textContent = "未检测到串口设备，插线后点刷新或直接手填设备路径";
    serialPortsList.append(empty);
    return;
  }
  for (const port of ports) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "serial-port-btn";
    button.dataset.path = port.path || "";

    const title = document.createElement("span");
    title.className = "serial-port-title";
    const headline = port.model && port.model !== port.label
      ? `${port.label || port.path} · ${port.model}`
      : (port.label || port.path);
    title.textContent = headline;

    const metaParts = [];
    if (port.vid_pid) metaParts.push(port.vid_pid);
    if (port.serial_number) metaParts.push(`SN:${port.serial_number}`);
    if (port.usb_interface) metaParts.push(`IF:${port.usb_interface}`);
    if (port.path && port.path !== port.label) metaParts.push(port.path);

    const meta = document.createElement("span");
    meta.className = "serial-port-meta";
    meta.textContent = metaParts.join(" · ") || (port.port_type || "串口设备");

    const adbIds = Array.isArray(port.adb_siblings)
      ? port.adb_siblings.map((item) => item.serial).filter(Boolean).join(", ")
      : "";
    button.title = adbIds ? `${headline}\n${meta.textContent}\nADB: ${adbIds}` : `${headline}\n${meta.textContent}`;
    button.append(title, meta);
    if (adbIds) {
      const adbLine = document.createElement("span");
      adbLine.className = "serial-port-adb";
      adbLine.textContent = `ADB: ${adbIds}`;
      button.append(adbLine);
    }
    button.addEventListener("click", () => {
      selectedSerialPort = port;
      if (serialDeviceInput) serialDeviceInput.value = port.path || "";
      if (serialErrorLine) serialErrorLine.textContent = "";
      highlightSelectedSerialPort();
    });
    serialPortsList.append(button);
  }
  highlightSelectedSerialPort();
}

async function loadSerialPorts() {
  if (!serialPortsList) return;
  serialScanGen += 1;
  const scanGen = serialScanGen;
  if (serialErrorLine) serialErrorLine.textContent = "";
  serialPortsList.replaceChildren();
  const loading = document.createElement("div");
  loading.className = "saved-empty";
  loading.textContent = "正在扫描本机串口设备…";
  serialPortsList.append(loading);
  try {
    const payload = await api("/api/v1/tabs/serial");
    if (scanGen !== serialScanGen || appView.style.display === "none") return;
    detectedSerialPorts = Array.isArray(payload && payload.ports) ? payload.ports : [];
    if (serialBaudSelect && Array.isArray(payload && payload.baud_rates) && payload.baud_rates.length > 0) {
      const prevBaud = Number(serialBaudSelect.value) || Number(payload.default_baud_rate) || 115200;
      serialBaudSelect.replaceChildren();
      for (const rate of payload.baud_rates) {
        const option = document.createElement("option");
        option.value = String(rate);
        option.textContent = String(rate);
        if (rate === prevBaud) option.selected = true;
        serialBaudSelect.append(option);
      }
    }
    if (selectedSerialPort) {
      selectedSerialPort = detectedSerialPorts.find((p) => p.path === selectedSerialPort.path) || null;
    }
    if (!selectedSerialPort && serialDeviceInput && !serialDeviceInput.value.trim() && detectedSerialPorts.length === 1) {
      selectedSerialPort = detectedSerialPorts[0];
      serialDeviceInput.value = selectedSerialPort.path || "";
    }
    renderSerialPorts(detectedSerialPorts);
  } catch (error) {
    if (scanGen !== serialScanGen) return;
    detectedSerialPorts = [];
    renderSerialPorts([]);
    if (serialErrorLine && error.status !== 401) {
      serialErrorLine.textContent = error.message;
    }
  }
}

if (openSerialButton && serialForm) {
  openSerialButton.addEventListener("click", () => {
    document.querySelector("#ssh-form").hidden = true;
    const willShow = serialForm.hidden;
    serialForm.hidden = !willShow;
    if (willShow) {
      loadSerialPorts().catch((error) => {
        if (error.status !== 401) setStatus(error.message);
      });
    }
  });
}

if (serialRefreshButton) {
  serialRefreshButton.addEventListener("click", () => {
    loadSerialPorts().catch((error) => {
      if (error.status !== 401) setStatus(error.message);
    });
  });
}

if (serialCancelButton && serialForm) {
  serialCancelButton.addEventListener("click", () => {
    serialForm.hidden = true;
    if (serialErrorLine) serialErrorLine.textContent = "";
  });
}

if (serialDeviceInput) {
  serialDeviceInput.addEventListener("input", () => {
    const val = serialDeviceInput.value.trim();
    selectedSerialPort = detectedSerialPorts.find((p) => p.path === val) || null;
    highlightSelectedSerialPort();
  });
}

if (serialForm) {
  serialForm.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (serialSubmitting) return;
    if (serialErrorLine) serialErrorLine.textContent = "";
    const device = serialDeviceInput ? serialDeviceInput.value.trim() : "";
    if (!device) {
      if (serialErrorLine) serialErrorLine.textContent = "请先选择或输入串口设备路径";
      return;
    }
    const baudRate = Number(serialBaudSelect ? serialBaudSelect.value : 115200) || 115200;
    const body = { device, baud_rate: baudRate };
    if (selectedSerialPort && selectedSerialPort.path === device) {
      if (selectedSerialPort.model) body.display_name = selectedSerialPort.model;
      if (typeof selectedSerialPort.vid === "number") body.vid = selectedSerialPort.vid;
      if (typeof selectedSerialPort.pid === "number") body.pid = selectedSerialPort.pid;
      if (selectedSerialPort.serial_number) body.serial_number = selectedSerialPort.serial_number;
      if (selectedSerialPort.usb_interface) body.usb_interface = selectedSerialPort.usb_interface;
    }
    serialSubmitting = true;
    if (serialSubmitButton) serialSubmitButton.disabled = true;
    setStatus(`正在打开串口 ${device} (${baudRate})…`);
    try {
      const opened = await api("/api/v1/tabs/serial", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(body),
      });
      serialForm.hidden = true;
      await refreshTabs();
      await selectOpened(opened.id);
    } catch (serialError) {
      if (serialErrorLine && serialError.status !== 401) {
        serialErrorLine.textContent = serialError.message;
      }
      if (serialError.status !== 401) setStatus(serialError.message);
    } finally {
      serialSubmitting = false;
      if (serialSubmitButton) serialSubmitButton.disabled = false;
    }
  });
}

document.querySelector("#saved-filter").addEventListener("input", renderSaved);

document.querySelector("#open-drawer").addEventListener("click", () => {
  setDrawer(!document.body.classList.contains("drawer-open"));
});
document.querySelector("#close-drawer").addEventListener("click", () => setDrawer(false));
document.querySelector("#drawer-backdrop").addEventListener("click", () => setDrawer(false));
function handleDesktopFontShortcut(event) {
  if (appView.style.display === "none") return false;
  if (!event.ctrlKey || event.altKey || event.metaKey) return false;
  if (event.key === "=" || event.key === "+") {
    event.preventDefault();
    setUserFontSize(((term && term.options && term.options.fontSize) || userFontSize) + 1, true);
    return true;
  }
  if (event.key === "-" && !event.shiftKey) {
    event.preventDefault();
    setUserFontSize(((term && term.options && term.options.fontSize) || userFontSize) - 1, true);
    return true;
  }
  if (event.key === "0") {
    event.preventDefault();
    const def = (DEFAULT_UI_PREFS[currentLayoutMode] && DEFAULT_UI_PREFS[currentLayoutMode].fontSize) || 14;
    setUserFontSize(def, true);
    return true;
  }
  return false;
}

document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") {
    if (copySheet && !copySheet.hidden) {
      closeCopySheet();
      return;
    }
    if (document.body.classList.contains("drawer-open")) setDrawer(false);
  }
  // 桌面端支持 Ctrl + +/-/0 快捷调字号。
  if (!findEditableTarget()) {
    handleDesktopFontShortcut(event);
  }
});

if (toggleSidebarButton) {
  toggleSidebarButton.addEventListener("click", () => {
    applySidebarCollapsed(!document.body.classList.contains("sidebar-collapsed"), true);
    requestAnimationFrame(pinVisibleArea);
  });
}

if (toggleFitButton) {
  toggleFitButton.addEventListener("click", () => {
    setFitWidthMode(!fitWidthEnabled, true);
  });
}

if (toggleSyncPtyButton) {
  toggleSyncPtyButton.addEventListener("click", () => {
    setSyncPtyMode(!syncPtyEnabled, true);
  });
}

if (toggleDockButton) {
  toggleDockButton.addEventListener("click", () => {
    applyDesktopDockOpen(touchDock ? touchDock.hidden : true, true);
    requestAnimationFrame(pinVisibleArea);
  });
}

if (toggleImmersiveButton) {
  toggleImmersiveButton.addEventListener("click", () => {
    applyImmersiveLandscape(!document.body.classList.contains("immersive-landscape"), true);
    requestAnimationFrame(pinVisibleArea);
  });
}

if (exitImmersiveButton) {
  exitImmersiveButton.addEventListener("click", () => {
    applyImmersiveLandscape(false, true);
    requestAnimationFrame(pinVisibleArea);
  });
}

if (expandLandscapeDockButton) {
  expandLandscapeDockButton.addEventListener("click", () => {
    applyLandscapeDockOpen(true, true);
    requestAnimationFrame(() => {
      pinVisibleArea();
      if (promptInput) promptInput.focus();
    });
  });
}

if (collapseLandscapeDockButton) {
  collapseLandscapeDockButton.addEventListener("click", () => {
    applyLandscapeDockOpen(false, true);
    if (promptInput && document.activeElement === promptInput) promptInput.blur();
    requestAnimationFrame(pinVisibleArea);
  });
}

if (readerToTermButton) {
  readerToTermButton.addEventListener("click", () => {
    setReaderMode(false, { userAction: true });
  });
}

if (fontDecButton) {
  fontDecButton.addEventListener("click", () => {
    const cur = (term && term.options && term.options.fontSize) || userFontSize;
    setUserFontSize(cur - 1, true);
  });
}
if (fontIncButton) {
  fontIncButton.addEventListener("click", () => {
    const cur = (term && term.options && term.options.fontSize) || userFontSize;
    setUserFontSize(cur + 1, true);
  });
}
if (fontResetButton) {
  fontResetButton.addEventListener("click", () => {
    const def = (DEFAULT_UI_PREFS[currentLayoutMode] && DEFAULT_UI_PREFS[currentLayoutMode].fontSize) || 14;
    setUserFontSize(def, true);
  });
}

if (landscapeQuick) {
  for (const [label, data] of LANDSCAPE_QUICK_KEYS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.tabIndex = -1;
    btn.textContent = label;
    let lastTouchAt = 0;
    const fire = () => {
      clearTerminalInputBuffer();
      enqueue(data);
      revealCursor();
    };
    btn.addEventListener("touchstart", (event) => {
      event.preventDefault();
      lastTouchAt = performance.now();
      btn.classList.add("pressed");
      fire();
    }, { passive: false });
    btn.addEventListener("touchend", (event) => {
      event.preventDefault();
      btn.classList.remove("pressed");
    }, { passive: false });
    btn.addEventListener("touchcancel", () => btn.classList.remove("pressed"), { passive: true });
    btn.addEventListener("mousedown", (event) => {
      event.preventDefault();
      if (performance.now() - lastTouchAt < 500) return;
      btn.classList.add("pressed");
      fire();
    });
    btn.addEventListener("mouseup", () => btn.classList.remove("pressed"));
    btn.addEventListener("mouseleave", () => btn.classList.remove("pressed"));
    btn.addEventListener("click", (event) => {
      if (event.detail !== 0 || performance.now() - lastTouchAt < 500) return;
      fire();
    });
    landscapeQuick.appendChild(btn);
  }
}

document.querySelector("#ssh-cancel").addEventListener("click", () => {
  document.querySelector("#ssh-form").hidden = true;
  document.querySelector("#ssh-error").textContent = "";
});

document.querySelector("#ssh-form").addEventListener("submit", (event) => {
  event.preventDefault();
  const error = document.querySelector("#ssh-error");
  error.textContent = "";
  const body = {
    host: document.querySelector("#ssh-host").value.trim(),
    user: document.querySelector("#ssh-user").value.trim(),
    port: Number(document.querySelector("#ssh-port").value) || 22,
  };
  const password = document.querySelector("#ssh-password").value;
  if (password) body.password = password;
  setStatus("正在打开 SSH 标签…");
  api("/api/v1/tabs/ssh", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  }).then(async (opened) => {
    document.querySelector("#ssh-password").value = "";
    document.querySelector("#ssh-form").hidden = true;
    await refreshTabs();
    await selectOpened(opened.id);
  }).catch((sshError) => {
    error.textContent = sshError.message;
    setStatus(sshError.message);
  });
});

document.querySelector("#close-current").addEventListener("click", () => {
  const tab = knownTabs.find((item) => item.id === currentTab);
  if (!tab) {
    setStatus("没有正在查看的标签");
    return;
  }
  closeTab(tab).catch((error) => setStatus(error.message));
});

document.querySelector("#resize").addEventListener("click", () => {
  ensureTerminal();
  manualSizeOverride = true;
  const cols = Math.max(20, Math.min(400, Number(document.querySelector("#cols").value) || 200));
  const rows = Math.max(5, Math.min(200, Number(document.querySelector("#rows").value) || 50));
  term.resize(cols, rows);
  if (syncPtyEnabled && activeSocket && activeSocket.readyState === WebSocket.OPEN) {
    lastSyncedPtyCols = cols;
    lastSyncedPtyRows = rows;
    activeSocket.send(JSON.stringify({ type: "resize", cols, rows }));
  }
  applySmartFitIfNeeded();
  syncStageWidth();
  syncStageHeight();
  if (!readerMode && stickToBottom) revealCursor();
  else syncStickToBottom();
});

window.addEventListener("resize", pinVisibleArea);
window.addEventListener("orientationchange", () => {
  setTimeout(pinVisibleArea, 80);
  setTimeout(pinVisibleArea, 260);
});
if (window.visualViewport) {
  window.visualViewport.addEventListener("resize", pinVisibleArea);
  window.visualViewport.addEventListener("scroll", pinVisibleArea);
}

if (jumpBottom) {
  jumpBottom.addEventListener("click", () => {
    revealCursor();
  });
}

if (toggleReaderButton) {
  toggleReaderButton.addEventListener("click", () => {
    setReaderMode(!readerMode, { userAction: true });
  });
}

if (toggleToolsButton && toolsBar) {
  const setToolsOpen = (open) => {
    toolsBar.hidden = !open;
    toggleToolsButton.classList.toggle("on", open);
    toggleToolsButton.setAttribute("aria-expanded", open ? "true" : "false");
    updateFooterVisibility();
    pinVisibleArea();
  };
  // 桌面与手机默认均收起尺寸工具栏，按需点击“尺寸”展开，最大化终端视野。
  setToolsOpen(false);
  toggleToolsButton.addEventListener("click", () => {
    setToolsOpen(toolsBar.hidden);
  });
}

if (readerText) {
  readerText.addEventListener("scroll", () => {
    if (readerMode) syncStickToBottom();
  });
  let readerTapStartX = 0;
  let readerTapStartY = 0;
  let readerTapStartAt = 0;
  let readerTapMoved = false;
  let suppressReaderClickUntil = 0;
  readerText.addEventListener("touchstart", (event) => {
    if (event.touches.length !== 1) {
      readerTapMoved = true;
      return;
    }
    const touch = event.touches[0];
    readerTapStartX = touch.clientX;
    readerTapStartY = touch.clientY;
    readerTapStartAt = performance.now();
    readerTapMoved = false;
  }, { passive: true });
  readerText.addEventListener("touchmove", (event) => {
    if (readerTapMoved || event.touches.length !== 1) return;
    const touch = event.touches[0];
    if (Math.abs(touch.clientX - readerTapStartX) > 8 || Math.abs(touch.clientY - readerTapStartY) > 8) {
      readerTapMoved = true;
    }
  }, { passive: true });
  readerText.addEventListener("touchend", () => {
    const now = performance.now();
    const isLongPress = (now - readerTapStartAt) >= 420;
    if (!readerMode || readerTapMoved || isLongPress) {
      // 阻止拖动或长按松手后触发浏览器合成 click 误弹软键盘。
      suppressReaderClickUntil = now + 500;
      return;
    }
    const sel = window.getSelection ? window.getSelection() : null;
    if (sel && !sel.isCollapsed) {
      suppressReaderClickUntil = now + 500;
      return;
    }
    suppressReaderClickUntil = now + 500;
    focusTerminalInput();
  }, { passive: true });
  readerText.addEventListener("click", () => {
    if (!readerMode || performance.now() < suppressReaderClickUntil) return;
    const sel = window.getSelection ? window.getSelection() : null;
    if (sel && !sel.isCollapsed) return;
    focusTerminalInput();
  });
}

const readerCopyButton = document.querySelector("#reader-copy");
if (readerCopyButton) {
  readerCopyButton.addEventListener("click", async () => {
    const text = extractTerminalText();
    if (!text) {
      setStatus("当前没有可复制的内容");
      return;
    }
    const ok = await copyTextToClipboard(text);
    setStatus(ok ? "已复制全部文本到剪贴板" : "复制失败，请长按正文手动选择复制");
  });
}

if (readerLoadMoreButton) {
  readerLoadMoreButton.addEventListener("click", () => {
    loadOlderHistory();
  });
}

if (screenLoadMoreButton) {
  screenLoadMoreButton.addEventListener("click", () => {
    loadOlderHistory();
  });
}

if (altOpenAgentButton) {
  altOpenAgentButton.addEventListener("click", () => {
    altBannerDismissed = true;
    updateAltTuiBanner();
    setAgentView(true);
  });
}

if (altSyncPtyButton) {
  altSyncPtyButton.addEventListener("click", () => {
    setSyncPtyMode(true, true);
  });
}

if (altFitWidthButton) {
  altFitWidthButton.addEventListener("click", () => {
    altBannerDismissed = true;
    setFitWidthMode(true, true);
    updateAltTuiBanner();
  });
}

if (altBannerCloseButton) {
  altBannerCloseButton.addEventListener("click", () => {
    altBannerDismissed = true;
    updateAltTuiBanner();
  });
}

if (copySheetCloseButton) {
  copySheetCloseButton.addEventListener("click", () => {
    closeCopySheet();
  });
}

if (copySheetSelectedButton) {
  copySheetSelectedButton.addEventListener("click", async () => {
    const sel = window.getSelection ? window.getSelection() : null;
    const text = sel ? sel.toString() : "";
    if (!text) {
      setStatus("请先长按文字或拖动水滴选中要复制的内容");
      return;
    }
    const ok = await copyTextToClipboard(text);
    setStatus(ok ? `已复制所选内容（${text.length} 字）` : "复制失败，请使用系统弹出菜单的「复制」");
    if (ok) closeCopySheet();
  });
}

if (copySheetAllButton) {
  copySheetAllButton.addEventListener("click", async () => {
    if (!copySheetPlainText) {
      setStatus("当前没有可复制的内容");
      return;
    }
    const ok = await copyTextToClipboard(copySheetPlainText);
    setStatus(ok ? "已复制当前屏全部文本到剪贴板" : "复制失败，请长按正文手动复制");
    if (ok) closeCopySheet();
  });
}

const readerRefreshButton = document.querySelector("#reader-refresh");
if (readerRefreshButton) {
  readerRefreshButton.addEventListener("click", () => {
    if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
      const target = Math.max(INITIAL_HISTORY_LINES, remoteHistoryIncluded);
      activeSocket.send(JSON.stringify({ type: "resync", history_lines: target }));
    } else {
      renderReaderNow(true);
    }
  });
}

if (promptInput) {
  promptInput.addEventListener("input", () => {
    autoResizePrompt();
    if (agentViewActive) updateAgentSlashMenu();
  });
  promptInput.addEventListener("keydown", (event) => {
    if (event.isComposing || event.keyCode === 229) return;
    if (agentViewActive && agentSlashOpen) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        moveAgentSlashSelection(1);
        return;
      }
      if (event.key === "ArrowUp") {
        event.preventDefault();
        moveAgentSlashSelection(-1);
        return;
      }
      if (event.key === "Tab" || (event.key === "Enter" && !event.shiftKey && !event.ctrlKey && !event.metaKey)) {
        event.preventDefault();
        applyAgentSlashSelection();
        return;
      }
      if (event.key === "Escape") {
        event.preventDefault();
        closeAgentSlashMenu(true);
        return;
      }
    }
    if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
      event.preventDefault();
      submitPrompt(true);
    }
  });
  promptInput.addEventListener("paste", (event) => {
    const pastedFiles = extractClipboardFiles(event.clipboardData);
    if (pastedFiles.length === 0) return;
    event.preventDefault();
    uploadFiles(pastedFiles);
  });
}

if (promptSend) {
  promptSend.addEventListener("click", () => submitPrompt(true));
}

if (promptPaste) {
  promptPaste.addEventListener("click", () => submitPrompt(false));
}

function inferImageExtension(file) {
  const mime = String((file && file.type) || "").toLowerCase().split(";")[0].trim();
  if (mime === "image/png") return "png";
  if (mime === "image/jpeg" || mime === "image/jpg") return "jpg";
  if (mime === "image/webp") return "webp";
  if (mime === "image/gif") return "gif";
  if (mime === "image/bmp" || mime === "image/x-ms-bmp") return "bmp";
  const name = String((file && file.name) || "").toLowerCase();
  const dot = name.lastIndexOf(".");
  if (dot >= 0) {
    const ext = name.slice(dot + 1);
    if (ext === "png" || ext === "webp" || ext === "gif" || ext === "bmp") return ext;
    if (ext === "jpg" || ext === "jpeg") return "jpg";
  }
  return null;
}

function isLikelyImageFile(file) {
  if (!file) return false;
  const mime = String(file.type || "").toLowerCase();
  if (mime.startsWith("image/")) return true;
  return inferImageExtension(file) !== null;
}

function extractClipboardFiles(clipboardData) {
  if (!clipboardData) return [];
  const files = [];
  if (clipboardData.items && clipboardData.items.length > 0) {
    for (let i = 0; i < clipboardData.items.length; i += 1) {
      const item = clipboardData.items[i];
      if (item && item.kind === "file") {
        const file = item.getAsFile();
        if (file) files.push(file);
      }
    }
  }
  if (files.length === 0 && clipboardData.files && clipboardData.files.length > 0) {
    for (let i = 0; i < clipboardData.files.length; i += 1) {
      const file = clipboardData.files[i];
      if (file) files.push(file);
    }
  }
  return files;
}

function extractDroppedFiles(dataTransfer) {
  if (!dataTransfer) return { files: [], skippedDirectory: false };
  const files = [];
  let skippedDirectory = false;
  if (dataTransfer.items && dataTransfer.items.length > 0) {
    for (let i = 0; i < dataTransfer.items.length; i += 1) {
      const item = dataTransfer.items[i];
      if (!item || item.kind !== "file") continue;
      if (typeof item.webkitGetAsEntry === "function") {
        const entry = item.webkitGetAsEntry();
        if (entry && entry.isDirectory) {
          skippedDirectory = true;
          continue;
        }
      }
      const file = item.getAsFile();
      if (file) files.push(file);
    }
    if (files.length > 0 || skippedDirectory) {
      return { files, skippedDirectory };
    }
  }
  if (dataTransfer.files && dataTransfer.files.length > 0) {
    for (let i = 0; i < dataTransfer.files.length; i += 1) {
      const file = dataTransfer.files[i];
      if (file) files.push(file);
    }
  }
  return { files, skippedDirectory };
}

function bytesToBase64(bytes) {
  const parts = [];
  const step = 0x4000;
  for (let i = 0; i < bytes.length; i += step) {
    const sub = bytes.subarray(i, Math.min(i + step, bytes.length));
    let chunk = "";
    for (let j = 0; j < sub.length; j += 1) {
      chunk += String.fromCharCode(sub[j]);
    }
    parts.push(chunk);
  }
  return btoa(parts.join(""));
}

function canvasToBlob(canvas, mime, quality) {
  return new Promise((resolve) => {
    try {
      canvas.toBlob((blob) => resolve(blob || null), mime, quality);
    } catch (_error) {
      resolve(null);
    }
  });
}

async function decodeImageSource(file) {
  if (typeof createImageBitmap === "function") {
    try {
      const bitmap = await createImageBitmap(file);
      return {
        width: bitmap.width,
        height: bitmap.height,
        draw: (ctx, w, h) => ctx.drawImage(bitmap, 0, 0, w, h),
        close: () => {
          if (typeof bitmap.close === "function") bitmap.close();
        },
      };
    } catch (_error) {
      // 某些移动端格式退回 Image + ObjectURL 解码。
    }
  }
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise((resolve, reject) => {
      const el = new Image();
      el.onload = () => resolve(el);
      el.onerror = () => reject(new Error("无法解析该图片文件"));
      el.src = url;
    });
    return {
      width: img.naturalWidth || img.width,
      height: img.naturalHeight || img.height,
      draw: (ctx, w, h) => ctx.drawImage(img, 0, 0, w, h),
      close: () => URL.revokeObjectURL(url),
    };
  } catch (error) {
    URL.revokeObjectURL(url);
    throw error;
  }
}

async function prepareBrowserImageForUpload(file) {
  const originalExt = inferImageExtension(file);
  const directOk = originalExt && originalExt !== "bmp" && file.size > 0 && file.size <= IMAGE_DIRECT_PASS_MAX_BYTES;
  if (directOk) {
    const bytes = new Uint8Array(await file.arrayBuffer());
    return { bytes, ext: originalExt };
  }

  let decoded = null;
  try {
    decoded = await decodeImageSource(file);
    const maxEdge = Math.max(decoded.width || 0, decoded.height || 0);
    if (maxEdge <= 0) {
      throw new Error("图片尺寸无效");
    }
    const scale = maxEdge > IMAGE_MAX_DIMENSION ? IMAGE_MAX_DIMENSION / maxEdge : 1;
    const width = Math.max(1, Math.round(decoded.width * scale));
    const height = Math.max(1, Math.round(decoded.height * scale));

    const canvas = document.createElement("canvas");
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext("2d");
    if (!ctx) {
      throw new Error("浏览器不支持画布压缩");
    }
    decoded.draw(ctx, width, height);

    let bestBlob = null;
    let bestExt = null;
    const webpBlob = await canvasToBlob(canvas, "image/webp", 0.88);
    if (webpBlob && webpBlob.type === "image/webp" && webpBlob.size > 0) {
      bestBlob = webpBlob;
      bestExt = "webp";
    } else {
      // 旧版浏览器不支持 WebP 编码时铺白底转 JPEG，避免透明区域变黑。
      ctx.save();
      ctx.globalCompositeOperation = "destination-over";
      ctx.fillStyle = "#ffffff";
      ctx.fillRect(0, 0, width, height);
      ctx.restore();
      const jpgBlob = await canvasToBlob(canvas, "image/jpeg", 0.88);
      if (jpgBlob && jpgBlob.size > 0) {
        bestBlob = jpgBlob;
        bestExt = "jpg";
      } else {
        const pngBlob = await canvasToBlob(canvas, "image/png");
        if (pngBlob && pngBlob.size > 0) {
          bestBlob = pngBlob;
          bestExt = "png";
        }
      }
    }

    if (bestBlob && bestExt) {
      if (originalExt && file.size <= IMAGE_MAX_UPLOAD_BYTES && file.size <= bestBlob.size && scale === 1) {
        const bytes = new Uint8Array(await file.arrayBuffer());
        return { bytes, ext: originalExt };
      }
      if (bestBlob.size <= IMAGE_MAX_UPLOAD_BYTES) {
        const bytes = new Uint8Array(await bestBlob.arrayBuffer());
        return { bytes, ext: bestExt };
      }
      // 超大图再降一档质量重试，尽量让手机原图能顺利发出。
      const fallbackMime = bestExt === "webp" ? "image/webp" : "image/jpeg";
      const smaller = await canvasToBlob(canvas, fallbackMime, 0.72);
      if (smaller && smaller.size > 0 && smaller.size <= IMAGE_MAX_UPLOAD_BYTES) {
        const bytes = new Uint8Array(await smaller.arrayBuffer());
        return { bytes, ext: bestExt };
      }
      throw new Error("图片体积过大（压缩后仍超过 20 MB）");
    }
  } catch (error) {
    if (originalExt && file.size > 0 && file.size <= IMAGE_MAX_UPLOAD_BYTES) {
      const bytes = new Uint8Array(await file.arrayBuffer());
      return { bytes, ext: originalExt };
    }
    throw error;
  } finally {
    if (decoded && typeof decoded.close === "function") {
      decoded.close();
    }
  }

  if (originalExt && file.size > 0 && file.size <= IMAGE_MAX_UPLOAD_BYTES) {
    const bytes = new Uint8Array(await file.arrayBuffer());
    return { bytes, ext: originalExt };
  }
  throw new Error("无法处理该图片文件");
}

async function waitForOpenSocket(maxWaitMs = 4000) {
  if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
    return activeSocket;
  }
  if (!wsSupported || !currentTab) {
    return null;
  }
  // 手机切去系统相册再返回时，WS 可能刚断开正在重连；稍微等它连上再开传。
  if (!activeSocket && reconnectTimer) {
    clearTimeout(reconnectTimer);
    reconnectTimer = null;
    connectWebSocket(generation, 0);
  }
  const deadline = performance.now() + maxWaitMs;
  while (performance.now() < deadline) {
    if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
      return activeSocket;
    }
    await sleep(80);
  }
  return activeSocket && activeSocket.readyState === WebSocket.OPEN ? activeSocket : null;
}

async function prepareBrowserFileForUpload(file) {
  if (isLikelyImageFile(file)) {
    const prepared = await prepareBrowserImageForUpload(file);
    return {
      kind: "image",
      ext: prepared.ext,
      filename: file.name || `image.${prepared.ext}`,
      bytes: prepared.bytes,
    };
  }
  if (file.size <= 0) {
    throw new Error("文件内容为空");
  }
  if (file.size > IMAGE_MAX_UPLOAD_BYTES) {
    throw new Error(`文件体积过大（最大 ${Math.round(IMAGE_MAX_UPLOAD_BYTES / (1024 * 1024))} MB）`);
  }
  const bytes = new Uint8Array(await file.arrayBuffer());
  return {
    kind: "file",
    ext: "",
    filename: file.name || "file",
    bytes,
  };
}

async function uploadSingleFile(file, labelPrefix, prependSpace = false) {
  let sock = null;
  let uploadId = null;
  let begun = false;
  let committed = false;
  try {
    const displayName = (file && file.name) || "文件";
    setStatus(`${labelPrefix}正在处理 ${displayName}…`);
    const prepared = await prepareBrowserFileForUpload(file);
    if (!prepared.bytes || prepared.bytes.length === 0) {
      throw new Error("文件内容为空");
    }
    if (prepared.bytes.length > IMAGE_MAX_UPLOAD_BYTES) {
      throw new Error(`文件体积过大（最大 ${Math.round(IMAGE_MAX_UPLOAD_BYTES / (1024 * 1024))} MB）`);
    }

    sock = await waitForOpenSocket(4000);
    if (!sock || sock.readyState !== WebSocket.OPEN) {
      throw new Error("当前未建立实时通道，请等待重连后再上传");
    }

    const totalBytes = prepared.bytes.length;
    const totalChunks = Math.ceil(totalBytes / IMAGE_CHUNK_RAW_BYTES);
    uploadId = `up-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;

    let ackedIndex = -1;
    let terminalError = null;
    let uploadedPath = null;
    let wakeWaiter = null;

    const notifyWaiter = () => {
      if (wakeWaiter) {
        const fn = wakeWaiter;
        wakeWaiter = null;
        fn();
      }
    };

    const waitSignal = (timeoutMs, timeoutMessage) => new Promise((resolve, reject) => {
      let timer = setTimeout(() => {
        timer = null;
        if (wakeWaiter === onWake) wakeWaiter = null;
        reject(new Error(timeoutMessage));
      }, timeoutMs);
      const onWake = () => {
        if (timer) {
          clearTimeout(timer);
          timer = null;
        }
        resolve();
      };
      wakeWaiter = onWake;
    });

    activeImageUpload = {
      uploadId,
      sock,
      onAck(nextIndex) {
        if (typeof nextIndex === "number" && nextIndex > ackedIndex) {
          ackedIndex = nextIndex;
          notifyWaiter();
        }
      },
      onUploaded(path) {
        uploadedPath = path;
        notifyWaiter();
      },
      onError(message) {
        terminalError = new Error(message || "文件上传失败");
        notifyWaiter();
      },
      abort(reason) {
        terminalError = new Error(reason || "文件上传已取消");
        notifyWaiter();
      },
    };

    const beginPayload = {
      type: "image_begin",
      upload_id: uploadId,
      kind: prepared.kind,
      total_bytes: totalBytes,
      total_chunks: totalChunks,
    };
    if (prepared.kind === "file") {
      beginPayload.filename = prepared.filename;
    } else {
      beginPayload.ext = prepared.ext;
    }
    sock.send(JSON.stringify(beginPayload));
    begun = true;

    while (ackedIndex < 0) {
      if (terminalError) throw terminalError;
      if (sock.readyState !== WebSocket.OPEN) throw new Error("实时连接已断开");
      await waitSignal(IMAGE_ACK_TIMEOUT_MS, "等待终端响应上传请求超时");
    }

    let nextToSend = 0;
    while (ackedIndex < totalChunks) {
      if (terminalError) throw terminalError;
      if (sock.readyState !== WebSocket.OPEN) throw new Error("实时连接已断开");

      while (nextToSend < totalChunks && nextToSend - ackedIndex < IMAGE_WINDOW_SIZE) {
        const start = nextToSend * IMAGE_CHUNK_RAW_BYTES;
        const end = Math.min(start + IMAGE_CHUNK_RAW_BYTES, totalBytes);
        const slice = prepared.bytes.subarray(start, end);
        sock.send(JSON.stringify({
          type: "image_chunk",
          upload_id: uploadId,
          index: nextToSend,
          data_b64: bytesToBase64(slice),
        }));
        nextToSend += 1;
      }

      const pct = Math.min(99, Math.max(1, Math.round((ackedIndex / totalChunks) * 100)));
      setStatus(`${labelPrefix}正在上传 ${displayName} ${pct}%…`);
      if (ackedIndex < totalChunks) {
        await waitSignal(IMAGE_ACK_TIMEOUT_MS, "上传文件分片超时");
      }
    }

    const directAgentUpload = agentViewActive && agentSendMode === "direct";
    setStatus(directAgentUpload ? `${labelPrefix}正在保存并填入输入框…` : `${labelPrefix}正在保存并传入终端…`);
    committed = true;
    if (!directAgentUpload && prependSpace && sock.readyState === WebSocket.OPEN) {
      // 多文件连续粘贴时在真正提交前补一个空格，既避免路径粘连又保证前序失败时不留多余空格。
      sock.send(JSON.stringify({ type: "write", data: " " }));
    }
    sock.send(JSON.stringify({
      type: "image_commit",
      upload_id: uploadId,
      paste_to_terminal: !directAgentUpload,
    }));

    while (uploadedPath === null) {
      if (terminalError) throw terminalError;
      if (sock.readyState !== WebSocket.OPEN) throw new Error("实时连接已断开");
      await waitSignal(IMAGE_COMMIT_TIMEOUT_MS, "等待终端保存或上传到远端超时");
    }

    return { sock, path: uploadedPath, directAgentUpload };
  } catch (error) {
    if (begun && !committed && uploadId && sock && sock.readyState === WebSocket.OPEN) {
      try {
        sock.send(JSON.stringify({ type: "image_cancel", upload_id: uploadId }));
      } catch (_ignore) {}
    }
    throw error;
  } finally {
    if (activeImageUpload && activeImageUpload.uploadId === uploadId) {
      activeImageUpload = null;
    }
  }
}

function setUploadButtonsDisabled(disabled) {
  if (promptImage) promptImage.disabled = disabled;
  if (headerUploadButton) headerUploadButton.disabled = disabled;
  if (landscapeUploadButton) landscapeUploadButton.disabled = disabled;
}

function triggerFilePicker() {
  if (!currentTab) {
    setStatus("请先选择一个终端标签页");
    return;
  }
  if (!imageFileInput) return;
  imageFileInput.value = "";
  imageFileInput.click();
}

async function uploadFiles(rawFiles) {
  const list = Array.from(rawFiles || []).filter(Boolean);
  if (list.length === 0) return;
  if (!currentTab) {
    setStatus("请先选择一个终端标签页");
    return;
  }
  if (uploadBatchRunning || activeImageUpload) {
    setStatus("正在上传上一个文件，请稍候…");
    return;
  }
  uploadBatchRunning = true;
  setUploadButtonsDisabled(true);
  let uploadedCount = 0;
  let directUploadedCount = 0;
  let lastPath = "";
  let lastWasDirect = false;
  try {
    for (let i = 0; i < list.length; i += 1) {
      const prefix = list.length > 1 ? `[${i + 1}/${list.length}] ` : "";
      const result = await uploadSingleFile(list[i], prefix, i > 0);
      uploadedCount += 1;
      lastPath = result.path || "";
      lastWasDirect = Boolean(result.directAgentUpload);
      if (lastWasDirect) directUploadedCount += 1;
      if (lastWasDirect && lastPath && promptInput) {
        const sep = promptInput.value && !/\s$/.test(promptInput.value) ? " " : "";
        promptInput.value = `${promptInput.value}${sep}${lastPath} `;
        autoResizePrompt();
      }
    }
    if (uploadedCount === 1) {
      const baseName = lastPath.split("/").pop() || lastPath;
      if (lastWasDirect) {
        setStatus(baseName ? `文件已填入输入框：${baseName}` : "文件已填入输入框");
      } else {
        setStatus(baseName ? `文件已传入终端：${baseName}` : "文件已传入终端");
      }
    } else if (directUploadedCount === uploadedCount) {
      setStatus(`已填入 ${uploadedCount} 个文件路径到输入框`);
    } else if (directUploadedCount === 0) {
      setStatus(`已传入 ${uploadedCount} 个文件到终端`);
    } else {
      setStatus(`已上传 ${uploadedCount} 个文件（${directUploadedCount} 个填入输入框，${uploadedCount - directUploadedCount} 个传入终端）`);
    }
    if (agentViewActive) {
      if (!isMobileLayout() && promptInput) promptInput.focus();
    } else if (!readerMode) {
      revealCursor();
      if (!isMobileLayout() && term) term.focus();
    }
  } catch (error) {
    const msg = error && error.message ? error.message : "未知错误";
    setStatus(uploadedCount > 0 ? `已传入 ${uploadedCount} 个，后续上传失败：${msg}` : `上传失败：${msg}`);
  } finally {
    uploadBatchRunning = false;
    setUploadButtonsDisabled(false);
  }
}

if (promptImage && imageFileInput) {
  promptImage.addEventListener("click", triggerFilePicker);
  if (headerUploadButton) headerUploadButton.addEventListener("click", triggerFilePicker);
  if (landscapeUploadButton) landscapeUploadButton.addEventListener("click", triggerFilePicker);
  imageFileInput.addEventListener("change", () => {
    const files = imageFileInput.files ? Array.from(imageFileInput.files) : [];
    imageFileInput.value = "";
    if (files.length > 0) {
      uploadFiles(files);
    }
  });
}

if (mainArea) {
  let imageDragDepth = 0;
  const hasDraggedFiles = (event) => Boolean(
    event.dataTransfer
    && event.dataTransfer.types
    && Array.from(event.dataTransfer.types).includes("Files"),
  );
  mainArea.addEventListener("dragenter", (event) => {
    if (!hasDraggedFiles(event)) return;
    event.preventDefault();
    imageDragDepth += 1;
    document.body.classList.add("image-drag-over");
  });
  mainArea.addEventListener("dragover", (event) => {
    if (!hasDraggedFiles(event)) return;
    event.preventDefault();
    if (event.dataTransfer) event.dataTransfer.dropEffect = "copy";
    document.body.classList.add("image-drag-over");
  });
  mainArea.addEventListener("dragleave", (event) => {
    if (!hasDraggedFiles(event)) return;
    imageDragDepth = Math.max(0, imageDragDepth - 1);
    if (imageDragDepth === 0) {
      document.body.classList.remove("image-drag-over");
    }
  });
  mainArea.addEventListener("drop", (event) => {
    if (!hasDraggedFiles(event)) return;
    event.preventDefault();
    imageDragDepth = 0;
    document.body.classList.remove("image-drag-over");
    const { files: droppedFiles, skippedDirectory } = extractDroppedFiles(event.dataTransfer);
    if (droppedFiles.length === 0) {
      setStatus(skippedDirectory ? "暂不支持直接拖入文件夹，请拖入具体文件" : "未检测到可上传的文件");
      return;
    }
    uploadFiles(droppedFiles);
  });
}

document.querySelector("#resync").addEventListener("click", () => {
  if (!currentTab) return;
  manualSizeOverride = false;
  if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
    const target = Math.max(INITIAL_HISTORY_LINES, remoteHistoryIncluded);
    activeSocket.send(JSON.stringify({ type: "resync", history_lines: target }));
    return;
  }
  selectPane(currentTab, currentPane).catch((error) => setStatus(error.message));
});

document.addEventListener("visibilitychange", () => {
  if (appView.style.display === "none") return;
  if (document.hidden) {
    clearAgentPollTimer();
    clearWakeHealthTimer();
    cancelPostWriteLayout();
    if (pendingOutputChunks.length > 0) {
      pendingOutputChunks = [];
      pendingOutputChars = 0;
      pendingOutputMeta = null;
      hiddenOutputSkipped = true;
    }
    sendVisibilityState(false, false);
    return;
  }
  refreshTabs().catch((error) => {
    if (error.status !== 401) setStatus(error.message);
  });
  if (!currentTab) return;
  if (agentViewActive) {
    pollAgentTranscriptOnce().catch(() => {});
    scheduleAgentPoll();
  }
  const gen = generation;
  if (activeSocket && activeSocket.readyState === WebSocket.OPEN) {
    const needResync = hiddenOutputSkipped || pendingOutputChunks.length > 0;
    pendingOutputChunks = [];
    pendingOutputChars = 0;
    pendingOutputMeta = null;
    hiddenOutputSkipped = false;
    if (sendVisibilityState(true, needResync, Math.max(INITIAL_HISTORY_LINES, remoteHistoryIncluded))) {
      armWakeHealthCheck(gen, activeSocket);
      if (syncPtyEnabled && !readerMode) {
        lastSyncedPtyCols = 0;
        lastSyncedPtyRows = 0;
        schedulePtyResizeSync(true);
      }
    } else {
      connectWebSocket(gen, 0);
      return;
    }
    if (pendingSnapshot || pendingResize) {
      kickTerminalPump(gen);
    } else if (term) {
      syncStageWidth();
      syncStageHeight();
      if (readerMode) renderReaderNow();
      else if (stickToBottom) revealCursor();
      else syncStickToBottom();
    }
  } else if (activeSocket && activeSocket.readyState === WebSocket.CONNECTING) {
    armWakeHealthCheck(gen, activeSocket);
  } else if (wsSupported) {
    connectWebSocket(gen, 0);
  }
});

window.addEventListener("online", () => {
  if (!currentTab || appView.style.display === "none") return;
  if (wsSupported && (!activeSocket || activeSocket.readyState !== WebSocket.OPEN)) {
    connectWebSocket(generation, 0);
  }
});

const passwordInput = document.querySelector("#password");
const togglePasswordButton = document.querySelector("#toggle-password");
const totpRow = document.querySelector("#totp-row");
const totpInput = document.querySelector("#totp");
const loginHint = document.querySelector("#login-hint");
const logoutButton = document.querySelector("#logout-btn");
const logoutAllButton = document.querySelector("#logout-all");
let totpRequired = false;

async function refreshAuthConfig() {
  try {
    const cfg = await api("/auth-config");
    totpRequired = Boolean(cfg && cfg.totp_required);
    if (totpRow) totpRow.hidden = !totpRequired;
    if (totpInput) totpInput.required = totpRequired;
    if (loginHint) {
      if (totpRequired) {
        loginHint.textContent = "已启用 2FA：请输入持久化口令与 6 位动态验证码。";
      } else if (cfg && cfg.persistent) {
        loginHint.textContent = "请输入已配置的持久化登录口令。";
      } else {
        loginHint.textContent = "输入本机遥控进程打印的口令。口令不会出现在地址栏里。";
      }
    }
  } catch (_error) {
    // 兼容旧版未实现 /auth-config 的 serve.py。
  }
}

function setPasswordVisible(visible) {
  if (!passwordInput || !togglePasswordButton) return;
  const shown = Boolean(visible);
  passwordInput.type = shown ? "text" : "password";
  togglePasswordButton.textContent = shown ? "隐藏" : "显示";
  togglePasswordButton.setAttribute("aria-pressed", shown ? "true" : "false");
  togglePasswordButton.setAttribute("aria-label", shown ? "隐藏口令" : "显示口令");
}

if (togglePasswordButton && passwordInput) {
  let lastTouchAt = 0;
  const flip = () => setPasswordVisible(passwordInput.type === "password");
  togglePasswordButton.addEventListener("touchstart", (event) => {
    event.preventDefault();
    lastTouchAt = performance.now();
    flip();
  }, { passive: false });
  togglePasswordButton.addEventListener("mousedown", (event) => {
    event.preventDefault();
    if (performance.now() - lastTouchAt < 500) return;
    flip();
  });
  togglePasswordButton.addEventListener("click", (event) => {
    if (event.detail !== 0 || performance.now() - lastTouchAt < 500) return;
    flip();
  });
}

if (logoutButton) {
  logoutButton.addEventListener("click", async () => {
    try {
      await api("/logout", { method: "POST" });
    } catch (_error) {}
    handleUnauthorized("已退出登录");
    refreshAuthConfig();
  });
}

if (logoutAllButton) {
  logoutAllButton.addEventListener("click", async () => {
    const accepted = window.confirm("踢出全部已登录设备？包含当前手机在内的所有浏览器都需要重新登录。");
    if (!accepted) return;
    try {
      const res = await api("/logout-all", { method: "POST" });
      const count = res && typeof res.revoked === "number" ? res.revoked : 1;
      handleUnauthorized(`已下线全部 ${count} 台设备，请重新登录`);
    } catch (error) {
      if (error.status !== 401) setStatus(error.message);
    }
    refreshAuthConfig();
  });
}

loginForm.addEventListener("submit", async (event) => {
  event.preventDefault();
  loginError.textContent = "";
  const body = { password: passwordInput.value };
  if (totpRequired && totpInput) {
    body.totp = totpInput.value.trim();
  }
  try {
    await api("/login", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    });
    passwordInput.value = "";
    if (totpInput) totpInput.value = "";
    setPasswordVisible(false);
    await enter();
  } catch (error) {
    loginError.textContent = error.message;
  }
});

function renderInstances(info) {
  const apiInfo = info.api || {};
  activeInstancePid = apiInfo.pid || null;
  availableInstances = Array.isArray(info.instances) && info.instances.length
    ? info.instances
    : (apiInfo.pid ? [{ ...apiInfo, active: true }] : []);
  if (instanceSelect) {
    instanceSelect.replaceChildren();
    for (const item of availableInstances) {
      const option = document.createElement("option");
      option.value = String(item.pid);
      option.textContent = `PID ${item.pid} (:${item.port})`;
      if (item.pid === activeInstancePid) option.selected = true;
      instanceSelect.appendChild(option);
    }
  }
  const others = info.others || [];
  const multiHint = availableInstances.length > 1 ? `（共 ${availableInstances.length} 个实例可切换）` : "";
  if (others.length) {
    const pids = others.map((item) => item.pid).join("、");
    notice.textContent = `当前实例 PID ${apiInfo.pid} (:${apiInfo.port})${multiHint}；另检测到未启用 API 的旧实例 PID ${pids}。`;
  } else {
    notice.textContent = `当前实例 PID ${apiInfo.pid} (:${apiInfo.port})${multiHint}。`;
  }
  const sessionMeta = document.querySelector("#session-meta");
  if (sessionMeta) {
    const count = Number(info.sessions || 1);
    const authInfo = info.auth || {};
    const badge = authInfo.totp_required ? "口令 + 2FA" : (authInfo.persistent ? "持久化口令" : "临时口令");
    sessionMeta.textContent = `安全状态：${badge} · 在线设备 ${count} 台`;
  }
}

async function switchInstance(pid) {
  setStatus(`正在切换到实例 PID ${pid}…`);
  generation += 1;
  closeActiveSocket();
  closeCopySheet();
  setAgentView(false);
  resetAgentTranscriptState();
  currentTab = null;
  currentPane = null;
  cursor = null;
  streamId = null;
  wsSupported = true;
  remoteSizeSynced = false;
  manualSizeOverride = false;
  remoteMouseMode = false;
  remoteSgrMouse = false;
  lastSyncedPtyCols = 0;
  lastSyncedPtyRows = 0;
  lastContentCols = 0;
  lastReaderSignature = "";
  terminalWriteSeq += 1;
  ansiModeTail = "";
  remoteHistoryIncluded = 0;
  remoteHistoryTotal = 0;
  historyByteCapReached = false;
  loadingMoreHistory = false;
  historyLoadInFlightBuffer = null;
  historyLoadBufferChars = 0;
  historyLoadBufferOverflow = false;
  historyLoadPendingResize = null;
  readerRenderCap = 4000;
  altBannerDismissed = false;
  autoReaderSuspendedForAlt = false;
  if (term) {
    term.reset();
    syncStageWidth();
    syncStageHeight();
  }
  const info = await api("/select-instance", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ pid }),
  });
  renderInstances(info);
  await refreshTabs();
  if (!currentTab) {
    setStatus(`已切换到实例 PID ${pid}（当前无打开标签）`);
  }
}

async function refreshInstances() {
  const info = await api("/meta");
  renderInstances(info);
}

if (instanceSelect) {
  instanceSelect.addEventListener("change", () => {
    const pid = Number(instanceSelect.value);
    if (!pid || pid === activeInstancePid) return;
    switchInstance(pid).catch((error) => {
      if (error.status !== 401) setStatus(error.message);
    });
  });
}

const refreshInstancesButton = document.querySelector("#refresh-instances");
if (refreshInstancesButton) {
  refreshInstancesButton.addEventListener("click", () => {
    refreshInstances().catch((error) => {
      if (error.status !== 401) setStatus(error.message);
    });
  });
}

// ---------------------------------------------------------------------------
// 多 Agent 原生对话视图（Agy / Claude / Codex / Grok：直读本地或 SSH 日志 + 后台直连/PTY 回写）
// ---------------------------------------------------------------------------
const AGENT_POLL_INTERVAL_MS = 1500;
const AGENT_POLL_RUNNING_MS = 700;
const AGENT_PROVIDER_LABELS = {
  agy: "Agy",
  claude: "Claude",
  codex: "Codex",
  grok: "Grok",
};
let agentViewActive = false;
let agentReqGen = 0;
let agentCommandsReqGen = 0;
let agentPendingRender = false;
let agentProvider = "agy";
let agentProviderPinned = false;
let agentSessions = [];
let agentHostKind = "";
let agentConversationId = "";
let agentLivePtyProvider = "";
let agentLivePtyId = "";
let agentSendMode = "direct";
let agentRunning = false;
let agentRunError = "";
let agentEvents = [];
let agentStartOffset = 0;
let agentNextOffset = 0;
let agentHasOlder = false;
let agentPollTimer = null;
let activeAgentPollToken = 0;
let nextAgentPollToken = 0;
let agentLoadingOlder = false;
let agentStickBottom = true;
let agentOptimisticText = "";
let agentOptimisticSentAt = 0;
let agentCommands = [];
let agentCommandsLoadedKey = "";
let agentSlashMatches = [];
let agentSlashSelectedIdx = 0;
let agentSlashOpen = false;
let agentSlashDismissedQuery = null;

function agentProviderLabel(provider = agentProvider) {
  return AGENT_PROVIDER_LABELS[provider] || provider || "Agent";
}

function updateAgentProviderButtons() {
  if (!agentProvidersBar) return;
  for (const btn of agentProvidersBar.querySelectorAll(".ag-provider-btn")) {
    const active = btn.dataset.provider === agentProvider;
    btn.classList.toggle("on", active);
    btn.setAttribute("aria-selected", String(active));
  }
}

function selectedAgentSession() {
  return agentSessions.find((s) => s.conversation_id === agentConversationId) || null;
}

function clearAgentPollTimer() {
  if (agentPollTimer) {
    clearTimeout(agentPollTimer);
    agentPollTimer = null;
  }
}

function closeAgentSlashMenu(dismissCurrentQuery = false) {
  if (dismissCurrentQuery && promptInput) {
    agentSlashDismissedQuery = promptInput.value;
  }
  agentSlashOpen = false;
  agentSlashMatches = [];
  agentSlashSelectedIdx = 0;
  if (agentSlashMenu) agentSlashMenu.hidden = true;
}

function renderAgentSlashMenu() {
  if (!agentSlashMenu || !agentSlashList) return;
  if (!agentSlashOpen || agentSlashMatches.length === 0) {
    agentSlashMenu.hidden = true;
    return;
  }
  if (agentSlashTitle) {
    agentSlashTitle.textContent = `斜杠命令与技能（${agentSlashMatches.length} 项 · 点选或 ↑↓ + Enter/Tab）`;
  }
  const frag = document.createDocumentFragment();
  agentSlashMatches.forEach((cmd, idx) => {
    const item = document.createElement("button");
    item.type = "button";
    item.className = idx === agentSlashSelectedIdx ? "ag-slash-item active" : "ag-slash-item";
    item.dataset.idx = String(idx);

    const top = document.createElement("div");
    top.className = "ag-slash-top";
    const nm = document.createElement("span");
    nm.className = "ag-slash-name";
    nm.textContent = `/${cmd.name}`;
    const tag = document.createElement("span");
    tag.className = cmd.kind === "builtin" ? "ag-slash-tag builtin" : "ag-slash-tag";
    tag.textContent = cmd.kind === "builtin" ? "内置" : "技能";
    top.append(nm, tag);

    const desc = document.createElement("div");
    desc.className = "ag-slash-desc";
    desc.textContent = cmd.description || "";
    item.append(top, desc);

    item.addEventListener("mousedown", (event) => {
      event.preventDefault();
    });
    item.addEventListener("click", () => {
      agentSlashSelectedIdx = idx;
      applyAgentSlashSelection();
    });
    frag.appendChild(item);
  });
  agentSlashList.replaceChildren(frag);
  agentSlashMenu.hidden = false;
  const activeEl = agentSlashList.querySelector(".ag-slash-item.active");
  if (activeEl && typeof activeEl.scrollIntoView === "function") {
    activeEl.scrollIntoView({ block: "nearest" });
  }
}

function updateAgentSlashMenu() {
  if (!agentViewActive || !promptInput) {
    closeAgentSlashMenu();
    return;
  }
  const raw = promptInput.value || "";
  if (agentSlashDismissedQuery !== null && raw === agentSlashDismissedQuery) {
    return;
  }
  agentSlashDismissedQuery = null;
  const match = /^\/([^\s]*)$/.exec(raw);
  if (!match) {
    closeAgentSlashMenu();
    return;
  }
  const query = match[1].toLowerCase();
  const scored = [];
  for (const cmd of agentCommands) {
    const nameLower = String(cmd.name || "").toLowerCase();
    const descLower = String(cmd.description || "").toLowerCase();
    let score = -1;
    if (!query) {
      score = cmd.kind === "builtin" ? 200 : 100;
    } else if (nameLower === query) {
      score = 1000;
    } else if (nameLower.startsWith(query)) {
      score = 500;
    } else if (nameLower.includes(query)) {
      score = 300;
    } else if (descLower.includes(query)) {
      score = 150;
    }
    if (score >= 0) {
      scored.push({ cmd, score });
    }
  }
  scored.sort((a, b) => b.score - a.score || a.cmd.name.localeCompare(b.cmd.name));
  agentSlashMatches = scored.slice(0, 30).map((s) => s.cmd);
  agentSlashSelectedIdx = 0;
  agentSlashOpen = agentSlashMatches.length > 0;
  renderAgentSlashMenu();
}

function moveAgentSlashSelection(delta) {
  if (!agentSlashOpen || agentSlashMatches.length === 0) return;
  const n = agentSlashMatches.length;
  agentSlashSelectedIdx = (agentSlashSelectedIdx + delta + n) % n;
  renderAgentSlashMenu();
}

function applyAgentSlashSelection() {
  if (!agentSlashOpen || !promptInput) return;
  const chosen = agentSlashMatches[agentSlashSelectedIdx];
  if (!chosen) return;
  const nextVal = `/${chosen.name} `;
  promptInput.value = nextVal;
  autoResizePrompt();
  closeAgentSlashMenu();
  promptInput.focus();
  if (typeof promptInput.setSelectionRange === "function") {
    try {
      promptInput.setSelectionRange(nextVal.length, nextVal.length);
    } catch (_err) {}
  }
}

function handleAgentSlashKey(seq) {
  if (!agentSlashOpen) return false;
  if (seq === "\u001b[A") {
    moveAgentSlashSelection(-1);
    return true;
  }
  if (seq === "\u001b[B") {
    moveAgentSlashSelection(1);
    return true;
  }
  if (seq === "\t" || seq === "\r") {
    applyAgentSlashSelection();
    return true;
  }
  if (seq === "\u001b") {
    closeAgentSlashMenu(true);
    return true;
  }
  return false;
}

async function loadAgentCommands(force = false) {
  if (!currentTab) return;
  const cacheKey = `${currentTab}:${currentPane || ""}:${agentProvider}`;
  if (!force && agentCommandsLoadedKey === cacheKey && agentCommands.length > 0) return;
  const cmdGen = ++agentCommandsReqGen;
  try {
    const qs = buildAgentQueryParams({ provider: agentProvider });
    const url = `/api/v1/tabs/${encodeURIComponent(currentTab)}/agy/commands${qs ? `?${qs}` : ""}`;
    const data = await api(url);
    if (cmdGen !== agentCommandsReqGen || !agentViewActive) return;
    agentCommands = Array.isArray(data.commands) ? data.commands : [];
    agentCommandsLoadedKey = cacheKey;
    updateAgentSlashMenu();
  } catch (_error) {
    // 技能列表读取失败不影响正常对话
  }
}

function updateAgentRouteControls() {
  const pLabel = agentProviderLabel();
  if (agentRouteModeButton) {
    const isDirect = agentSendMode === "direct";
    agentRouteModeButton.textContent = isDirect ? "⚡ 直连" : "🔗 终端";
    agentRouteModeButton.classList.toggle("direct", isDirect);
    agentRouteModeButton.classList.toggle("pty", !isDirect);
    agentRouteModeButton.title = isDirect
      ? `当前：后台直连续聊所选 ${pLabel} 会话（不耦合 Shell 命令行）。点此可切为联动当前终端`
      : `当前：联动发送给当前终端里正在运行的 ${pLabel}。点此可切为后台直连续聊`;
  }
  if (agentStopButton) {
    agentStopButton.hidden = !(agentSendMode === "direct" && agentRunning);
  }
  if (agentRunBanner) {
    if (agentSendMode === "direct" && agentRunning && agentRunError) {
      agentRunBanner.hidden = false;
      agentRunBanner.classList.add("error");
      agentRunBanner.textContent = `⏳ 正在执行中 · ${agentRunError}`;
    } else if (agentSendMode === "direct" && agentRunning) {
      agentRunBanner.hidden = false;
      agentRunBanner.classList.remove("error");
      agentRunBanner.textContent = `⏳ ${pLabel} 正在后台执行此会话（独立于 Shell），新步骤会自动流式同步…`;
    } else if (agentSendMode === "direct" && agentRunError) {
      agentRunBanner.hidden = false;
      agentRunBanner.classList.add("error");
      agentRunBanner.textContent = `⚠ ${agentRunError}`;
    } else {
      agentRunBanner.hidden = true;
      agentRunBanner.classList.remove("error");
      agentRunBanner.textContent = "";
    }
  }
  if (promptInput && agentViewActive) {
    promptInput.placeholder = agentSendMode === "direct"
      ? `发给 ${pLabel}，或按 / 调用技能…`
      : `发给终端 ${pLabel}，或按 / 调用技能…`;
  }
  document.body.classList.toggle("agent-direct-mode", agentViewActive && agentSendMode === "direct");
}

function chooseDefaultAgentSendMode() {
  if (
    agentConversationId
    && agentLivePtyId
    && agentLivePtyProvider === agentProvider
    && agentConversationId === agentLivePtyId
  ) {
    agentSendMode = "pty";
  } else {
    agentSendMode = "direct";
  }
  updateAgentRouteControls();
}

function resetAgentLoadOlderButton() {
  agentLoadingOlder = false;
  if (agentLoadOlderButton) {
    agentLoadOlderButton.disabled = false;
    agentLoadOlderButton.textContent = "↑ 更早";
    agentLoadOlderButton.hidden = !agentHasOlder;
  }
}

function resetAgentTranscriptState() {
  clearAgentPollTimer();
  closeAgentSlashMenu();
  agentReqGen += 1;
  agentCommandsReqGen += 1;
  agentPendingRender = false;
  agentProviderPinned = false;
  agentSessions = [];
  agentCommands = [];
  agentCommandsLoadedKey = "";
  agentHostKind = "";
  agentConversationId = "";
  agentLivePtyProvider = "";
  agentLivePtyId = "";
  agentSendMode = "direct";
  agentRunning = false;
  agentRunError = "";
  agentEvents = [];
  agentStartOffset = 0;
  agentNextOffset = 0;
  agentHasOlder = false;
  activeAgentPollToken = 0;
  agentStickBottom = true;
  agentOptimisticText = "";
  agentOptimisticSentAt = 0;
  resetAgentLoadOlderButton();
  if (agentJumpBottomButton) agentJumpBottomButton.hidden = true;
  updateAgentProviderButtons();
  updateAgentRouteControls();
}

function setAgentStatusText(text) {
  if (agentStatus) agentStatus.textContent = text;
}

function updateAgentJumpButton() {
  if (!agentJumpBottomButton || !agentMessages) return;
  const dist = agentMessages.scrollHeight - agentMessages.scrollTop - agentMessages.clientHeight;
  agentStickBottom = dist <= 88;
  agentJumpBottomButton.hidden = agentStickBottom || agentEvents.length === 0;
}

function scrollAgentToBottom() {
  if (!agentMessages) return;
  agentMessages.scrollTop = agentMessages.scrollHeight;
  agentStickBottom = true;
  if (agentJumpBottomButton) agentJumpBottomButton.hidden = true;
}

function formatAgentTime(iso) {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

function formatAgentSessionLabel(session) {
  const ws = session.workspace ? session.workspace.replace(/\/+$/, "").split("/").pop() : "";
  const prompt = (session.last_prompt || "").trim();
  const shortPrompt = prompt.length > 44 ? `${prompt.slice(0, 44)}…` : prompt;
  if (ws && shortPrompt) return `[${ws}] ${shortPrompt}`;
  if (ws) return `[${ws}] ${session.conversation_id.slice(0, 8)}`;
  return shortPrompt || session.conversation_id.slice(0, 12);
}

function appendInlineFormattedText(parent, text) {
  const pattern = /(\[[^\]\n]+\]\(file:\/\/[^)\s]+\)|`[^`\n]+`|\*\*[^*\n]+\*\*)/g;
  let lastIndex = 0;
  let match = pattern.exec(text);
  while (match !== null) {
    if (match.index > lastIndex) {
      parent.appendChild(document.createTextNode(text.slice(lastIndex, match.index)));
    }
    const token = match[0];
    if (token.startsWith("[") && token.includes("](file://")) {
      const closeBracket = token.indexOf("](");
      const label = token.slice(1, closeBracket);
      const url = token.slice(closeBracket + 2, -1);
      const span = document.createElement("span");
      span.className = "ag-file-ref";
      span.textContent = label;
      span.title = url;
      parent.appendChild(span);
    } else if (token.startsWith("`") && token.endsWith("`")) {
      const code = document.createElement("code");
      code.textContent = token.slice(1, -1);
      parent.appendChild(code);
    } else if (token.startsWith("**") && token.endsWith("**")) {
      const strong = document.createElement("strong");
      appendInlineFormattedText(strong, token.slice(2, -2));
      parent.appendChild(strong);
    } else {
      parent.appendChild(document.createTextNode(token));
    }
    lastIndex = match.index + token.length;
    match = pattern.exec(text);
  }
  if (lastIndex < text.length) {
    parent.appendChild(document.createTextNode(text.slice(lastIndex)));
  }
}

function renderMarkdownLite(text) {
  const root = document.createElement("div");
  root.className = "ag-md";
  const lines = String(text || "").replace(/\r\n/g, "\n").split("\n");
  let idx = 0;
  while (idx < lines.length) {
    const line = lines[idx];
    if (line.trim().startsWith("```")) {
      const lang = line.trim().slice(3).trim();
      const codeLines = [];
      idx += 1;
      while (idx < lines.length && !lines[idx].trim().startsWith("```")) {
        codeLines.push(lines[idx]);
        idx += 1;
      }
      if (idx < lines.length) idx += 1;
      const codeBody = codeLines.join("\n");
      const wrap = document.createElement("div");
      wrap.className = "ag-code-wrap";
      const head = document.createElement("div");
      head.className = "ag-code-head";
      const label = document.createElement("span");
      label.textContent = lang || "code";
      const copyBtn = document.createElement("button");
      copyBtn.type = "button";
      copyBtn.textContent = "复制";
      copyBtn.addEventListener("click", async () => {
        const ok = await copyTextToClipboard(codeBody);
        copyBtn.textContent = ok ? "已复制" : "失败";
        setTimeout(() => {
          copyBtn.textContent = "复制";
        }, 1200);
      });
      head.append(label, copyBtn);
      const pre = document.createElement("pre");
      pre.className = "ag-code-pre";
      pre.textContent = codeBody;
      wrap.append(head, pre);
      root.appendChild(wrap);
      continue;
    }
    const headingMatch = /^(#{1,4})\s+(.+)$/.exec(line.trim());
    if (headingMatch) {
      const h = document.createElement(headingMatch[1].length <= 2 ? "h3" : "h4");
      appendInlineFormattedText(h, headingMatch[2]);
      root.appendChild(h);
      idx += 1;
      continue;
    }
    if (/^\s*[-*]\s+/.test(line)) {
      const ul = document.createElement("ul");
      while (idx < lines.length && /^\s*[-*]\s+/.test(lines[idx])) {
        const li = document.createElement("li");
        appendInlineFormattedText(li, lines[idx].replace(/^\s*[-*]\s+/, ""));
        ul.appendChild(li);
        idx += 1;
      }
      root.appendChild(ul);
      continue;
    }
    if (!line.trim()) {
      idx += 1;
      continue;
    }
    const paraLines = [];
    while (
      idx < lines.length
      && lines[idx].trim()
      && !lines[idx].trim().startsWith("```")
      && !/^(#{1,4})\s+/.test(lines[idx].trim())
      && !/^\s*[-*]\s+/.test(lines[idx])
    ) {
      paraLines.push(lines[idx]);
      idx += 1;
    }
    const p = document.createElement("p");
    appendInlineFormattedText(p, paraLines.join("\n"));
    root.appendChild(p);
  }
  return root;
}

function buildAgentToolGroupNode(groupEvents, openKeys) {
  const details = document.createElement("details");
  details.className = "ag-details";
  const detailKey = `tool-group:${groupEvents[0] ? groupEvents[0].step_index : 0}`;
  details.dataset.agKey = detailKey;
  if (openKeys && openKeys.has(detailKey)) {
    details.open = true;
  }
  const summary = document.createElement("summary");
  const names = [];
  let hasError = false;
  for (const ev of groupEvents) {
    if (ev.error || ev.status === "ERROR") hasError = true;
    if (Array.isArray(ev.tool_calls)) {
      for (const call of ev.tool_calls) {
        if (call.name && !names.includes(call.name)) names.push(call.name);
      }
    }
  }
  const previewNames = names.slice(0, 3).join(" · ");
  const extraCount = names.length > 3 ? ` 等 ${names.length} 类` : "";
  const errTag = hasError ? "（含错误）" : "";
  summary.textContent = previewNames
    ? `⚙ 工具调用（${groupEvents.length} 步）· ${previewNames}${extraCount}${errTag}`
    : `⚙ 执行过程（${groupEvents.length} 步）${errTag}`;
  details.appendChild(summary);

  const body = document.createElement("div");
  body.className = "ag-details-body";
  for (const ev of groupEvents) {
    const item = document.createElement("div");
    item.className = "ag-tool-item";
    if (ev.kind === "assistant") {
      if (ev.thinking) {
        const th = document.createElement("div");
        th.style.color = "#8c96ac";
        th.style.marginBottom = "4px";
        th.textContent = `思考：${ev.thinking}`;
        item.appendChild(th);
      }
      for (const call of ev.tool_calls || []) {
        const line = document.createElement("div");
        const nm = document.createElement("span");
        nm.className = "ag-tool-name";
        nm.textContent = call.name;
        line.appendChild(nm);
        if (call.summary) {
          line.appendChild(document.createTextNode(`  ${call.summary}`));
        }
        item.appendChild(line);
      }
    } else if (ev.kind === "tool_result") {
      if (ev.content) {
        const pre = document.createElement("pre");
        pre.className = "ag-tool-out";
        pre.textContent = ev.content;
        item.appendChild(pre);
      }
    } else if (ev.kind === "system") {
      const sys = document.createElement("div");
      sys.textContent = `[系统通知] ${ev.content}`;
      item.appendChild(sys);
    }
    if (ev.error) {
      const errEl = document.createElement("div");
      errEl.className = "ag-error";
      errEl.textContent = ev.error;
      item.appendChild(errEl);
    }
    body.appendChild(item);
  }
  details.appendChild(body);
  return details;
}

function isCollapsibleToolStep(ev) {
  if (!ev) return false;
  if (ev.kind === "tool_result" || ev.kind === "system") return true;
  if (ev.kind === "assistant" && !ev.content) return true;
  return false;
}

function hasActiveAgentSelection() {
  if (!agentMessages || typeof window.getSelection !== "function") return false;
  const sel = window.getSelection();
  if (!sel || sel.isCollapsed || !sel.rangeCount) return false;
  const range = sel.getRangeAt(0);
  return agentMessages.contains(range.commonAncestorContainer);
}

function renderAgentMessages(forceBottom = false, preserveAnchor = null) {
  if (!agentMessages) return;
  if (!forceBottom && !preserveAnchor && hasActiveAgentSelection()) {
    agentPendingRender = true;
    return;
  }
  agentPendingRender = false;
  const openKeys = new Set();
  for (const el of agentMessages.querySelectorAll("details[data-ag-key][open]")) {
    if (el.dataset.agKey) openKeys.add(el.dataset.agKey);
  }
  const shouldStick = forceBottom || (!preserveAnchor && agentStickBottom);
  const frag = document.createDocumentFragment();

  if (agentEvents.length === 0 && !agentOptimisticText) {
    const empty = document.createElement("div");
    empty.className = "ag-empty";
    const pLabel = agentProviderLabel();
    empty.textContent = agentConversationId
      ? `当前 ${pLabel} 会话暂无可展示的对话步骤，发一条消息或等待回复即可自动同步。`
      : `当前主机未检测到 ${pLabel} 会话记录，可切换顶部其他 Agent（Agy / Claude / Codex / Grok）。`;
    frag.appendChild(empty);
  } else {
    let idx = 0;
    while (idx < agentEvents.length) {
      const ev = agentEvents[idx];
      if (isCollapsibleToolStep(ev)) {
        const group = [];
        while (idx < agentEvents.length && isCollapsibleToolStep(agentEvents[idx])) {
          group.push(agentEvents[idx]);
          idx += 1;
        }
        frag.appendChild(buildAgentToolGroupNode(group, openKeys));
        continue;
      }
      if (ev.kind === "checkpoint") {
        const div = document.createElement("div");
        div.className = "ag-checkpoint";
        div.textContent = `—— ${ev.content || "上下文已压缩"} ——`;
        frag.appendChild(div);
        idx += 1;
        continue;
      }
      if (ev.kind === "user") {
        const row = document.createElement("div");
        row.className = "ag-row ag-row-user";
        const bubble = document.createElement("div");
        bubble.className = "ag-bubble-user";
        bubble.textContent = ev.content;
        row.appendChild(bubble);
        const ts = formatAgentTime(ev.created_at);
        if (ts) {
          const meta = document.createElement("div");
          meta.className = "ag-meta";
          meta.textContent = ts;
          row.appendChild(meta);
        }
        frag.appendChild(row);
        idx += 1;
        continue;
      }
      if (ev.kind === "assistant") {
        const row = document.createElement("div");
        row.className = "ag-row ag-row-assistant";
        const card = document.createElement("div");
        card.className = "ag-card-assistant";
        if (ev.thinking) {
          const details = document.createElement("details");
          details.className = "ag-details";
          const thinkKey = `thinking:${ev.step_index}`;
          details.dataset.agKey = thinkKey;
          if (openKeys.has(thinkKey)) details.open = true;
          const sum = document.createElement("summary");
          sum.textContent = "💭 思考过程（点击展开）";
          const body = document.createElement("div");
          body.className = "ag-details-body";
          body.textContent = ev.thinking;
          details.append(sum, body);
          card.appendChild(details);
        }
        if (ev.content) {
          card.appendChild(renderMarkdownLite(ev.content));
        }
        if (Array.isArray(ev.tool_calls) && ev.tool_calls.length > 0) {
          const details = document.createElement("details");
          details.className = "ag-details";
          const callsKey = `tool-calls:${ev.step_index}`;
          details.dataset.agKey = callsKey;
          if (openKeys.has(callsKey)) details.open = true;
          const sum = document.createElement("summary");
          sum.textContent = `⚙ 发起工具调用（${ev.tool_calls.length} 项）`;
          const body = document.createElement("div");
          body.className = "ag-details-body";
          for (const call of ev.tool_calls) {
            const line = document.createElement("div");
            const nm = document.createElement("span");
            nm.className = "ag-tool-name";
            nm.textContent = call.name;
            line.appendChild(nm);
            if (call.summary) line.appendChild(document.createTextNode(`  ${call.summary}`));
            body.appendChild(line);
          }
          details.append(sum, body);
          card.appendChild(details);
        }
        if (ev.error) {
          const errEl = document.createElement("div");
          errEl.className = "ag-error";
          errEl.textContent = ev.error;
          card.appendChild(errEl);
        }
        row.appendChild(card);
        const metaParts = [];
        if (ev.model) metaParts.push(ev.model);
        const ts = formatAgentTime(ev.created_at);
        if (ts) metaParts.push(ts);
        if (metaParts.length > 0) {
          const meta = document.createElement("div");
          meta.className = "ag-meta";
          meta.textContent = metaParts.join(" · ");
          row.appendChild(meta);
        }
        frag.appendChild(row);
        idx += 1;
        continue;
      }
      idx += 1;
    }
  }

  if (agentOptimisticText) {
    const row = document.createElement("div");
    row.className = "ag-row ag-row-user";
    const bubble = document.createElement("div");
    bubble.className = "ag-bubble-user ag-bubble-optimistic";
    bubble.textContent = agentOptimisticText;
    const meta = document.createElement("div");
    meta.className = "ag-meta";
    const pLabel = agentProviderLabel();
    meta.textContent = agentSendMode === "direct"
      ? `已直连提交给 ${pLabel} 会话，等待写入记录…`
      : `已发送到当前终端，等待 ${pLabel} 写入会话…`;
    row.append(bubble, meta);
    frag.appendChild(row);
  }

  agentMessages.replaceChildren(frag);
  if (preserveAnchor) {
    const delta = agentMessages.scrollHeight - preserveAnchor.prevHeight;
    agentMessages.scrollTop = Math.max(0, preserveAnchor.prevTop + delta);
    updateAgentJumpButton();
  } else if (shouldStick) {
    scrollAgentToBottom();
  } else {
    updateAgentJumpButton();
  }
}

function mergeAgentEvents(existing, incoming, prepend = false) {
  const byStep = new Map();
  const ordered = prepend ? [...incoming, ...existing] : [...existing, ...incoming];
  for (const ev of ordered) {
    byStep.set(ev.step_index, ev);
  }
  return Array.from(byStep.values()).sort((a, b) => a.step_index - b.step_index);
}

function updateAgentSessionSelectOptions() {
  if (!agentSessionSelect) return;
  agentSessionSelect.replaceChildren();
  if (agentSessions.length === 0) {
    const opt = document.createElement("option");
    opt.value = "";
    opt.textContent = `未发现 ${agentProviderLabel()} 会话`;
    agentSessionSelect.appendChild(opt);
    return;
  }
  for (const session of agentSessions) {
    const opt = document.createElement("option");
    opt.value = session.conversation_id;
    opt.textContent = formatAgentSessionLabel(session);
    if (session.conversation_id === agentConversationId) {
      opt.selected = true;
    }
    agentSessionSelect.appendChild(opt);
  }
}

function buildAgentQueryParams(extra = {}) {
  const params = new URLSearchParams();
  if (currentPane) params.set("pane_id", currentPane);
  for (const [k, v] of Object.entries(extra)) {
    if (v !== null && v !== undefined && v !== "") {
      params.set(k, String(v));
    }
  }
  return params.toString();
}

function scheduleAgentPoll(delayMs = null) {
  clearAgentPollTimer();
  if (!agentViewActive || document.hidden || !currentTab || !agentConversationId) return;
  let wait;
  if (delayMs !== null) {
    wait = delayMs;
  } else if (agentRunning) {
    wait = AGENT_POLL_RUNNING_MS;
  } else {
    wait = AGENT_POLL_INTERVAL_MS;
  }
  const reqGen = agentReqGen;
  agentPollTimer = setTimeout(() => {
    agentPollTimer = null;
    if (reqGen !== agentReqGen) return;
    pollAgentTranscriptOnce()
      .catch(() => {})
      .finally(() => {
        if (reqGen === agentReqGen) scheduleAgentPoll();
      });
  }, wait);
}

async function loadAgentSessions(preserveSelection = false) {
  if (!currentTab) {
    setAgentStatusText("请先选择一个本地或 SSH 终端标签");
    return;
  }
  const reqGen = ++agentReqGen;
  clearAgentPollTimer();
  activeAgentPollToken = 0;
  resetAgentLoadOlderButton();
  updateAgentProviderButtons();
  setAgentStatusText(`正在读取 ${agentProviderLabel()} 会话列表…`);
  try {
    const qs = buildAgentQueryParams({ provider: agentProvider });
    const url = `/api/v1/tabs/${encodeURIComponent(currentTab)}/agy/sessions${qs ? `?${qs}` : ""}`;
    const data = await api(url);
    if (reqGen !== agentReqGen || !agentViewActive) return;
    const detectedLive = data.live_pty_provider || "";
    if (!agentProviderPinned && detectedLive && detectedLive !== agentProvider && AGENT_PROVIDER_LABELS[detectedLive]) {
      agentProvider = detectedLive;
      agentProviderPinned = true;
      updateAgentProviderButtons();
      loadAgentSessions(false).catch(() => {});
      loadAgentCommands(true).catch(() => {});
      return;
    }
    agentHostKind = data.host_kind || "";
    agentLivePtyProvider = detectedLive;
    agentLivePtyId = data.live_pty_conversation_id || "";
    agentSessions = Array.isArray(data.sessions) ? data.sessions : [];
    const stillExists = preserveSelection
      && agentConversationId
      && agentSessions.some((s) => s.conversation_id === agentConversationId);
    if (!stillExists) {
      agentConversationId = data.recommended_id || (agentSessions[0] ? agentSessions[0].conversation_id : "");
    }
    chooseDefaultAgentSendMode();
    updateAgentSessionSelectOptions();
    if (!agentConversationId) {
      agentEvents = [];
      renderAgentMessages(true);
      const hostLabel = agentHostKind === "ssh" ? "远端 SSH 主机" : "本机";
      setAgentStatusText(`${hostLabel}未找到 ${agentProviderLabel()} 会话记录`);
      return;
    }
    await loadAgentTranscriptInitial(reqGen);
  } catch (error) {
    if (reqGen !== agentReqGen || !agentViewActive) return;
    setAgentStatusText(`读取 ${agentProviderLabel()} 会话失败：${error.message}`);
    renderAgentMessages(true);
  }
}

async function loadAgentTranscriptInitial(expectedGen) {
  if (!currentTab || !agentConversationId) return;
  clearAgentPollTimer();
  activeAgentPollToken = 0;
  resetAgentLoadOlderButton();
  const reqGen = expectedGen ?? ++agentReqGen;
  setAgentStatusText(`正在加载 ${agentProviderLabel()} 最近对话…`);
  try {
    const selected = selectedAgentSession();
    const qs = buildAgentQueryParams({
      provider: agentProvider,
      conversation_id: agentConversationId,
      source_hint: selected && selected.source_hint ? selected.source_hint : null,
    });
    const data = await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/agy/transcript?${qs}`);
    if (reqGen !== agentReqGen || !agentViewActive) return;
    agentStartOffset = Number(data.start_offset) || 0;
    agentNextOffset = Number(data.next_offset) || 0;
    agentHasOlder = Boolean(data.has_older);
    agentRunning = Boolean(data.running);
    agentRunError = data.run_error || "";
    agentEvents = Array.isArray(data.events) ? data.events : [];
    if (agentLoadOlderButton) agentLoadOlderButton.hidden = !agentHasOlder;
    updateAgentRouteControls();
    renderAgentMessages(true);
    updateAgentSyncedStatus();
    scheduleAgentPoll();
  } catch (error) {
    if (reqGen !== agentReqGen || !agentViewActive) return;
    setAgentStatusText(`加载对话失败：${error.message}`);
  }
}

function updateAgentSyncedStatus() {
  const hostLabel = agentHostKind === "ssh" ? "SSH 远端" : "本机";
  const selected = selectedAgentSession();
  const ws = selected && selected.workspace ? selected.workspace : agentConversationId.slice(0, 8);
  const modeTag = agentSendMode === "direct" ? "⚡ 后台直连" : "🔗 联动终端";
  const now = formatAgentTime(new Date().toISOString());
  setAgentStatusText(`${hostLabel} · ${agentProviderLabel()} · ${modeTag} · ${ws} · ${now}`);
}

async function pollAgentTranscriptOnce() {
  if (!agentViewActive || document.hidden || !currentTab || !agentConversationId) return;
  if (activeAgentPollToken !== 0) return;
  const pollToken = ++nextAgentPollToken;
  activeAgentPollToken = pollToken;
  const reqGen = agentReqGen;
  try {
    const selected = selectedAgentSession();
    const qs = buildAgentQueryParams({
      provider: agentProvider,
      conversation_id: agentConversationId,
      source_hint: selected && selected.source_hint ? selected.source_hint : null,
      since_offset: agentNextOffset,
    });
    const data = await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/agy/transcript?${qs}`);
    if (reqGen !== agentReqGen || !agentViewActive) return;
    agentRunning = Boolean(data.running);
    agentRunError = data.run_error || "";
    updateAgentRouteControls();
    const incoming = Array.isArray(data.events) ? data.events : [];
    if (data.reset) {
      agentStartOffset = Number(data.start_offset) || 0;
      agentNextOffset = Number(data.next_offset) || 0;
      agentHasOlder = Boolean(data.has_older);
      agentEvents = incoming;
      if (agentLoadOlderButton) agentLoadOlderButton.hidden = !agentHasOlder;
      renderAgentMessages(true);
    } else {
      const nextOffset = Number(data.next_offset);
      if (Number.isFinite(nextOffset) && nextOffset > agentNextOffset) {
        agentNextOffset = nextOffset;
      }
      if (incoming.length > 0) {
        agentEvents = mergeAgentEvents(agentEvents, incoming, false);
        if (agentOptimisticText && incoming.some((ev) => ev.kind === "user")) {
          agentOptimisticText = "";
          agentOptimisticSentAt = 0;
        } else if (agentOptimisticText && !agentRunning && Date.now() - agentOptimisticSentAt > 15000) {
          agentOptimisticText = "";
          agentOptimisticSentAt = 0;
        }
        renderAgentMessages(false);
      } else if (agentOptimisticText && !agentRunning && Date.now() - agentOptimisticSentAt > 15000) {
        agentOptimisticText = "";
        agentOptimisticSentAt = 0;
        renderAgentMessages(false);
      }
    }
    updateAgentSyncedStatus();
  } catch (error) {
    if (reqGen !== agentReqGen || !agentViewActive) return;
    setAgentStatusText(`同步暂缓：${error.message}`);
  } finally {
    if (activeAgentPollToken === pollToken) {
      activeAgentPollToken = 0;
    }
  }
}

async function sendAgentDirectPrompt(promptText) {
  if (!currentTab || !agentConversationId) {
    setStatus(`请先选择一个 ${agentProviderLabel()} 会话`);
    return;
  }
  const reqGen = agentReqGen;
  const selected = selectedAgentSession();
  agentRunError = "";
  agentRunning = true;
  agentOptimisticText = promptText;
  agentOptimisticSentAt = Date.now();
  updateAgentRouteControls();
  renderAgentMessages(true);
  try {
    await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/agy/send`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        pane_id: currentPane || null,
        provider: agentProvider,
        conversation_id: agentConversationId,
        workspace: selected && selected.workspace ? selected.workspace : null,
        prompt: promptText,
      }),
    });
    if (reqGen !== agentReqGen) return;
    updateAgentSyncedStatus();
    scheduleAgentPoll(450);
  } catch (error) {
    if (reqGen !== agentReqGen) return;
    // 409 Conflict 表示远端该会话正在执行上一条任务，必须保留 running=true 与「停止」按钮。
    if (!error || error.status !== 409) {
      agentRunning = false;
    }
    agentRunError = (error && error.message) ? error.message : "发送失败";
    agentOptimisticText = "";
    agentOptimisticSentAt = 0;
    if (promptInput && !promptInput.value) {
      promptInput.value = promptText;
      autoResizePrompt();
    }
    updateAgentRouteControls();
    renderAgentMessages(false);
    if (error && error.status === 409) {
      scheduleAgentPoll(400);
    }
  }
}

async function cancelAgentDirectRun() {
  if (!currentTab || !agentConversationId) return;
  try {
    await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/agy/cancel`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        provider: agentProvider,
        conversation_id: agentConversationId,
      }),
    });
    setStatus(`已发送停止信号给后台 ${agentProviderLabel()} 任务`);
    scheduleAgentPoll(300);
  } catch (error) {
    setStatus(`停止失败：${error.message}`);
  }
}

function handleAgentDirectKey(seq) {
  if (seq === "\u001b" || seq === "\u0003") {
    if (agentRunning) {
      cancelAgentDirectRun();
    }
    return true;
  }
  if (!promptInput) return true;
  if (seq === "\r") {
    if (promptInput.value.trim()) {
      submitPrompt(true);
    }
    return true;
  }
  if (seq === "\u0015") {
    promptInput.value = "";
    autoResizePrompt();
    closeAgentSlashMenu();
    return true;
  }
  const len = promptInput.value.length;
  const pos = typeof promptInput.selectionStart === "number" ? promptInput.selectionStart : len;
  if (seq === "\u001b[D") {
    const next = Math.max(0, pos - 1);
    promptInput.focus();
    promptInput.setSelectionRange(next, next);
    return true;
  }
  if (seq === "\u001b[C") {
    const next = Math.min(len, pos + 1);
    promptInput.focus();
    promptInput.setSelectionRange(next, next);
    return true;
  }
  if (seq === "\u001b[H") {
    promptInput.focus();
    promptInput.setSelectionRange(0, 0);
    return true;
  }
  if (seq === "\u001b[F") {
    promptInput.focus();
    promptInput.setSelectionRange(len, len);
    return true;
  }
  if (seq === "\u001b[A" && agentMessages) {
    agentMessages.scrollTop = Math.max(0, agentMessages.scrollTop - 160);
    updateAgentJumpButton();
    return true;
  }
  if (seq === "\u001b[B" && agentMessages) {
    agentMessages.scrollTop = Math.min(agentMessages.scrollHeight, agentMessages.scrollTop + 160);
    updateAgentJumpButton();
    return true;
  }
  // 其他控制键在后台直连模式下不误发给底层 Shell 命令行
  return true;
}

async function loadOlderAgentTranscript() {
  if (!agentViewActive || !currentTab || !agentConversationId || !agentHasOlder || agentLoadingOlder) return;
  agentLoadingOlder = true;
  const reqGen = agentReqGen;
  if (agentLoadOlderButton) {
    agentLoadOlderButton.disabled = true;
    agentLoadOlderButton.textContent = "加载中…";
  }
  const prevAnchor = agentMessages
    ? { prevHeight: agentMessages.scrollHeight, prevTop: agentMessages.scrollTop }
    : null;
  try {
    const selected = selectedAgentSession();
    const qs = buildAgentQueryParams({
      provider: agentProvider,
      conversation_id: agentConversationId,
      source_hint: selected && selected.source_hint ? selected.source_hint : null,
      before_offset: agentStartOffset,
    });
    const data = await api(`/api/v1/tabs/${encodeURIComponent(currentTab)}/agy/transcript?${qs}`);
    if (reqGen !== agentReqGen || !agentViewActive) return;
    agentStartOffset = Number(data.start_offset) || 0;
    agentHasOlder = Boolean(data.has_older);
    const older = Array.isArray(data.events) ? data.events : [];
    if (older.length > 0) {
      agentEvents = mergeAgentEvents(agentEvents, older, true);
      renderAgentMessages(false, prevAnchor);
    }
  } catch (error) {
    if (reqGen === agentReqGen) setAgentStatusText(`加载更早对话失败：${error.message}`);
  } finally {
    if (reqGen === agentReqGen) {
      resetAgentLoadOlderButton();
    }
  }
}

function setAgentView(enabled) {
  const next = Boolean(enabled);
  if (agentViewActive === next) return;
  agentViewActive = next;
  document.body.classList.toggle("agent-view-active", next);
  if (agentView) agentView.hidden = !next;
  if (toggleAgentButton) {
    toggleAgentButton.classList.toggle("on", next);
    toggleAgentButton.setAttribute("aria-pressed", String(next));
  }
  if (next) {
    closeCopySheet();
    if (term && term.textarea && typeof term.textarea.blur === "function") {
      term.textarea.blur();
    }
    // 进入 Agy 原生对话视图时主动释放远端 PTY 尺寸接管，确保 PC 始终保持原宽。
    if (syncPtyEnabled) {
      setSyncPtyMode(false, false);
    }
    updateAgentRouteControls();
    loadAgentSessions(true).catch(() => {});
    loadAgentCommands(false).catch(() => {});
  } else {
    clearAgentPollTimer();
    closeAgentSlashMenu();
    agentReqGen += 1;
    agentCommandsReqGen += 1;
    activeAgentPollToken = 0;
    agentPendingRender = false;
    resetAgentLoadOlderButton();
    document.body.classList.remove("agent-direct-mode");
    if (promptInput) promptInput.placeholder = "输入指令或中文 Prompt…";
    if (readerMode) {
      renderReaderNow(true);
    } else if (term) {
      syncStageWidth();
      syncStageHeight();
      term.focus();
    }
  }
}

if (agentProvidersBar) {
  agentProvidersBar.addEventListener("click", (event) => {
    const btn = event.target.closest(".ag-provider-btn");
    if (!btn) return;
    const nextProvider = btn.dataset.provider;
    if (!nextProvider || nextProvider === agentProvider) return;
    agentProvider = nextProvider;
    agentProviderPinned = true;
    agentConversationId = "";
    agentSessions = [];
    agentEvents = [];
    agentStartOffset = 0;
    agentNextOffset = 0;
    agentHasOlder = false;
    activeAgentPollToken = 0;
    agentPendingRender = false;
    agentOptimisticText = "";
    agentRunning = false;
    agentRunError = "";
    agentCommands = [];
    agentCommandsLoadedKey = "";
    resetAgentLoadOlderButton();
    closeAgentSlashMenu();
    updateAgentProviderButtons();
    updateAgentRouteControls();
    renderAgentMessages(true);
    loadAgentSessions(false).catch(() => {});
    loadAgentCommands(true).catch(() => {});
  });
}

if (agentSlashCloseButton) {
  agentSlashCloseButton.addEventListener("click", () => {
    closeAgentSlashMenu(true);
  });
}

if (agentRouteModeButton) {
  agentRouteModeButton.addEventListener("click", () => {
    agentSendMode = agentSendMode === "direct" ? "pty" : "direct";
    updateAgentRouteControls();
    updateAgentSyncedStatus();
  });
}

if (agentStopButton) {
  agentStopButton.addEventListener("click", () => {
    cancelAgentDirectRun();
  });
}

if (toggleAgentButton) {
  toggleAgentButton.addEventListener("click", () => {
    setAgentView(!agentViewActive);
  });
}

if (agentExitButton) {
  agentExitButton.addEventListener("click", () => {
    setAgentView(false);
  });
}

if (agentRefreshButton) {
  agentRefreshButton.addEventListener("click", () => {
    loadAgentSessions(true).catch(() => {});
    loadAgentCommands(true).catch(() => {});
  });
}

if (agentLoadOlderButton) {
  agentLoadOlderButton.addEventListener("click", () => {
    loadOlderAgentTranscript().catch(() => {});
  });
}

if (agentSessionSelect) {
  agentSessionSelect.addEventListener("change", () => {
    const nextId = agentSessionSelect.value;
    if (!nextId || nextId === agentConversationId) return;
    agentConversationId = nextId;
    agentEvents = [];
    agentStartOffset = 0;
    agentNextOffset = 0;
    agentHasOlder = false;
    activeAgentPollToken = 0;
    agentPendingRender = false;
    agentOptimisticText = "";
    agentRunning = false;
    agentRunError = "";
    resetAgentLoadOlderButton();
    chooseDefaultAgentSendMode();
    loadAgentTranscriptInitial().catch(() => {});
  });
}

document.addEventListener("selectionchange", () => {
  if (!agentPendingRender || !agentViewActive) return;
  if (!hasActiveAgentSelection()) {
    renderAgentMessages(false);
  }
});

if (agentMessages) {
  agentMessages.addEventListener("scroll", () => {
    updateAgentJumpButton();
  }, { passive: true });
}

if (agentJumpBottomButton) {
  agentJumpBottomButton.addEventListener("click", () => {
    scrollAgentToBottom();
  });
}

async function enter() {
  const info = await api("/meta");
  loginView.style.display = "none";
  appView.style.display = "grid";
  applyLayoutMode(detectLayoutMode(), true);
  renderInstances(info);
  await refreshTabs();
  await loadSaved();
  if (tabsTimer) clearInterval(tabsTimer);
  // 降低后台标签列表轮询频率（15s），避免触及 cpolar 免费版 40 连接/分钟限流；
  // 打开抽屉、新建/关闭标签或切回前台时会立即刷新。
  tabsTimer = setInterval(() => {
    if (document.hidden) return;
    refreshTabs().catch((error) => {
      if (error.status !== 401) setStatus(error.message);
    });
  }, 15000);
  pinVisibleArea();
}

applyLayoutMode(detectLayoutMode(), true);

enter().catch(() => {
  loginView.style.display = "grid";
  refreshAuthConfig();
});
