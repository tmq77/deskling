#![windows_subsystem = "windows"]

mod app;
mod clean;
mod drag;
mod effects;
mod flyout;
mod gpu;
mod host;
mod idle;
mod metrics;
mod motion;
mod paint;
mod panel;
mod portrait;
mod sensors;
mod state;
mod status;

#[cfg(test)]
fn test_image(img: &tiny_skia::Pixmap, name: &str) {
    if let Some(dir) = std::env::var_os("DESKLING_PREVIEW_DIR") {
        let rgba: Vec<_> = img
            .pixels()
            .iter()
            .flat_map(|px| {
                let c = px.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        image::save_buffer(
            std::path::Path::new(&dir).join(format!("{name}.png")),
            &rgba,
            img.width(),
            img.height(),
            image::ColorType::Rgba8,
        )
        .unwrap();
    }
}

fn main() {
    if let Err(msg) = app::run() {
        use windows_sys::{
            Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW},
            core::w,
        };
        let text: Vec<_> = msg.encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                w!("桌灵"),
                MB_ICONERROR,
            );
        }
    }
}
