import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { STLLoader } from "three/addons/loaders/STLLoader.js";

const COLOR_HEX = {
  grey: "#7d848d",
  navy_grey: "#485366",
  black: "#1e2024",
  white: "#ebeef2",
  white_smoke: "#dcdedf",
  beige: "#dfc09f",
  clear: "#cbe7ff",
  translucent_green: "#2cb696",
  aqua_blue: "#3898ec",
  red: "#b8443a",
};

const state = {
  printers: [],
  resins: [],
  resinCategory: "all",
  arrangeAnchor: "center",
  arrangeRaftMode: "unified", // "unified" | "grid"
  plate: null,
  selectedId: null,
  selectedModels: new Set(), // multi-selection (Shift+Click)
  tool: "orbit", // "orbit" | "move"
  modelGroups: new Map(), // modelId -> { group, partMesh }
  dragging: null,
  undoStack: [],
  redoStack: [],
};

const els = {
  sidecarStatus: document.getElementById("sidecar-status"),
  printerSelect: document.getElementById("printer-select"),
  printerMeta: document.getElementById("printer-meta"),
  resinFilterBar: document.getElementById("resin-filter-bar"),
  resinSelect: document.getElementById("resin-select"),
  colorSelect: document.getElementById("color-select"),
  colorDot: document.getElementById("color-dot"),
  plateCount: document.getElementById("plate-count"),
  dropzone: document.getElementById("dropzone"),
  stlInput: document.getElementById("stl-input"),
  modelsList: document.getElementById("models-list"),
  autoOrient: document.getElementById("auto-orient"),
  autoSupports: document.getElementById("auto-supports"),
  autoSupportBtn: document.getElementById("auto-support-btn"),
  expNormal: document.getElementById("exp-normal"),
  expBottom: document.getElementById("exp-bottom"),
  expMode: document.getElementById("exp-mode"),
  sidebarError: document.getElementById("sidebar-error"),
  exportStatus: document.getElementById("export-status"),
  exportFormat: document.getElementById("export-format"),
  exportBtn: document.getElementById("export-btn"),
  satelliteBtn: document.getElementById("satellite-btn"),
  viewport: document.getElementById("viewport"),
  plateDims: document.getElementById("plate-dims"),
  plateCapacity: document.getElementById("plate-capacity"),
  hudHint: document.getElementById("hud-hint"),
  emptyHint: document.getElementById("empty-hint"),
  toolOrbit: document.getElementById("tool-orbit"),
  toolMove: document.getElementById("tool-move"),
  arrangeBtn: document.getElementById("arrange-btn"),
  arrangePopover: document.getElementById("arrange-popover"),
  arrangeRaftBar: document.getElementById("arrange-raft-bar"),
  unifiedRaftList: document.getElementById("unified-raft-list"),
  arrangeError: document.getElementById("arrange-error"),
  arrangeCancelBtn: document.getElementById("arrange-cancel-btn"),
  arrangeApplyBtn: document.getElementById("arrange-apply-btn"),
  undoBtn: document.getElementById("undo-btn"),
  redoBtn: document.getElementById("redo-btn"),
  resetCamBtn: document.getElementById("reset-cam-btn"),
  transformBar: document.getElementById("transform-bar"),
  selModelName: document.getElementById("sel-model-name"),
  selOrientBtn: document.getElementById("sel-orient-btn"),
  selFillBtn: document.getElementById("sel-fill-btn"),
  selMirrorBtn: document.getElementById("sel-mirror-btn"),
  selDupBtn: document.getElementById("sel-dup-btn"),
  selectionToolbar: document.getElementById("selection-toolbar"),
  selectionCount: document.getElementById("selection-count"),
  selDelBtn: document.getElementById("sel-del-btn"),
  selRaftBtn: document.getElementById("sel-raft-btn"),
  selClearBtn: document.getElementById("sel-clear-btn"),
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
  removalProtocol: document.getElementById("removal-protocol"),
  presetName: document.getElementById("preset-name"),
  presetCat: document.getElementById("preset-cat"),
  presetVisc: document.getElementById("preset-visc"),
  presetElong: document.getElementById("preset-elong"),
  savePresetBtn: document.getElementById("save-preset-btn"),
  presetNote: document.getElementById("preset-note"),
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
const sharedRaftGroup = new THREE.Group();
scene.add(plateGroup, sharedRaftGroup, modelsGroup);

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
// Multi-selected models: accent (gold) tint + emissive glow.
const partMatMulti = new THREE.MeshStandardMaterial({
  color: 0xf0b84a,
  emissive: 0xe5a00d,
  emissiveIntensity: 0.55,
  roughness: 0.4,
  metalness: 0.18,
});
const supportMats = {
  anchor: new THREE.MeshStandardMaterial({ color: 0xdc5b5b, roughness: 0.45, metalness: 0.1 }),
  micro: new THREE.MeshStandardMaterial({ color: 0x60a5fa, roughness: 0.45, metalness: 0.1 }),
  light: new THREE.MeshStandardMaterial({ color: 0xe5a00d, roughness: 0.45, metalness: 0.1 }),
  medium: new THREE.MeshStandardMaterial({ color: 0xf97316, roughness: 0.45, metalness: 0.1 }),
  heavy: new THREE.MeshStandardMaterial({ color: 0xf97316, roughness: 0.45, metalness: 0.1 }),
  trunk: new THREE.MeshStandardMaterial({ color: 0xa68b5b, roughness: 0.55, metalness: 0.15 }),
  bracing: new THREE.MeshStandardMaterial({ color: 0x6b7280, roughness: 0.6, metalness: 0.2 }),
};
const raftMat = new THREE.MeshStandardMaterial({
  color: 0x3c4149,
  roughness: 0.75,
  metalness: 0.15,
});
const islandRedMat = new THREE.MeshStandardMaterial({
  color: 0xff1e1e,
  emissive: 0xff0000,
  emissiveIntensity: 0.85,
  roughness: 0.25,
  metalness: 0.0,
});

function addSegmentMesh(group, p0, p1, r0, r1, mat, modelId, radialSegs = 6) {
  const dir = new THREE.Vector3().subVectors(p1, p0);
  const len = dir.length();
  if (len < 0.05) return;
  const geo = new THREE.CylinderGeometry(r1, r0, len, radialSegs);
  const mesh = new THREE.Mesh(geo, mat);
  mesh.position.addVectors(p0, p1).multiplyScalar(0.5);
  mesh.quaternion.setFromUnitVectors(new THREE.Vector3(0, 1, 0), dir.normalize());
  mesh.userData.modelId = modelId;
  group.add(mesh);
}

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
  const margin = printer.safe_margin_mm ?? 2.0;
  const ux = Math.max(10, x - 2 * margin);
  const uy = Math.max(10, y - 2 * margin);
  els.plateDims.textContent = `${x.toFixed(1)} × ${y.toFixed(1)} × ${z.toFixed(0)} mm`;

  const slab = new THREE.Mesh(
    new THREE.BoxGeometry(x, 2, y),
    new THREE.MeshStandardMaterial({ color: 0x1c1f24, roughness: 0.7, metalness: 0.35 }),
  );
  slab.position.set(0, -1, 0);
  plateGroup.add(slab);

  // Accurate metric grid lines (10 mm minor, 50 mm major)
  const minorPts = [];
  const majorPts = [];
  const halfX = x * 0.5;
  const halfY = y * 0.5;
  for (let gx = -Math.floor(halfX / 10) * 10; gx <= halfX; gx += 10) {
    const arr = gx % 50 === 0 ? majorPts : minorPts;
    arr.push(gx, 0.06, -halfY, gx, 0.06, halfY);
  }
  for (let gy = -Math.floor(halfY / 10) * 10; gy <= halfY; gy += 10) {
    const arr = gy % 50 === 0 ? majorPts : minorPts;
    arr.push(-halfX, 0.06, gy, halfX, 0.06, gy);
  }
  if (minorPts.length) {
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.Float32BufferAttribute(minorPts, 3));
    plateGroup.add(new THREE.LineSegments(geo, new THREE.LineBasicMaterial({ color: 0x25282e })));
  }
  if (majorPts.length) {
    const geo = new THREE.BufferGeometry();
    geo.setAttribute("position", new THREE.Float32BufferAttribute(majorPts, 3));
    plateGroup.add(new THREE.LineSegments(geo, new THREE.LineBasicMaterial({ color: 0x3b4048 })));
  }

  // Amber inner LCD safe-margin frame
  const safePts = [
    -ux * 0.5, 0.08, -uy * 0.5, ux * 0.5, 0.08, -uy * 0.5,
    ux * 0.5, 0.08, -uy * 0.5, ux * 0.5, 0.08, uy * 0.5,
    ux * 0.5, 0.08, uy * 0.5, -ux * 0.5, 0.08, uy * 0.5,
    -ux * 0.5, 0.08, uy * 0.5, -ux * 0.5, 0.08, -uy * 0.5,
  ];
  const safeGeo = new THREE.BufferGeometry();
  safeGeo.setAttribute("position", new THREE.Float32BufferAttribute(safePts, 3));
  plateGroup.add(
    new THREE.LineSegments(
      safeGeo,
      new THREE.LineBasicMaterial({ color: 0xe5a00d, transparent: true, opacity: 0.45 }),
    ),
  );

  const edges = new THREE.EdgesGeometry(new THREE.BoxGeometry(x, z, y));
  const line = new THREE.LineSegments(
    edges,
    new THREE.LineBasicMaterial({ color: 0x2d3138, transparent: true, opacity: 0.65 }),
  );
  line.position.set(0, z / 2, 0);
  plateGroup.add(line);
}

function populatePrinterSelect() {
  els.printerSelect.innerHTML = "";
  const groups = new Map();
  for (const p of state.printers) {
    const brand = p.is_user_preset ? "Preset Utente" : (p.brand || "Altro");
    if (!groups.has(brand)) groups.set(brand, []);
    groups.get(brand).push(p);
  }
  for (const [brand, list] of groups.entries()) {
    const og = document.createElement("optgroup");
    og.label = brand;
    for (const p of list) {
      const opt = document.createElement("option");
      opt.value = p.id;
      opt.textContent = p.name;
      og.appendChild(opt);
    }
    els.printerSelect.appendChild(og);
  }
}

function populateResinSelect(keepValue) {
  const prev = keepValue ?? els.resinSelect.value;
  els.resinSelect.innerHTML = "";
  const filtered = state.resins.filter((r) => {
    if (state.resinCategory === "all") return true;
    if (r.category === state.resinCategory) return true;
    return Array.isArray(r.tags) && r.tags.includes(state.resinCategory);
  });
  for (const r of filtered) {
    const opt = document.createElement("option");
    opt.value = r.id;
    opt.textContent = r.is_user_preset ? `★ ${r.name}` : r.name;
    els.resinSelect.appendChild(opt);
  }
  if (filtered.some((r) => r.id === prev)) {
    els.resinSelect.value = prev;
  } else if (filtered.length > 0) {
    els.resinSelect.value = filtered[0].id;
  }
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
  const selected = state.selectedModels;
  for (const [id, entry] of state.modelGroups.entries()) {
    if (selected.has(id)) {
      entry.partMesh.material = partMatMulti;
    } else {
      entry.partMesh.material = id === state.selectedId ? partMatSelected : partMatDefault;
    }
  }
  for (const li of els.modelsList.querySelectorAll(".model-item")) {
    li.classList.toggle("selected", li.dataset.id === state.selectedId);
    li.classList.toggle("selected-multi", selected.has(li.dataset.id));
  }
  updateSelectionToolbar();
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
  state.selectedModels.clear();
  state.selectedId = id;
  updateSelectionVisuals();
}

function toggleModelSelection(id) {
  if (state.selectedModels.has(id)) {
    state.selectedModels.delete(id);
    if (state.selectedId === id) {
      state.selectedId = state.selectedModels.values().next().value ?? null;
    }
  } else {
    state.selectedModels.add(id);
    state.selectedId = id;
  }
  updateSelectionVisuals();
}

function clearSelection() {
  state.selectedModels.clear();
  state.selectedId = null;
  updateSelectionVisuals();
}

function updateSelectionToolbar() {
  const n = state.selectedModels.size;
  els.selectionToolbar.hidden = n === 0;
  if (n > 0) {
    els.selectionCount.textContent =
      n === 1 ? "1 modello selezionato" : `${n} modelli selezionati`;
  }
}

// Single-flight 3D sync: at most one syncModels3D runs at a time and it always
// renders the newest snapshot ("latest wins"). Overlapping renders can no longer
// interleave their clear/rebuild cycles and drop or duplicate model groups.
const syncQueue = { running: false, pending: null };

function requestSync(models) {
  syncQueue.pending = models;
  if (!syncQueue.running) drainSyncQueue();
}

async function drainSyncQueue() {
  syncQueue.running = true;
  try {
    while (syncQueue.pending) {
      const models = syncQueue.pending;
      syncQueue.pending = null;
      await syncModels3D(models);
    }
  } finally {
    syncQueue.running = false;
  }
}

const geometryCache = new Map(); // `id|stlKey` -> parsed BufferGeometry

// The served lifted STL is fully baked from these transforms, so they identify its content.
function modelStlKey(m) {
  return [m.rx_deg, m.ry_deg, m.rz_deg ?? 0, m.scale ?? 1, m.mirror_x ? 1 : 0, m.z_lift_mm ?? 0].join("_");
}

// Everything the 3D group renders except the group position (supports, islands, footprints).
function modelViewKey(m) {
  return JSON.stringify([
    m.supports ?? null,
    m.islands ?? [],
    m.in_bounds,
    m.collides_other,
    m.footprint_width_mm ?? 0,
    m.footprint_depth_mm ?? 0,
  ]);
}

async function getOrLoadGeometry(m, stlKey) {
  const key = `${m.id}|${stlKey}`;
  const cached = geometryCache.get(key);
  if (cached) return cached;
  const geo = await stlLoader.loadAsync(
    `/api/plate/models/${encodeURIComponent(m.id)}/stl?v=${stlKey}`,
  );
  geo.computeVertexNormals();
  geo.rotateX(-Math.PI / 2);
  geometryCache.set(key, geo);
  return geo;
}

async function syncModels3D(models) {
  els.emptyHint.hidden = models.length > 0;

  if (state.selectedId && !models.some((m) => m.id === state.selectedId)) {
    state.selectedId = models[0]?.id ?? null;
  } else if (!state.selectedId && models.length > 0) {
    state.selectedId = models[0].id;
  }
  for (const id of [...state.selectedModels]) {
    if (!models.some((m) => m.id === id)) state.selectedModels.delete(id);
  }

  // Differential sync: unchanged models keep their group (position update only),
  // changed ones are rebuilt from cached geometry, removed ones are dropped.
  const seen = new Set();
  for (const m of models) {
    const stlKey = modelStlKey(m);
    const viewKey = modelViewKey(m);
    seen.add(m.id);
    const entry = state.modelGroups.get(m.id);
    if (entry && entry.stlKey === stlKey && entry.viewKey === viewKey) {
      entry.group.position.set(m.offset_x_mm, 0, -m.offset_y_mm);
      continue;
    }
    if (entry) {
      modelsGroup.remove(entry.group);
      state.modelGroups.delete(m.id);
    }
    try {
      const geo = await getOrLoadGeometry(m, stlKey);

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
        const { raft, tips, trunks, branches, bracing } = m.supports;

        // 1. Connected Web / Lattice Raft (beveled pads + interconnecting bars)
        for (const foot of raft.feet || []) {
          const rBot = Math.max(1.0, foot.radius_mm);
          const rTop = Math.max(0.6, rBot - raft.thickness_mm * 0.45);
          const fMesh = new THREE.Mesh(
            new THREE.CylinderGeometry(rTop, rBot, raft.thickness_mm, 12),
            raftMat,
          );
          fMesh.position.set(foot.x, raft.thickness_mm / 2, -foot.y);
          fMesh.userData.modelId = m.id;
          group.add(fMesh);
        }
        for (const link of raft.links || []) {
          const dx = link.x2 - link.x1;
          const dz = -(link.y2 - link.y1);
          const len = Math.hypot(dx, dz);
          if (len < 0.2) continue;
          const bar = new THREE.Mesh(
            new THREE.BoxGeometry(len, raft.thickness_mm, link.width_mm || 2.2),
            raftMat,
          );
          bar.position.set((link.x1 + link.x2) * 0.5, raft.thickness_mm * 0.5, -(link.y1 + link.y2) * 0.5);
          bar.rotation.y = -Math.atan2(dz, dx);
          bar.userData.modelId = m.id;
          group.add(bar);
        }

        // 2. Parent trunks
        for (const tr of trunks || []) {
          addSegmentMesh(
            group,
            new THREE.Vector3(tr.base_x, tr.z_base, -tr.base_y),
            new THREE.Vector3(tr.top_x, tr.top_z, -tr.top_y),
            tr.lower_diameter_mm * 0.5,
            tr.upper_diameter_mm * 0.5,
            tr.is_anchor ? supportMats.anchor : supportMats.trunk,
            m.id,
            8,
          );
        }

        // 3. Child branches + elbows + tapered necks + micro-sphere tips
        for (const br of branches || []) {
          const tip = tips?.[br.tip_index];
          const mat = supportMats[tip?.class] || supportMats.light;
          const pStart = new THREE.Vector3(br.start_x, br.start_z, -br.start_y);
          const pNeck = tip
            ? new THREE.Vector3(tip.neck_x ?? br.end_x, tip.neck_z ?? br.end_z, -(tip.neck_y ?? br.end_y))
            : new THREE.Vector3(br.end_x, br.end_z, -br.end_y);
          const pTip = new THREE.Vector3(br.end_x, br.end_z, -br.end_y);
          const rShaft = br.diameter_mm * 0.5;
          const rTip = (tip?.tip_diameter_mm ?? 0.3) * 0.5;

          if (br.mid_x != null && br.mid_y != null && br.mid_z != null) {
            const pMid = new THREE.Vector3(br.mid_x, br.mid_z, -br.mid_y);
            addSegmentMesh(group, pStart, pMid, rShaft, rShaft * 0.85, mat, m.id, 8);
            const midJoint = new THREE.Mesh(new THREE.SphereGeometry(rShaft * 0.88, 6, 5), mat);
            midJoint.position.copy(pMid);
            midJoint.userData.modelId = m.id;
            group.add(midJoint);
            addSegmentMesh(group, pMid, pNeck, rShaft * 0.85, rShaft * 0.65, mat, m.id, 8);
          } else {
            addSegmentMesh(group, pStart, pNeck, rShaft, rShaft * 0.65, mat, m.id, 8);
          }

          const neckJoint = new THREE.Mesh(new THREE.SphereGeometry(rShaft * 0.66, 6, 5), mat);
          neckJoint.position.copy(pNeck);
          neckJoint.userData.modelId = m.id;
          group.add(neckJoint);
          addSegmentMesh(group, pNeck, pTip, rShaft * 0.65, rTip, mat, m.id, 8);

          if (tip?.contact_shape === "micro_sphere") {
            const sphereR = ((tip.tip_diameter_mm ?? 0.3) + 0.08) * 0.5;
            const bulb = new THREE.Mesh(new THREE.SphereGeometry(sphereR, 8, 6), mat);
            bulb.position.copy(pTip);
            bulb.userData.modelId = m.id;
            group.add(bulb);
          }
        }

        // 4. Thin selective cross-bracing (with joint spheres at both ends)
        for (const st of bracing || []) {
          const p1 = new THREE.Vector3(st.x1, st.z1, -st.y1);
          const p2 = new THREE.Vector3(st.x2, st.z2, -st.y2);
          const r = st.diameter_mm * 0.5;
          const j1 = new THREE.Mesh(new THREE.SphereGeometry(r * 1.05, 6, 5), supportMats.bracing);
          j1.position.copy(p1);
          j1.userData.modelId = m.id;
          const j2 = new THREE.Mesh(new THREE.SphereGeometry(r * 1.05, 6, 5), supportMats.bracing);
          j2.position.copy(p2);
          j2.userData.modelId = m.id;
          group.add(j1, j2);
          addSegmentMesh(group, p1, p2, r, r, supportMats.bracing, m.id, 8);
        }
      }

      // Red spots ("macchie rosse") for any unsupported true islands
      const islands = m.islands || m.supports?.islands || [];
      for (const isl of islands) {
        if (isl.supported) continue;
        const spot = new THREE.Mesh(new THREE.SphereGeometry(0.55, 12, 10), islandRedMat);
        spot.position.set(isl.x, isl.z, -isl.y);
        spot.userData.modelId = m.id;
        group.add(spot);
      }

      // 2D Footprint indicator on the build plate (red if overflow or collision)
      const fpW = m.footprint_width_mm || ((m.analysis.bounds?.size_mm?.x ?? 25) + 5);
      const fpD = m.footprint_depth_mm || ((m.analysis.bounds?.size_mm?.y ?? 25) + 5);
      const fpColor = !m.in_bounds || m.collides_other ? 0xff3b3b : 0x4ade80;
      const fpPts = [
        -fpW * 0.5, 0.14, -fpD * 0.5, fpW * 0.5, 0.14, -fpD * 0.5,
        fpW * 0.5, 0.14, -fpD * 0.5, fpW * 0.5, 0.14, fpD * 0.5,
        fpW * 0.5, 0.14, fpD * 0.5, -fpW * 0.5, 0.14, fpD * 0.5,
        -fpW * 0.5, 0.14, fpD * 0.5, -fpW * 0.5, 0.14, -fpD * 0.5,
      ];
      const fpGeo = new THREE.BufferGeometry();
      fpGeo.setAttribute("position", new THREE.Float32BufferAttribute(fpPts, 3));
      group.add(
        new THREE.LineSegments(
          fpGeo,
          new THREE.LineBasicMaterial({ color: fpColor, transparent: true, opacity: 0.55 }),
        ),
      );

      modelsGroup.add(group);
      state.modelGroups.set(m.id, { group, partMesh, stlKey, viewKey });
    } catch (err) {
      showError(`Errore caricamento 3D (${m.name}): ${err.message}`);
    }
  }
  for (const [id, entry] of [...state.modelGroups.entries()]) {
    if (!seen.has(id)) {
      modelsGroup.remove(entry.group);
      state.modelGroups.delete(id);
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
      if (e.shiftKey) {
        toggleModelSelection(modelId);
      } else {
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
  const satOk = Boolean(sc?.elegoo_satellite_path);
  els.sidecarStatus.textContent = `SatelLite ${satOk ? "pronto" : "assente"} · PrusaSlicer ${prusaOk ? "pronto" : "assente"}`;

  els.printerSelect.value = settings.printer_id;
  populateResinSelect(settings.resin_id);
  els.colorSelect.value = settings.color_override || "";
  const activeResin = state.resins.find((r) => r.id === settings.resin_id);
  const dotColor = settings.color_override
    ? COLOR_HEX[settings.color_override]
    : (activeResin?.color_hex || COLOR_HEX[activeResin?.color] || "#7d848d");
  els.colorDot.style.background = dotColor;

  els.autoOrient.checked = settings.auto_orient;
  els.autoSupports.checked = settings.auto_supports;
  els.ambientTemp.value = settings.ambient_temp_c;
  els.layerHeight.value = settings.layer_height_mm;
  els.vatPreheated.checked = settings.vat_preheated;
  els.kMacchina.value = settings.k_macchina.toFixed(2);
  els.plateCount.textContent = String(models.length);

  const activePrinter = state.printers.find((p) => p.id === settings.printer_id);
  const cap = resp.plate.capacity;
  if (activePrinter) {
    const px = `${activePrinter.pixel_xy_um.x}×${activePrinter.pixel_xy_um.y} µm`;
    const maxN = cap?.max_supported_miniatures ?? "?";
    els.printerMeta.textContent = `${activePrinter.build_volume_mm.x.toFixed(1)}×${activePrinter.build_volume_mm.y.toFixed(1)} mm · ${activePrinter.resolution_class || ""} (${px}) · max ~${maxN} mini`;
  }
  if (cap) {
    const ov = cap.overflow_count > 0 ? ` · ${cap.overflow_count} FUORI PIATTO` : "";
    els.plateCapacity.textContent = `Capienza: ${cap.models_fitting} / ${cap.max_supported_miniatures} mini (${cap.utilization_pct.toFixed(0)}%)${ov}`;
  }
  drawBuildPlate(activePrinter);

  els.modelsList.innerHTML = "";
  for (const m of models) {
    const li = document.createElement("li");
    li.className = "model-item";
    li.dataset.id = m.id;
    li.addEventListener("click", (e) => {
      if (e.shiftKey) toggleModelSelection(m.id);
      else selectModel(m.id);
    });
    const info = document.createElement("div");
    info.className = "model-info";
    const name = document.createElement("span");
    name.className = "model-name";
    name.textContent = m.name;
    const c = m.supports?.counts;
    const pillars = c
      ? `${c.anchor}A · ${c.light}L · ${c.micro}µ · ${c.bracing_struts} br` +
        (c.audit_passes ? ` · audit ${c.audit_passes}p` : "")
      : "preview (senza supporti)";
    const sub = document.createElement("span");
    sub.className = "model-sub";
    sub.textContent = `${m.analysis.volume_cm3.toFixed(1)} cm³ · rot ${m.rx_deg}°/${m.ry_deg}° · ${pillars}`;
    const islands = m.islands || m.supports?.islands || [];
    const unsupportedIslands = islands.filter((i) => !i.supported).length;
    const badgeRow = document.createElement("div");
    badgeRow.className = "badge-row";
    const islBadge = document.createElement("span");
    islBadge.className = unsupportedIslands > 0 ? "island-badge-err" : "island-badge-ok";
    islBadge.textContent =
      unsupportedIslands > 0
        ? `⚠ ${unsupportedIslands} isole rosse`
        : `✓ 0 isole rosse`;
    badgeRow.appendChild(islBadge);
    if (c && typeof c.success_probability_pct === "number") {
      const probBadge = document.createElement("span");
      const ok = Boolean(c.is_printable);
      probBadge.className = ok ? "island-badge-ok" : "island-badge-err";
      const fb = c.fallback_healed ? ` (+${c.fallback_healed} fb)` : "";
      probBadge.textContent = `${c.success_probability_pct.toFixed(0)}%${ok ? " OK" : " <80%"}${fb}`;
      badgeRow.appendChild(probBadge);
    }
    info.append(name, sub, badgeRow);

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
      ["Viscosità reale", `${tri.peel_thermal.effective_viscosity_mpa_s.toFixed(0)} mPa·s`],
      ["Cinetica UV / Film", `×${(tri.exposure.temp_kinetic_factor ?? 1).toFixed(2)} / ×${(tri.exposure.film_scatter_factor ?? 1).toFixed(2)}`],
      ["Anti-Aliasing", `AA ${tri.exposure.recommended_aa_level ?? 4} / Grey ${tri.exposure.recommended_aa_grey_pct ?? 25}%`],
      ["Burn-in raft", `${tri.peel_thermal.bottom_layers} layer (${(tri.peel_thermal.burn_in_thickness_mm ?? 0.25).toFixed(2)} mm)`],
      ["Transition layers", `${tri.peel_thermal.transition_layers}`],
      ["Lift bifase", `${(tri.peel_thermal.lift_distance_stage1_mm ?? 2).toFixed(1)} + ${(tri.peel_thermal.lift_distance_stage2_mm ?? 3).toFixed(1)} mm`],
      ["Wait after retract", `${tri.peel_thermal.wait_after_retract_s.toFixed(1)} s`],
      ["Wait before lift", `${tri.peel_thermal.wait_before_lift_s.toFixed(1)} s`],
      ["Punta / Pixel min", `${tri.supports.tip_diameter_mm.toFixed(2)} mm (min ${(tri.supports.min_pixel_tip_mm ?? 0.16).toFixed(2)})`],
      ["Collo breakaway", `${(tri.supports.neck_constriction_ratio ?? 0.65).toFixed(2)}×`],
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
    els.removalProtocol.textContent = tri.supports.removal_protocol || "";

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

  renderSharedRaftLinks(resp.plate);
  if (reloadMeshes) {
    requestSync(models);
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
    color_override: els.colorSelect.value || null,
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

async function fillPlate() {
  if (!state.selectedId) return;
  showError("");
  showStatus("Riempimento piatto alla capienza massima...");
  try {
    const resp = await apiJson("/api/plate/fill", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ model_id: state.selectedId }),
    });
    renderPlate(resp, true);
    showStatus("");
  } catch (err) {
    showStatus("");
    showError(err.message);
  }
}

async function saveUserResinPreset() {
  const name = els.presetName.value.trim();
  if (!name) {
    els.presetNote.textContent = "Inserisci un nome per il preset.";
    return;
  }
  const color = els.colorSelect.value || "grey";
  const slug = name.toLowerCase().replace(/[^a-z0-9]+/g, "_").replace(/^_|_$/g, "");
  const payload = {
    id: `user_${slug}_${Date.now() % 10000}`,
    name,
    brand: "Utente",
    category: els.presetCat.value,
    tags: [els.presetCat.value],
    color,
    color_hex: COLOR_HEX[color] || "#7d848d",
    is_user_preset: true,
    confidence_tier: "estimated",
    resin_class: els.presetCat.value === "abs_like" ? "abs_like" : els.presetCat.value === "high_res_8k" ? "high_detail" : "standard",
    is_water_wash: els.presetCat.value === "water_washable",
    liquid_density_g_cm3: 1.10,
    solid_density_g_cm3: 1.16,
    viscosity_25c_mpa_s: Number(els.presetVisc.value) || 250,
    viscosity_range_mpa_s: null,
    shore_hardness: "82D",
    tensile_mpa: 36.0,
    elongation_pct: Number(els.presetElong.value) || 20,
    hdt_045mpa_c: null,
    shrinkage_pct_range: null,
    ec_mj_cm2: null,
    dp_um: null,
    pigment_factor_default: 1.0,
    estimated_fields: ["ec_mj_cm2", "dp_um"],
    hardware_todos: [],
  };
  try {
    const saved = await apiJson("/api/presets/resins", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    state.resins.push(saved);
    state.resinCategory = "all";
    populateResinSelect(saved.id);
    els.presetName.value = "";
    els.presetNote.textContent = `Salvato preset "${saved.name}".`;
    await saveSettings();
  } catch (err) {
    els.presetNote.textContent = err.message;
  }
}

async function uploadFiles(files) {
  showError("");
  const total = files.length;
  let index = 0;
  for (const file of files) {
    index += 1;
    const mb = (file.size / (1024 * 1024)).toFixed(1);
    showStatus(
      total > 1
        ? `Caricamento ${index}/${total}: ${file.name} (${mb} MB)...`
        : `Caricamento ${file.name} (${mb} MB)...`,
    );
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

// Undo/Redo system
function saveUndoState() {
  if (!state.plate) return;
  const snapshot = JSON.stringify(state.plate.models);
  state.undoStack.push(snapshot);
  if (state.undoStack.length > 50) state.undoStack.shift(); // Limit stack size
  state.redoStack = []; // Clear redo on new action
}

async function undo() {
  if (state.undoStack.length === 0) return;
  const current = JSON.stringify(state.plate?.models || []);
  state.redoStack.push(current);
  const snapshot = state.undoStack.pop();
  await restoreState(snapshot);
}

async function redo() {
  if (state.redoStack.length === 0) return;
  const current = JSON.stringify(state.plate?.models || []);
  state.undoStack.push(current);
  const snapshot = state.redoStack.pop();
  await restoreState(snapshot);
}

async function restoreState(modelsJson) {
  showError("");
  try {
    const models = JSON.parse(modelsJson);
    // For now, we'll use patchModel to restore individual models
    // This is a simplified version - full undo would need API support
    showStatus("Ripristino stato...");
    // TODO: Implement proper undo/redo with API endpoint
    showStatus("Undo/Redo: funzionalità in sviluppo");
  } catch (err) {
    showError("Errore ripristino stato: " + err.message);
  }
}

async function patchModel(id, patch, reloadMeshes = false) {
  // Save state before mutation for undo
  saveUndoState();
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

function renderSharedRaftLinks(plate) {
  sharedRaftGroup.clear();
  const links = plate?.shared_raft_links || [];
  const hRaft = plate?.last_triangulation?.supports?.raft_thickness_mm || 0.5;
  for (const link of links) {
    const dx = link.x2 - link.x1;
    const dz = -(link.y2 - link.y1);
    const len = Math.hypot(dx, dz);
    if (len < 0.2) continue;
    const bar = new THREE.Mesh(
      new THREE.BoxGeometry(len, hRaft, link.width_mm || 2.8),
      raftMat,
    );
    bar.position.set(
      (link.x1 + link.x2) * 0.5,
      hRaft * 0.5,
      -(link.y1 + link.y2) * 0.5,
    );
    bar.rotation.y = -Math.atan2(dz, dx);
    sharedRaftGroup.add(bar);
  }
}

function updateUnifiedRaftChecklist() {
  els.unifiedRaftList.innerHTML = "";
  const models = state.plate?.models || [];
  const existingUnified = new Set(state.plate?.unified_raft_model_ids || []);
  for (const m of models) {
    const lbl = document.createElement("label");
    lbl.className = "toggle-row";
    lbl.style.fontSize = "12px";
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.value = m.id;
    cb.checked = existingUnified.size > 0 ? existingUnified.has(m.id) : true;
    const span = document.createElement("span");
    span.textContent = m.name;
    lbl.append(cb, span);
    els.unifiedRaftList.appendChild(lbl);
  }
}

function setArrangeOpen(open) {
  els.arrangePopover.hidden = !open;
  els.arrangeBtn.setAttribute("aria-expanded", String(open));
  els.arrangeError.hidden = true;
  if (open) {
    // Reset to default
    state.arrangeRaftMode = "unified";
    for (const b of els.arrangeRaftBar.querySelectorAll(".pill-btn")) {
      b.classList.toggle("active", b.dataset.raft === "unified");
    }
    // Show checklist for unified mode
    els.unifiedRaftList.hidden = false;
    updateUnifiedRaftChecklist();
  }
}

async function arrangePlate() {
  els.arrangeError.hidden = true;
  showError("");
  let unifiedIds = null;
  // Get selected models from checklist (always shown for "Collegata")
  if (state.arrangeRaftMode === "unified") {
    unifiedIds = [...els.unifiedRaftList.querySelectorAll("input:checked")].map((el) => el.value);
    if (unifiedIds.length < 2) {
      els.arrangeError.textContent = "Seleziona almeno 2 modelli per collegare le zattere.";
      els.arrangeError.hidden = false;
      return;
    }
  }
  try {
    const resp = await apiJson("/api/plate/arrange", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        anchor: state.arrangeAnchor,
        unified_raft_model_ids: unifiedIds,
        raft_mode: state.arrangeRaftMode,
      }),
    });
    setArrangeOpen(false);
    renderPlate(resp, true);
    const outside = resp.plate.models.filter((m) => !m.in_bounds).length;
    let statusMsg;
    if (state.arrangeRaftMode === "unified") {
      statusMsg = `Auto-disponi completato con zattera collegata (${unifiedIds.length} modelli uniti).`;
    } else {
      statusMsg = outside > 0
        ? `Auto-disponi (griglia) completato: ${outside} modelli fuori area utile, parcheggiati davanti al piatto.`
        : "Auto-disponi (griglia) completato senza collisioni.";
    }
    showStatus(statusMsg);
  } catch (err) {
    els.arrangeError.textContent = err.message;
    els.arrangeError.hidden = false;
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

async function deleteSelectedModels() {
  const ids = [...state.selectedModels];
  if (!ids.length) return;
  showError("");
  showStatus(`Elimino ${ids.length} modelli...`);
  let error = null;
  let deleted = 0;
  for (const id of ids) {
    try {
      await apiJson(`/api/plate/models/${encodeURIComponent(id)}`, { method: "DELETE" });
      deleted += 1;
    } catch (err) {
      error = err;
      break;
    }
  }
  clearSelection();
  // Refetch so a partially failed batch still leaves the UI in sync with the plate.
  try {
    renderPlate(await apiJson("/api/plate"), true);
  } catch (err) {
    error = error ?? err;
  }
  showStatus("");
  if (error) {
    showError(`Eliminati ${deleted}/${ids.length}: ${error.message}`);
  } else {
    showStatus(`${deleted} modelli eliminati.`);
  }
}

async function arrangeUnifiedSelected() {
  const ids = [...state.selectedModels];
  if (ids.length < 2) {
    showError("Seleziona almeno 2 modelli per creare una zattera unica.");
    return;
  }
  showError("");
  showStatus("Disposizione con zattera unica...");
  try {
    const resp = await apiJson("/api/plate/arrange", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        anchor: state.arrangeAnchor,
        unified_raft_model_ids: ids,
        raft_mode: "unified",
      }),
    });
    renderPlate(resp, true);
    showStatus(`Zattera unica creata: ${ids.length} modelli uniti.`);
  } catch (err) {
    showStatus("");
    showError(err.message);
  }
}

async function openInSatellite() {
  showError("");
  showStatus("Esportazione piatto supportato e avvio ELEGOO SatelLite...");
  try {
    const rep = await apiJson("/api/plate/open-satellite", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ launch: true }),
    });
    showStatus(`Aperto in SatelLite: ${rep.stl_path} (${rep.triangle_count} tri)`);
  } catch (err) {
    showStatus("");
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

  populatePrinterSelect();
  populateResinSelect(plateResp.plate.settings.resin_id);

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
  els.colorSelect.addEventListener("change", saveSettings);
  for (const btn of els.resinFilterBar.querySelectorAll(".pill-btn")) {
    btn.addEventListener("click", () => {
      state.resinCategory = btn.dataset.cat;
      for (const b of els.resinFilterBar.querySelectorAll(".pill-btn")) {
        b.classList.toggle("active", b === btn);
      }
      populateResinSelect();
    });
  }
  els.savePresetBtn.addEventListener("click", saveUserResinPreset);
  els.selFillBtn.addEventListener("click", fillPlate);
  els.autoOrient.addEventListener("change", saveSettings);
  els.autoSupports.addEventListener("change", saveSettings);
  els.autoSupportBtn.addEventListener("click", async () => {
    showError("");
    els.autoSupportBtn.disabled = true;
    els.autoSupportBtn.textContent = "Audit layer...";
    els.exportBtn.disabled = els.satelliteBtn.disabled = true;
    showStatus("Generazione supporti e auto-audit layer-by-layer...");
    try {
      const resp = await apiJson("/api/plate/auto-support", { method: "POST" });
      renderPlate(resp, true);
      showStatus("");
    } catch (err) {
      showStatus("");
      showError(err.message);
    } finally {
      els.autoSupportBtn.disabled = false;
      els.autoSupportBtn.textContent = "Auto-supporta e Audit";
      els.exportBtn.disabled = els.satelliteBtn.disabled = false;
    }
  });
  els.applyAdvBtn.addEventListener("click", saveSettings);
  els.satelliteBtn.addEventListener("click", openInSatellite);
  els.exportBtn.addEventListener("click", exportPlate);
  els.toolOrbit.addEventListener("click", () => setTool("orbit"));
  els.toolMove.addEventListener("click", () => setTool("move"));
  els.arrangeBtn.addEventListener("click", () => setArrangeOpen(els.arrangePopover.hidden));
  els.arrangeCancelBtn.addEventListener("click", () => setArrangeOpen(false));
  els.arrangeApplyBtn.addEventListener("click", arrangePlate);
  // Raft mode pills (Collegata/A griglia)
  for (const btn of els.arrangeRaftBar.querySelectorAll(".pill-btn")) {
    btn.addEventListener("click", () => {
      state.arrangeRaftMode = btn.dataset.raft;
      for (const b of els.arrangeRaftBar.querySelectorAll(".pill-btn")) {
        b.classList.toggle("active", b === btn);
      }
      // Show checklist only for "Collegata" mode
      els.unifiedRaftList.hidden = state.arrangeRaftMode !== "unified";
    });
  }
  els.resetCamBtn.addEventListener("click", () => {
    resetCamera(state.printers.find((p) => p.id === els.printerSelect.value));
  });
  els.undoBtn.addEventListener("click", undo);
  els.redoBtn.addEventListener("click", redo);
  // Keyboard shortcuts for undo/redo
  window.addEventListener("keydown", (e) => {
    if (e.ctrlKey && e.key === "z") {
      e.preventDefault();
      undo();
    } else if (e.ctrlKey && e.key === "y") {
      e.preventDefault();
      redo();
    }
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
  els.selDelBtn.addEventListener("click", deleteSelectedModels);
  els.selRaftBtn.addEventListener("click", arrangeUnifiedSelected);
  els.selClearBtn.addEventListener("click", clearSelection);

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
