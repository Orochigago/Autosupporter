<div align="center">
  <img src="branding/kit/autosupporter-app-icon.svg" alt="Autosupporter logo" width="96" height="96" />
  <h1>Autosupporter</h1>
  <p><strong>Motore fisico-predittivo e auto-supporter MSLA scritto in Rust</strong></p>
  <p>
    <a href="https://github.com/Orochigago/Autosupporter/releases/latest"><strong>⬇ Scarica Autosupporter (Windows .exe)</strong></a>
    ·
    <a href="#avvio-rapido">Avvio rapido</a>
    ·
    <a href="#funzionalità-principali">Funzionalità</a>
    ·
    <a href="#compilazione-da-sorgente">Compila da sorgente</a>
  </p>
</div>

---

## Cos'è Autosupporter

**Autosupporter** è uno strumento desktop Windows (con interfaccia Three.js locale integrata via WebView2) progettato per preparare miniature e modelli **STL** alla stampa 3D a resina (**MSLA**) con un flusso rapido: carica il modello, lascia che il motore in **Rust** orienti, supporti e verifichi il piatto, poi aprilo direttamente in **ELEGOO SatelLite**.

## Download rapido (Release)

- **Ultima release Windows (`.exe` portatile):**  
  👉 **[Scarica dalla pagina Releases](https://github.com/Orochigago/Autosupporter/releases/latest)**
- Pacchetto: `Autosupporter-Portable.zip` (include `Autosupporter.exe`, `autosupporter-server.exe`, `autosupporter-cli.exe`, `data/` e `web/`).
- Requisiti: **Windows 10/11** con **Microsoft Edge WebView2 Runtime** (preinstallato su Windows 11 e nella maggior parte delle installazioni Windows 10).

## Funzionalità principali

### 1. Triangolazione fisico-predittiva
- Incrocia i parametri di **stampante**, **resina** e **temperatura ambiente** (con fattore di calibrazione `k_macchina`) per stimare:
  - esposizione normale (curva di Jacobs con fallback di classe se mancano `Ec`/`Dp`),
  - layer di base (`bottom` / `transition`),
  - profili **Tilt Release**, tempi di pausa e vincoli di distacco.
- Database iniziale versionato e validato in `data/`:
  - **Stampanti:** Elegoo Saturn 4 Ultra (12K), Elegoo Saturn 4 Ultra 16K, Elegoo Mars 5 Ultra (9K).
  - **Resine:** Anycubic Water-Wash ABS-Like 3.0 (`confidence_tier: "estimated"`, predisposto per loop di calibrazione `k_macchina`).

### 2. Auto-supporti strutturali in Rust (100% deterministici)
- **Rilevamento isole e minimi locali Z** sulla topologia della mesh con filtro aria-sottostante e deduplica spaziale O(1).
- **Classificazione automatica del carico** per ogni punto di supporto:
  - `Anchor` (ancoraggi strutturali per piedi/arti e masse principali),
  - `Medium` (orli piatti, mantelli, sezioni ad alto carico),
  - `Light` e `Micro` (dettagli fini e micro-isole).
- **Penetrazione calibrata e controventi diagonali (bracing)** tra colonne vicine per evitare collassi in fase di peel.
- **Raft continuo** da `0,5 mm` con margine `1 mm`.

### 3. Audit layer-by-layer e soglia di successo
- Simula la stampa strato per strato dopo la generazione dei supporti per individuare eventuali zone ancora scoperte.
- Calcola una **stima euristica** di probabilità di riuscita (soglia minima target `80%`) e riprova orientamenti alternativi se necessario.
> *Nota:* il punteggio di audit è una stima euristica basata su geometria e parametri inseriti, non sostituisce il controllo visivo o la calibrazione fisica sulla propria stampante.

### 4. Workbench 3D & Integrazione
- **Viewport Three.js** interattivo per ispezionare orientamento, supporti, isole e zattera.
- **Apertura diretta in ELEGOO SatelLite** del piatto preparato.
- **Modulo di rete SDCP v3.0** (`src/net/sdcp_client.rs`): discovery UDP `3000`, WebSocket `3030`, upload asincrono e stop prioritario.

## Avvio rapido

1. Estrai `Autosupporter-Portable.zip` in una cartella locale (es. `C:\Autosupporter-Portable`).
2. Avvia **`Autosupporter.exe`** per la finestra desktop nativa.
   - In alternativa, avvia **`autosupporter-server.exe`** per usare l'interfaccia dal browser su `http://127.0.0.1:3080` (flag `--no-open` per non aprire automaticamente la scheda).
3. Seleziona stampante e resina, trascina uno o più file `.stl`, esegui **Auto-supporta e Audit** e poi **Apri in ELEGOO SatelLite**.

## Struttura del repository

```text
data/        # Database stampanti/resine JSON (printers_db.json, resins_db.json)
src/core/    # Motore di triangolazione, collisione voxel, orientamento, supporti, audit
src/net/     # Client SDCP v3.0 (UDP/WebSocket)
src/api/     # Server Axum locale per il workbench 3D
src/bin/     # Entrypoint desktop WebView2 e CLI
web/         # Interfaccia Three.js e icone web
branding/    # Logo A-Strut, kit SVG/PNG e guida brand
tests/       # Test di unità e integrazione
```

## Compilazione da sorgente

Richiede **Rust** (stable, edition 2021):

```bash
cargo build --release --bin autosupporter-desktop
cargo test
```

## Licenza

Distribuito sotto licenza inclusa nel file [`LICENSE`](LICENSE).
