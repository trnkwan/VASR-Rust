const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const opener = window.__TAURI__.opener;

const TABS = ["display", "tuning", "color", "instalock", "mods", "update"];
const MUSIC_MODES = [
  { value: "ingame", label: "INGAME" },
  { value: "popup", label: "POPUP 5S" },
  { value: "always", label: "ALWAYS" },
];
const MUSIC_CORNERS = [
  { value: "top-right", label: "TOP-RIGHT" },
  { value: "top-left", label: "TOP-LEFT" },
  { value: "bottom-left", label: "BOTTOM-LEFT" },
  { value: "bottom-right", label: "BOTTOM-RIGHT" },
];
const BG_FITS = [
  { value: "cover", label: "COVER" },
  { value: "contain", label: "CONTAIN" },
  { value: "fill", label: "STRETCH" },
];
const BG_POSITIONS = [
  { value: "center", label: "CENTER" },
  { value: "top", label: "TOP" },
  { value: "bottom", label: "BOTTOM" },
  { value: "left", label: "LEFT" },
  { value: "right", label: "RIGHT" },
];
const MODIFIER_CODES = new Set([
  "ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight",
  "AltLeft", "AltRight", "MetaLeft", "MetaRight",
]);

let currentConfig = null;
let resolutionModes = [];
let latestReleaseUrl = "https://github.com/trnkwan/VASR-Rust/releases/latest";
let agentList = [];
let selectedAgent = null;
let instalockRunning = false;
let instalockDelay = 3;
let currentSat = 100;
let colorFocusOnly = true;
let liveDisplayRes = "";
let liveGameState = "OFFLINE";

let supportedLocales = [];
let voiceLocales = [];
let selectedTextLocale = "en_US";
let selectedVoiceLocale = "ja_JP";

let activePopoverKey = null;
let windowActive = !document.hidden;
let windowHidden = document.hidden;
let agentsLoaded = false;
let activeBgUrl = "";
let activeBgKind = "none"; // "none" | "video" | "animated_img" | "static_img"
let workshopItems = [];
let workshopFiltered = [];
let workshopRendered = 0;
let workshopFilter = "ALL";
const WS_BATCH_SIZE = 60;

const $ = (id) => document.getElementById(id);

function appendLog(level, text) {
  const box = $("log-output");
  const line = document.createElement("div");
  line.className = `log-line ${level}`;
  const time = new Date().toLocaleTimeString("vi-VN", { hour12: false });
  line.textContent = `[${time}] ${text}`;
  box.appendChild(line);
  while (box.childElementCount > 200) {
    box.firstElementChild.remove();
  }
  box.scrollTop = box.scrollHeight;
  $("cli-preview").textContent = text;
}

function showToast(message, isError = false) {
  const container = $("toast-container");
  const el = document.createElement("div");
  el.className = `toast${isError ? " err" : ""}`;
  el.textContent = message;
  container.appendChild(el);
  setTimeout(() => el.remove(), 2600);
}

function setProgress(active) {
  $("sync-progress").classList.toggle("hidden", !active);
}

function setToggleLabel(id, isOn) {
  const el = $(id);
  if (!el) return;
  el.textContent = isOn ? "ON" : "OFF";
  el.classList.toggle("on", Boolean(isOn));
}

function switchTab(tabName, focusTabBtn = false) {
  if (!TABS.includes(tabName)) return;
  closePopover();
  document.querySelectorAll(".tab-btn").forEach((b) => {
    const active = b.dataset.tab === tabName;
    b.classList.toggle("active", active);
    b.setAttribute("aria-selected", active ? "true" : "false");
    if (active && focusTabBtn) b.focus();
  });
  document.querySelectorAll(".tab-panel").forEach((s) => {
    s.classList.toggle("active", s.id === `tab-${tabName}`);
  });
  if (tabName === "instalock" && !agentsLoaded) {
    agentsLoaded = true;
    loadAgentsUI();
  }
}

function updateMonitorVisualizer() {
  const resStr = liveDisplayRes || (currentConfig && currentConfig.MATCH_RES) || "1920x1080";
  const parts = String(resStr).toLowerCase().split("x").map((n) => parseInt(n, 10));
  const w = parts[0] || 1920;
  const h = parts[1] || 1080;
  const ratio = w / h;
  const isStretched = ratio < 1.65;

  const bezel = $("mon-bezel");
  bezel.classList.toggle("stretched", isStretched);
  bezel.style.aspectRatio = isStretched ? "4 / 3" : "16 / 9";

  $("viz-ratio").textContent = isStretched ? "4:3 STRETCHED" : "16:9 NATIVE";
  $("viz-ratio").style.color = isStretched ? "var(--amber)" : "var(--green)";
  $("viz-res").textContent = resStr.toUpperCase();
  $("viz-stretch").textContent = isStretched ? "←── STRETCHED ──→" : "────────────────";
  $("viz-state").textContent = `STATE: ${liveGameState}`;

  if (currentConfig) {
    $("viz-match").textContent = currentConfig.MATCH_RES;
    $("viz-lobby").textContent = currentConfig.LOBBY_RES;
    $("viz-native").textContent = currentConfig.NATIVE_DESKTOP;
  }
}

function updateSaturationUI(pct) {
  currentSat = Math.max(100, Math.min(200, Number(pct) || 100));
  $("val-sat").textContent = `${currentSat}%`;
  $("meter-pct").textContent = `${currentSat}%`;
  $("meter-state").textContent = currentSat <= 100 ? "STATUS: OFF (NATIVE)" : "STATUS: ACTIVE";
  $("meter-state").style.color = currentSat <= 100 ? "var(--muted)" : "var(--green)";
  const filled = Math.round(((currentSat - 100) / 100) * 20);
  $("meter-bar").textContent = `[${"█".repeat(filled)}${"░".repeat(20 - filled)}]`;
  setToggleLabel("val-color-focus", colorFocusOnly);
}

function syncConfigControls(cfg) {
  if (!cfg) return;
  document.body.classList.toggle("no-anim", !cfg.animations);
  $("val-match").textContent = cfg.MATCH_RES;
  $("val-lobby").textContent = cfg.LOBBY_RES;
  $("val-native").textContent = cfg.NATIVE_DESKTOP;

  setToggleLabel("val-watcher", cfg.log_watcher);
  setToggleLabel("val-anim", cfg.animations);
  setToggleLabel("val-music-ov", cfg.music_overlay !== false);
  setToggleLabel("val-prio", cfg.cpu_prio);
  setToggleLabel("val-aff", cfg.cpu_affinity);
  setToggleLabel("val-auto-vng", Boolean(cfg.auto_vng_bypass));

  const modeObj = MUSIC_MODES.find((m) => m.value === (cfg.music_mode || "ingame")) || MUSIC_MODES[0];
  $("val-music-mode").textContent = modeObj.label;

  const cornerObj = MUSIC_CORNERS.find((c) => c.value === (cfg.music_corner || "top-right")) || MUSIC_CORNERS[0];
  $("val-music-corner").textContent = cornerObj.label;

  const syncHotkey = (id, val) => {
    const el = $(id);
    if (el && !el.classList.contains("recording")) el.value = val;
  };
  syncHotkey("inp-hotkey", cfg.hotkey || "F9");
  syncHotkey("inp-ytm-hotkey", cfg.ytm_hotkey || "Ctrl+Shift+M");

  if (document.activeElement !== $("inp-paks-dir") && cfg.valorant_paks_dir) {
    $("inp-paks-dir").value = cfg.valorant_paks_dir;
  }

  updateMonitorVisualizer();
  updateTuningPreview(cfg);
  applyBackground(cfg);
}

function getBgFileName(path) {
  if (!path) return "NONE";
  const parts = String(path).split(/[\\/]/);
  return (parts[parts.length - 1] || path).toUpperCase();
}

function applyBackground(cfg) {
  const layer = $("bg-layer");
  const vid = $("bg-video");
  const img = $("bg-image");
  const scrim = $("bg-scrim");
  if (!layer || !vid || !img || !scrim || !cfg) return;

  const rawPath = (cfg.bg_path || "").trim();
  const dim = Math.max(0, Math.min(95, Number(cfg.bg_dim ?? 75)));
  const blur = Math.max(0, Math.min(16, Number(cfg.bg_blur ?? 0)));
  const mono = Boolean(cfg.bg_mono);
  const fitObj = BG_FITS.find((f) => f.value === (cfg.bg_fit || "cover")) || BG_FITS[0];
  const posObj = BG_POSITIONS.find((p) => p.value === (cfg.bg_pos || "center")) || BG_POSITIONS[0];

  if ($("val-bg-fit")) $("val-bg-fit").textContent = fitObj.label;
  if ($("val-bg-pos")) $("val-bg-pos").textContent = posObj.label;
  if ($("val-bg-dim")) $("val-bg-dim").textContent = `${dim}%`;
  if ($("val-bg-blur")) $("val-bg-blur").textContent = `${blur}PX`;
  setToggleLabel("val-bg-mono", mono);
  if ($("viz-bg-file")) $("viz-bg-file").textContent = getBgFileName(rawPath);

  scrim.style.background = `rgba(0, 0, 0, ${dim / 100})`;
  const filters = [];
  if (blur > 0) filters.push(`blur(${blur}px)`);
  if (mono) filters.push("grayscale(1)");
  const filterCss = filters.length ? filters.join(" ") : "none";
  const scaleCss = (blur > 0 && fitObj.value !== "contain") ? "scale(1.04)" : "none";
  vid.style.objectFit = fitObj.value;
  vid.style.objectPosition = posObj.value;
  vid.style.filter = filterCss;
  vid.style.transform = scaleCss;
  img.style.objectFit = fitObj.value;
  img.style.objectPosition = posObj.value;
  img.style.filter = filterCss;
  img.style.transform = scaleCss;

  if (!rawPath) {
    document.body.classList.remove("has-bg");
    activeBgUrl = "";
    activeBgKind = "none";
    vid.pause();
    vid.removeAttribute("src");
    vid.load();
    vid.style.display = "none";
    img.removeAttribute("src");
    img.style.display = "none";
    layer.classList.add("hidden");
    return;
  }

  const ext = rawPath.split(".").pop().toLowerCase();
  const url = convertFileSrc(rawPath);
  const nextKind = (ext === "mp4" || ext === "webm")
    ? "video"
    : (ext === "gif" || ext === "webp")
      ? "animated_img"
      : "static_img";

  document.body.classList.add("has-bg");
  layer.classList.remove("hidden");
  if (url !== activeBgUrl || nextKind !== activeBgKind) {
    activeBgUrl = url;
    activeBgKind = nextKind;
    if (nextKind === "video") {
      img.removeAttribute("src");
      img.style.display = "none";
      vid.src = url;
      vid.style.display = "block";
    } else {
      vid.pause();
      vid.removeAttribute("src");
      vid.load();
      vid.style.display = "none";
      img.src = url;
      img.style.display = "block";
    }
  }
  updateBackgroundPlayback();
}

function updateBackgroundPlayback() {
  if (activeBgKind === "none" || !activeBgUrl) return;
  const shouldUnload = windowHidden || document.hidden || liveGameState === "INGAME";
  const shouldPlay = !shouldUnload && windowActive;
  const vid = $("bg-video");
  const img = $("bg-image");
  if (!vid || !img) return;

  if (activeBgKind === "video") {
    if (shouldUnload) {
      // Fully release 2K/4K video decoder & frame buffers while hidden in Tray or INGAME
      if (vid.getAttribute("src")) {
        vid.pause();
        vid.removeAttribute("src");
        vid.load();
      }
      vid.style.display = "none";
    } else {
      if (vid.getAttribute("src") !== activeBgUrl) {
        vid.src = activeBgUrl;
      }
      vid.style.display = "block";
      if (shouldPlay) {
        if (vid.paused) vid.play().catch(() => {});
      } else if (!vid.paused) {
        vid.pause();
      }
    }
  } else if (activeBgKind === "animated_img" || activeBgKind === "static_img") {
    if (shouldUnload) {
      img.style.display = "none";
      if (img.getAttribute("src")) img.removeAttribute("src");
    } else {
      if (img.getAttribute("src") !== activeBgUrl) img.src = activeBgUrl;
      img.style.display = "block";
    }
  }
}

function updateTuningPreview(cfg) {
  if (!cfg) return;
  const hudOn = cfg.music_overlay !== false;
  const corner = cfg.music_corner || "top-right";
  const modeObj = MUSIC_MODES.find((m) => m.value === (cfg.music_mode || "ingame")) || MUSIC_MODES[0];

  const screen = $("viz-hud-screen");
  const badge = $("viz-hud-badge");
  if (screen) screen.classList.toggle("off", !hudOn);
  if (badge) badge.className = `hud-badge pos-${corner}`;
  if ($("viz-hud-mode")) $("viz-hud-mode").textContent = hudOn ? `MODE: ${modeObj.label}` : "MUSIC HUD: OFF";

  if ($("viz-hk-main")) $("viz-hk-main").textContent = (cfg.hotkey || "F9").toUpperCase();
  if ($("viz-hk-ytm")) $("viz-hk-ytm").textContent = (cfg.ytm_hotkey || "Ctrl+Shift+M").toUpperCase();
  if ($("viz-cpu-prio")) {
    $("viz-cpu-prio").textContent = cfg.cpu_prio ? "HIGH" : "NORMAL";
    $("viz-cpu-prio").style.color = cfg.cpu_prio ? "var(--green)" : "var(--muted)";
  }
  if ($("viz-cpu-aff")) {
    $("viz-cpu-aff").textContent = cfg.cpu_affinity ? "ISOLATED (OS)" : "ALL CORES";
    $("viz-cpu-aff").style.color = cfg.cpu_affinity ? "var(--amber)" : "var(--muted)";
  }
  const c0 = $("viz-c0");
  if (c0) {
    c0.textContent = cfg.cpu_affinity ? "C0: WINDOWS" : "C0: SHARED";
    c0.classList.toggle("isolated", Boolean(cfg.cpu_affinity));
  }
}

async function persistConfig(patch) {
  const nextCfg = { ...currentConfig, ...patch };
  try {
    currentConfig = await invoke("update_config", { newCfg: nextCfg });
    syncConfigControls(currentConfig);
    showToast("Đã lưu cấu hình.");
  } catch (err) {
    syncConfigControls(currentConfig);
    appendLog("err", String(err));
    showToast(String(err), true);
  }
}

/* Popover selector for resolutions and locales */
function closePopover() {
  activePopoverKey = null;
  $("mode-popover").classList.add("hidden");
  $("mode-popover").innerHTML = "";
}

function getPopoverOptions(key) {
  if (key === "MATCH_RES" || key === "LOBBY_RES" || key === "NATIVE_DESKTOP") {
    const cur = currentConfig ? currentConfig[key] : "";
    const list = resolutionModes.includes(cur) || !cur ? resolutionModes : [cur, ...resolutionModes];
    return {
      current: cur,
      items: list.map((m) => ({ value: m, label: m })),
      onSelect: (val) => persistConfig({ [key]: val }),
    };
  }
  if (key === "text_locale") {
    return {
      current: selectedTextLocale,
      items: supportedLocales.map((x) => ({ value: x.code, label: x.label })),
      onSelect: (val) => {
        selectedTextLocale = val;
        $("val-text-locale").textContent = val;
      },
    };
  }
  if (key === "voice_locale") {
    return {
      current: selectedVoiceLocale,
      items: voiceLocales.map((x) => ({ value: x.code, label: x.label })),
      onSelect: (val) => {
        selectedVoiceLocale = val;
        $("val-voice-locale").textContent = val;
      },
    };
  }
  return null;
}

function openPopover(key, anchorEl) {
  if (activePopoverKey === key) {
    closePopover();
    return;
  }
  const spec = getPopoverOptions(key);
  if (!spec || !spec.items.length) return;

  activePopoverKey = key;
  const pop = $("mode-popover");
  pop.innerHTML = "";
  for (const item of spec.items) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `popover-item${item.value === spec.current ? " active" : ""}`;
    btn.textContent = item.label;
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      spec.onSelect(item.value);
      closePopover();
    });
    pop.appendChild(btn);
  }

  pop.classList.remove("hidden");
  const rect = anchorEl.getBoundingClientRect();
  const popW = Math.max(170, pop.offsetWidth);
  const left = Math.min(window.innerWidth - popW - 16, Math.max(16, rect.right - popW));
  const spaceBelow = window.innerHeight - rect.bottom - 36;
  const top = spaceBelow >= 140 ? rect.bottom + 4 : Math.max(12, rect.top - Math.min(240, pop.offsetHeight) - 4);
  pop.style.left = `${left}px`;
  pop.style.top = `${top}px`;

  const activeItem = pop.querySelector(".popover-item.active");
  if (activeItem) activeItem.scrollIntoView({ block: "nearest" });
}

/* Stepper & Toggle Handlers */
function cycleArray(arr, currentVal, dir) {
  if (!arr.length) return currentVal;
  const idx = arr.indexOf(currentVal);
  if (idx === -1) return arr[0];
  return arr[(idx + dir + arr.length) % arr.length];
}

function handleToggle(key) {
  if (key === "color_focus") {
    colorFocusOnly = !colorFocusOnly;
    setToggleLabel("val-color-focus", colorFocusOnly);
    applyColor(currentSat);
    return;
  }
  if (!currentConfig) return;
  const cur = key === "music_overlay" ? currentConfig.music_overlay !== false : Boolean(currentConfig[key]);
  persistConfig({ [key]: !cur });
}

function handleStep(key, dir) {
  if (key === "MATCH_RES" || key === "LOBBY_RES" || key === "NATIVE_DESKTOP") {
    if (!currentConfig || !resolutionModes.length) return;
    const list = resolutionModes.includes(currentConfig[key])
      ? resolutionModes
      : [currentConfig[key], ...resolutionModes];
    const next = cycleArray(list, currentConfig[key], dir);
    persistConfig({ [key]: next });
    return;
  }
  if (key === "music_mode") {
    const vals = MUSIC_MODES.map((m) => m.value);
    const next = cycleArray(vals, currentConfig?.music_mode || "ingame", dir);
    persistConfig({ music_mode: next });
    return;
  }
  if (key === "music_corner") {
    const vals = MUSIC_CORNERS.map((c) => c.value);
    const next = cycleArray(vals, currentConfig?.music_corner || "top-right", dir);
    persistConfig({ music_corner: next });
    return;
  }
  if (key === "saturation") {
    const next = Math.max(100, Math.min(200, currentSat + dir * 5));
    if (next !== currentSat) applyColor(next);
    return;
  }
  if (key === "il_delay") {
    instalockDelay = Math.max(0, Math.min(60, instalockDelay + dir));
    $("val-il-delay").textContent = String(instalockDelay);
    return;
  }
  if (key === "text_locale") {
    const codes = supportedLocales.map((x) => x.code);
    selectedTextLocale = cycleArray(codes, selectedTextLocale, dir);
    $("val-text-locale").textContent = selectedTextLocale;
    return;
  }
  if (key === "voice_locale") {
    const codes = voiceLocales.map((x) => x.code);
    selectedVoiceLocale = cycleArray(codes, selectedVoiceLocale, dir);
    $("val-voice-locale").textContent = selectedVoiceLocale;
    return;
  }
  if (key === "bg_fit") {
    const vals = BG_FITS.map((f) => f.value);
    const next = cycleArray(vals, currentConfig?.bg_fit || "cover", dir);
    persistConfig({ bg_fit: next });
    return;
  }
  if (key === "bg_pos") {
    const vals = BG_POSITIONS.map((p) => p.value);
    const next = cycleArray(vals, currentConfig?.bg_pos || "center", dir);
    persistConfig({ bg_pos: next });
    return;
  }
  if (key === "bg_dim") {
    const cur = Number(currentConfig?.bg_dim ?? 75);
    const next = Math.max(0, Math.min(95, cur + dir * 5));
    if (next !== cur) persistConfig({ bg_dim: next });
    return;
  }
  if (key === "bg_blur") {
    const cur = Number(currentConfig?.bg_blur ?? 0);
    const next = Math.max(0, Math.min(16, cur + dir * 2));
    if (next !== cur) persistConfig({ bg_blur: next });
    return;
  }
  // Toggle rows also respond to Left/Right arrows
  if (["log_watcher", "animations", "music_overlay", "cpu_prio", "cpu_affinity", "auto_vng_bypass", "color_focus", "bg_mono"].includes(key)) {
    handleToggle(key);
  }
}

/* Color Saturation */
async function applyColor(percent) {
  const pct = Math.max(100, Math.min(200, Number(percent) || 100));
  updateSaturationUI(pct);
  try {
    const st = await invoke("set_desktop_color", { percent: pct, focusOnly: colorFocusOnly });
    $("color-status-msg").textContent = st.message;
    showToast(st.message);
  } catch (err) {
    $("color-status-msg").textContent = String(err);
    showToast(String(err), true);
  }
}

/* Instalock */
function renderAgentGrid(filter = "") {
  const grid = $("agent-grid");
  const q = filter.trim().toLowerCase();
  const filtered = q ? agentList.filter((a) => a.name.toLowerCase().includes(q)) : agentList;
  $("il-count").textContent = `${filtered.length}/${agentList.length} AGENTS`;
  grid.innerHTML = "";
  for (const agent of filtered) {
    const card = document.createElement("div");
    card.className = `agent-key${selectedAgent && selectedAgent.uuid === agent.uuid ? " selected" : ""}`;
    const img = document.createElement("img");
    img.src = agent.icon_url;
    img.alt = agent.name;
    img.loading = "lazy";
    const label = document.createElement("span");
    label.textContent = agent.name.toUpperCase();
    card.append(img, label);
    card.addEventListener("click", () => {
      if (instalockRunning) return;
      selectedAgent = agent;
      $("il-target").textContent = agent.name.toUpperCase();
      renderAgentGrid($("il-search").value);
    });
    grid.appendChild(card);
  }
}

async function loadAgentsUI() {
  try {
    agentList = await invoke("get_agents");
    renderAgentGrid($("il-search").value);
  } catch (err) {
    appendLog("err", `Load agents failed: ${err}`);
  }
}

function updateInstalockUI(st) {
  instalockRunning = st.running;
  $("il-badge").textContent = st.countdown !== "--" ? `${st.stage} ${st.countdown}` : st.stage;
  $("il-status").textContent = st.message;
  const btn = $("btn-il-toggle");
  btn.textContent = st.running ? "[ DISARM ]" : "[ ARM INSTALOCK ]";
  btn.classList.toggle("danger", st.running);
}

/* Updates */
async function runGamePatchCheck() {
  setProgress(true);
  try {
    const info = await invoke("check_game_patch");
    $("upd-live").textContent = info.live_version;
    $("upd-local").textContent = info.local_version;
    $("upd-compat").textContent = info.log_markers_ok ? "COMPATIBLE" : "WARNING";
    $("upd-compat").style.color = info.log_markers_ok ? "var(--green)" : "var(--amber)";
    $("upd-game-msg").textContent = info.log_message;
    if (info.patch_mismatch || !info.log_markers_ok) {
      $("tab-btn-update").textContent = "UPDATE *";
    }
  } catch (err) {
    appendLog("err", String(err));
    showToast(String(err), true);
  } finally {
    setProgress(false);
  }
}

async function runAgentSync() {
  setProgress(true);
  try {
    const res = await invoke("sync_game_agents");
    const msg = `Đã đồng bộ ${res.total_agents} agents (${res.added_agents.length} mới).`;
    $("upd-game-msg").textContent = msg;
    showToast(msg);
    // Agents are lazy-loaded when the user first opens the INSTALOCK tab to save startup RAM.
  } catch (err) {
    appendLog("err", String(err));
    showToast(String(err), true);
  } finally {
    setProgress(false);
  }
}

async function runReleaseCheck() {
  setProgress(true);
  try {
    const rel = await invoke("check_tool_update");
    latestReleaseUrl = rel.html_url || latestReleaseUrl;
    $("upd-rel-latest").textContent = rel.latest_version;
    $("upd-rel-latest").style.color = rel.update_available ? "var(--amber)" : "var(--green)";
    $("upd-rel-notes").textContent = rel.notes || "Không có ghi chú phát hành.";
    if (rel.update_available) {
      $("tab-btn-update").textContent = "UPDATE *";
      showToast(`Có bản VASR mới: ${rel.latest_version}`);
    } else {
      showToast("Bạn đang dùng bản mới nhất.");
    }
  } catch (err) {
    appendLog("err", String(err));
    showToast(String(err), true);
  } finally {
    setProgress(false);
  }
}

/* Hotkey Recorder */
function codeToTauriKey(code) {
  if (/^Key[A-Z]$/.test(code)) return code.slice(3);
  if (/^Digit[0-9]$/.test(code)) return code.slice(5);
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) return code;
  const direct = [
    "Space", "Tab", "Enter", "Backspace", "Delete", "Insert",
    "Home", "End", "PageUp", "PageDown",
    "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight",
    "Backquote", "Minus", "Equal", "BracketLeft", "BracketRight",
    "Backslash", "Semicolon", "Quote", "Comma", "Period", "Slash",
    "PrintScreen", "Pause", "ScrollLock", "CapsLock", "NumLock",
    "Numpad0", "Numpad1", "Numpad2", "Numpad3", "Numpad4",
    "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9",
    "NumpadAdd", "NumpadSubtract", "NumpadMultiply", "NumpadDivide",
    "NumpadDecimal", "NumpadEnter",
  ];
  return direct.includes(code) ? code : null;
}

function eventToShortcut(e) {
  const mods = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.shiftKey) mods.push("Shift");
  if (e.altKey) mods.push("Alt");
  if (e.metaKey) mods.push("Super");
  if (MODIFIER_CODES.has(e.code)) {
    return { pending: true, preview: mods.length ? `${mods.join("+")}+...` : "PRESS KEYS..." };
  }
  const key = codeToTauriKey(e.code);
  if (!key) return { invalid: true };
  return { shortcut: [...mods, key].join("+") };
}

function bindHotkeyRecorder(inputId, configKey) {
  const input = $(inputId);
  let recording = false;

  const stopRecording = (resumeHotkeys = true) => {
    if (!recording) return;
    recording = false;
    input.classList.remove("recording");
    if (currentConfig) input.value = currentConfig[configKey] || "";
    if (resumeHotkeys) invoke("set_hotkeys_paused", { paused: false }).catch(() => {});
  };

  const startRecording = () => {
    if (recording) return;
    recording = true;
    input.classList.add("recording");
    input.value = "PRESS KEYS...";
    invoke("set_hotkeys_paused", { paused: true }).catch(() => {});
  };

  input.addEventListener("focus", startRecording);
  input.addEventListener("click", startRecording);
  input.addEventListener("blur", () => stopRecording(true));

  input.addEventListener("keydown", async (e) => {
    if (!recording) return;
    e.preventDefault();
    e.stopPropagation();
    if (e.code === "Escape") {
      stopRecording(true);
      input.blur();
      return;
    }
    const parsed = eventToShortcut(e);
    if (parsed.pending) {
      input.value = parsed.preview;
      return;
    }
    if (parsed.invalid) {
      showToast(`Phím không hỗ trợ: ${e.code}`, true);
      return;
    }
    recording = false;
    input.classList.remove("recording");
    input.value = parsed.shortcut;
    input.blur();
    await persistConfig({ [configKey]: parsed.shortcut });
  });
}

/* Drawers */
function toggleDrawer(drawerId, btnId, caretId, forceOpen = null) {
  const drawer = $(drawerId);
  const open = forceOpen === null ? !drawer.classList.contains("open") : forceOpen;
  drawer.classList.toggle("open", open);
  $(btnId).setAttribute("aria-expanded", open ? "true" : "false");
  $(caretId).textContent = open ? "v" : "^";
  if (open && drawerId === "drawer-cli") {
    const box = $("log-output");
    box.scrollTop = box.scrollHeight;
    $("cli-input").focus();
  }
}

function updateHelpFromTarget(target) {
  if (!target || typeof target.closest !== "function") return;
  const el = target.closest("[data-help-title]");
  if (!el) return;
  $("help-title").textContent = el.dataset.helpTitle;
  $("help-body").textContent = el.dataset.helpBody || "";
}

/* Keyboard Navigation */
function bindKeyboardNavigation() {
  document.addEventListener("keydown", (e) => {
    const activeEl = document.activeElement;
    const isRecording = activeEl && activeEl.classList.contains("recording");
    if (isRecording) return;

    const isTyping = activeEl && (activeEl.tagName === "INPUT" || activeEl.tagName === "TEXTAREA") && !activeEl.readOnly;

    if (e.key === "Escape") {
      if (activePopoverKey) {
        closePopover();
        return;
      }
      if ($("drawer-cli").classList.contains("open")) {
        toggleDrawer("drawer-cli", "btn-toggle-cli", "cli-caret", false);
        return;
      }
      if ($("drawer-help").classList.contains("open")) {
        toggleDrawer("drawer-help", "btn-toggle-help", "help-caret", false);
      }
      return;
    }

    if (e.code === "Backquote" && !isTyping) {
      e.preventDefault();
      toggleDrawer("drawer-cli", "btn-toggle-cli", "cli-caret");
      return;
    }

    if (isTyping) return;

    // Tab bar Left/Right navigation
    if (activeEl && activeEl.classList.contains("tab-btn")) {
      if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
        e.preventDefault();
        const curIdx = TABS.indexOf(activeEl.dataset.tab);
        const dir = e.key === "ArrowRight" ? 1 : -1;
        const nextTab = TABS[(curIdx + dir + TABS.length) % TABS.length];
        switchTab(nextTab, true);
        return;
      }
      if (e.key === "ArrowDown") {
        const panel = document.querySelector(".tab-panel.active");
        const firstRow = panel && panel.querySelector(".term-row[tabindex='0']");
        if (firstRow) {
          e.preventDefault();
          firstRow.focus();
        }
        return;
      }
    }

    // Active panel row navigation
    const panel = document.querySelector(".tab-panel.active");
    if (!panel) return;
    const rows = Array.from(panel.querySelectorAll(".term-row[tabindex='0']"));
    if (!rows.length) return;

    const focusedRow = activeEl ? activeEl.closest(".term-row[tabindex='0']") : null;

    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      closePopover();
      const idx = focusedRow ? rows.indexOf(focusedRow) : -1;
      const dir = e.key === "ArrowDown" ? 1 : -1;
      const nextIdx = idx === -1 ? 0 : (idx + dir + rows.length) % rows.length;
      rows[nextIdx].focus();
      return;
    }

    if (!focusedRow) return;

    if (e.key === "ArrowLeft" || e.key === "ArrowRight") {
      const stepKey = focusedRow.dataset.stepper;
      if (stepKey) {
        e.preventDefault();
        handleStep(stepKey, e.key === "ArrowRight" ? 1 : -1);
      }
      return;
    }

    if (e.key === "Enter" || e.key === " ") {
      if (focusedRow.dataset.toggle) {
        e.preventDefault();
        handleToggle(focusedRow.dataset.toggle);
        return;
      }
      if (focusedRow.dataset.action) {
        e.preventDefault();
        const target = $(focusedRow.dataset.action);
        if (target) {
          if (target.tagName === "INPUT") target.focus();
          else target.click();
        }
        return;
      }
      const popBtn = focusedRow.querySelector("[data-popover]");
      if (popBtn) {
        e.preventDefault();
        openPopover(popBtn.dataset.popover, popBtn);
      }
    }
  });
}

async function init() {
  appendLog("info", "VASR_TERMINAL v2.0.0 (Rust + Tauri v2) // ONLINE");

  const [cfg, modes] = await Promise.all([
    invoke("get_config"),
    invoke("list_resolutions"),
  ]);
  currentConfig = cfg;
  resolutionModes = modes || [];
  syncConfigControls(cfg);
  updateSaturationUI(100);

  // Tab bar clicks
  document.querySelectorAll(".tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  });

  // Stepper arrows & values
  document.querySelectorAll("[data-step]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      handleStep(btn.dataset.step, Number(btn.dataset.dir));
    });
  });

  document.querySelectorAll("[data-toggle-btn]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      handleToggle(btn.dataset.toggleBtn);
    });
  });

  document.querySelectorAll("[data-popover]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      openPopover(btn.dataset.popover, btn);
    });
  });

  document.addEventListener("click", (e) => {
    if (activePopoverKey && !e.target.closest("#mode-popover") && !e.target.closest("[data-popover]")) {
      closePopover();
    }
  });

  // Profile apply buttons
  document.querySelectorAll("[data-profile]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        showToast(await invoke("apply_profile", { profile: btn.dataset.profile }));
      } catch (err) {
        showToast(String(err), true);
      }
    });
  });

  $("btn-tune").addEventListener("click", async () => {
    try {
      showToast(await invoke("tune_game"));
    } catch (err) {
      showToast(String(err), true);
    }
  });

  $("btn-power").addEventListener("click", async () => {
    try {
      showToast(await invoke("set_power_plan", { enable: true }));
    } catch (err) {
      showToast(String(err), true);
    }
  });

  // Hotkey recorders
  bindHotkeyRecorder("inp-hotkey", "hotkey");
  bindHotkeyRecorder("inp-ytm-hotkey", "ytm_hotkey");
  $("btn-reset-hk").addEventListener("click", () => {
    persistConfig({
      hotkey: "F9",
      ytm_hotkey: "Ctrl+Shift+M",
    });
  });
  $("btn-test-ytm").addEventListener("click", () => invoke("toggle_ytm_overlay_cmd"));

  // Color presets & reset
  document.querySelectorAll("[data-sat]").forEach((btn) => {
    btn.addEventListener("click", () => applyColor(btn.dataset.sat));
  });
  $("btn-color-reset").addEventListener("click", async () => {
    try {
      const st = await invoke("reset_desktop_color");
      updateSaturationUI(100);
      $("color-status-msg").textContent = st.message;
      showToast(st.message);
    } catch (err) {
      $("color-status-msg").textContent = String(err);
      showToast(String(err), true);
    }
  });

  // Instalock
  $("il-search").addEventListener("input", (e) => renderAgentGrid(e.target.value));
  $("btn-il-toggle").addEventListener("click", async () => {
    try {
      if (instalockRunning) {
        updateInstalockUI(await invoke("disarm_instalock"));
      } else {
        if (!selectedAgent) {
          showToast("Hãy chọn một Agent trước!", true);
          return;
        }
        updateInstalockUI(await invoke("arm_instalock", {
          agentName: selectedAgent.name,
          agentId: selectedAgent.uuid,
          delaySeconds: instalockDelay,
        }));
      }
    } catch (err) {
      showToast(String(err), true);
    }
  });

  // Agents are lazy-loaded when the user first opens the INSTALOCK tab to save startup RAM.

  setInterval(async () => {
    if (!instalockRunning) return;
    try {
      updateInstalockUI(await invoke("get_instalock_status"));
    } catch (_) {}
  }, 500);

  // Mods: Voice Swap, VNG Bypass, zh_CN
  const renderVoiceSwap = (st) => {
    if (!st) return;
    if (st.supported_locales && st.supported_locales.length) {
      supportedLocales = st.supported_locales;
      voiceLocales = st.supported_locales.filter((x) => x.has_voice);
      if (!supportedLocales.some((x) => x.code === selectedTextLocale)) {
        selectedTextLocale = st.active_text_locale || "en_US";
      }
      if (!voiceLocales.some((x) => x.code === selectedVoiceLocale)) {
        selectedVoiceLocale = st.active_locale || "ja_JP";
      }
      $("val-text-locale").textContent = selectedTextLocale;
      $("val-voice-locale").textContent = selectedVoiceLocale;
    }
    if (st.paks_dir && document.activeElement !== $("inp-paks-dir")) {
      $("inp-paks-dir").value = st.paks_dir;
    }
    $("vs-locales").textContent = st.detected_locales.length
      ? st.detected_locales.join(", ")
      : (st.paks_found ? "NONE" : "PAKS NOT FOUND");
    const backups = st.backed_up_text_locales || [];
    $("vs-backup").textContent = backups.length ? backups.join(", ") : "NONE";
    $("vs-backup").style.color = backups.length ? "var(--green)" : "var(--amber)";
    const textLoc = st.active_text_locale || "en_US";
    $("vs-state").textContent = st.active_locale
      ? `ACTIVE (${st.active_locale} + ${textLoc})`
      : "STANDBY";
    $("vs-state").style.color = st.active_locale ? "var(--green)" : "var(--muted)";
    if (st.vng_files_present > 0) {
      $("vs-vng").textContent = `PRESENT (${st.vng_files_present} FILES)`;
      $("vs-vng").style.color = "var(--amber)";
    } else if (st.vng_backup_files > 0) {
      $("vs-vng").textContent = `REMOVED (BACKUP: ${st.vng_backup_files} FILES)`;
      $("vs-vng").style.color = "var(--green)";
    } else {
      $("vs-vng").textContent = st.paks_found ? "NOT FOUND (GLOBAL)" : "--";
      $("vs-vng").style.color = "var(--muted)";
    }
    $("vs-zhcn").textContent = st.zh_cn_unlocked
      ? "UNLOCKED (READ-ONLY + DENY WRITE)"
      : "LOCKED (DEFAULT)";
    $("vs-zhcn").style.color = st.zh_cn_unlocked ? "var(--green)" : "var(--muted)";
    if (st.message) $("vs-msg").textContent = st.message;
  };

  const refreshVoiceSwap = async () => {
    try { renderVoiceSwap(await invoke("voice_swap_status")); } catch (_) {}
  };
  await refreshVoiceSwap();
  await listen("vasr://voice_swap_refresh", () => { refreshVoiceSwap(); });

  $("btn-vs-scan").addEventListener("click", async () => {
    await persistConfig({ valorant_paks_dir: $("inp-paks-dir").value.trim() });
    await refreshVoiceSwap();
  });
  $("btn-vs-backup").addEventListener("click", async () => {
    try {
      const st = await invoke("voice_swap_backup_en", { textLocale: selectedTextLocale });
      renderVoiceSwap(st);
      showToast(`Đã backup gói Text ${selectedTextLocale}.`);
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-vs-apply").addEventListener("click", async () => {
    try {
      const st = await invoke("voice_swap_apply", {
        locale: selectedVoiceLocale,
        textLocale: selectedTextLocale,
      });
      renderVoiceSwap(st);
      showToast(`Đã bật Voice ${selectedVoiceLocale} + Text ${selectedTextLocale}.`);
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-vs-restore").addEventListener("click", async () => {
    try {
      const st = await invoke("voice_swap_restore", { locale: selectedVoiceLocale });
      renderVoiceSwap(st);
      showToast("Đã khôi phục file text gốc.");
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-vng-remove").addEventListener("click", async () => {
    try {
      const st = await invoke("vng_logo_remove");
      renderVoiceSwap(st);
      showToast("Đã backup & xóa 4 file VNGLogo.");
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-vng-restore").addEventListener("click", async () => {
    try {
      const st = await invoke("vng_logo_restore");
      renderVoiceSwap(st);
      showToast("Đã khôi phục lại 4 file VNGLogo.");
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-zhcn-unlock").addEventListener("click", async () => {
    try {
      const st = await invoke("zh_cn_unlock");
      renderVoiceSwap(st);
      showToast("Đã mở khóa zh_CN (Read-only + Deny Write). Mở Riot Client → bấm Repair (1 lần).");
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-zhcn-restore").addEventListener("click", async () => {
    try {
      const st = await invoke("zh_cn_restore");
      renderVoiceSwap(st);
      showToast("Đã khôi phục product_settings.yaml gốc.");
    } catch (err) {
      showToast(String(err), true);
    }
  });

  // Update buttons
  $("btn-check-game").addEventListener("click", runGamePatchCheck);
  $("btn-sync-agents").addEventListener("click", runAgentSync);
  $("btn-check-rel").addEventListener("click", runReleaseCheck);
  $("btn-open-gh").addEventListener("click", () => opener.openUrl(latestReleaseUrl));

  // Custom Background error logging (helps catch missing/forbidden files)
  $("bg-image").addEventListener("error", () => {
    if (activeBgUrl && $("bg-image").getAttribute("src")) {
      appendLog("warn", `[BG] Không tải được ảnh nền: ${currentConfig?.bg_path || ""}`);
    }
  });
  $("bg-video").addEventListener("error", () => {
    if (activeBgUrl && $("bg-video").getAttribute("src")) {
      appendLog("warn", `[BG] Không decode được video nền: ${currentConfig?.bg_path || ""}`);
    }
  });

  // Custom Background controls
  $("btn-bg-browse").addEventListener("click", async () => {
    try {
      const updated = await invoke("pick_background_file");
      if (updated) {
        currentConfig = updated;
        syncConfigControls(currentConfig);
        showToast("Đã cập nhật nền tùy chỉnh.");
      }
    } catch (err) {
      appendLog("err", String(err));
      showToast(String(err), true);
    }
  });
  $("btn-bg-workshop").addEventListener("click", async () => {
    try {
      workshopItems = await invoke("scan_wallpaper_workshop");
      if (!workshopItems || !workshopItems.length) {
        showToast("Không tìm thấy wallpaper Video/GIF nào trong Steam Workshop (431960).", true);
        return;
      }
      workshopFilter = "ALL";
      $("ws-search").value = "";
      document.querySelectorAll(".ws-filter").forEach((b) => {
        b.classList.toggle("active", b.dataset.wsFilter === "ALL");
      });
      renderWorkshopGrid();
      $("workshop-modal").classList.remove("hidden");
      $("ws-search").focus();
    } catch (err) {
      appendLog("err", String(err));
      showToast(String(err), true);
    }
  });
  const closeWorkshopModal = () => {
    $("workshop-modal").classList.add("hidden");
    $("ws-grid").innerHTML = "";
    workshopItems = [];
    workshopFiltered = [];
    workshopRendered = 0;
  };
  $("btn-ws-close").addEventListener("click", closeWorkshopModal);
  $("workshop-modal").addEventListener("click", (e) => {
    if (e.target === $("workshop-modal")) closeWorkshopModal();
  });
  $("ws-search").addEventListener("input", () => renderWorkshopGrid());
  $("ws-grid").addEventListener("scroll", () => {
    const g = $("ws-grid");
    if (workshopRendered < workshopFiltered.length && g.scrollTop + g.clientHeight >= g.scrollHeight - 260) {
      appendWorkshopBatch();
    }
  });
  document.querySelectorAll(".ws-filter").forEach((btn) => {
    btn.addEventListener("click", () => {
      workshopFilter = btn.dataset.wsFilter;
      document.querySelectorAll(".ws-filter").forEach((b) => {
        b.classList.toggle("active", b === btn);
      });
      renderWorkshopGrid();
    });
  });
  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && !$("workshop-modal").classList.contains("hidden")) {
      closeWorkshopModal();
    }
  });
  $("btn-bg-clear").addEventListener("click", () => {
    if (!currentConfig || !currentConfig.bg_path) return;
    persistConfig({ bg_path: "" });
  });

  document.addEventListener("visibilitychange", () => {
    windowHidden = document.hidden;
    windowActive = !document.hidden;
    updateBackgroundPlayback();
  });
  window.addEventListener("blur", () => {
    windowActive = false;
    updateBackgroundPlayback();
  });
  window.addEventListener("focus", () => {
    windowHidden = false;
    windowActive = true;
    updateBackgroundPlayback();
  });
  await listen("vasr://window_hidden", (ev) => {
    windowHidden = Boolean(ev.payload);
    if (windowHidden) windowActive = false;
    updateBackgroundPlayback();
  });
  await listen("vasr://window_active", (ev) => {
    windowActive = Boolean(ev.payload);
    if (windowActive) windowHidden = false;
    updateBackgroundPlayback();
  });

  // Bottom Drawers
  $("btn-toggle-help").addEventListener("click", () => {
    toggleDrawer("drawer-help", "btn-toggle-help", "help-caret");
  });
  $("btn-toggle-cli").addEventListener("click", () => {
    toggleDrawer("drawer-cli", "btn-toggle-cli", "cli-caret");
  });

  // Contextual Help on hover & focus
  document.addEventListener("mouseover", (e) => updateHelpFromTarget(e.target));
  document.addEventListener("focusin", (e) => updateHelpFromTarget(e.target));

  // CLI Form
  $("cli-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const raw = $("cli-input").value.trim();
    $("cli-input").value = "";
    if (!raw) return;
    appendLog("info", `> ${raw}`);
    const cmd = raw.toLowerCase();
    if (cmd === "clear" || cmd === "cls") {
      $("log-output").innerHTML = "";
      $("cli-preview").textContent = "CLEARED";
    } else if (cmd === "help") {
      appendLog("info", "Lệnh: match | lobby | desktop | tune | power | update | sync | clear");
    } else if (cmd === "match") {
      await invoke("apply_profile", { profile: "MATCH_RES" }).catch((err) => appendLog("err", String(err)));
    } else if (cmd === "lobby") {
      await invoke("apply_profile", { profile: "LOBBY_RES" }).catch((err) => appendLog("err", String(err)));
    } else if (cmd === "desktop" || cmd === "native") {
      await invoke("apply_profile", { profile: "NATIVE_DESKTOP" }).catch((err) => appendLog("err", String(err)));
    } else if (cmd === "tune") {
      await invoke("tune_game").catch((err) => appendLog("err", String(err)));
    } else if (cmd === "power") {
      await invoke("set_power_plan", { enable: true }).catch((err) => appendLog("err", String(err)));
    } else if (cmd === "update") {
      switchTab("update");
      await runGamePatchCheck();
      await runReleaseCheck();
    } else if (cmd === "sync") {
      switchTab("update");
      await runAgentSync();
    } else {
      appendLog("warn", `Không nhận diện được lệnh '${raw}'. Gõ 'help' để xem danh sách.`);
    }
  });

  // Keyboard navigation
  bindKeyboardNavigation();

  // Tauri Event Listeners
  await listen("vasr://log", (ev) => appendLog(ev.payload.level, ev.payload.message));
  await listen("vasr://config", (ev) => {
    currentConfig = ev.payload;
    syncConfigControls(currentConfig);
  });
  await listen("vasr://telemetry", (ev) => {
    const t = ev.payload;
    liveDisplayRes = t.resolution;
    liveGameState = t.game_state;
    $("tel-res").textContent = t.resolution;
    $("tel-state").textContent = t.game_state;
    $("tel-cpu").textContent = `${t.cpu_threads}T`;
    $("tel-ram").textContent = `${t.ram_gb}GB`;
    const diamond = $("status-diamond");
    diamond.textContent = t.valorant_online ? "◆" : "◇";
    diamond.className = `diamond ${t.valorant_online ? "online" : "offline"}`;
    $("status-text").textContent = t.valorant_online
      ? `VALORANT ONLINE (PID ${t.valorant_pid})`
      : "VALORANT OFFLINE";
    updateMonitorVisualizer();
    updateBackgroundPlayback();
  });

  if (cfg.auto_check_updates) {
    setTimeout(() => {
      runGamePatchCheck();
      runReleaseCheck();
    }, 2000);
  }
}

function createWorkshopTile(item) {
  const isActive = currentConfig && currentConfig.bg_path === item.file_path;
  const tile = document.createElement("div");
  tile.className = `ws-tile${isActive ? " active" : ""}`;
  tile.dataset.path = item.file_path;
  tile.title = item.title;

  const thumbWrap = document.createElement("div");
  thumbWrap.className = "ws-thumb-wrap";
  if (item.preview_path) {
    const img = document.createElement("img");
    img.src = convertFileSrc(item.preview_path);
    img.alt = item.title;
    img.loading = "lazy";
    img.decoding = "async";
    thumbWrap.appendChild(img);
  } else {
    const fb = document.createElement("span");
    fb.className = "ws-thumb-fallback";
    fb.textContent = item.kind;
    thumbWrap.appendChild(fb);
  }
  const badge = document.createElement("span");
  badge.className = "ws-badge";
  badge.dataset.kind = item.kind;
  badge.textContent = isActive ? "ACTIVE" : item.kind;
  thumbWrap.appendChild(badge);

  const name = document.createElement("div");
  name.className = "ws-name";
  name.textContent = item.title;

  tile.append(thumbWrap, name);
  tile.addEventListener("click", async () => {
    try {
      currentConfig = await invoke("set_background_path", { path: item.file_path });
      syncConfigControls(currentConfig);
      document.querySelectorAll("#ws-grid .ws-tile").forEach((el) => {
        const active = el.dataset.path === item.file_path;
        el.classList.toggle("active", active);
        const b = el.querySelector(".ws-badge");
        if (b) b.textContent = active ? "ACTIVE" : b.dataset.kind;
      });
      showToast(`Đã đặt nền: ${item.title}`);
    } catch (err) {
      appendLog("err", String(err));
      showToast(String(err), true);
    }
  });
  return tile;
}

function appendWorkshopBatch() {
  const grid = $("ws-grid");
  const end = Math.min(workshopFiltered.length, workshopRendered + WS_BATCH_SIZE);
  const frag = document.createDocumentFragment();
  for (let i = workshopRendered; i < end; i++) {
    frag.appendChild(createWorkshopTile(workshopFiltered[i]));
  }
  grid.appendChild(frag);
  workshopRendered = end;
}

function renderWorkshopGrid() {
  const grid = $("ws-grid");
  const q = ($("ws-search").value || "").trim().toLowerCase();
  workshopFiltered = workshopItems.filter((item) => {
    if (workshopFilter !== "ALL" && item.kind !== workshopFilter) return false;
    if (q && !item.title.toLowerCase().includes(q) && !item.id.includes(q)) return false;
    return true;
  });
  $("ws-count").textContent = `${workshopFiltered.length}/${workshopItems.length} ITEMS`;
  grid.innerHTML = "";
  grid.scrollTop = 0;
  workshopRendered = 0;
  appendWorkshopBatch();
}

init();
