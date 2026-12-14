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
  const order = ["console", "tuning", "color", "instalock", "update"];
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

async function persistConfig(patch) {
  currentConfig = { ...currentConfig, ...patch };
  document.body.classList.toggle("no-anim", !currentConfig.animations);
  try {
    currentConfig = await invoke("update_config", { newCfg: currentConfig });
    showToast("Đã lưu cấu hình.");
  } catch (err) {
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
    card.innerHTML = `<img src="${agent.icon_url}" alt="${agent.name}" loading="lazy" /><span>${agent.name.toUpperCase()}</span>`;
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
  $("chk-prio").checked = cfg.cpu_prio;
  $("chk-aff").checked = cfg.cpu_affinity;
  $("inp-hotkey").value = cfg.hotkey;
  $("inp-ov-hotkey").value = cfg.overlay_hotkey || "Ctrl+Shift+O";

  $("chk-watcher").addEventListener("change", (e) => persistConfig({ log_watcher: e.target.checked }));
  $("chk-anim").addEventListener("change", (e) => persistConfig({ animations: e.target.checked }));
  $("chk-prio").addEventListener("change", (e) => persistConfig({ cpu_prio: e.target.checked }));
  $("chk-aff").addEventListener("change", (e) => persistConfig({ cpu_affinity: e.target.checked }));
  $("btn-save-hk").addEventListener("click", () => {
    const val = $("inp-hotkey").value.trim().toUpperCase();
    const ov = $("inp-ov-hotkey").value.trim();
    if (val) persistConfig({ hotkey: val, overlay_hotkey: ov || "Ctrl+Shift+O" });
  });
  $("btn-test-ov").addEventListener("click", () => invoke("toggle_overlay_cmd"));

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
    $("color-slider").value = 100;
    $("color-val-label").textContent = "100% (OFF)";
    const st = await invoke("reset_desktop_color");
    $("color-status-msg").textContent = st.message;
    showToast(st.message);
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
