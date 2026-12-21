const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const opener = window.__TAURI__.opener;

let currentConfig = null;
let latestReleaseUrl = "https://github.com/trnkwan/VASR-Rust/releases/latest";
let agentList = [];
let selectedAgent = null;
let instalockRunning = false;

const $ = (id) => document.getElementById(id);

function appendLog(level, text) {
  const box = $("log-output");
  const line = document.createElement("div");
  line.className = `log-line ${level}`;
  const time = new Date().toLocaleTimeString("vi-VN", { hour12: false });
  line.textContent = `[${time}] ${text}`;
  box.appendChild(line);
  box.scrollTop = box.scrollHeight;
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

function switchTab(tabName) {
  const order = ["console", "tuning", "color", "instalock", "update", "guide"];
  const idx = order.indexOf(tabName);
  if (idx === -1) return;
  $("tab-indicator").style.transform = `translateX(${idx * 100}%)`;
  document.querySelectorAll(".tab-btn").forEach((b) => {
    b.classList.toggle("active", b.dataset.tab === tabName);
  });
  document.querySelectorAll(".tab-content").forEach((s) => {
    s.classList.toggle("active", s.id === `tab-${tabName}`);
  });
}

function syncConfigControls(cfg) {
  if (!cfg) return;
  document.body.classList.toggle("no-anim", !cfg.animations);
  $("sel-match").value = cfg.MATCH_RES;
  $("sel-lobby").value = cfg.LOBBY_RES;
  $("sel-native").value = cfg.NATIVE_DESKTOP;
  $("chk-watcher").checked = cfg.log_watcher;
  $("chk-anim").checked = cfg.animations;
  $("chk-music-ov").checked = cfg.music_overlay !== false;
  $("sel-music-mode").value = cfg.music_mode || "ingame";
  $("sel-music-corner").value = cfg.music_corner || "top-right";
  $("chk-prio").checked = cfg.cpu_prio;
  $("chk-aff").checked = cfg.cpu_affinity;
  const syncHotkey = (id, val) => {
    const el = $(id);
    if (!el.classList.contains("recording")) el.value = val;
  };
  syncHotkey("inp-hotkey", cfg.hotkey);
  syncHotkey("inp-ov-hotkey", cfg.overlay_hotkey || "Ctrl+Shift+O");
  syncHotkey("inp-ytm-hotkey", cfg.ytm_hotkey || "Ctrl+Shift+M");
  if (document.activeElement !== $("inp-paks-dir") && cfg.valorant_paks_dir) {
    $("inp-paks-dir").value = cfg.valorant_paks_dir;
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
      $("tab-btn-update").textContent = "UPDATE •";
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
    await loadAgentsUI();
  } catch (err) {
    appendLog("err", String(err));
    showToast(String(err), true);
  } finally {
    setProgress(false);
  }
}

async function applyColor(percent) {
  const pct = Number(percent);
  const focusOnly = $("chk-color-focus").checked;
  $("color-slider").value = pct;
  $("color-val-label").textContent = pct <= 100 ? "100% (OFF)" : `${pct}%`;
  try {
    const st = await invoke("set_desktop_color", { percent: pct, focusOnly });
    $("color-status-msg").textContent = st.message;
    showToast(st.message);
  } catch (err) {
    $("color-status-msg").textContent = String(err);
    showToast(String(err), true);
  }
}

function renderAgentGrid(filter = "") {
  const grid = $("agent-grid");
  const q = filter.trim().toLowerCase();
  const filtered = q ? agentList.filter((a) => a.name.toLowerCase().includes(q)) : agentList;
  $("il-count").textContent = `${agentList.length} AGENTS · TỰ ĐỒNG BỘ TỪ VALORANT-API`;
  grid.innerHTML = "";
  for (const agent of filtered) {
    const card = document.createElement("div");
    card.className = `agent-card${selectedAgent && selectedAgent.uuid === agent.uuid ? " selected" : ""}`;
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
  btn.textContent = st.running ? "DISARM INSTALOCK" : "ARM INSTALOCK";
  btn.classList.toggle("danger", st.running);
  btn.classList.toggle("primary", !st.running);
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
      $("tab-btn-update").textContent = "UPDATE •";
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

async function init() {
  appendLog("info", "VASR v2.0.0 (Rust + Tauri v2) // ONLINE");

  const [cfg, modes] = await Promise.all([
    invoke("get_config"),
    invoke("list_resolutions"),
  ]);
  currentConfig = cfg;
  document.body.classList.toggle("no-anim", !cfg.animations);

  const fillSelect = (id, key) => {
    const sel = $(id);
    const list = modes.includes(cfg[key]) ? modes : [cfg[key], ...modes];
    sel.innerHTML = list.map((m) => `<option value="${m}">${m}</option>`).join("");
    sel.value = cfg[key];
    sel.addEventListener("change", () => persistConfig({ [key]: sel.value }));
  };
  fillSelect("sel-match", "MATCH_RES");
  fillSelect("sel-lobby", "LOBBY_RES");
  fillSelect("sel-native", "NATIVE_DESKTOP");

  $("chk-watcher").checked = cfg.log_watcher;
  $("chk-anim").checked = cfg.animations;
  $("chk-music-ov").checked = cfg.music_overlay !== false;
  $("sel-music-mode").value = cfg.music_mode || "ingame";
  $("sel-music-corner").value = cfg.music_corner || "top-right";
  $("chk-prio").checked = cfg.cpu_prio;
  $("chk-aff").checked = cfg.cpu_affinity;
  const syncHotkey = (id, val) => {
    const el = $(id);
    if (!el.classList.contains("recording")) el.value = val;
  };
  syncHotkey("inp-hotkey", cfg.hotkey);
  syncHotkey("inp-ov-hotkey", cfg.overlay_hotkey || "Ctrl+Shift+O");
  syncHotkey("inp-ytm-hotkey", cfg.ytm_hotkey || "Ctrl+Shift+M");

  $("chk-watcher").addEventListener("change", (e) => persistConfig({ log_watcher: e.target.checked }));
  $("chk-anim").addEventListener("change", (e) => persistConfig({ animations: e.target.checked }));
  $("chk-music-ov").addEventListener("change", (e) => persistConfig({ music_overlay: e.target.checked }));
  $("sel-music-mode").addEventListener("change", (e) => persistConfig({ music_mode: e.target.value }));
  $("sel-music-corner").addEventListener("change", (e) => persistConfig({ music_corner: e.target.value }));
  $("chk-prio").addEventListener("change", (e) => persistConfig({ cpu_prio: e.target.checked }));
  $("chk-aff").addEventListener("change", (e) => persistConfig({ cpu_affinity: e.target.checked }));
const MODIFIER_CODES = new Set([
  "ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight",
  "AltLeft", "AltRight", "MetaLeft", "MetaRight",
]);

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
    // update_config resumes & re-registers all hotkeys atomically
    await persistConfig({ [configKey]: parsed.shortcut });
  });
}

  bindHotkeyRecorder("inp-hotkey", "hotkey");
  bindHotkeyRecorder("inp-ov-hotkey", "overlay_hotkey");
  bindHotkeyRecorder("inp-ytm-hotkey", "ytm_hotkey");
  $("btn-reset-hk").addEventListener("click", () => {
    persistConfig({
      hotkey: "F9",
      overlay_hotkey: "Ctrl+Shift+O",
      ytm_hotkey: "Ctrl+Shift+M",
    });
  });
  $("btn-test-ov").addEventListener("click", () => invoke("toggle_overlay_cmd"));
  $("btn-test-ytm").addEventListener("click", () => invoke("toggle_ytm_overlay_cmd"));

  document.querySelectorAll(".tab-btn").forEach((btn) => {
    btn.addEventListener("click", () => switchTab(btn.dataset.tab));
  });

  document.querySelectorAll("[data-profile]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        const msg = await invoke("apply_profile", { profile: btn.dataset.profile });
        showToast(msg);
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

  document.querySelectorAll("[data-media]").forEach((btn) => {
    btn.addEventListener("click", async () => {
      try {
        await invoke("media_control", { action: btn.dataset.media });
      } catch (err) {
        showToast(String(err), true);
      }
    });
  });

  $("color-slider").addEventListener("change", (e) => applyColor(e.target.value));
  $("color-slider").addEventListener("input", (e) => {
    const v = Number(e.target.value);
    $("color-val-label").textContent = v <= 100 ? "100% (OFF)" : `${v}%`;
  });
  document.querySelectorAll("[data-sat]").forEach((btn) => {
    btn.addEventListener("click", () => applyColor(btn.dataset.sat));
  });
  $("chk-color-focus").addEventListener("change", () => applyColor($("color-slider").value));
  $("btn-color-reset").addEventListener("click", async () => {
    try {
      const st = await invoke("reset_desktop_color");
      $("color-slider").value = 100;
      $("color-val-label").textContent = "100% (OFF)";
      $("color-status-msg").textContent = st.message;
      showToast(st.message);
    } catch (err) {
      $("color-status-msg").textContent = String(err);
      showToast(String(err), true);
    }
  });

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
        const delaySeconds = Math.max(0, Math.min(60, parseInt($("il-delay").value, 10) || 0));
        updateInstalockUI(await invoke("arm_instalock", {
          agentName: selectedAgent.name,
          agentId: selectedAgent.uuid,
          delaySeconds,
        }));
      }
    } catch (err) {
      showToast(String(err), true);
    }
  });

  await loadAgentsUI();

  const fillLocaleSelect = (id, list, defaultVal) => {
    const sel = $(id);
    const prev = sel.value;
    sel.innerHTML = "";
    for (const item of list) {
      const opt = document.createElement("option");
      opt.value = item.code;
      opt.textContent = item.label;
      sel.appendChild(opt);
    }
    if (prev && list.some((x) => x.code === prev)) sel.value = prev;
    else if (list.some((x) => x.code === defaultVal)) sel.value = defaultVal;
  };

  const renderVoiceSwap = (st) => {
    if (!st) return;
    if (st.supported_locales && st.supported_locales.length) {
      const voiceLocales = st.supported_locales.filter((x) => x.has_voice);
      fillLocaleSelect("sel-text-locale", st.supported_locales, st.active_text_locale || "en_US");
      fillLocaleSelect("sel-voice-locale", voiceLocales, st.active_locale || "ja_JP");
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
      ? "UNLOCKED (READ-ONLY)"
      : "LOCKED (DEFAULT)";
    $("vs-zhcn").style.color = st.zh_cn_unlocked ? "var(--green)" : "var(--muted)";
    if (st.message) $("vs-msg").textContent = st.message;
  };
  const refreshVoiceSwap = async () => {
    try { renderVoiceSwap(await invoke("voice_swap_status")); } catch (_) {}
  };
  await refreshVoiceSwap();

  $("btn-vs-scan").addEventListener("click", async () => {
    await persistConfig({ valorant_paks_dir: $("inp-paks-dir").value.trim() });
    await refreshVoiceSwap();
  });
  $("btn-vs-backup").addEventListener("click", async () => {
    const textLocale = $("sel-text-locale").value || "en_US";
    try {
      const st = await invoke("voice_swap_backup_en", { textLocale });
      renderVoiceSwap(st);
      showToast(`Đã backup gói Text ${textLocale}.`);
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-vs-apply").addEventListener("click", async () => {
    const locale = $("sel-voice-locale").value;
    const textLocale = $("sel-text-locale").value || "en_US";
    try {
      const st = await invoke("voice_swap_apply", { locale, textLocale });
      renderVoiceSwap(st);
      showToast(`Đã bật Voice ${locale} + Text ${textLocale}.`);
    } catch (err) {
      showToast(String(err), true);
    }
  });
  $("btn-vs-restore").addEventListener("click", async () => {
    const locale = $("sel-voice-locale").value;
    try {
      const st = await invoke("voice_swap_restore", { locale });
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
      showToast("Đã mở khóa zh_CN (Read-only). Mở Riot Client để tải gói tiếng Trung.");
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
  setInterval(async () => {
    if (!instalockRunning) return;
    try {
      updateInstalockUI(await invoke("get_instalock_status"));
    } catch (_) {}
  }, 500);

  $("btn-check-game").addEventListener("click", runGamePatchCheck);
  $("btn-sync-agents").addEventListener("click", runAgentSync);
  $("btn-check-rel").addEventListener("click", runReleaseCheck);
  $("btn-open-gh").addEventListener("click", () => opener.openUrl(latestReleaseUrl));

  $("cli-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const raw = $("cli-input").value.trim();
    $("cli-input").value = "";
    if (!raw) return;
    appendLog("info", `> ${raw}`);
    const cmd = raw.toLowerCase();
    if (cmd === "clear" || cmd === "cls") {
      $("log-output").innerHTML = "";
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

  await listen("vasr://log", (ev) => appendLog(ev.payload.level, ev.payload.message));
  await listen("vasr://config", (ev) => {
    currentConfig = ev.payload;
    syncConfigControls(currentConfig);
  });
  await listen("vasr://telemetry", (ev) => {
    const t = ev.payload;
    $("tel-res").textContent = t.resolution;
    $("tel-state").textContent = t.game_state;
    $("tel-cpu").textContent = `${t.cpu_threads} THREADS`;
    $("tel-ram").textContent = `${t.ram_gb} GB`;
    const dot = $("status-dot");
    dot.className = `pulse-dot ${t.valorant_online ? "online" : "offline"}`;
    $("status-text").textContent = t.valorant_online
      ? `VALORANT ONLINE (PID ${t.valorant_pid})`
      : "VALORANT OFFLINE";
  });

  if (cfg.auto_check_updates) {
    setTimeout(() => {
      runGamePatchCheck();
      runReleaseCheck();
    }, 2000);
  }
}

init();
