//! Optional desktop integration check. Ask egui for just this viewport after
//! the editor, asynchronous agent request and modal layout have settled.
use super::*;
use std::{fs::File, io::BufWriter};

pub(super) fn capture(ctx: &egui::Context) {
    let Some(path) = std::env::var_os("NOWDAW_SCREENSHOT_TO") else {
        return;
    };
    match ctx.cumulative_pass_nr() {
        0..=21 => ctx.request_repaint(),
        22 => ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default())),
        _ => {
            let image = ctx.input(|i| {
                i.events.iter().find_map(|e| match e {
                    Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            if let Some(image) = image {
                let file = BufWriter::new(File::create(path).expect("screenshot file"));
                let mut encoder =
                    png::Encoder::new(file, image.width() as u32, image.height() as u32);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut output = encoder.write_header().expect("screenshot header");
                let data = image
                    .pixels
                    .iter()
                    .flat_map(|c| c.to_array())
                    .collect::<Vec<_>>();
                output.write_image_data(&data).expect("screenshot data");
                output.finish().expect("screenshot completion");
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
}
