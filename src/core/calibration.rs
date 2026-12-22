use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrintFeedback {
    Ok,
    PlateDetachment,
    Delamination,
    SoftDetail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationState {
    pub printer_id: String,
    pub resin_id: String,
    pub k_macchina: f64,
    pub samples: u32,
}

impl CalibrationState {
    pub fn new(printer_id: impl Into<String>, resin_id: impl Into<String>) -> Self {
        Self {
            printer_id: printer_id.into(),
            resin_id: resin_id.into(),
            k_macchina: 1.0,
            samples: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalibrationAdjustment {
    pub previous_k_macchina: f64,
    pub updated_k_macchina: f64,
    pub samples: u32,
    pub note: String,
}

// shortcut: fixed MVP step sizes; replace with Cure Rate Table regression once hardware logs exist.
pub fn apply_feedback(
    state: &mut CalibrationState,
    feedback: PrintFeedback,
) -> CalibrationAdjustment {
    let prev = state.k_macchina;
    let (delta, note) = match feedback {
        PrintFeedback::Ok => (0.0, "Print OK: k_macchina confirmed."),
        PrintFeedback::SoftDetail => (
            0.08,
            "Soft detail: increased k_macchina (+0.08) to raise UV cure dose.",
        ),
        PrintFeedback::Delamination => (
            0.05,
            "Delamination: increased k_macchina (+0.05); also verify peel speed and wait_after_retract.",
        ),
        PrintFeedback::PlateDetachment => (
            0.03,
            "Plate detachment: slight k_macchina bump (+0.03); verify bottom exposure and bed leveling.",
        ),
    };
    state.k_macchina = (prev + delta).clamp(0.70, 1.50);
    state.samples += 1;
    CalibrationAdjustment {
        previous_k_macchina: prev,
        updated_k_macchina: state.k_macchina,
        samples: state.samples,
        note: note.to_string(),
    }
}
