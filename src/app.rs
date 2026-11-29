use eframe::egui;

#[derive(Default)]
pub struct PdfMateApp;

impl PdfMateApp {
    pub fn new() -> Self {
        Self
    }
}

impl eframe::App for PdfMateApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.heading("PdfMate MVP");
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.label("Open a PDF to begin.");
        });
    }
}
