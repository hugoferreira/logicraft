use eframe::egui::ViewportBuilder;
use logic_workbench::workbench::DesignReference;

fn main() -> eframe::Result {
    eframe::run_native(
        "Logicraft Design Reference",
        eframe::NativeOptions {
            renderer: eframe::Renderer::Wgpu,
            viewport: ViewportBuilder::default()
                .with_inner_size([1020.0, 920.0])
                .with_min_inner_size([700.0, 550.0]),
            ..Default::default()
        },
        Box::new(|creation| Ok(Box::new(DesignReference::new(&creation.egui_ctx)))),
    )
}
