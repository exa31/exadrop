(function () {
  "use strict";

  const STORAGE_KEY_SOUND = "print_portal_sound_enabled";

  let jobs = [];
  let stats = {
    pending_count: 0,
    printing_count: 0,
    completed_count: 0,
    today_jobs_count: 0,
    total_files_count: 0,
    total_size_bytes: 0,
  };
  let appConfig = {
    shop_name: "ExaDrop Print Center",
    local_url: window.location.origin,
    auto_cleanup_enabled: true,
    auto_cleanup_hours: 24,
  };
  let activeFilter = "all";
  let searchQuery = "";
  let soundEnabled = localStorage.getItem(STORAGE_KEY_SOUND) !== "false";
  let audioCtx = null;
  let eventSource = null;
  let highlightedIds = new Set();
  let lastTriggerEl = null;

  const shopNameEl = document.getElementById("dash-shop-name");
  const lanUrlPill = document.getElementById("lan-url-pill");
  const ssePill = document.getElementById("sse-status-pill");
  const sseText = document.getElementById("sse-status-text");
  const soundToggleBtn = document.getElementById("sound-toggle-btn");
  const soundToggleLabel = document.getElementById("sound-toggle-label");
  const testSoundBtn = document.getElementById("test-sound-btn");
  const tunnelBtn = document.getElementById("tunnel-btn");
  const tunnelBtnLabel = document.getElementById("tunnel-btn-label");
  const multipcBtn = document.getElementById("multipc-btn");
  const mikrotikBtn = document.getElementById("mikrotik-btn");
  const openBrowserBtn = document.getElementById("open-browser-btn");
  const openUploadBtn = document.getElementById("open-upload-btn");
  const mpManualInappBtn = document.getElementById("mp-manual-inapp-btn");
  const remoteModeBanner = document.getElementById("remote-mode-banner");
  const remoteModeText = document.getElementById("remote-mode-text");
  const remoteModeBackBtn = document.getElementById("remote-mode-back-btn");

  const multipcDialog = document.getElementById("multipc-dialog");
  const multipcCloseBtn = document.getElementById("multipc-close-btn");
  const multipcDoneBtn = document.getElementById("multipc-done-btn");
  const mpTabJoin = document.getElementById("mp-tab-join");
  const mpTabSwitch = document.getElementById("mp-tab-switch");
  const mpPanelJoin = document.getElementById("mp-panel-join");
  const mpPanelSwitch = document.getElementById("mp-panel-switch");
  const mpSelfInfo = document.getElementById("mp-self-info");
  const mpScanPeersBtn = document.getElementById("mp-scan-peers-btn");
  const mpJoinStatus = document.getElementById("mp-join-status");
  const mpPeersList = document.getElementById("mp-peers-list");
  const mpManualForm = document.getElementById("mp-manual-form");
  const mpManualHost = document.getElementById("mp-manual-host");
  const mpMtScanBtn = document.getElementById("mp-mt-scan-btn");
  const mpMtDiscovered = document.getElementById("mp-mt-discovered");
  const mpSwitchForm = document.getElementById("mp-switch-form");
  const mpMtHost = document.getElementById("mp-mt-host");
  const mpMtPort = document.getElementById("mp-mt-port");
  const mpMtUser = document.getElementById("mp-mt-user");
  const mpMtPass = document.getElementById("mp-mt-pass");
  const mpServerIp = document.getElementById("mp-server-ip");
  const mpDnsName = document.getElementById("mp-dns-name");
  const mpOptDhcp = document.getElementById("mp-opt-dhcp");
  const mpSwitchBtn = document.getElementById("mp-switch-btn");
  const mpSwitchStatus = document.getElementById("mp-switch-status");
  const mpResultsList = document.getElementById("mp-results-list");

  const tunnelDialog = document.getElementById("tunnel-dialog");
  const tunnelCloseBtn = document.getElementById("tunnel-close-btn");
  const tunnelDoneBtn = document.getElementById("tunnel-done-btn");
  const tunnelStatusCard = document.getElementById("tunnel-status-card");
  const tunnelStateText = document.getElementById("tunnel-state-text");
  const tunnelActiveUrl = document.getElementById("tunnel-active-url");
  const tunnelCopyUrlBtn = document.getElementById("tunnel-copy-url-btn");
  const tunnelErrorText = document.getElementById("tunnel-error-text");
  const tunnelStartBtn = document.getElementById("tunnel-start-btn");
  const tunnelStopBtn = document.getElementById("tunnel-stop-btn");
  const tunnelForm = document.getElementById("tunnel-form");
  const tunnelModeSelect = document.getElementById("tunnel-mode-select");
  const cloudflaredBox = document.getElementById("cloudflared-box");
  const cloudflaredStatusText = document.getElementById("cloudflared-status-text");
  const installCloudflaredBtn = document.getElementById("install-cloudflared-btn");
  const tunnelTokenGroup = document.getElementById("tunnel-token-group");
  const tunnelTokenInput = document.getElementById("tunnel-token-input");
  const tunnelClearToken = document.getElementById("tunnel-clear-token");
  const tunnelUrlGroup = document.getElementById("tunnel-url-group");
  const tunnelCustomUrlInput = document.getElementById("tunnel-custom-url-input");
  const tunnelAutoStart = document.getElementById("tunnel-auto-start");
  const remotePinInput = document.getElementById("remote-pin-input");
  const clearRemotePin = document.getElementById("clear-remote-pin");
  const qrTabLan = document.getElementById("qr-tab-lan");
  const qrTabTunnel = document.getElementById("qr-tab-tunnel");
  const tunnelQrImg = document.getElementById("tunnel-qr-img");
  const qrCaption = document.getElementById("qr-caption");
  const printPosterLink = document.getElementById("print-poster-link");
  let activeQrTarget = "lan";
  let tunnelStatus = null;

  const mtTabAuto = document.getElementById("mt-tab-auto");
  const mtTabManual = document.getElementById("mt-tab-manual");
  const mtPanelAuto = document.getElementById("mt-panel-auto");
  const mtPanelManual = document.getElementById("mt-panel-manual");
  const mtScanBtn = document.getElementById("mt-scan-btn");
  const mtDiscoveredList = document.getElementById("mt-discovered-list");
  const mtConnectForm = document.getElementById("mt-connect-form");
  const mtHostInput = document.getElementById("mt-host");
  const mtPortInput = document.getElementById("mt-port");
  const mtUserInput = document.getElementById("mt-user");
  const mtPassInput = document.getElementById("mt-pass");
  const mtInspectBtn = document.getElementById("mt-inspect-btn");
  const mtStatusMsg = document.getElementById("mt-status-msg");
  const mtApplySection = document.getElementById("mt-apply-section");
  const mtRouterSummary = document.getElementById("mt-router-summary");
  const mtApplyForm = document.getElementById("mt-apply-form");
  const mtServerIpInput = document.getElementById("mt-server-ip");
  const mtDnsNameInput = document.getElementById("mt-dns-name");
  const mtLeaseChips = document.getElementById("mt-lease-chips");
  const mtOptWg = document.getElementById("mt-opt-wg");
  const mtOptDns = document.getElementById("mt-opt-dns");
  const mtOptDhcp = document.getElementById("mt-opt-dhcp");
  const mtSetupMode = document.getElementById("mt-setup-mode");
  const mtVapOptions = document.getElementById("mt-vap-options");
  const mtVapMaster = document.getElementById("mt-vap-master");
  const mtVapSsid = document.getElementById("mt-vap-ssid");
  const mtVapSubnet = document.getElementById("mt-vap-subnet");
  const mtVapBlockInternet = document.getElementById("mt-vap-block-internet");
  const mtExistingOptions = document.getElementById("mt-existing-options");
  const mtLoginMode = document.getElementById("mt-login-mode");
  const mtApplyBtn = document.getElementById("mt-apply-btn");
  const mtRemoveVapBtn = document.getElementById("mt-remove-vap-btn");
  const mtRestoreBtn = document.getElementById("mt-restore-btn");
  const mtResultsList = document.getElementById("mt-results-list");
  let mtLastInspect = null;

  const statPending = document.getElementById("stat-pending");
  const statPrinting = document.getElementById("stat-printing");
  const statCompleted = document.getElementById("stat-completed");
  const statStorage = document.getElementById("stat-storage");
  const statFiles = document.getElementById("stat-files");

  const countAll = document.getElementById("count-all");
  const countPending = document.getElementById("count-pending");
  const countPrinting = document.getElementById("count-printing");
  const countCompleted = document.getElementById("count-completed");

  const tabBtns = Array.from(document.querySelectorAll(".filter-tabs .tab-btn"));
  const searchInput = document.getElementById("queue-search");
  const refreshBtn = document.getElementById("refresh-btn");
  const cleanupHintEl = document.getElementById("auto-cleanup-info");
  const cleanupCompletedBtn = document.getElementById("cleanup-completed-btn");
  const cleanupOldBtn = document.getElementById("cleanup-old-btn");
  const queueListEl = document.getElementById("queue-list");

  const previewDialog = document.getElementById("preview-dialog");
  const previewTitle = document.getElementById("preview-title");
  const previewStage = document.getElementById("preview-stage");
  const previewCloseBtn = document.getElementById("preview-close-btn");
  const previewPrintBtn = document.getElementById("preview-print-btn");
  const previewNewtabLink = document.getElementById("preview-newtab-link");
  const previewDownloadLink = document.getElementById("preview-download-link");

  const confirmDialog = document.getElementById("confirm-dialog");
  const confirmTitle = document.getElementById("confirm-title");
  const confirmMessage = document.getElementById("confirm-message");
  const confirmOkBtn = document.getElementById("confirm-ok-btn");

  const mikrotikDialog = document.getElementById("mikrotik-dialog");
  const mikrotikCloseBtn = document.getElementById("mikrotik-close-btn");
  const mikrotikDoneBtn = document.getElementById("mikrotik-done-btn");
  const guideServerUrl = document.getElementById("guide-server-url");
  const guideWalledGarden = document.getElementById("guide-walled-garden");
  const guideDnsStatic = document.getElementById("guide-dns-static");
  const guideLoginHtml = document.getElementById("guide-login-html");

  const toastRegion = document.getElementById("toast-region");
  const liveAnnouncer = document.getElementById("live-announcer");

  // Safari fallback for <dialog closedby="any">
  if (!("closedBy" in HTMLDialogElement.prototype)) {
    const outside = (e, dialog) => {
      const r = dialog.getBoundingClientRect();
      return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
    };
    for (const dialog of document.querySelectorAll('dialog[closedby="any"]')) {
      let pressedOutside = false;
      dialog.addEventListener("pointerdown", (e) => {
        pressedOutside = outside(e, dialog);
      });
      dialog.addEventListener("pointerup", (e) => {
        if (pressedOutside && outside(e, dialog)) dialog.close();
      });
    }
  }

  function formatBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB"];
    const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
    const val = bytes / Math.pow(1024, i);
    return (i === 0 ? val.toFixed(0) : val.toFixed(val >= 10 ? 1 : 2)) + " " + units[i];
  }

  function formatTime(iso) {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return "-";
    const hh = String(d.getHours()).padStart(2, "0");
    const mm = String(d.getMinutes()).padStart(2, "0");
    const ss = String(d.getSeconds()).padStart(2, "0");
    const diffSec = Math.max(0, Math.floor((Date.now() - d.getTime()) / 1000));
    let rel = "baru saja";
    if (diffSec >= 86400) rel = Math.floor(diffSec / 86400) + " hari lalu";
    else if (diffSec >= 3600) rel = Math.floor(diffSec / 3600) + " jam lalu";
    else if (diffSec >= 60) rel = Math.floor(diffSec / 60) + " mnt lalu";
    return hh + ":" + mm + ":" + ss + " • " + rel;
  }

  function statusLabel(status) {
    if (status === "pending") return "Menunggu";
    if (status === "printing") return "Diproses";
    if (status === "completed") return "Selesai";
    return status;
  }

  function categoryBadgeText(cat) {
    switch (cat) {
      case "image": return "IMG";
      case "pdf": return "PDF";
      case "word": return "DOC";
      case "excel": return "XLS";
      case "powerpoint": return "PPT";
      case "document": return "TXT";
      default: return "FILE";
    }
  }

  // Web Audio synthesized two-tone ding-dong (100% offline, zero audio files needed)
  function ensureAudioContext() {
    const Ctx = window.AudioContext || window.webkitAudioContext;
    if (!Ctx) return null;
    if (!audioCtx) audioCtx = new Ctx();
    if (audioCtx.state === "suspended") {
      audioCtx.resume().catch(() => {});
    }
    return audioCtx;
  }

  function playDing(force) {
    if (!force && !soundEnabled) return;
    const ctx = ensureAudioContext();
    if (!ctx) return;

    const now = ctx.currentTime;
    const notes = [
      { freq: 880, start: 0, dur: 0.16, peak: 0.2 },
      { freq: 1174.66, start: 0.13, dur: 0.28, peak: 0.24 },
    ];

    for (const n of notes) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.setValueAtTime(n.freq, now + n.start);
      gain.gain.setValueAtTime(0.0001, now + n.start);
      gain.gain.exponentialRampToValueAtTime(n.peak, now + n.start + 0.015);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + n.start + n.dur);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + n.start);
      osc.stop(now + n.start + n.dur + 0.02);
    }
  }

  function updateSoundUI() {
    soundToggleBtn.setAttribute("aria-pressed", String(soundEnabled));
    soundToggleLabel.textContent = soundEnabled ? "Suara: Aktif" : "Suara: Mati";
  }

  function announce(text) {
    if (typeof document.ariaNotify === "function") {
      document.ariaNotify(text);
    } else if (liveAnnouncer) {
      liveAnnouncer.textContent = "";
      window.setTimeout(() => {
        liveAnnouncer.textContent = text;
      }, 30);
    }
  }

  function anyModalOpen() {
    return (
      previewDialog.open ||
      confirmDialog.open ||
      mikrotikDialog.open ||
      tunnelDialog.open ||
      (multipcDialog && multipcDialog.open)
    );
  }

  function showToast(title, message, variant) {
    // Do not display background toasts while a modal dialog is open
    if (anyModalOpen()) return;

    const toast = document.createElement("div");
    toast.className = "toast-item toast-" + (variant || "info");
    toast.setAttribute("popover", "manual");

    const textWrap = document.createElement("div");
    textWrap.className = "toast-text";
    const strong = document.createElement("span");
    strong.className = "toast-title";
    strong.textContent = title;
    textWrap.appendChild(strong);
    if (message) {
      const span = document.createElement("span");
      span.textContent = message;
      textWrap.appendChild(span);
    }

    const closeBtn = document.createElement("button");
    closeBtn.type = "button";
    closeBtn.className = "toast-close";
    closeBtn.setAttribute("aria-label", "Tutup notifikasi");
    closeBtn.textContent = "✕";

    const dismiss = () => {
      const hadFocus = toast.contains(document.activeElement);
      const nextToast = toast.nextElementSibling || toast.previousElementSibling;
      try {
        if (typeof toast.hidePopover === "function") toast.hidePopover();
      } catch {
        // Ignore if already hidden
      }
      toast.classList.remove("is-open");
      toast.remove();
      if (hadFocus) {
        if (nextToast) {
          const btn = nextToast.querySelector("button");
          if (btn) btn.focus();
        } else if (lastTriggerEl && document.contains(lastTriggerEl)) {
          lastTriggerEl.focus();
        }
      }
    };

    closeBtn.addEventListener("click", dismiss);

    toast.appendChild(textWrap);
    toast.appendChild(closeBtn);
    toastRegion.appendChild(toast);

    if (typeof toast.showPopover === "function") {
      try {
        toast.showPopover();
      } catch {
        toast.classList.add("is-open");
      }
    } else {
      toast.classList.add("is-open");
    }

    announce(title + (message ? ". " + message : ""));

    let timer = null;
    const scheduleClose = () => {
      timer = window.setTimeout(() => {
        if (toast.contains(document.activeElement)) {
          scheduleClose();
          return;
        }
        dismiss();
      }, 5000);
    };
    scheduleClose();

    toast.addEventListener("focusin", () => {
      if (timer) window.clearTimeout(timer);
    });
    toast.addEventListener("focusout", () => {
      if (!toast.contains(document.activeElement)) scheduleClose();
    });
  }

  function showConfirm(title, message, okLabel) {
    lastTriggerEl = document.activeElement;
    confirmTitle.textContent = title;
    confirmMessage.textContent = message;
    confirmOkBtn.textContent = okLabel || "Ya, Lanjutkan";
    confirmDialog.returnValue = "";
    confirmDialog.showModal();

    return new Promise((resolve) => {
      const onClose = () => {
        const accepted = confirmDialog.returnValue === "confirm";
        confirmDialog.returnValue = "";
        confirmDialog.removeEventListener("close", onClose);
        resolve(accepted);
      };
      confirmDialog.addEventListener("close", onClose);
    });
  }

  async function apiJson(url, options) {
    const res = await fetch(url, options);
    let body = null;
    try {
      body = await res.json();
    } catch {
      body = null;
    }
    if (!res.ok) {
      throw new Error((body && body.message) || "Permintaan gagal (" + res.status + ")");
    }
    return body;
  }

  async function loadConfig() {
    try {
      const body = await apiJson("/api/v1/print-queue/config");
      if (body && body.data) {
        appConfig = body.data;
        shopNameEl.textContent = appConfig.shop_name + " — Kasir";
        lanUrlPill.textContent = appConfig.local_url;
        cleanupHintEl.textContent = appConfig.auto_cleanup_enabled
          ? "Auto-hapus aktif: file selesai lebih dari " + appConfig.auto_cleanup_hours + " jam dibersihkan otomatis."
          : "Auto-hapus nonaktif. Gunakan tombol di kanan untuk menjaga kapasitas storage PC.";
      }
    } catch {
      // Keep default text
    }
  }

  async function loadQueue() {
    try {
      const params = new URLSearchParams();
      if (activeFilter && activeFilter !== "all") params.set("status", activeFilter);
      if (searchQuery.trim()) params.set("q", searchQuery.trim());
      const body = await apiJson("/api/v1/print-queue/jobs?" + params.toString());
      if (body && body.data) {
        jobs = Array.isArray(body.data.jobs) ? body.data.jobs : [];
        stats = body.data.stats || stats;
        renderStats();
        renderQueue();
      }
    } catch (err) {
      showToast("Gagal memuat antrian", err.message, "error");
    }
  }

  function renderStats() {
    const totalAll =
      (stats.pending_count || 0) + (stats.printing_count || 0) + (stats.completed_count || 0);
    statPending.textContent = String(stats.pending_count || 0);
    statPrinting.textContent = String(stats.printing_count || 0);
    statCompleted.textContent = String(stats.completed_count || 0);
    statStorage.textContent = formatBytes(stats.total_size_bytes || 0);
    statFiles.textContent = (stats.total_files_count || 0) + " file tersimpan";

    countAll.textContent = String(totalAll);
    countPending.textContent = String(stats.pending_count || 0);
    countPrinting.textContent = String(stats.printing_count || 0);
    countCompleted.textContent = String(stats.completed_count || 0);
  }

  function renderQueue() {
    queueListEl.textContent = "";

    if (jobs.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      const h2 = document.createElement("h2");
      h2.textContent = "Belum ada antrian print";
      const p = document.createElement("p");
      p.textContent =
        "File yang dikirim pelanggan lewat Wi-Fi akan otomatis muncul di sini secara realtime.";
      empty.appendChild(h2);
      empty.appendChild(p);
      queueListEl.appendChild(empty);
      return;
    }

    for (const job of jobs) {
      const card = document.createElement("article");
      card.className =
        "job-card status-" +
        job.status +
        (highlightedIds.has(job.id) ? " is-new" : "");

      // Card Header
      const head = document.createElement("div");
      head.className = "job-head";

      const identity = document.createElement("div");
      identity.className = "job-identity";

      const codeEl = document.createElement("div");
      codeEl.className = "job-code";
      codeEl.textContent = job.queue_code;
      identity.appendChild(codeEl);

      const info = document.createElement("div");
      info.className = "job-info";

      const customerLine = document.createElement("div");
      customerLine.className = "job-customer";
      const nameSpan = document.createElement("span");
      nameSpan.textContent = job.customer_name && job.customer_name.trim() ? job.customer_name : "Tanpa Nama";
      customerLine.appendChild(nameSpan);

      const badge = document.createElement("span");
      badge.className = "status-badge status-badge--" + job.status;
      badge.textContent = statusLabel(job.status);
      customerLine.appendChild(badge);
      info.appendChild(customerLine);

      const meta = document.createElement("div");
      meta.className = "job-meta";
      meta.textContent =
        formatTime(job.created_at) +
        " • " +
        job.total_files +
        " file • " +
        formatBytes(job.total_size_bytes) +
        (job.client_ip ? " • IP " + job.client_ip : "");
      info.appendChild(meta);

      identity.appendChild(info);
      head.appendChild(identity);

      const actions = document.createElement("div");
      actions.className = "job-actions";

      const openFolderBtn = document.createElement("button");
      openFolderBtn.type = "button";
      openFolderBtn.className = "btn btn-secondary btn-sm";
      openFolderBtn.textContent = "Buka Folder";
      openFolderBtn.addEventListener("click", () => handleOpenFolder(job.id, job.queue_code));
      actions.appendChild(openFolderBtn);

      if (job.status === "pending") {
        const procBtn = document.createElement("button");
        procBtn.type = "button";
        procBtn.className = "btn btn-primary btn-sm";
        procBtn.textContent = "Proses";
        procBtn.addEventListener("click", () => handleStatusChange(job.id, "printing", job.queue_code));
        actions.appendChild(procBtn);
      }

      if (job.status !== "completed") {
        const doneBtn = document.createElement("button");
        doneBtn.type = "button";
        doneBtn.className = "btn btn-success btn-sm";
        doneBtn.textContent = "Tandai Selesai";
        doneBtn.addEventListener("click", () => handleStatusChange(job.id, "completed", job.queue_code));
        actions.appendChild(doneBtn);
      } else {
        const reopenBtn = document.createElement("button");
        reopenBtn.type = "button";
        reopenBtn.className = "btn btn-secondary btn-sm";
        reopenBtn.textContent = "Buka Lagi";
        reopenBtn.addEventListener("click", () => handleStatusChange(job.id, "pending", job.queue_code));
        actions.appendChild(reopenBtn);
      }

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn btn-danger-outline btn-sm";
      delBtn.textContent = "Hapus";
      delBtn.addEventListener("click", () => handleDeleteJob(job.id, job.queue_code));
      actions.appendChild(delBtn);

      head.appendChild(actions);
      card.appendChild(head);

      // File Table
      const tableWrap = document.createElement("div");
      tableWrap.className = "file-table-wrap";
      const table = document.createElement("table");
      table.className = "file-table";
      const tbody = document.createElement("tbody");

      for (const file of job.files || []) {
        const tr = document.createElement("tr");

        const tdMain = document.createElement("td");
        const mainFlex = document.createElement("div");
        mainFlex.className = "file-cell-main";

        const chip = document.createElement("span");
        chip.className = "file-type-chip file-type-chip--" + file.file_category;
        chip.textContent = categoryBadgeText(file.file_category);
        mainFlex.appendChild(chip);

        const title = document.createElement("span");
        title.className = "file-title";
        title.textContent = file.original_name;
        mainFlex.appendChild(title);

        tdMain.appendChild(mainFlex);
        tr.appendChild(tdMain);

        const tdSize = document.createElement("td");
        tdSize.className = "file-cell-size";
        tdSize.textContent = formatBytes(file.size_bytes);
        tr.appendChild(tdSize);

        const tdAct = document.createElement("td");
        tdAct.className = "file-cell-actions";
        const rowAct = document.createElement("div");
        rowAct.className = "file-actions-row";

        if (file.is_previewable) {
          const prevBtn = document.createElement("button");
          prevBtn.type = "button";
          prevBtn.className = "btn btn-primary btn-sm";
          prevBtn.textContent = "Preview";
          prevBtn.addEventListener("click", () => openPreview(file));
          rowAct.appendChild(prevBtn);
        }

        const dlLink = document.createElement("a");
        dlLink.className = "btn btn-secondary btn-sm";
        dlLink.href = file.download_url;
        dlLink.setAttribute("download", file.original_name);
        dlLink.textContent = "Download";
        rowAct.appendChild(dlLink);

        const revealBtn = document.createElement("button");
        revealBtn.type = "button";
        revealBtn.className = "btn btn-ghost btn-sm";
        revealBtn.textContent = "Explorer";
        revealBtn.addEventListener("click", () => handleRevealFile(file.id, file.original_name));
        rowAct.appendChild(revealBtn);

        tdAct.appendChild(rowAct);
        tr.appendChild(tdAct);
        tbody.appendChild(tr);
      }

      table.appendChild(tbody);
      tableWrap.appendChild(table);
      card.appendChild(tableWrap);
      queueListEl.appendChild(card);
    }
  }

  async function handleStatusChange(jobId, newStatus, queueCode) {
    try {
      await apiJson("/api/v1/print-queue/jobs/" + jobId + "/status", {
        method: "PATCH",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ status: newStatus }),
      });
      showToast("Status diperbarui", "Antrian " + queueCode + " → " + statusLabel(newStatus), "success");
      await loadQueue();
    } catch (err) {
      showToast("Gagal memperbarui status", err.message, "error");
    }
  }

  async function handleDeleteJob(jobId, queueCode) {
    const ok = await showConfirm(
      "Hapus antrian " + queueCode + "?",
      "Semua file di dalam antrian ini akan dihapus permanen dari PC kasir.",
      "Hapus Permanen"
    );
    if (!ok) return;

    try {
      await apiJson("/api/v1/print-queue/jobs/" + jobId, { method: "DELETE" });
      showToast("Antrian dihapus", "Antrian " + queueCode + " telah dibersihkan.", "success");
      await loadQueue();
    } catch (err) {
      showToast("Gagal menghapus antrian", err.message, "error");
    }
  }

  async function handleOpenFolder(jobId, queueCode) {
    try {
      await apiJson("/api/v1/print-queue/jobs/" + jobId + "/open-folder", { method: "POST" });
      showToast("Folder dibuka", "Membuka folder antrian " + queueCode + " di Explorer/Finder.", "info");
    } catch (err) {
      showToast("Gagal membuka folder", err.message, "error");
    }
  }

  async function handleRevealFile(fileId, fileName) {
    try {
      await apiJson("/api/v1/print-queue/files/" + fileId + "/reveal", { method: "POST" });
      showToast("File ditampilkan", fileName, "info");
    } catch (err) {
      showToast("Gagal membuka Explorer", err.message, "error");
    }
  }

  function isLoopbackOrigin() {
    return (
      window.location.hostname === "127.0.0.1" ||
      window.location.hostname === "localhost" ||
      window.location.hostname === "[::1]"
    );
  }

  async function openInSystemBrowser(targetUrl) {
    let fullUrl = targetUrl;
    try {
      fullUrl = new URL(targetUrl, window.location.origin).href;
    } catch {
      fullUrl = targetUrl;
    }
    if (isLoopbackOrigin()) {
      try {
        await apiJson("/api/v1/peers/open-browser", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify({ url: fullUrl }),
        });
        showToast("Membuka browser", fullUrl, "info");
        return;
      } catch {
        // Fallback below if running in a non-desktop context
      }
    }
    window.open(fullUrl, "_blank", "noopener");
  }

  function openPreview(file) {
    lastTriggerEl = document.activeElement;
    previewTitle.textContent = file.original_name;
    previewStage.textContent = "";
    previewNewtabLink.href = file.preview_url;
    previewNewtabLink.onclick = (e) => {
      e.preventDefault();
      openInSystemBrowser(file.preview_url);
    };
    previewDownloadLink.href = file.download_url;
    previewDownloadLink.setAttribute("download", file.original_name);

    const isImage = file.mime_type && file.mime_type.startsWith("image/");
    if (isImage) {
      const img = document.createElement("img");
      img.src = file.preview_url;
      img.alt = file.original_name;
      previewStage.appendChild(img);
    } else {
      const frame = document.createElement("iframe");
      frame.src = file.preview_url;
      frame.title = file.original_name;
      previewStage.appendChild(frame);
    }

    previewPrintBtn.onclick = () => {
      openInSystemBrowser(file.preview_url);
    };

    previewDialog.showModal();
  }

  previewCloseBtn.addEventListener("click", () => previewDialog.close());
  previewDialog.addEventListener("close", () => {
    previewStage.textContent = "";
  });

  async function openMikrotikGuide() {
    lastTriggerEl = document.activeElement;
    try {
      const body = await apiJson("/api/v1/print-queue/mikrotik-guide");
      if (body && body.data) {
        guideServerUrl.textContent = body.data.local_url;
        guideWalledGarden.textContent = body.data.walled_garden_cmd;
        guideDnsStatic.textContent = body.data.dns_static_cmd;
        guideLoginHtml.textContent = body.data.login_html;
      }
      mikrotikDialog.showModal();
    } catch (err) {
      showToast("Gagal memuat panduan", err.message, "error");
    }
  }

  function syncTunnelModeVisibility() {
    const mode = tunnelModeSelect.value;
    tunnelTokenGroup.hidden = mode !== "cloudflare_named";
    tunnelUrlGroup.hidden = mode !== "cloudflare_named" && mode !== "custom";
    cloudflaredBox.hidden = mode !== "cloudflare_quick" && mode !== "cloudflare_named";
  }

  function updateQrPreview() {
    const target = activeQrTarget === "tunnel" && tunnelStatus && tunnelStatus.public_url ? "tunnel" : "lan";
    qrTabLan.setAttribute("aria-pressed", String(target === "lan"));
    qrTabTunnel.setAttribute("aria-pressed", String(target === "tunnel"));
    tunnelQrImg.src = "/api/v1/tunnel/qr?target=" + target + "&t=" + Date.now();
    if (printPosterLink) {
      printPosterLink.href = "/poster-qr?target=" + target;
    }
    qrCaption.textContent =
      target === "tunnel"
        ? "Scan dari HP mana saja (paket data / luar toko)"
        : "Scan dari HP yang terhubung Wi-Fi toko";
  }

  function applyTunnelStatus(data) {
    tunnelStatus = data;
    const isRunning = data.state === "running";
    const isStarting = data.state === "starting";

    tunnelBtn.classList.toggle("is-online", isRunning);
    tunnelBtn.classList.toggle("is-starting", isStarting);
    tunnelStatusCard.classList.toggle("is-online", isRunning);

    if (isRunning) {
      tunnelBtnLabel.textContent = "Online: Aktif";
      tunnelStateText.textContent = "Status: Online Aktif";
      tunnelActiveUrl.textContent = data.public_url || data.lan_url;
      tunnelStartBtn.hidden = true;
      tunnelStopBtn.hidden = false;
    } else if (isStarting) {
      tunnelBtnLabel.textContent = "Online: Menghubungkan...";
      tunnelStateText.textContent = "Status: Menunggu URL Tunnel...";
      tunnelActiveUrl.textContent = data.lan_url;
      tunnelStartBtn.hidden = true;
      tunnelStopBtn.hidden = false;
    } else {
      tunnelBtnLabel.textContent = "Mode Online: Mati";
      tunnelStateText.textContent =
        data.state === "error" ? "Status: Gagal terhubung" : "Status: Offline (LAN Saja)";
      tunnelActiveUrl.textContent = data.lan_url;
      tunnelStartBtn.hidden = false;
      tunnelStopBtn.hidden = true;
    }

    if (data.last_error) {
      tunnelErrorText.textContent = data.last_error;
      tunnelErrorText.hidden = false;
    } else {
      tunnelErrorText.textContent = "";
      tunnelErrorText.hidden = true;
    }

    if (data.cloudflared_installed) {
      cloudflaredStatusText.textContent = "cloudflared siap digunakan.";
      installCloudflaredBtn.hidden = true;
    } else {
      cloudflaredStatusText.textContent = "cloudflared belum terpasang.";
      installCloudflaredBtn.hidden = false;
    }

    if (data.settings) {
      tunnelModeSelect.value = data.settings.tunnel_mode || "off";
      tunnelCustomUrlInput.value = data.settings.tunnel_custom_url || "";
      tunnelAutoStart.checked = Boolean(data.settings.tunnel_auto_start);
      tunnelTokenInput.placeholder = data.settings.has_tunnel_token
        ? "Token sudah tersimpan (kosongkan jika tidak diubah)"
        : "Paste token eyJ...";
      remotePinInput.placeholder = data.settings.has_remote_dashboard_pin
        ? "PIN sudah aktif (kosongkan jika tidak diubah)"
        : "Min 4 karakter (kosong = lokal saja)";
      tunnelClearToken.checked = false;
      clearRemotePin.checked = false;
    }

    syncTunnelModeVisibility();
    if (tunnelDialog.open) updateQrPreview();
  }

  async function loadTunnelStatus() {
    try {
      const body = await apiJson("/api/v1/tunnel/status");
      if (body && body.data) applyTunnelStatus(body.data);
    } catch {
      // Ignore if tunnel routes unavailable
    }
  }

  async function openTunnelDialog() {
    lastTriggerEl = document.activeElement;
    await loadTunnelStatus();
    tunnelDialog.showModal();
    updateQrPreview();
  }

  tunnelBtn.addEventListener("click", openTunnelDialog);
  tunnelCloseBtn.addEventListener("click", () => tunnelDialog.close());
  tunnelDoneBtn.addEventListener("click", () => tunnelDialog.close());
  tunnelModeSelect.addEventListener("change", syncTunnelModeVisibility);

  qrTabLan.addEventListener("click", () => {
    activeQrTarget = "lan";
    updateQrPreview();
  });
  qrTabTunnel.addEventListener("click", () => {
    activeQrTarget = "tunnel";
    updateQrPreview();
  });

  tunnelCopyUrlBtn.addEventListener("click", () => {
    const text = tunnelActiveUrl.textContent || "";
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).then(() => {
        showToast("Link disalin", text, "success");
      });
    }
  });

  installCloudflaredBtn.addEventListener("click", async () => {
    installCloudflaredBtn.disabled = true;
    installCloudflaredBtn.textContent = "Mengunduh...";
    try {
      await apiJson("/api/v1/tunnel/install-cloudflared", { method: "POST" });
      showToast("cloudflared siap", "Binary resmi berhasil diunduh.", "success");
      await loadTunnelStatus();
    } catch (err) {
      showToast("Gagal mengunduh cloudflared", err.message, "error");
    } finally {
      installCloudflaredBtn.disabled = false;
      installCloudflaredBtn.textContent = "Download cloudflared";
    }
  });

  tunnelForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    const payload = {
      tunnel_mode: tunnelModeSelect.value,
      tunnel_token: tunnelTokenInput.value.trim() || null,
      clear_tunnel_token: tunnelClearToken.checked,
      tunnel_custom_url: tunnelCustomUrlInput.value.trim(),
      tunnel_auto_start: tunnelAutoStart.checked,
      remote_dashboard_pin: remotePinInput.value.trim() || null,
      clear_remote_dashboard_pin: clearRemotePin.checked,
    };
    try {
      const body = await apiJson("/api/v1/tunnel/settings", {
        method: "PUT",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload),
      });
      tunnelTokenInput.value = "";
      remotePinInput.value = "";
      if (body && body.data) applyTunnelStatus(body.data);
      showToast("Pengaturan disimpan", "Konfigurasi tunnel & keamanan diperbarui.", "success");
    } catch (err) {
      showToast("Gagal menyimpan", err.message, "error");
    }
  });

  tunnelStartBtn.addEventListener("click", async () => {
    tunnelStartBtn.disabled = true;
    try {
      const body = await apiJson("/api/v1/tunnel/start", { method: "POST" });
      if (body && body.data) applyTunnelStatus(body.data);
      showToast("Tunnel dijalankan", "Menghubungkan jalur online...", "info");
    } catch (err) {
      showToast("Gagal mengaktifkan tunnel", err.message, "error");
    } finally {
      tunnelStartBtn.disabled = false;
    }
  });

  tunnelStopBtn.addEventListener("click", async () => {
    tunnelStopBtn.disabled = true;
    try {
      const body = await apiJson("/api/v1/tunnel/stop", { method: "POST" });
      if (body && body.data) applyTunnelStatus(body.data);
      showToast("Mode online dimatikan", "ExaDrop kembali ke mode LAN lokal saja.", "info");
    } catch (err) {
      showToast("Gagal mematikan tunnel", err.message, "error");
    } finally {
      tunnelStopBtn.disabled = false;
    }
  });

  function setMtStatus(msg, kind) {
    mtStatusMsg.textContent = msg;
    mtStatusMsg.className = "mt-alert" + (kind ? " is-" + kind : "");
    mtStatusMsg.hidden = !msg;
  }

  function switchMtTab(tab) {
    const isAuto = tab === "auto";
    mtTabAuto.setAttribute("aria-pressed", String(isAuto));
    mtTabManual.setAttribute("aria-pressed", String(!isAuto));
    mtPanelAuto.hidden = !isAuto;
    mtPanelManual.hidden = isAuto;
  }

  function syncMtSetupModeVisibility() {
    const isVap = mtSetupMode.value === "virtual_ap";
    mtVapOptions.hidden = !isVap;
    mtExistingOptions.hidden = isVap;
    mtRestoreBtn.hidden = isVap;
    mtRemoveVapBtn.hidden = !isVap && !(mtLastInspect && mtLastInspect.has_virtual_ap);
  }

  function renderMtResults(steps) {
    mtResultsList.textContent = "";
    for (const s of steps) {
      const li = document.createElement("li");
      const tag = document.createElement("span");
      tag.className = s.status === "failed" ? "mt-res-fail" : s.status === "skipped" ? "mt-res-skip" : "mt-res-ok";
      tag.textContent = "[" + s.status.toUpperCase() + "] ";
      li.appendChild(tag);
      li.appendChild(document.createTextNode(s.step + ": " + s.detail));
      mtResultsList.appendChild(li);
    }
    mtResultsList.hidden = steps.length === 0;
  }

  mtTabAuto.addEventListener("click", () => switchMtTab("auto"));
  mtTabManual.addEventListener("click", () => switchMtTab("manual"));
  mtSetupMode.addEventListener("change", syncMtSetupModeVisibility);

  mtScanBtn.addEventListener("click", async () => {
    mtScanBtn.disabled = true;
    mtScanBtn.textContent = "Memindai LAN...";
    mtDiscoveredList.textContent = "";
    try {
      const body = await apiJson("/api/v1/mikrotik/discover");
      const list = body && Array.isArray(body.data) ? body.data : [];
      if (list.length === 0) {
        setMtStatus(
          "Tidak ditemukan MikroTik. Di macOS, pastikan izin aktif di System Settings → Privacy & Security → Local Network → ExaDrop, lalu pastikan API (8728) / MNDP aktif di router.",
          ""
        );
      } else {
        setMtStatus("Ditemukan " + list.length + " router MikroTik. Klik IP untuk mengisi otomatis.", "success");
        for (const r of list) {
          const chip = document.createElement("button");
          chip.type = "button";
          chip.className = "btn btn-primary btn-sm";
          const details = [r.board, r.version].filter(Boolean).join(" • ");
          if (r.identity) {
            chip.textContent = r.identity + " • " + r.host + (details ? " (" + details + ")" : "");
          } else {
            chip.textContent = r.host + ":" + r.api_port;
          }
          const tipParts = [r.source ? "Source: " + r.source : "", r.mac ? "MAC: " + r.mac : "", r.interface ? "Iface: " + r.interface : ""].filter(Boolean);
          if (tipParts.length > 0) chip.title = tipParts.join(" | ");
          chip.addEventListener("click", () => {
            mtHostInput.value = r.host;
            mtPortInput.value = String(r.api_port);
            mtUserInput.focus();
          });
          mtDiscoveredList.appendChild(chip);
        }
      }
    } catch (err) {
      setMtStatus("Gagal memindai LAN: " + err.message, "error");
    } finally {
      mtScanBtn.disabled = false;
      mtScanBtn.textContent = "Scan MikroTik di LAN";
    }
  });

  mtConnectForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    mtInspectBtn.disabled = true;
    mtInspectBtn.textContent = "Menghubungkan...";
    mtResultsList.hidden = true;
    setMtStatus("Memeriksa router MikroTik...", "");
    try {
      const body = await apiJson("/api/v1/mikrotik/inspect", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          host: mtHostInput.value.trim(),
          port: Number(mtPortInput.value) || 8728,
          username: mtUserInput.value.trim(),
          password: mtPassInput.value,
        }),
      });
      const info = body && body.data;
      if (!info) throw new Error("Respons router kosong.");
      mtLastInspect = info;
      mtApplySection.hidden = false;
      mtServerIpInput.value = info.suggested_server_ip || "";

      const masters = (info.wireless_interfaces || []).filter(
        (w) => !w.master_interface && w.name !== "wlan-exadrop"
      );
      mtVapMaster.textContent = "";
      if (masters.length === 0) {
        const opt = document.createElement("option");
        opt.value = "";
        opt.textContent = "Tidak ada interface Wi-Fi master";
        mtVapMaster.appendChild(opt);
      } else {
        for (const w of masters) {
          const opt = document.createElement("option");
          opt.value = w.name;
          opt.textContent = w.name + (w.ssid ? " (" + w.ssid + ")" : "");
          mtVapMaster.appendChild(opt);
        }
      }
      if (info.virtual_ap_ssid) {
        mtVapSsid.value = info.virtual_ap_ssid;
      }
      mtSetupMode.value = masters.length > 0 ? "virtual_ap" : "existing_hotspot";
      syncMtSetupModeVisibility();

      const hsNames = (info.hotspots || []).map((h) => h.name + " (" + h.interface + ", dir: " + h.html_directory + ")").join(", ") || "tidak terdeteksi";
      const vapStatus = info.has_virtual_ap
        ? "Aktif" + (info.virtual_ap_ssid ? " (" + info.virtual_ap_ssid + ")" : "")
        : "Belum ada";
      mtRouterSummary.textContent =
        "Terhubung ke " + info.identity + " (" + info.board_name + " • RouterOS " + info.version + ") | " +
        "Hotspot: " + hsNames + " | " +
        "Virtual Wi-Fi Print: " + vapStatus + " | " +
        "FTP: " + (info.ftp_enabled ? "Aktif (:" + info.ftp_port + ")" : "Nonaktif") + " | " +
        "Walled Garden ExaDrop: " + (info.has_exadrop_walled_garden ? "Sudah ada" : "Belum ada");

      mtLeaseChips.textContent = "";
      for (const lease of info.dhcp_leases || []) {
        if (!lease.address) continue;
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "btn btn-secondary btn-sm";
        btn.textContent = (lease.host_name ? lease.host_name + " • " : "") + lease.address;
        btn.addEventListener("click", () => {
          mtServerIpInput.value = lease.address;
        });
        mtLeaseChips.appendChild(btn);
      }

      setMtStatus("Berhasil terhubung ke " + info.identity + ". Periksa opsi di bawah lalu tekan Terapkan.", "success");
    } catch (err) {
      mtApplySection.hidden = true;
      setMtStatus("Gagal terhubung: " + err.message, "error");
    } finally {
      mtInspectBtn.disabled = false;
      mtInspectBtn.textContent = "Hubungkan & Cek Router";
    }
  });

  mtApplyForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    const isVap = mtSetupMode.value === "virtual_ap";
    const ok = await showConfirm(
      isVap ? "Buat Virtual Wi-Fi Print di MikroTik?" : "Terapkan setup ExaDrop ke MikroTik?",
      isVap
        ? "ExaDrop akan membuat SSID print terpisah (wlan-exadrop) tanpa mengganggu Wi-Fi voucher/QRIS yang sudah ada."
        : "Perubahan hanya menambahkan/memperbarui rule berlabel ExaDrop dan membuat backup login.html sebelum diubah.",
      "Terapkan Sekarang"
    );
    if (!ok) return;

    mtApplyBtn.disabled = true;
    mtApplyBtn.textContent = "Menerapkan...";
    mtResultsList.textContent = "";
    mtResultsList.hidden = true;

    const firstHotspot = mtLastInspect && mtLastInspect.hotspots && mtLastInspect.hotspots[0];
    const htmlDir = (firstHotspot && firstHotspot.html_directory) || "hotspot";

    try {
      const body = await apiJson("/api/v1/mikrotik/apply", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          host: mtHostInput.value.trim(),
          port: Number(mtPortInput.value) || 8728,
          ftp_port: (mtLastInspect && mtLastInspect.ftp_port) || 21,
          username: mtUserInput.value.trim(),
          password: mtPassInput.value,
          server_ip: mtServerIpInput.value.trim(),
          server_port: (mtLastInspect && mtLastInspect.server_port) || 8080,
          add_walled_garden: mtOptWg.checked,
          add_dns_static: mtOptDns.checked,
          dns_name: mtDnsNameInput.value.trim() || "print.lokal",
          make_dhcp_static: mtOptDhcp.checked,
          setup_mode: mtSetupMode.value,
          virtual_ap_master_iface: isVap ? (mtVapMaster.value || null) : null,
          virtual_ap_ssid: isVap ? (mtVapSsid.value.trim() || "PRINT-EXADROP") : null,
          virtual_ap_subnet: isVap ? (mtVapSubnet.value.trim() || "192.168.201") : null,
          block_internet: isVap ? mtVapBlockInternet.checked : true,
          login_html_mode: isVap ? "none" : mtLoginMode.value,
          hotspot_html_dir: htmlDir,
        }),
      });

      const steps = body && body.data && Array.isArray(body.data.steps) ? body.data.steps : [];
      renderMtResults(steps);
      if (isVap && mtLastInspect) {
        mtLastInspect.has_virtual_ap = true;
        syncMtSetupModeVisibility();
      }
      setMtStatus("Proses setup selesai. Cek rincian tiap langkah di bawah.", "success");
    } catch (err) {
      setMtStatus("Gagal menerapkan setup: " + err.message, "error");
    } finally {
      mtApplyBtn.disabled = false;
      mtApplyBtn.textContent = "Terapkan ke MikroTik Sekarang";
    }
  });

  mtRemoveVapBtn.addEventListener("click", async () => {
    const ok = await showConfirm(
      "Hapus Virtual Wi-Fi Print?",
      "Semua interface wlan-exadrop, DHCP, Hotspot, firewall isolasi, dan folder hotspot-exadrop buatan ExaDrop akan dihapus. Hotspot voucher/QRIS lama tetap aman.",
      "Ya, Hapus"
    );
    if (!ok) return;

    mtRemoveVapBtn.disabled = true;
    mtRemoveVapBtn.textContent = "Menghapus...";
    const firstHotspot = mtLastInspect && mtLastInspect.hotspots && mtLastInspect.hotspots[0];
    const htmlDir = (firstHotspot && firstHotspot.html_directory) || "hotspot";

    try {
      const body = await apiJson("/api/v1/mikrotik/remove-virtual-ap", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          host: mtHostInput.value.trim(),
          port: Number(mtPortInput.value) || 8728,
          ftp_port: (mtLastInspect && mtLastInspect.ftp_port) || 21,
          username: mtUserInput.value.trim(),
          password: mtPassInput.value,
          hotspot_html_dir: htmlDir,
        }),
      });
      const steps = body && body.data && Array.isArray(body.data.steps) ? body.data.steps : [];
      renderMtResults(steps);
      if (mtLastInspect) {
        mtLastInspect.has_virtual_ap = false;
        syncMtSetupModeVisibility();
      }
      setMtStatus("Virtual Wi-Fi Print selesai dibersihkan.", "success");
    } catch (err) {
      setMtStatus("Gagal menghapus Virtual Wi-Fi Print: " + err.message, "error");
    } finally {
      mtRemoveVapBtn.disabled = false;
      mtRemoveVapBtn.textContent = "Hapus Virtual Wi-Fi Print";
    }
  });

  mtRestoreBtn.addEventListener("click", async () => {
    const ok = await showConfirm(
      "Restore backup login.html?",
      "File hotspot/login.html di MikroTik akan dikembalikan ke versi asli sebelum diubah ExaDrop.",
      "Ya, Restore"
    );
    if (!ok) return;

    const firstHotspot = mtLastInspect && mtLastInspect.hotspots && mtLastInspect.hotspots[0];
    const htmlDir = (firstHotspot && firstHotspot.html_directory) || "hotspot";

    try {
      const body = await apiJson("/api/v1/mikrotik/restore-login", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          host: mtHostInput.value.trim(),
          ftp_port: (mtLastInspect && mtLastInspect.ftp_port) || 21,
          username: mtUserInput.value.trim(),
          password: mtPassInput.value,
          hotspot_html_dir: htmlDir,
        }),
      });
      setMtStatus((body && body.data && body.data.detail) || "login.html berhasil dipulihkan.", "success");
    } catch (err) {
      setMtStatus("Gagal restore backup: " + err.message, "error");
    }
  });

  mikrotikBtn.addEventListener("click", openMikrotikGuide);
  mikrotikCloseBtn.addEventListener("click", () => mikrotikDialog.close());
  mikrotikDoneBtn.addEventListener("click", () => mikrotikDialog.close());

  // Multi-PC Peer Discovery & 1-Click Server Switching
  function setMpStatus(el, msg, kind) {
    el.textContent = msg;
    el.className = "mt-alert" + (kind ? " is-" + kind : "");
    el.hidden = !msg;
  }

  function switchMpTab(tab) {
    const isJoin = tab === "join";
    mpTabJoin.setAttribute("aria-pressed", String(isJoin));
    mpTabSwitch.setAttribute("aria-pressed", String(!isJoin));
    mpPanelJoin.hidden = !isJoin;
    mpPanelSwitch.hidden = isJoin;
  }

  function renderSelfInfo(data) {
    const pinLabel = data && data.self_has_remote_pin ? "PIN Aktif (siap diakses PC lain)" : "PIN Belum Diset";
    const ip = (data && data.self_ip) || appConfig.local_ip || "-";
    const port = (data && data.self_port) || appConfig.port || 8080;
    const host = (data && data.self_hostname) || "PC Ini";
    mpSelfInfo.textContent =
      "PC Ini: " + host + " • " + ip + ":" + port + " • " + pinLabel;
    if (!mpServerIp.value.trim() && ip && ip !== "-") {
      mpServerIp.value = ip;
    }
  }

  function renderDiscoveredPeers(peers) {
    mpPeersList.textContent = "";
    if (!peers || peers.length === 0) {
      return;
    }
    for (const peer of peers) {
      const card = document.createElement("div");
      card.className = "mt-card";
      card.style.marginBottom = "0";
      card.style.display = "flex";
      card.style.alignItems = "center";
      card.style.justifyContent = "space-between";
      card.style.gap = "0.75rem";
      card.style.flexWrap = "wrap";

      const meta = document.createElement("div");
      const title = document.createElement("strong");
      title.textContent = peer.shop_name + " (" + peer.hostname + ")";
      meta.appendChild(title);
      const sub = document.createElement("div");
      sub.className = "mt-hint";
      sub.style.margin = "0.2rem 0 0";
      sub.textContent =
        peer.host +
        ":" +
        peer.port +
        " • v" +
        peer.version +
        " • " +
        (peer.has_remote_pin ? "PIN Aktif" : "Belum Ada PIN di PC Utama");
      meta.appendChild(sub);

      const btnWrap = document.createElement("div");
      btnWrap.style.display = "flex";
      btnWrap.style.gap = "0.4rem";
      btnWrap.style.flexWrap = "wrap";

      const browserBtn = document.createElement("button");
      browserBtn.type = "button";
      browserBtn.className = "btn btn-primary btn-sm";
      browserBtn.textContent = "Buka di Browser";
      browserBtn.addEventListener("click", () => openInSystemBrowser(peer.dashboard_url));

      const link = document.createElement("a");
      link.href = peer.dashboard_url;
      link.className = "btn btn-secondary btn-sm";
      link.textContent = "Buka di App";

      btnWrap.appendChild(browserBtn);
      btnWrap.appendChild(link);
      card.appendChild(meta);
      card.appendChild(btnWrap);
      mpPeersList.appendChild(card);
    }
  }

  async function scanLanPeers() {
    mpScanPeersBtn.disabled = true;
    mpScanPeersBtn.textContent = "Memindai LAN...";
    mpPeersList.textContent = "";
    setMpStatus(mpJoinStatus, "Mencari server ExaDrop lain di jaringan lokal...", "");
    try {
      const body = await apiJson("/api/v1/peers/discover");
      const data = body && body.data;
      if (data) {
        renderSelfInfo(data);
        const peers = Array.isArray(data.peers) ? data.peers : [];
        renderDiscoveredPeers(peers);
        if (peers.length === 0) {
          setMpStatus(
            mpJoinStatus,
            "Belum ditemukan PC server ExaDrop lain di subnet ini. Pastikan ExaDrop aktif di PC utama atau gunakan form IP manual di bawah.",
            ""
          );
        } else {
          setMpStatus(
            mpJoinStatus,
            "Ditemukan " + peers.length + " server ExaDrop lain! Klik Buka Dashboard untuk gabung.",
            "success"
          );
        }
      }
    } catch (err) {
      setMpStatus(mpJoinStatus, "Gagal memindai peer: " + err.message, "error");
    } finally {
      mpScanPeersBtn.disabled = false;
      mpScanPeersBtn.textContent = "Cari PC Server ExaDrop di LAN";
    }
  }

  async function openMultipcDialog() {
    lastTriggerEl = document.activeElement;
    if (appConfig.local_ip) {
      mpServerIp.value = appConfig.local_ip;
    }
    mpSwitchStatus.hidden = true;
    mpResultsList.hidden = true;
    multipcDialog.showModal();
    await scanLanPeers();
  }

  multipcBtn.addEventListener("click", openMultipcDialog);
  multipcCloseBtn.addEventListener("click", () => multipcDialog.close());
  multipcDoneBtn.addEventListener("click", () => multipcDialog.close());
  mpTabJoin.addEventListener("click", () => switchMpTab("join"));
  mpTabSwitch.addEventListener("click", () => switchMpTab("switch"));
  mpScanPeersBtn.addEventListener("click", scanLanPeers);

  function normalizeDashboardUrl(input) {
    let raw = (input || "").trim();
    if (!raw) return "";
    if (!raw.startsWith("http://") && !raw.startsWith("https://")) {
      raw = "http://" + raw;
    }
    raw = raw.replace(/\/+$/, "");
    if (!raw.endsWith("/dashboard")) {
      raw += "/dashboard";
    }
    return raw;
  }

  mpManualForm.addEventListener("submit", (e) => {
    e.preventDefault();
    const url = normalizeDashboardUrl(mpManualHost.value);
    if (!url) return;
    openInSystemBrowser(url);
  });

  if (mpManualInappBtn) {
    mpManualInappBtn.addEventListener("click", () => {
      const url = normalizeDashboardUrl(mpManualHost.value);
      if (!url) return;
      window.location.href = url;
    });
  }

  if (openBrowserBtn) {
    openBrowserBtn.addEventListener("click", () => {
      openInSystemBrowser(window.location.href);
    });
  }

  if (openUploadBtn) {
    openUploadBtn.addEventListener("click", () => {
      const base = (appConfig && appConfig.local_url) || window.location.origin;
      openInSystemBrowser(base.replace(/\/+$/, "") + "/");
    });
  }

  mpMtScanBtn.addEventListener("click", async () => {
    mpMtScanBtn.disabled = true;
    mpMtScanBtn.textContent = "Memindai...";
    mpMtDiscovered.textContent = "";
    try {
      const body = await apiJson("/api/v1/mikrotik/discover");
      const list = body && Array.isArray(body.data) ? body.data : [];
      if (list.length === 0) {
        setMpStatus(mpSwitchStatus, "Tidak ditemukan MikroTik. Masukkan IP router secara manual.", "");
      } else {
        setMpStatus(mpSwitchStatus, "Ditemukan " + list.length + " router. Klik untuk mengisi otomatis.", "success");
        for (const r of list) {
          const chip = document.createElement("button");
          chip.type = "button";
          chip.className = "btn btn-primary btn-sm";
          chip.textContent = (r.identity ? r.identity + " • " : "") + r.host;
          chip.addEventListener("click", () => {
            mpMtHost.value = r.host;
            mpMtPort.value = String(r.api_port);
            mpMtUser.focus();
          });
          mpMtDiscovered.appendChild(chip);
        }
      }
    } catch (err) {
      setMpStatus(mpSwitchStatus, "Gagal scan MikroTik: " + err.message, "error");
    } finally {
      mpMtScanBtn.disabled = false;
      mpMtScanBtn.textContent = "Scan MikroTik di LAN";
    }
  });

  mpSwitchForm.addEventListener("submit", async (e) => {
    e.preventDefault();
    const ok = await showConfirm(
      "Pindahkan Server MikroTik ke PC Ini?",
      "MikroTik akan mengarahkan " +
        (mpDnsName.value.trim() || "print.lokal") +
        ", Walled Garden IP, dan Firewall Isolasi ke " +
        mpServerIp.value.trim() +
        " tanpa menyentuh hotspot/login.html.",
      "Pindahkan Sekarang"
    );
    if (!ok) return;

    mpSwitchBtn.disabled = true;
    mpSwitchBtn.textContent = "Memindahkan...";
    mpResultsList.textContent = "";
    mpResultsList.hidden = true;
    try {
      const body = await apiJson("/api/v1/mikrotik/switch-server", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          host: mpMtHost.value.trim(),
          port: Number(mpMtPort.value) || 8728,
          username: mpMtUser.value.trim(),
          password: mpMtPass.value,
          server_ip: mpServerIp.value.trim(),
          server_port: appConfig.port || 8080,
          dns_name: mpDnsName.value.trim() || "print.lokal",
          make_dhcp_static: mpOptDhcp.checked,
        }),
      });
      const steps = body && body.data && Array.isArray(body.data.steps) ? body.data.steps : [];
      for (const s of steps) {
        const li = document.createElement("li");
        const tag = document.createElement("span");
        tag.className = s.status === "failed" ? "mt-res-fail" : s.status === "skipped" ? "mt-res-skip" : "mt-res-ok";
        tag.textContent = "[" + s.status.toUpperCase() + "] ";
        li.appendChild(tag);
        li.appendChild(document.createTextNode(s.step + ": " + s.detail));
        mpResultsList.appendChild(li);
      }
      mpResultsList.hidden = steps.length === 0;
      setMpStatus(
        mpSwitchStatus,
        "Selesai! Pelanggan di PRINT-EXADROP sekarang otomatis mengarah ke PC ini (" + mpServerIp.value.trim() + ").",
        "success"
      );
    } catch (err) {
      setMpStatus(mpSwitchStatus, "Gagal memindahkan server: " + err.message, "error");
    } finally {
      mpSwitchBtn.disabled = false;
      mpSwitchBtn.textContent = "Pindahkan Server MikroTik ke PC Ini (1 Klik)";
    }
  });

  for (const btn of document.querySelectorAll("[data-copy-target]")) {
    btn.addEventListener("click", () => {
      const id = btn.getAttribute("data-copy-target");
      const target = document.getElementById(id);
      if (!target) return;
      const text = target.textContent || "";
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(text).then(() => {
          const orig = btn.textContent;
          btn.textContent = "Tersalin!";
          window.setTimeout(() => {
            btn.textContent = orig;
          }, 1500);
        });
      }
    });
  }

  soundToggleBtn.addEventListener("click", () => {
    soundEnabled = !soundEnabled;
    localStorage.setItem(STORAGE_KEY_SOUND, String(soundEnabled));
    updateSoundUI();
    if (soundEnabled) playDing(true);
  });

  testSoundBtn.addEventListener("click", () => {
    playDing(true);
    showToast("Tes suara", "Suara notifikasi berfungsi normal.", "info");
  });

  for (const tab of tabBtns) {
    tab.addEventListener("click", () => {
      activeFilter = tab.getAttribute("data-status") || "all";
      for (const t of tabBtns) {
        t.setAttribute("aria-pressed", String(t === tab));
      }
      loadQueue();
    });
  }

  let searchTimer = null;
  searchInput.addEventListener("input", () => {
    searchQuery = searchInput.value;
    if (searchTimer) window.clearTimeout(searchTimer);
    searchTimer = window.setTimeout(() => loadQueue(), 220);
  });

  refreshBtn.addEventListener("click", () => loadQueue());

  cleanupCompletedBtn.addEventListener("click", async () => {
    const ok = await showConfirm(
      "Bersihkan semua file selesai?",
      "Semua antrian berstatus Selesai beserta file fisiknya akan dihapus permanen dari PC kasir.",
      "Bersihkan Sekarang"
    );
    if (!ok) return;

    try {
      const body = await apiJson("/api/v1/print-queue/cleanup/completed", { method: "POST" });
      const d = body && body.data ? body.data : { deleted_jobs: 0, deleted_files: 0, freed_bytes: 0 };
      showToast(
        "Pembersihan selesai",
        d.deleted_jobs + " antrian (" + formatBytes(d.freed_bytes) + ") dihapus.",
        "success"
      );
      await loadQueue();
    } catch (err) {
      showToast("Gagal membersihkan file", err.message, "error");
    }
  });

  cleanupOldBtn.addEventListener("click", async () => {
    const hrs = appConfig.auto_cleanup_hours || 24;
    const ok = await showConfirm(
      "Hapus file lama (> " + hrs + " jam)?",
      "Semua file selesai yang usianya lebih dari " + hrs + " jam akan dihapus permanen.",
      "Hapus File Lama"
    );
    if (!ok) return;

    try {
      const body = await apiJson("/api/v1/print-queue/cleanup/old", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ hours: hrs, include_pending: false }),
      });
      const d = body && body.data ? body.data : { deleted_jobs: 0, deleted_files: 0, freed_bytes: 0 };
      showToast(
        "File lama dibersihkan",
        d.deleted_jobs + " antrian (" + formatBytes(d.freed_bytes) + ") dihapus.",
        "success"
      );
      await loadQueue();
    } catch (err) {
      showToast("Gagal menghapus file lama", err.message, "error");
    }
  });

  function setSseStatus(online, label) {
    ssePill.classList.toggle("is-online", online);
    ssePill.classList.toggle("is-offline", !online);
    sseText.textContent = label;
  }

  function connectSse() {
    if (eventSource) {
      eventSource.close();
      eventSource = null;
    }

    setSseStatus(false, "Menghubungkan...");
    eventSource = new EventSource("/api/v1/realtime/sse");

    eventSource.onopen = () => {
      setSseStatus(true, "Terhubung Realtime");
    };

    eventSource.onmessage = (evt) => {
      let data = null;
      try {
        data = JSON.parse(evt.data);
      } catch {
        return;
      }
      if (!data || !data.event) return;

      if (data.event === "job_created" && data.payload && data.payload.job) {
        const job = data.payload.job;
        highlightedIds.add(job.id);
        window.setTimeout(() => highlightedIds.delete(job.id), 3000);
        playDing(false);
        const sender = job.customer_name && job.customer_name.trim() ? job.customer_name : "Tanpa Nama";
        showToast(
          "File Baru Masuk: " + job.queue_code,
          sender + " (" + job.total_files + " file • " + formatBytes(job.total_size_bytes) + ")",
          "info"
        );
        loadQueue();
      } else if (
        data.event === "job_updated" ||
        data.event === "job_deleted" ||
        data.event === "cleanup_completed"
      ) {
        loadQueue();
      } else if (data.event === "tunnel_status_changed") {
        loadTunnelStatus();
      }
    };

    eventSource.onerror = () => {
      setSseStatus(false, "Menyambungkan ulang...");
    };
  }

  // Periodically refresh relative timestamps without losing state
  window.setInterval(() => {
    if (!anyModalOpen() && jobs.length > 0) {
      renderQueue();
    }
  }, 30000);

  // Unlock AudioContext on first user gesture anywhere on page
  document.addEventListener(
    "pointerdown",
    () => {
      ensureAudioContext();
    },
    { once: true }
  );

  const isRemoteHost =
    window.location.hostname !== "127.0.0.1" &&
    window.location.hostname !== "localhost" &&
    window.location.hostname !== "[::1]";
  if (isRemoteHost) {
    if (remoteModeBanner && remoteModeText) {
      remoteModeText.textContent =
        "Mode Multi-PC: terhubung ke PC Server Utama (" + window.location.host + ")";
      remoteModeBanner.hidden = false;
    }
    if (remoteModeBackBtn) {
      remoteModeBackBtn.href = "http://127.0.0.1:8080/dashboard";
    }
    if (multipcBtn) multipcBtn.hidden = true;
    if (mikrotikBtn) mikrotikBtn.hidden = true;
    if (openBrowserBtn) openBrowserBtn.hidden = true;
  }

  updateSoundUI();
  loadConfig();
  loadQueue();
  loadTunnelStatus();
  connectSse();
})();
