import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { STLLoader } from "three/addons/loaders/STLLoader.js";

const state = {
  printers: [],
  resins: [],
  plate: null,
  selectedId: null,
  tool: "orbit", // "orbit" | "move"
  modelGroups: new Map(), // modelId -> { group, partMesh }
  dragging: null,
};

const els = {
  sidecarStatus: document.getElementById("sidecar-status"),
  printerSelect: document.getElementById("printer-select"),
  resinSelect: document.getElementById("resin-select"),
  plateCount: document.getElementById("plate-count"),
  dropzone: document.getElementById("dropzone"),
  stlInput: document.getElementById("stl-input"),
  modelsList: document.getElementById("models-list"),
  autoOrient: document.getElementById("auto-orient"),
  autoSupports: document.getElementById("auto-supports"),
  expNormal: document.getElementById("exp-normal"),
  expBottom: document.getElementById("exp-bottom"),
  expMode: document.getElementById("exp-mode"),
  sidebarError: document.getElementById("sidebar-error"),
  exportStatus: document.getElementById("export-status"),
  exportFormat: document.getElementById("export-format"),
  exportBtn: document.getElementById("export-btn"),
  viewport: document.getElementById("viewport"),
  plateDims: document.getElementById("plate-dims"),
  hudHint: document.getElementById("hud-hint"),
  emptyHint: document.getElementById("empty-hint"),
  toolOrbit: document.getElementById("tool-orbit"),
  toolMove: document.getElementById("tool-move"),
  arrangeBtn: document.getElementById("arrange-btn"),
  resetCamBtn: document.getElementById("reset-cam-btn"),
  transformBar: document.getElementById("transform-bar"),
  selModelName: document.getElementById("sel-model-name"),
  selOrientBtn: document.getElementById("sel-orient-btn"),
  selMirrorBtn: document.getElementById("sel-mirror-btn"),
  selDupBtn: document.getElementById("sel-dup-btn"),
  tX: document.getElementById("t-x"),
  tY: document.getElementById("t-y"),
  tRx: document.getElementById("t-rx"),
  tRy: document.getElementById("t-ry"),
  tRz: document.getElementById("t-rz"),
  tScale: document.getElementById("t-scale"),
  advToggle: document.getElementById("advanced-toggle"),
  advClose: document.getElementById("advanced-close"),
  advDrawer: document.getElementById("advanced-drawer"),
  advBackdrop: document.getElementById("drawer-backdrop"),
  ambientTemp: document.getElementById("ambient-temp"),
  layerHeight: document.getElementById("layer-height"),
  vatPreheated: document.getElementById("vat-preheated"),
  kMacchina: document.getElementById("k-macchina"),
  applyAdvBtn: document.getElementById("apply-adv-btn"),
  calNote: document.getElementById("cal-note"),
  occupancyLabel: document.getElementById("occupancy-label"),
  chart: document.getElementById("jacobs-chart"),
  peelMeterVal: document.getElementById("peel-meter-val"),
  peelFill: document.getElementById("peel-fill"),
  advTableBody: document.getElementById("adv-table-body"),
  diagnosticsList: document.getElementById("diagnostics-list"),
  todosList: document.getElementById("todos-list"),
  sdcpIp: document.getElementById("sdcp-ip"),
  sdcpSizeMb: document.getElementById("sdcp-size-mb"),
  sdcpBtn: document.getElementById("sdcp-estimate-btn"),
  sdcpOutput: document.getElementById("sdcp-output"),
};

// Three.js scene setup (Z-up STL mapped to Y-up Three.js: X->X, Y->-Z, Z->Y).
const scene = new THREE.Scene();
scene.background = new THREE.Color(0x111214);

const camera = new THREE.PerspectiveCamera(38, 1, 1, 2000);
const renderer = new THREE.WebGLRenderer({ antialias: true });
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
els.viewport.appendChild(renderer.domElement);

const controls = new OrbitControls(camera, renderer.domElement);
controls.enableDamping = true;
controls.dampingFactor = 0.08;
controls.maxPolarAngle = Math.PI * 0.495;

scene.add(new THREE.HemisphereLight(0xf2f3f5, 0x26292e, 0.85));
const keyLight = new THREE.DirectionalLight(0xffffff, 1.15);
keyLight.position.set(160, 260, 180);
scene.add(keyLight);
const rimLight = new THREE.DirectionalLight(0xe5a00d, 0.25);
rimLight.position.set(-180, 120, -160);
scene.add(rimLight);

const plateGroup = new THREE.Group();
const modelsGroup = new THREE.Group();
scene.add(plateGroup, modelsGroup);

const stlLoader = new STLLoader();
const raycaster = new THREE.Raycaster();
const pointer = new THREE.Vector2();
const groundPlane = new THREE.Plane(new THREE.Vector3(0, 1, 0), 0);

const partMatDefault = new THREE.MeshStandardMaterial({
  color: 0x9aa3b2,
  roughness: 0.42,
  metalness: 0.18,
});
const partMatSelected = new THREE.MeshStandardMaterial({
  color: 0xd8dee9,
  emissive: 0x3a2906,
  roughness: 0.38,
  metalness: 0.2,
});
const supportMat = new THREE.MeshStandardMaterial({
  color: 0xe5a00d,
  roughness: 0.5,
  metalness: 0.1,
});
const raftMat = new THREE.MeshStandardMaterial({
  color: 0x3c4149,
  roughness: 0.75,
  metalness: 0.15,
});

function resizeRenderer() {
  const w = els.viewport.clientWidth || 640;
  const h = els.viewport.clientHeight || 480;
  camera.aspect = w / h;
  camera.updateProjectionMatrix();
  renderer.setSize(w, h, false);
}

function resetCamera(printer) {
  const bx = printer?.build_volume_mm?.x ?? 211.68;
  const by = printer?.build_volume_mm?.y ?? 118.37;
  const bz = printer?.build_volume_mm?.z ?? 220;
  const dist = Math.max(bx, by, bz) * 1.45;
  camera.position.set(dist * 0.72, dist * 0.58, dist * 0.82);
  controls.target.set(0, bz * 0.16, 0);
  controls.update();
}

function drawBuildPlate(printer) {
  plateGroup.clear();
  if (!printer) return;
  const { x, y, z } = printer.build_volume_mm;
  els.plateDims.textContent = `${x.toFixed(1)} × ${y.toFixed(1)} × ${z.toFixed(0)} mm`;

  const slab = new THREE.Mesh(
    new THREE.BoxGeometry(x, 2, y),
    new THREE.MeshStandardMaterial({ color: 0x1c1f24, roughness: 0.7, metalness: 0.35 }),
  );
  slab.position.set(0, -1, 0);
  plateGroup.add(slab);

  const grid = new THREE.GridHelper(
    Math.max(x, y),
    Math.round(Math.max(x, y) / 10),
    0x3b4048,
    0x25282e,
  );
  grid.position.y = 0.05;
  grid.scale.set(x / Math.max(x, y), 1, y / Math.max(x, y));
  plateGroup.add(grid);

  const edges = new THREE.EdgesGeometry(new THREE.BoxGeometry(x, z, y));
  const line = new THREE.LineSegments(
    edges,
    new THREE.LineBasicMaterial({ color: 0x2d3138, transparent: true, opacity: 0.7 }),
  );
  line.position.set(0, z / 2, 0);
  plateGroup.add(line);
}

function setTool(tool) {
  state.tool = tool;
  els.toolOrbit.classList.toggle("active", tool === "orbit");
  els.toolMove.classList.toggle("active", tool === "move");
  els.hudHint.textContent =
    tool === "move"
      ? "Trascina un modello sul piatto per spostarlo"
      : "Clicca un modello per selezionarlo";
}

function updateSelectionVisuals() {
  for (const [id, entry] of state.modelGroups.entries()) {
    entry.partMesh.material = id === state.selectedId ? partMatSelected : partMatDefault;
  }
  for (const li of els.modelsList.querySelectorAll(".model-item")) {
    li.classList.toggle("selected", li.dataset.id === state.selectedId);
  }
  const m = state.plate?.models?.find((item) => item.id === state.selectedId);
  if (!m) {
    els.transformBar.hidden = true;
    return;
  }
  els.transformBar.hidden = false;
  els.selModelName.textContent = m.name;
  els.tX.value = m.offset_x_mm.toFixed(1);
  els.tY.value = m.offset_y_mm.toFixed(1);
  els.tRx.value = m.rx_deg.toFixed(0);
  els.tRy.value = m.ry_deg.toFixed(0);
  els.tRz.value = (m.rz_deg ?? 0).toFixed(0);
  els.tScale.value = Math.round((m.scale ?? 1) * 100);
}

function selectModel(id) {
  state.selectedId = id;
  updateSelectionVisuals();
}

async function syncModels3D(models) {
  modelsGroup.clear();
  state.modelGroups.clear();
  els.emptyHint.hidden = models.length > 0;

  if (state.selectedId && !models.some((m) => m.id === state.selectedId)) {
    state.selectedId = models[0]?.id ?? null;
  } else if (!state.selectedId && models.length > 0) {
    state.selectedId = models[0].id;
  }

  for (const m of models) {
    try {
      const geo = await stlLoader.loadAsync(
        `/api/plate/models/${encodeURIComponent(m.id)}/stl?v=${Date.now()}`,
      );
      geo.computeVertexNormals();
      geo.rotateX(-Math.PI / 2);

      const group = new THREE.Group();
      group.position.set(m.offset_x_mm, 0, -m.offset_y_mm);
      group.userData.modelId = m.id;

      const partMesh = new THREE.Mesh(
        geo,
        m.id === state.selectedId ? partMatSelected : partMatDefault,
      );
      partMesh.userData.modelId = m.id;
      group.add(partMesh);

      if (m.supports) {
        const { raft, pillars } = m.supports;
        const rw = Math.max(1, raft.max_x - raft.min_x);
        const rd = Math.max(1, raft.max_y - raft.min_y);
        const rcX = 0.5 * (raft.min_x + raft.max_x);
        const rcY = 0.5 * (raft.min_y + raft.max_y);
        const raftMesh = new THREE.Mesh(new THREE.BoxGeometry(rw, raft.thickness_mm, rd), raftMat);
        raftMesh.position.set(rcX, raft.thickness_mm / 2, -rcY);
        raftMesh.userData.modelId = m.id;
        group.add(raftMesh);

        for (const p of pillars) {
          const h = Math.max(0.4, p.z_top - p.z_base);
          const pillar = new THREE.Mesh(
            new THREE.CylinderGeometry(p.tip_diameter_mm * 0.5, p.shaft_diameter_mm * 0.5, h, 6),
            supportMat,
          );
          pillar.position.set(p.x, p.z_base + h / 2, -p.y);
          pillar.userData.modelId = m.id;
          group.add(pillar);
        }
      }

      modelsGroup.add(group);
      state.modelGroups.set(m.id, { group, partMesh });
    } catch (err) {
      showError(`Errore caricamento 3D (${m.name}): ${err.message}`);
    }
  }
  updateSelectionVisuals();
}

function getPointerNDC(event) {
  const rect = renderer.domElement.getBoundingClientRect();
  pointer.x = ((event.clientX - rect.left) / rect.width) * 2 - 1;
  pointer.y = -((event.clientY - rect.top) / rect.height) * 2 + 1;
}

renderer.domElement.addEventListener("pointerdown", (e) => {
  if (e.button !== 0) return;
  getPointerNDC(e);
  raycaster.setFromCamera(pointer, camera);
  const hits = raycaster.intersectObjects(modelsGroup.children, true);
  if (hits.length > 0) {
    const modelId = hits[0].object.userData.modelId;
    if (modelId) {
      selectModel(modelId);
      if (state.tool === "move") {
        const hitPt = new THREE.Vector3();
        if (raycaster.ray.intersectPlane(groundPlane, hitPt)) {
          const entry = state.modelGroups.get(modelId);
          state.dragging = {
            modelId,
            offsetX: entry.group.position.x - hitPt.x,
            offsetZ: entry.group.position.z - hitPt.z,
          };
          controls.enabled = false;
        }
      }
    }
  }
});

renderer.domElement.addEventListener("pointermove", (e) => {
  if (!state.dragging) return;
  getPointerNDC(e);
  raycaster.setFromCamera(pointer, camera);
  const hitPt = new THREE.Vector3();
  if (raycaster.ray.intersectPlane(groundPlane, hitPt)) {
    const entry = state.modelGroups.get(state.dragging.modelId);
    if (!entry) return;
    const printer = state.printers.find((p) => p.id === state.plate?.settings?.printer_id);
    const halfX = (printer?.build_volume_mm?.x ?? 200) * 0.5;
    const halfY = (printer?.build_volume_mm?.y ?? 120) * 0.5;
    const nx = Math.max(-halfX, Math.min(halfX, hitPt.x + state.dragging.offsetX));
    const nz = Math.max(-halfY, Math.min(halfY, hitPt.z + state.dragging.offsetZ));
    entry.group.position.x = nx;
    entry.group.position.z = nz;
    els.tX.value = nx.toFixed(1);
    els.tY.value = (-nz).toFixed(1);
  }
});

window.addEventListener("pointerup", async () => {
  if (!state.dragging) return;
  const { modelId } = state.dragging;
  state.dragging = null;
  controls.enabled = true;
  const entry = state.modelGroups.get(modelId);
  if (!entry) return;
  await patchModel(modelId, {
    offset_x_mm: Number(entry.group.position.x.toFixed(2)),
    offset_y_mm: Number((-entry.group.position.z).toFixed(2)),
  });
});

function animate() {
  requestAnimationFrame(animate);
  controls.update();
  renderer.render(scene, camera);
}

async function apiJson(url, options = {}) {
  const res = await fetch(url, options);
  const raw = await res.text();
  let data = null;
  try {
    data = raw ? JSON.parse(raw) : null;
  } catch {
    data = null;
  }
  if (!res.ok) {
    throw new Error(data?.error?.message || raw || `HTTP ${res.status}`);
  }
  return data;
}

function showError(msg) {
  els.sidebarError.textContent = msg;
  els.sidebarError.hidden = !msg;
}

function showStatus(msg) {
  els.exportStatus.textContent = msg;
  els.exportStatus.hidden = !msg;
}

function renderChart(points, activeLayerMm) {
  const w = 420;
  const h = 160;
  const pad = { top: 16, right: 16, bottom: 26, left: 38 };
  const innerW = w - pad.left - pad.right;
  const innerH = h - pad.top - pad.bottom;
  const maxY = Math.max(4, ...points.map((p) => p.exposure_s * 1.15));
  const sx = (um) => pad.left + ((um - 20) / 130) * innerW;
  const sy = (s) => pad.top + innerH - (s / maxY) * innerH;

  let grid = "";
  for (let i = 0; i <= 3; i++) {
    const val = (maxY * i) / 3;
    const y = sy(val);
    grid += `<line x1="${pad.left}" y1="${y}" x2="${w - pad.right}" y2="${y}" stroke="rgba(255,255,255,0.07)" />`;
    grid += `<text x="${pad.left - 6}" y="${y + 4}" text-anchor="end" fill="#6b7280" font-size="10">${val.toFixed(1)}s</text>`;
  }
  const pathD = points
    .map((p, i) => `${i === 0 ? "M" : "L"} ${sx(p.layer_um).toFixed(1)} ${sy(p.exposure_s).toFixed(1)}`)
    .join(" ");
  const activeUm = Math.round(activeLayerMm * 1000);
  const dots = points
    .map((p) => {
      const hit = Math.abs(p.layer_um - activeUm) < 1;
      return `<circle cx="${sx(p.layer_um).toFixed(1)}" cy="${sy(p.exposure_s).toFixed(1)}" r="${hit ? 4.5 : 3}" fill="${hit ? "#e5a00d" : "#a0a6b1"}" />
      <text x="${sx(p.layer_um).toFixed(1)}" y="${h - 8}" text-anchor="middle" fill="#6b7280" font-size="10">${p.layer_um}</text>`;
    })
    .join("");
  els.chart.innerHTML = `${grid}<path d="${pathD}" fill="none" stroke="#e5a00d" stroke-width="2" />${dots}`;
}

function renderPlate(resp, reloadMeshes = true) {
  state.plate = resp.plate;
  const { settings, models, last_triangulation: tri } = resp.plate;
  const sc = resp.sidecars;

  const prusaOk = Boolean(sc?.prusa_slicer_path);
  const uvOk = Boolean(sc?.uvtools_path);
  els.sidecarStatus.textContent = `PrusaSlicer ${prusaOk ? "pronto" : "assente"} · UVtools ${uvOk ? "pronto" : "assente"}`;

  els.printerSelect.value = settings.printer_id;
  els.resinSelect.value = settings.resin_id;
  els.autoOrient.checked = settings.auto_orient;
  els.autoSupports.checked = settings.auto_supports;
  els.ambientTemp.value = settings.ambient_temp_c;
  els.layerHeight.value = settings.layer_height_mm;
  els.vatPreheated.checked = settings.vat_preheated;
  els.kMacchina.value = settings.k_macchina.toFixed(2);
  els.plateCount.textContent = String(models.length);

  const activePrinter = state.printers.find((p) => p.id === settings.printer_id);
  drawBuildPlate(activePrinter);

  els.modelsList.innerHTML = "";
  for (const m of models) {
    const li = document.createElement("li");
    li.className = "model-item";
    li.dataset.id = m.id;
    li.addEventListener("click", () => selectModel(m.id));
    const info = document.createElement("div");
    info.className = "model-info";
    const name = document.createElement("span");
    name.className = "model-name";
    name.textContent = m.name;
    const pillars = m.supports ? `${m.supports.pillars.length} supporti` : "senza supporti";
    const sub = document.createElement("span");
    sub.className = "model-sub";
    sub.textContent = `${m.analysis.volume_cm3.toFixed(1)} cm³ · rot ${m.rx_deg}°/${m.ry_deg}° · ${pillars}`;
    info.append(name, sub);

    const del = document.createElement("button");
    del.type = "button";
    del.className = "model-del";
    del.textContent = "Rimuovi";
    del.addEventListener("click", (e) => {
      e.stopPropagation();
      deleteModel(m.id);
    });
    li.append(info, del);
    els.modelsList.appendChild(li);
  }

  if (tri) {
    els.expNormal.textContent = `${tri.exposure.normal_exposure_s.toFixed(2)} s`;
    els.expBottom.textContent = `Bottom ${tri.peel_thermal.bottom_layers} × ${tri.peel_thermal.bottom_exposure_s.toFixed(1)} s`;
    els.expMode.textContent = tri.peel_thermal.multi_plate_mode ? "Multi-plate" : "Singolo";

    els.occupancyLabel.textContent = `${tri.peel_thermal.plate_occupancy_pct.toFixed(1)}%`;
    renderChart(tri.exposure.curve_points, settings.layer_height_mm);
    const pct = Math.min(100, (tri.peel_thermal.estimated_peel_force_kgf / 25) * 100);
    els.peelFill.style.width = `${pct.toFixed(1)}%`;
    els.peelMeterVal.textContent = `${tri.peel_thermal.estimated_peel_force_kgf.toFixed(2)} kgf (${tri.peel_thermal.lift_speed_mm_min.toFixed(0)} mm/min)`;

    els.advTableBody.innerHTML = "";
    for (const [k, v] of [
      ["Temp effettiva", `${tri.peel_thermal.effective_temp_c.toFixed(1)} °C`],
      ["Viscosità", `${tri.peel_thermal.effective_viscosity_mpa_s.toFixed(0)} mPa·s`],
      ["Transition layers", `${tri.peel_thermal.transition_layers}`],
      ["Wait after retract", `${tri.peel_thermal.wait_after_retract_s.toFixed(1)} s`],
      ["Wait before lift", `${tri.peel_thermal.wait_before_lift_s.toFixed(1)} s`],
      ["Punta supporto", `${tri.supports.tip_diameter_mm.toFixed(2)} mm`],
      ["Angolo critico", `${tri.supports.critical_overhang_angle_deg.toFixed(0)}°`],
    ]) {
      const tr = document.createElement("tr");
      const td1 = document.createElement("td");
      const td2 = document.createElement("td");
      td1.textContent = k;
      td2.textContent = v;
      tr.append(td1, td2);
      els.advTableBody.appendChild(tr);
    }

    els.diagnosticsList.innerHTML = "";
    for (const d of tri.diagnostics) {
      const li = document.createElement("li");
      li.className = "diag-item";
      li.innerHTML = `<span class="diag-code">${d.code}</span>${d.message}`;
      els.diagnosticsList.appendChild(li);
    }
    els.todosList.innerHTML = "";
    for (const t of [...tri.estimated_fields.map((f) => `estimated: ${f}`), ...tri.hardware_todos]) {
      const li = document.createElement("li");
      li.textContent = t;
      els.todosList.appendChild(li);
    }
  } else {
    els.expNormal.textContent = "-- s";
    els.expBottom.textContent = "Bottom --";
    els.expMode.textContent = "Vuoto";
    els.diagnosticsList.innerHTML = "";
    els.todosList.innerHTML = "";
    els.advTableBody.innerHTML = "";
  }

  if (reloadMeshes) {
    syncModels3D(models);
  } else {
    for (const m of models) {
      const entry = state.modelGroups.get(m.id);
      if (entry) {
        entry.group.position.set(m.offset_x_mm, 0, -m.offset_y_mm);
      }
    }
    updateSelectionVisuals();
  }
}

async function saveSettings() {
  showError("");
  const payload = {
    printer_id: els.printerSelect.value,
    resin_id: els.resinSelect.value,
    ambient_temp_c: Number(els.ambientTemp.value) || 22,
    layer_height_mm: Number(els.layerHeight.value) || 0.05,
    k_macchina: Number(els.kMacchina.value) || 1.0,
    vat_preheated: els.vatPreheated.checked,
    auto_orient: els.autoOrient.checked,
    auto_supports: els.autoSupports.checked,
  };
  try {
    const resp = await apiJson("/api/plate/settings", {
      method: "PUT",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    renderPlate(resp, true);
  } catch (err) {
    showError(err.message);
  }
}

async function uploadFiles(files) {
  showError("");
  for (const file of files) {
    const mb = (file.size / (1024 * 1024)).toFixed(1);
    showStatus(`Caricamento ${file.name} (${mb} MB)...`);
    try {
      const resp = await apiJson(`/api/plate/models?name=${encodeURIComponent(file.name)}`, {
        method: "POST",
        headers: { "Content-Type": "application/octet-stream" },
        body: file,
      });
      state.selectedId = resp.plate.models[resp.plate.models.length - 1]?.id ?? null;
      renderPlate(resp, true);
      showStatus("");
    } catch (err) {
      showStatus("");
      showError(`${file.name}: ${err.message}`);
    }
  }
}

async function patchModel(id, patch, reloadMeshes = false) {
  showError("");
  try {
    const resp = await apiJson(`/api/plate/models/${encodeURIComponent(id)}`, {
      method: "PATCH",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(patch),
    });
    renderPlate(resp, reloadMeshes);
  } catch (err) {
    showError(err.message);
  }
}

async function duplicateSelected() {
  if (!state.selectedId) return;
  showError("");
  try {
    const resp = await apiJson(`/api/plate/models/${encodeURIComponent(state.selectedId)}/duplicate`, {
      method: "POST",
    });
    state.selectedId = resp.plate.models[resp.plate.models.length - 1]?.id ?? null;
    renderPlate(resp, true);
  } catch (err) {
    showError(err.message);
  }
}

async function arrangePlate() {
  showError("");
  try {
    const resp = await apiJson("/api/plate/arrange", { method: "POST" });
    renderPlate(resp, false);
  } catch (err) {
    showError(err.message);
  }
}

async function deleteModel(id) {
  showError("");
  try {
    const resp = await apiJson(`/api/plate/models/${encodeURIComponent(id)}`, { method: "DELETE" });
    renderPlate(resp, true);
  } catch (err) {
    showError(err.message);
  }
}

async function exportPlate() {
  showError("");
  showStatus("Slicing in corso con PrusaSlicer CLI...");
  try {
    const report = await apiJson("/api/plate/export", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ format: els.exportFormat.value }),
    });
    showStatus(
      report.uvtools_used
        ? `Esportato: ${report.output_final_path}`
        : `Esportato SL1: ${report.output_sl1_path}`,
    );
  } catch (err) {
    showStatus("");
    showError(err.message);
  }
}

async function sendFeedback(feedback) {
  try {
    const adj = await apiJson("/api/calibration/feedback", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        printer_id: els.printerSelect.value,
        resin_id: els.resinSelect.value,
        feedback,
      }),
    });
    els.calNote.textContent = adj.note;
    const plateResp = await apiJson("/api/plate");
    renderPlate(plateResp, false);
  } catch (err) {
    els.calNote.textContent = err.message;
  }
}

async function estimateSdcp() {
  const bytes = Math.round(Number(els.sdcpSizeMb.value) * 1024 * 1024);
  try {
    const res = await apiJson("/api/network/sdcp/estimate-upload", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ file_size_bytes: bytes, ip: els.sdcpIp.value.trim() || null }),
    });
    els.sdcpOutput.innerHTML = `ETA @ ${res.estimate.throughput_limit_mb_s} MB/s: <strong>${res.estimate.estimated_seconds.toFixed(1)} s</strong><br>WS: ${res.ws_endpoint || "n/d"}<br>${res.hardware_todo}`;
  } catch (err) {
    els.sdcpOutput.textContent = err.message;
  }
}

function setDrawerOpen(open) {
  els.advDrawer.hidden = !open;
  els.advBackdrop.hidden = !open;
  els.advToggle.setAttribute("aria-expanded", String(open));
}

async function init() {
  const [printersData, resinsData, plateResp] = await Promise.all([
    apiJson("/api/printers"),
    apiJson("/api/resins"),
    apiJson("/api/plate"),
  ]);
  state.printers = printersData.printers;
  state.resins = resinsData.resins;

  for (const p of state.printers) {
    const opt = document.createElement("option");
    opt.value = p.id;
    opt.textContent = p.name;
    els.printerSelect.appendChild(opt);
  }
  for (const r of state.resins) {
    const opt = document.createElement("option");
    opt.value = r.id;
    opt.textContent = r.name;
    els.resinSelect.appendChild(opt);
  }

  resizeRenderer();
  window.addEventListener("resize", resizeRenderer);
  const activePrinter = state.printers.find((p) => p.id === plateResp.plate.settings.printer_id);
  resetCamera(activePrinter);
  animate();

  renderPlate(plateResp, true);
  await estimateSdcp();

  els.printerSelect.addEventListener("change", async () => {
    await saveSettings();
    resetCamera(state.printers.find((p) => p.id === els.printerSelect.value));
  });
  els.resinSelect.addEventListener("change", saveSettings);
  els.autoOrient.addEventListener("change", saveSettings);
  els.autoSupports.addEventListener("change", saveSettings);
  els.applyAdvBtn.addEventListener("click", saveSettings);
  els.exportBtn.addEventListener("click", exportPlate);
  els.toolOrbit.addEventListener("click", () => setTool("orbit"));
  els.toolMove.addEventListener("click", () => setTool("move"));
  els.arrangeBtn.addEventListener("click", arrangePlate);
  els.resetCamBtn.addEventListener("click", () => {
    resetCamera(state.printers.find((p) => p.id === els.printerSelect.value));
  });

  // Selected model numeric transforms
  els.tX.addEventListener("change", () => {
    if (state.selectedId) patchModel(state.selectedId, { offset_x_mm: Number(els.tX.value) }, false);
  });
  els.tY.addEventListener("change", () => {
    if (state.selectedId) patchModel(state.selectedId, { offset_y_mm: Number(els.tY.value) }, false);
  });
  els.tRx.addEventListener("change", () => {
    if (state.selectedId) patchModel(state.selectedId, { rx_deg: Number(els.tRx.value) }, true);
  });
  els.tRy.addEventListener("change", () => {
    if (state.selectedId) patchModel(state.selectedId, { ry_deg: Number(els.tRy.value) }, true);
  });
  els.tRz.addEventListener("change", () => {
    if (state.selectedId) patchModel(state.selectedId, { rz_deg: Number(els.tRz.value) }, true);
  });
  els.tScale.addEventListener("change", () => {
    if (state.selectedId) patchModel(state.selectedId, { scale: Number(els.tScale.value) / 100 }, true);
  });
  els.selOrientBtn.addEventListener("click", () => {
    if (state.selectedId) patchModel(state.selectedId, { auto_orient_now: true }, true);
  });
  els.selMirrorBtn.addEventListener("click", () => {
    const m = state.plate?.models?.find((item) => item.id === state.selectedId);
    if (m) patchModel(m.id, { mirror_x: !m.mirror_x }, true);
  });
  els.selDupBtn.addEventListener("click", duplicateSelected);

  els.stlInput.addEventListener("change", (e) => {
    if (e.target.files?.length) uploadFiles(e.target.files);
    e.target.value = "";
  });
  els.dropzone.addEventListener("dragover", (e) => {
    e.preventDefault();
    els.dropzone.classList.add("dragover");
  });
  els.dropzone.addEventListener("dragleave", () => els.dropzone.classList.remove("dragover"));
  els.dropzone.addEventListener("drop", (e) => {
    e.preventDefault();
    els.dropzone.classList.remove("dragover");
    if (e.dataTransfer?.files?.length) uploadFiles(e.dataTransfer.files);
  });

  els.advToggle.addEventListener("click", () => setDrawerOpen(els.advDrawer.hidden));
  els.advClose.addEventListener("click", () => setDrawerOpen(false));
  els.advBackdrop.addEventListener("click", () => setDrawerOpen(false));
  els.sdcpBtn.addEventListener("click", estimateSdcp);
  for (const btn of document.querySelectorAll("[data-feedback]")) {
    btn.addEventListener("click", () => sendFeedback(btn.dataset.feedback));
  }
}

init().catch((err) => showError(err.message));
