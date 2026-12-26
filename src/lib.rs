#[cfg(not(target_arch = "wasm32"))]
pub mod agent;
pub mod audio;
#[cfg(target_arch = "wasm32")]
mod offline;
#[cfg(not(target_arch = "wasm32"))]
pub mod plugins;
#[cfg(not(target_arch = "wasm32"))]
pub mod storage;
mod ui;
#[cfg(not(target_arch = "wasm32"))]
use eframe::egui;
use nowdaw_engine::Session;

#[cfg(not(target_arch = "wasm32"))]
pub fn desktop(
    session: Session,
    file: Option<std::path::PathBuf>,
    agent: Option<agent::Agent>,
) -> anyhow::Result<()> {
    let mut icon = egui::IconData {
        rgba: vec![0; 64 * 64 * 4],
        width: 64,
        height: 64,
    };
    for y in 0i32..64 {
        for x in 0i32..64 {
            let dx = (x - 32).abs().saturating_sub(19).max(0);
            let dy = (y - 32).abs().saturating_sub(19).max(0);
            if dx * dx + dy * dy > 150 {
                continue;
            }
            let col = if [7, 15, 21, 11, 16]
                .iter()
                .enumerate()
                .any(|(i, h)| (x - 12 - i as i32 * 10).abs() < 3 && (y - 32).abs() <= *h)
            {
                [96, 229, 188, 255]
            } else {
                [24, 29, 34, 255]
            };
            let pos = (y * 64 + x) as usize * 4;
            icon.rgba[pos..pos + 4].copy_from_slice(&col);
        }
    }
    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1440., 920.])
        .with_min_inner_size([860., 560.])
        .with_icon(icon);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "NowDAW",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ui::Studio::new(
                &cc.egui_ctx,
                session,
                ui::Files::new(file),
                agent,
            )))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn start() -> Result<(), wasm_bindgen::JsValue> {
    use wasm_bindgen::{JsCast, JsValue};
    let canvas = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("studio"))
        .ok_or_else(|| JsValue::from_str("missing canvas"))?
        .dyn_into::<web_sys::HtmlCanvasElement>()?;
    let session =
        Session::new(nowdaw_engine::starter()).map_err(|e| JsValue::from_str(&e.to_string()))?;
    eframe::WebRunner::new()
        .start(
            canvas,
            eframe::WebOptions::default(),
            Box::new(move |cc| {
                Ok(Box::new(ui::Studio::new(
                    &cc.egui_ctx,
                    session,
                    ui::Files::new(),
                )))
            }),
        )
        .await
}
