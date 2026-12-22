const state = {
  printers: [],
  resins: [],
};

const els = {
  health: document.getElementById("health-pill"),
  printerSelect: document.getElementById("printer-select"),
  resinSelect: document.getElementById("resin-select"),
  confidenceBadge: document.getElementById("confidence-badge"),
  ambientTemp: document.getElementById("ambient-temp"),
  layerHeight: document.getElementById("layer-height"),
  volumeCm3: document.getElementById("volume-cm3"),
  maxAreaMm2: document.getElementById("max-area-mm2"),
  heightMm: document.getElementById("height-mm"),
  kMacchina: document.getElementById("k-macchina"),
  isMultiPlate: document.getElementById("is-multi-plate"),
  hasCavities: document.getElementById("has-cavities"),
  vatPreheated: document.getElementById("vat-preheated"),
  form: document.getElementById("triangulate-form"),
  formError: document.getElementById("form-error"),
  calSamples: document.getElementById("cal-samples"),
  calNote: document.getElementById("cal-note"),
  kpiExposure: document.getElementById("kpi-exposure"),
  kpiExposureSrc: document.getElementById("kpi-exposure-src"),
  kpiPeel: document.getElementById("kpi-peel"),
  kpiPeelN: document.getElementById("kpi-peel-n"),
  kpiLift: document.getElementById("kpi-lift"),
  kpiVisc: document.getElementById("kpi-visc"),
  kpiMass: document.getElementById("kpi-mass"),
  kpiAngle: document.getElementById("kpi-angle"),
  occupancyLabel: document.getElementById("occupancy-label"),
  chart: document.getElementById("jacobs-chart"),
  peelMeterVal: document.getElementById("peel-meter-val"),
  peelFill: document.getElementById("peel-fill"),
  peelTableBody: document.getElementById("peel-table-body"),
  supportTableBody: document.getElementById("support-table-body"),
  diagnosticsList: document.getElementById("diagnostics-list"),
  todosList: document.getElementById("todos-list"),
  sdcpIp: document.getElementById("sdcp-ip"),
  sdcpSizeMb: document.getElementById("sdcp-size-mb"),
  sdcpBtn: document.getElementById("sdcp-estimate-btn"),
  sdcpOutput: document.getElementById("sdcp-output"),
};

async function apiJson(url, options = {}) {
  const res = await fetch(url, {
    headers: { "Content-Type": "application/json" },
    ...options,
  });
  const data = await res.json();
  if (!res.ok) {
    const msg = data?.error?.message || `HTTP ${res.status}`;
    throw new Error(msg);
  }
  return data;
}

function showFormError(msg) {
  els.formError.textContent = msg;
  els.formError.hidden = !msg;
}

function renderTableRows(tbody, rows) {
  tbody.innerHTML = "";
  for (const [label, value] of rows) {
    const tr = document.createElement("tr");
    const tdL = document.createElement("td");
    const tdV = document.createElement("td");
    tdL.textContent = label;
    tdV.textContent = value;
    tr.append(tdL, tdV);
    tbody.appendChild(tr);
  }
}

function renderChart(points, activeLayerMm) {
  const w = 640;
  const h = 220;
  const pad = { top: 20, right: 24, bottom: 34, left: 48 };
  const innerW = w - pad.left - pad.right;
  const innerH = h - pad.top - pad.bottom;

  const minX = 20;
  const maxX = 150;
  const maxY = Math.max(4, ...points.map((p) => p.exposure_s * 1.15));

  const sx = (um) => pad.left + ((um - minX) / (maxX - minX)) * innerW;
  const sy = (sec) => pad.top + innerH - (sec / maxY) * innerH;

  let grid = "";
  for (let i = 0; i <= 4; i++) {
    const val = (maxY * i) / 4;
    const y = sy(val);
    grid += `<line x1="${pad.left}" y1="${y}" x2="${w - pad.right}" y2="${y}" stroke="rgba(255,255,255,0.07)" stroke-width="1" />`;
    grid += `<text x="${pad.left - 8}" y="${y + 4}" text-anchor="end" fill="#6b7280" font-size="11">${val.toFixed(1)}s</text>`;
  }

  const pathD = points
    .map((p, idx) => `${idx === 0 ? "M" : "L"} ${sx(p.layer_um).toFixed(1)} ${sy(p.exposure_s).toFixed(1)}`)
    .join(" ");

  let dots = "";
  const activeUm = Math.round(activeLayerMm * 1000);
  for (const p of points) {
    const cx = sx(p.layer_um).toFixed(1);
    const cy = sy(p.exposure_s).toFixed(1);
    const isCurrent = Math.abs(p.layer_um - activeUm) < 1;
    dots += `<circle cx="${cx}" cy="${cy}" r="${isCurrent ? 5 : 3.5}" fill="${isCurrent ? "#e5a00d" : "#a0a6b1"}" />`;
    dots += `<text x="${cx}" y="${h - 10}" text-anchor="middle" fill="#6b7280" font-size="11">${p.layer_um}µm</text>`;
  }

  els.chart.innerHTML = `${grid}<path d="${pathD}" fill="none" stroke="#e5a00d" stroke-width="2" />${dots}`;
}

function renderResult(res) {
  const { exposure, peel_thermal: pt, supports: sup } = res;
  els.confidenceBadge.textContent = res.resin_confidence_tier;

  els.kpiExposure.textContent = `${exposure.normal_exposure_s.toFixed(2)} s`;
  els.kpiExposureSrc.textContent =
    exposure.source === "jacobs_direct" ? "Jacobs diretto" : "Fallback di classe";

  els.kpiPeel.textContent = `${pt.estimated_peel_force_kgf.toFixed(2)} kgf`;
  els.kpiPeelN.textContent = `${pt.estimated_peel_force_n.toFixed(1)} N`;

  els.kpiLift.textContent = `${pt.lift_speed_mm_min.toFixed(0)} mm/min`;
  els.kpiVisc.textContent = `${pt.effective_viscosity_mpa_s.toFixed(0)} mPa·s @ ${pt.effective_temp_c.toFixed(1)} °C`;

  els.kpiMass.textContent = `${sup.estimated_mass_g.toFixed(1)} g`;
  els.kpiAngle.textContent = `Angolo critico ${sup.critical_overhang_angle_deg.toFixed(0)}° (${sup.anchor_density})`;

  els.occupancyLabel.textContent = `Occupazione piatto ${pt.plate_occupancy_pct.toFixed(1)}%`;
  renderChart(exposure.curve_points, Number(els.layerHeight.value));

  const pct = Math.min(100, (pt.estimated_peel_force_kgf / 25) * 100);
  els.peelFill.style.width = `${pct.toFixed(1)}%`;
  els.peelMeterVal.textContent = `${pt.estimated_peel_force_kgf.toFixed(2)} kgf / tetto film ${pt.film_max_lift_speed_mm_min} mm/min`;

  renderTableRows(els.peelTableBody, [
    ["Temperatura effettiva", `${pt.effective_temp_c.toFixed(1)} °C`],
    ["Viscosità effettiva", `${pt.effective_viscosity_mpa_s.toFixed(1)} mPa·s`],
    ["Profilo multi-plate", pt.multi_plate_mode ? "Attivo" : "Singolo"],
    ["Bottom layers", `${pt.bottom_layers} @ ${pt.bottom_exposure_s.toFixed(1)} s`],
    ["Transition layers", `${pt.transition_layers}`],
    ["Wait after retract", `${pt.wait_after_retract_s.toFixed(1)} s`],
    ["Wait before lift", `${pt.wait_before_lift_s.toFixed(1)} s`],
  ]);

  renderTableRows(els.supportTableBody, [
    ["Diametro punta", `${sup.tip_diameter_mm.toFixed(2)} mm`],
    ["Penetrazione", `${sup.tip_penetration_mm.toFixed(2)} mm`],
    ["Sformo conico", `${sup.cone_draft_angle_deg.toFixed(0)}°`],
    ["Controventature", `ogni ${sup.bracing_spacing_mm.toFixed(0)} mm`],
    ["Raft base", `${sup.raft_thickness_mm.toFixed(1)} mm (smusso ${sup.raft_bevel_deg.toFixed(0)}°)`],
    ["Angolo critico", `${sup.critical_overhang_angle_deg.toFixed(0)}°`],
    ["Avviso suction cups", sup.suction_cup_warning ? "Sì — svuotare" : "No"],
  ]);

  els.diagnosticsList.innerHTML = "";
  for (const d of res.diagnostics) {
    const li = document.createElement("li");
    li.className = "diag-item";
    li.dataset.severity = d.severity;
    const code = document.createElement("span");
    code.className = "diag-code";
    code.textContent = d.code;
    const msg = document.createElement("span");
    msg.textContent = d.message;
    li.append(code, msg);
    els.diagnosticsList.appendChild(li);
  }

  els.todosList.innerHTML = "";
  for (const item of [...res.estimated_fields.map((f) => `estimated: ${f}`), ...res.hardware_todos]) {
    const li = document.createElement("li");
    li.textContent = item;
    els.todosList.appendChild(li);
  }
}

async function runTriangulation() {
  showFormError("");
  const payload = {
    printer_id: els.printerSelect.value,
    resin_id: els.resinSelect.value,
    ambient_temp_c: Number(els.ambientTemp.value),
    layer_height_mm: Number(els.layerHeight.value),
    k_macchina: Number(els.kMacchina.value),
    vat_preheated: els.vatPreheated.checked,
    mesh: {
      volume_cm3: Number(els.volumeCm3.value),
      max_area_mm2: Number(els.maxAreaMm2.value),
      height_mm: Number(els.heightMm.value),
      is_multi_plate: els.isMultiPlate.checked,
      has_enclosed_cavities: els.hasCavities.checked,
    },
  };
  try {
    const res = await apiJson("/api/triangulate", {
      method: "POST",
      body: JSON.stringify(payload),
    });
    renderResult(res);
  } catch (err) {
    showFormError(err.message);
  }
}

async function estimateSdcp() {
  const sizeBytes = Math.round(Number(els.sdcpSizeMb.value) * 1024 * 1024);
  try {
    const res = await apiJson("/api/network/sdcp/estimate-upload", {
      method: "POST",
      body: JSON.stringify({
        file_size_bytes: sizeBytes,
        ip: els.sdcpIp.value.trim() || null,
      }),
    });
    const est = res.estimate;
    const warn = est.warning_message ? `<div>${est.warning_message}</div>` : "";
    els.sdcpOutput.innerHTML = `
      <div>ETA @ ${est.throughput_limit_mb_s} MB/s: <strong>${est.estimated_seconds.toFixed(1)} s</strong> (${est.file_size_mb.toFixed(1)} MB)</div>
      <div>Discovery UDP: ${res.discovery_udp_port} (M99999)</div>
      <div>WS: ${res.ws_endpoint || "nessun IP"}</div>
      <div>Upload: ${res.upload_endpoint || "nessun IP"}</div>
      ${warn}
      <div>${res.hardware_todo}</div>
    `;
  } catch (err) {
    els.sdcpOutput.textContent = err.message;
  }
}

async function sendFeedback(feedback) {
  try {
    const res = await apiJson("/api/calibration/feedback", {
      method: "POST",
      body: JSON.stringify({
        printer_id: els.printerSelect.value,
        resin_id: els.resinSelect.value,
        feedback,
      }),
    });
    els.kMacchina.value = res.updated_k_macchina.toFixed(2);
    els.calSamples.textContent = `${res.samples} campioni`;
    els.calNote.textContent = res.note;
    await runTriangulation();
  } catch (err) {
    els.calNote.textContent = err.message;
  }
}

async function init() {
  const [health, printersData, resinsData] = await Promise.all([
    apiJson("/api/health"),
    apiJson("/api/printers"),
    apiJson("/api/resins"),
  ]);
  state.printers = printersData.printers;
  state.resins = resinsData.resins;

  els.health.textContent = `${health.printers_count} stampanti, ${health.resins_count} resine`;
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

  els.printerSelect.value = "elegoo_saturn_4_ultra_16k";
  els.form.addEventListener("submit", (e) => {
    e.preventDefault();
    runTriangulation();
  });
  els.sdcpBtn.addEventListener("click", estimateSdcp);
  for (const btn of document.querySelectorAll("[data-feedback]")) {
    btn.addEventListener("click", () => sendFeedback(btn.dataset.feedback));
  }

  await Promise.all([runTriangulation(), estimateSdcp()]);
}

init().catch((err) => {
  showFormError(err.message);
});
