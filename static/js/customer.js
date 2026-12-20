(function () {
  "use strict";

  const config = {
    shopName: "ExaDrop Print Center",
    maxFileSizeMb: 25,
    maxFilesPerUpload: 20,
    localUrl: window.location.origin,
  };

  /** @type {Array<{id: string, file: File, thumbUrl: string | null, tooLarge: boolean}>} */
  let selectedFiles = [];
  let isUploading = false;

  const shopNameEl = document.getElementById("shop-name");
  const fallbackUrlEl = document.getElementById("fallback-url");
  const openBrowserLink = document.getElementById("open-browser-link");
  const copyUrlBtn = document.getElementById("copy-url-btn");
  const copyStatusEl = document.getElementById("copy-status");
  const limitsEl = document.getElementById("upload-limits");

  const form = document.getElementById("upload-form");
  const customerNameInput = document.getElementById("customer-name");
  const accessCodeField = document.getElementById("access-code-field");
  const accessCodeInput = document.getElementById("access-code");
  const connectionBadgeText = document.getElementById("connection-badge-text");
  const pickImages = document.getElementById("pick-images");
  const pickDocs = document.getElementById("pick-docs");
  const pickAny = document.getElementById("pick-any");

  const selectedSection = document.getElementById("selected-section");
  const selectedTitle = document.getElementById("selected-title");
  const fileListEl = document.getElementById("file-list");
  const clearFilesBtn = document.getElementById("clear-files-btn");

  const errorBox = document.getElementById("error-box");
  const progressWrap = document.getElementById("progress-wrap");
  const progressEl = document.getElementById("upload-progress");
  const progressPercent = document.getElementById("progress-percent");
  const progressBytes = document.getElementById("progress-bytes");
  const submitBtn = document.getElementById("submit-btn");

  const uploadCard = document.getElementById("upload-card");
  const successCard = document.getElementById("success-card");
  const successHeading = document.getElementById("success-heading");
  const successQueueCode = document.getElementById("success-queue-code");
  const sentFilesList = document.getElementById("sent-files-list");
  const sendMoreBtn = document.getElementById("send-more-btn");

  function formatBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
    const units = ["B", "KB", "MB", "GB"];
    const i = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
    const val = bytes / Math.pow(1024, i);
    return (i === 0 ? val.toFixed(0) : val.toFixed(val >= 10 ? 1 : 2)) + " " + units[i];
  }

  function getBadgeInfo(fileName) {
    const ext = (fileName.split(".").pop() || "").toLowerCase();
    if (ext === "pdf") return { label: "PDF", cls: "file-badge--pdf" };
    if (ext === "doc" || ext === "docx" || ext === "odt" || ext === "rtf") {
      return { label: "DOC", cls: "file-badge--word" };
    }
    if (ext === "xls" || ext === "xlsx" || ext === "csv" || ext === "ods") {
      return { label: "XLS", cls: "file-badge--excel" };
    }
    if (ext === "ppt" || ext === "pptx" || ext === "odp") {
      return { label: "PPT", cls: "file-badge--ppt" };
    }
    if (["jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif"].includes(ext)) {
      return { label: "IMG", cls: "file-badge--image" };
    }
    return { label: (ext || "FILE").slice(0, 4).toUpperCase(), cls: "" };
  }

  function showError(msg) {
    errorBox.textContent = msg;
    errorBox.hidden = false;
  }

  function clearError() {
    errorBox.textContent = "";
    errorBox.hidden = true;
  }

  function updateFallbackUrl(url) {
    fallbackUrlEl.textContent = url;
    openBrowserLink.href = url;
  }

  function loadConfig() {
    if (window.location.protocol === "https:" && connectionBadgeText) {
      connectionBadgeText.textContent = "Upload Online Terhubung";
    }
    updateFallbackUrl(window.location.origin);
    fetch("/api/v1/print-queue/config")
      .then((res) => (res.ok ? res.json() : null))
      .then((body) => {
        if (!body || !body.data) return;
        const d = body.data;
        if (d.shop_name) {
          config.shopName = d.shop_name;
          shopNameEl.textContent = d.shop_name;
          document.title = "Kirim File Print - " + d.shop_name;
        }
        if (d.max_file_size_mb) config.maxFileSizeMb = d.max_file_size_mb;
        if (d.max_files_per_upload) config.maxFilesPerUpload = d.max_files_per_upload;
        if (d.local_url) {
          config.localUrl = d.local_url;
          updateFallbackUrl(d.local_url);
        }
        if (accessCodeField) {
          accessCodeField.hidden = !d.requires_access_code;
          if (accessCodeInput) accessCodeInput.required = Boolean(d.requires_access_code);
        }
        limitsEl.textContent =
          "Maks. " + config.maxFileSizeMb + " MB per file • hingga " + config.maxFilesPerUpload + " file sekali kirim";
      })
      .catch(() => {
        // Keep defaults for ultra-reliable offline load
      });
  }

  function addFiles(fileList) {
    if (!fileList || fileList.length === 0) return;
    clearError();

    const maxBytes = config.maxFileSizeMb * 1024 * 1024;
    let skippedDup = 0;
    let skippedLimit = 0;

    for (const file of Array.from(fileList)) {
      const exists = selectedFiles.some(
        (item) =>
          item.file.name === file.name &&
          item.file.size === file.size &&
          item.file.lastModified === file.lastModified
      );
      if (exists) {
        skippedDup += 1;
        continue;
      }
      if (selectedFiles.length >= config.maxFilesPerUpload) {
        skippedLimit += 1;
        continue;
      }

      const isPreviewImage =
        file.type &&
        ["image/jpeg", "image/png", "image/gif", "image/webp", "image/bmp"].includes(file.type);
      const thumbUrl = isPreviewImage ? URL.createObjectURL(file) : null;

      selectedFiles.push({
        id: Math.random().toString(36).slice(2) + Date.now().toString(36),
        file,
        thumbUrl,
        tooLarge: file.size > maxBytes,
      });
    }

    if (skippedLimit > 0) {
      showError(
        "Maksimal " + config.maxFilesPerUpload + " file per pengiriman. Beberapa file tidak ditambahkan."
      );
    } else if (skippedDup > 0 && selectedFiles.length > 0) {
      // No hard error for duplicate skip
    }

    renderSelectedFiles();
  }

  function removeFile(id) {
    const idx = selectedFiles.findIndex((item) => item.id === id);
    if (idx === -1) return;
    const [removed] = selectedFiles.splice(idx, 1);
    if (removed.thumbUrl) URL.revokeObjectURL(removed.thumbUrl);
    clearError();
    renderSelectedFiles();
  }

  function clearAllFiles() {
    for (const item of selectedFiles) {
      if (item.thumbUrl) URL.revokeObjectURL(item.thumbUrl);
    }
    selectedFiles = [];
    clearError();
    renderSelectedFiles();
  }

  function renderSelectedFiles() {
    fileListEl.textContent = "";
    if (selectedFiles.length === 0) {
      selectedSection.hidden = true;
      return;
    }

    selectedSection.hidden = false;
    selectedTitle.textContent = "File Terpilih (" + selectedFiles.length + ")";

    for (const item of selectedFiles) {
      const li = document.createElement("li");
      li.className = "file-item" + (item.tooLarge ? " is-invalid" : "");

      if (item.thumbUrl) {
        const img = document.createElement("img");
        img.className = "file-thumb";
        img.src = item.thumbUrl;
        img.alt = "";
        li.appendChild(img);
      } else {
        const badgeInfo = getBadgeInfo(item.file.name);
        const badge = document.createElement("span");
        badge.className = "file-badge " + badgeInfo.cls;
        badge.textContent = badgeInfo.label;
        badge.setAttribute("aria-hidden", "true");
        li.appendChild(badge);
      }

      const meta = document.createElement("div");
      meta.className = "file-meta";

      const nameEl = document.createElement("span");
      nameEl.className = "file-name";
      nameEl.textContent = item.file.name;
      meta.appendChild(nameEl);

      const sizeEl = document.createElement("span");
      sizeEl.className = "file-size";
      sizeEl.textContent = formatBytes(item.file.size);
      meta.appendChild(sizeEl);

      if (item.tooLarge) {
        const warnEl = document.createElement("span");
        warnEl.className = "file-error";
        warnEl.textContent = "Melebihi batas " + config.maxFileSizeMb + " MB — hapus file ini";
        meta.appendChild(warnEl);
      }

      li.appendChild(meta);

      const removeBtn = document.createElement("button");
      removeBtn.type = "button";
      removeBtn.className = "btn btn-danger-outline btn-sm";
      removeBtn.textContent = "Hapus";
      removeBtn.disabled = isUploading;
      removeBtn.addEventListener("click", () => removeFile(item.id));
      li.appendChild(removeBtn);

      fileListEl.appendChild(li);
    }
  }

  function resetInputAfterPick(input) {
    input.addEventListener("change", () => {
      addFiles(input.files);
      // Clear value so picking the same file again triggers change event
      input.value = "";
    });
  }

  resetInputAfterPick(pickImages);
  resetInputAfterPick(pickDocs);
  resetInputAfterPick(pickAny);

  clearFilesBtn.addEventListener("click", () => {
    if (isUploading) return;
    clearAllFiles();
  });

  copyUrlBtn.addEventListener("click", () => {
    const text = config.localUrl || window.location.origin;
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard
        .writeText(text)
        .then(() => {
          copyStatusEl.textContent = "Alamat disalin!";
        })
        .catch(() => fallbackCopy(text));
    } else {
      fallbackCopy(text);
    }
  });

  function fallbackCopy(text) {
    const ta = document.createElement("textarea");
    ta.value = text;
    ta.setAttribute("readonly", "");
    ta.style.position = "fixed";
    ta.style.opacity = "0";
    document.body.appendChild(ta);
    ta.select();
    try {
      document.execCommand("copy");
      copyStatusEl.textContent = "Alamat disalin!";
    } catch {
      copyStatusEl.textContent = "Silakan salin manual alamat di atas.";
    }
    document.body.removeChild(ta);
  }

  form.addEventListener("submit", (e) => {
    e.preventDefault();
    if (isUploading) return;

    clearError();

    if (selectedFiles.length === 0) {
      showError("Silakan pilih minimal 1 file foto atau dokumen terlebih dahulu.");
      return;
    }

    const oversized = selectedFiles.find((item) => item.tooLarge);
    if (oversized) {
      showError(
        'File "' +
          oversized.file.name +
          '" melebihi batas ' +
          config.maxFileSizeMb +
          " MB. Hapus file tersebut sebelum mengirim."
      );
      return;
    }

    const formData = new FormData();
    const customerName = customerNameInput.value.trim();
    if (customerName) {
      formData.append("customer_name", customerName);
    }
    if (accessCodeField && !accessCodeField.hidden && accessCodeInput && accessCodeInput.value.trim()) {
      formData.append("access_code", accessCodeInput.value.trim());
    }
    for (const item of selectedFiles) {
      formData.append("files", item.file, item.file.name);
    }

    isUploading = true;
    submitBtn.disabled = true;
    clearFilesBtn.disabled = true;
    progressWrap.hidden = false;
    progressEl.value = 0;
    progressPercent.textContent = "0%";
    const totalBytes = selectedFiles.reduce((acc, item) => acc + item.file.size, 0);
    progressBytes.textContent = "0 B / " + formatBytes(totalBytes);
    renderSelectedFiles();

    const xhr = new XMLHttpRequest();
    xhr.open("POST", "/api/v1/print-queue/uploads", true);

    xhr.upload.addEventListener("progress", (evt) => {
      if (evt.lengthComputable && evt.total > 0) {
        const pct = Math.min(100, Math.round((evt.loaded / evt.total) * 100));
        progressEl.value = pct;
        progressPercent.textContent = pct + "%";
        progressBytes.textContent = formatBytes(evt.loaded) + " / " + formatBytes(evt.total);
      }
    });

    xhr.addEventListener("load", () => {
      isUploading = false;
      submitBtn.disabled = false;
      clearFilesBtn.disabled = false;

      let parsed = null;
      try {
        parsed = JSON.parse(xhr.responseText || "{}");
      } catch {
        parsed = null;
      }

      if (xhr.status >= 200 && xhr.status < 300 && parsed && parsed.data) {
        showSuccess(parsed.data);
        return;
      }

      progressWrap.hidden = true;
      const errCode = parsed && parsed.code;
      if (errCode === "FILE_TOO_LARGE") {
        showError("Ukuran file melebihi batas maksimal " + config.maxFileSizeMb + " MB.");
      } else if (errCode === "TOO_MANY_FILES") {
        showError("Jumlah file melebihi batas maksimal " + config.maxFilesPerUpload + " file.");
      } else if (errCode === "NO_FILES_UPLOADED") {
        showError("Tidak ada file yang diterima. Silakan pilih file kembali.");
      } else if (errCode === "INVALID_UPLOAD_CODE") {
        showError("Kode akses toko salah atau belum diisi. Minta kode ke kasir.");
      } else if (errCode === "RATE_LIMITED") {
        showError("Terlalu banyak percobaan upload. Tunggu sebentar lalu coba lagi.");
      } else {
        showError((parsed && parsed.message) || "Gagal mengirim file. Pastikan koneksi stabil.");
      }
      renderSelectedFiles();
    });

    xhr.addEventListener("error", () => {
      isUploading = false;
      submitBtn.disabled = false;
      clearFilesBtn.disabled = false;
      progressWrap.hidden = true;
      showError("Koneksi terputus saat mengunggah. Pastikan HP tetap terhubung ke Wi-Fi toko lalu coba lagi.");
      renderSelectedFiles();
    });

    xhr.send(formData);
  });

  function showSuccess(job) {
    progressWrap.hidden = true;
    successQueueCode.textContent = job.queue_code || "#01";
    sentFilesList.textContent = "";

    const files = Array.isArray(job.files) ? job.files : [];
    for (const f of files) {
      const li = document.createElement("li");
      li.textContent = "• " + f.original_name + " (" + formatBytes(f.size_bytes) + ")";
      sentFilesList.appendChild(li);
    }

    clearAllFiles();
    customerNameInput.value = "";
    uploadCard.hidden = true;
    successCard.hidden = false;
    successHeading.focus();
  }

  sendMoreBtn.addEventListener("click", () => {
    successCard.hidden = true;
    uploadCard.hidden = false;
    clearError();
    customerNameInput.focus();
  });

  loadConfig();
})();
