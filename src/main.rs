mod apps;
mod junk;
mod memory;
mod safe;

use eframe::egui;

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use apps::{AppEntry, Uninstall};
use junk::Category;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 640.0])
            .with_title("Limpiador"),
        ..Default::default()
    };
    eframe::run_native(
        "Limpiador",
        options,
        Box::new(|cc| Ok(Box::new(CleanerApp::new(cc)))),
    )
}

fn dark_theme(ctx: &egui::Context) {
    use egui::{Color32, Stroke, vec2};
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        for font in style.text_styles.values_mut() {
            font.size = 14.0;
        }
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.menu_margin = egui::Margin::same(20);

        let v = &mut style.visuals;
        v.panel_fill = Color32::from_gray(14);
        v.window_fill = Color32::from_gray(22);
        v.error_fg_color = Color32::from_rgb(235, 110, 110);
        v.weak_text_color = Some(Color32::from_gray(135));
        v.selection.bg_fill = Color32::from_gray(45);
        v.selection.stroke.color = Color32::WHITE;
        v.widgets.noninteractive.bg_stroke = Stroke::NONE;
        v.widgets.noninteractive.fg_stroke.color = Color32::from_gray(200);
        v.widgets.inactive.fg_stroke.color = Color32::from_gray(200);
        v.widgets.inactive.bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_gray(100));
    });
}

struct CleanerApp {
    home: std::path::PathBuf,
    tab: Tab,
    junk: Vec<Category>,
    apps: Vec<AppEntry>,
    mem: Option<memory::MemScan>,
    junk_ready: bool,
    apps_ready: bool,
    busy: bool,
    rx: Option<Receiver<Msg>>,
    confirm: Option<Confirm>,
    status: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Junk,
    Apps,
    Memory,
}

enum Msg {
    Junk(Vec<Category>),
    Apps(Vec<AppEntry>),
    Mem(Result<memory::MemScan, String>),
    /// Resultado de borrar y la lista ya actualizada.
    Done(String, Box<Msg>),
}

enum Confirm {
    Trash {
        count: usize,
        bytes: u64,
        /// Algún elemento ya está en la papelera: ese se borra, no se mueve.
        wipe_trash: bool,
        job: Job,
    },
    Quit { name: String },
}

enum Job {
    Junk(Vec<std::path::PathBuf>),
    Uninstall(Vec<Uninstall>),
}

impl CleanerApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        dark_theme(&cc.egui_ctx);
        Self {
            home: safe::home_dir(),
            tab: Tab::Junk,
            junk: Vec::new(),
            apps: Vec::new(),
            mem: None,
            junk_ready: false,
            apps_ready: false,
            busy: false,
            rx: None,
            confirm: None,
            status: "Pulsa Analizar. Nada se borra solo.".into(),
        }
    }

    fn spawn(&mut self, work: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.busy = true;
        self.status = "Trabajando…".into();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
    }

    fn poll(&mut self) {
        let Some(rx) = &self.rx else {
            return;
        };
        match rx.try_recv() {
            Ok(msg) => {
                self.rx = None;
                self.busy = false;
                self.apply(msg);
            }
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                self.busy = false;
                self.status = "La tarea se interrumpió.".into();
            }
        }
    }

    fn apply(&mut self, msg: Msg) {
        match msg {
            Msg::Junk(cats) => {
                let (n, bytes) = tally_junk(&cats);
                self.junk = cats;
                self.junk_ready = true;
                self.status = format!("Basura: {n} elementos, {}.", junk::fmt_bytes(bytes));
            }
            Msg::Apps(apps) => {
                let n = apps.len();
                self.apps = apps;
                self.apps_ready = true;
                self.status = format!("{n} apps.");
            }
            Msg::Mem(Ok(scan)) => {
                self.status = format!("{} apps en ejecución.", scan.apps.len());
                self.mem = Some(scan);
            }
            Msg::Mem(Err(e)) => self.status = e,
            Msg::Done(status, fresh) => {
                self.apply(*fresh);
                // Nada marcado: no volver a marcar lo que el usuario descartó.
                for item in self.junk.iter_mut().flat_map(|c| &mut c.items) {
                    item.checked = false;
                }
                self.status = status;
            }
        }
    }

    fn analyze(&mut self) {
        let home = self.home.clone();
        match self.tab {
            Tab::Junk => self.spawn(move || Msg::Junk(junk::scan(&home))),
            Tab::Apps => self.spawn(move || Msg::Apps(apps::scan(&home))),
            Tab::Memory => self.spawn(move || Msg::Mem(memory::scan(&home))),
        }
    }

    fn ask_trash(&mut self) {
        match self.tab {
            Tab::Junk => {
                let paths: Vec<_> = self
                    .junk
                    .iter()
                    .flat_map(|c| c.items.iter())
                    .filter(|i| i.checked)
                    .map(|i| i.path.clone())
                    .collect();
                let bytes = self
                    .junk
                    .iter()
                    .flat_map(|c| c.items.iter())
                    .filter(|i| i.checked)
                    .map(|i| i.bytes)
                    .sum();
                let wipe_trash = paths.iter().any(|path| safe::is_in_trash(&self.home, path));
                self.confirm = Some(Confirm::Trash {
                    count: paths.len(),
                    bytes,
                    wipe_trash,
                    job: Job::Junk(paths),
                });
            }
            Tab::Apps => {
                let mut count = 0;
                let mut bytes = 0;
                let mut items = Vec::new();
                for app in &self.apps {
                    let leftovers: Vec<_> = app
                        .leftovers
                        .iter()
                        .filter(|l| app.checked && l.checked)
                        .map(|l| l.path.clone())
                        .collect();
                    let left_bytes: u64 = app
                        .leftovers
                        .iter()
                        .filter(|l| app.checked && l.checked)
                        .map(|l| l.bytes)
                        .sum();
                    if app.checked {
                        count += 1 + leftovers.len();
                        bytes += app.bytes + left_bytes;
                        items.push(Uninstall {
                            bundle_path: Some(app.path.clone()),
                            bundle_id: app.bundle_id.clone(),
                            match_name: app.match_name.clone(),
                            leftovers,
                        });
                    }
                }
                self.confirm = Some(Confirm::Trash {
                    count,
                    bytes,
                    wipe_trash: false,
                    job: Job::Uninstall(items),
                });
            }
            Tab::Memory => {}
        }
    }

    fn run_confirm(&mut self) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        match confirm {
            Confirm::Quit { name } => {
                let known = self.mem.iter().flat_map(|m| &m.apps).any(|app| app.name == name);
                if !known {
                    self.status = "Esa app ya no está en la lista.".into();
                    return;
                }
                let home = self.home.clone();
                self.spawn(move || {
                    Msg::Mem(memory::quit(&name).and_then(|()| {
                        // shortcut: espera fija a que la app salga, sondear el proceso si alguna tarda más.
                        std::thread::sleep(Duration::from_secs(2));
                        memory::scan(&home)
                    }))
                });
            }
            Confirm::Trash { job, .. } => {
                let home = self.home.clone();
                self.spawn(move || {
                    let (moved, errors, fresh) = match job {
                        Job::Junk(paths) => (
                            paths.iter().any(|path| !safe::is_in_trash(&home, path)),
                            junk::trash_paths(&home, &paths),
                            Msg::Junk(junk::scan(&home)),
                        ),
                        Job::Uninstall(items) => (
                            true,
                            apps::trash_uninstalls(&home, &items),
                            Msg::Apps(apps::scan(&home)),
                        ),
                    };
                    let mut status = if errors.is_empty() {
                        "Hecho.".to_string()
                    } else {
                        errors.join(" · ")
                    };
                    if moved {
                        status += " Lo movido ocupa espacio hasta que vacíes la Papelera.";
                    }
                    Msg::Done(status, Box::new(fresh))
                });
            }
        }
    }
}

impl eframe::App for CleanerApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if self.busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin::symmetric(24, 14));
        egui::Panel::top("tabs").frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Junk, "Basura");
                ui.selectable_value(&mut self.tab, Tab::Apps, "Apps");
                ui.selectable_value(&mut self.tab, Tab::Memory, "Memoria");
                ui.add_space(24.0);
                let analyze = ui.add_enabled(!self.busy, egui::Button::new("Analizar"));
                if analyze.clicked() {
                    self.analyze();
                }
                if self.tab == Tab::Memory {
                    let purge = ui.add_enabled(!self.busy, egui::Button::new("Limpiar caché"));
                    if purge.clicked() {
                        let home = self.home.clone();
                        self.spawn(move || Msg::Mem(memory::purge().and_then(|()| memory::scan(&home))));
                    }
                } else {
                    let trash = ui.add_enabled(!self.busy, egui::Button::new("Mover a la papelera"));
                    if trash.clicked() {
                        self.ask_trash();
                    }
                }
            });
        });

        egui::Panel::bottom("status").frame(frame).show(ui, |ui| {
            ui.weak(&self.status);
        });

        egui::CentralPanel::default().frame(frame).show(ui, |ui| match self.tab {
            Tab::Junk => junk_ui(ui, &mut self.junk, self.junk_ready),
            Tab::Apps => apps_ui(ui, &mut self.apps, self.apps_ready),
            Tab::Memory => mem_ui(ui, &self.mem, self.busy, &mut self.confirm),
        });

        let answer = confirm_ui(ui.ctx(), &self.confirm, self.busy);
        if answer == Some(true) {
            self.run_confirm();
        } else if answer == Some(false) {
            self.confirm = None;
        }
    }
}

/// Ancho fijo para que los tamaños queden en columna.
fn size_text(bytes: u64) -> egui::RichText {
    egui::RichText::new(format!("{:>9} ", junk::fmt_bytes(bytes)))
        .monospace()
        .weak()
}

fn junk_ui(ui: &mut egui::Ui, cats: &mut [Category], ready: bool) {
    if !ready {
        ui.label("Analiza para ver cachés, registros, papelera, Xcode, Cargo, npm y Firefox.");
        return;
    }
    if cats.is_empty() {
        ui.label("Nada que limpiar.");
        return;
    }
    let blocked = |c: &Category| {
        c.note == junk::NO_ACCESS || c.items.iter().any(|i| i.error.as_deref() == Some(junk::NO_ACCESS))
    };
    if cats.iter().any(blocked) {
        ui.weak("Para incluir lo bloqueado: Ajustes > Privacidad y seguridad > Acceso total al disco. Con cargo run, el permiso es para tu terminal.");
        ui.add_space(8.0);
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for cat in cats {
            let mut usable = cat.items.iter().filter(|i| i.error.is_none()).peekable();
            if usable.peek().is_none() {
                ui.strong(cat.name);
            } else {
                let mut all = usable.all(|i| i.checked);
                if ui.checkbox(&mut all, egui::RichText::new(cat.name).strong()).changed() {
                    for item in &mut cat.items {
                        item.checked = all && item.error.is_none();
                    }
                }
            }
            if !cat.note.is_empty() {
                ui.colored_label(ui.visuals().error_fg_color, &cat.note);
            }
            for item in &mut cat.items {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut item.checked, (size_text(item.bytes), &item.label));
                    if let Some(err) = &item.error {
                        ui.colored_label(ui.visuals().error_fg_color, err);
                    }
                });
            }
            ui.add_space(16.0);
        }
    });
}

fn apps_ui(ui: &mut egui::Ui, apps: &mut [AppEntry], ready: bool) {
    if !ready {
        ui.label("Analiza para listar las apps de /Applications y ~/Applications. Marca una para ver sus restos; desmarca los que quieras conservar.");
        return;
    }
    if apps.is_empty() {
        ui.label("No hay apps en /Applications ni en ~/Applications.");
        return;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for app in apps {
            ui.horizontal(|ui| {
                ui.checkbox(&mut app.checked, (size_text(app.bytes), &app.name));
                ui.weak(&app.bundle_id);
            });
            if app.checked {
                if app.leftovers.is_empty() {
                    ui.weak("    Sin restos conocidos.");
                }
                for left in &mut app.leftovers {
                    ui.horizontal(|ui| {
                        ui.add_space(28.0);
                        let path = left.path.display().to_string();
                        ui.checkbox(&mut left.checked, (size_text(left.bytes), path));
                    });
                }
            }
        }
    });
}

fn mem_ui(
    ui: &mut egui::Ui,
    scan: &Option<memory::MemScan>,
    busy: bool,
    confirm: &mut Option<Confirm>,
) {
    ui.weak("La memoria comprimida solo se libera cerrando apps. Limpiar la caché pide tu contraseña, y macOS la vuelve a llenar con el uso.");
    let Some(memory::MemScan { apps, total, used, compressed, cached, free }) = scan else {
        ui.label("Analiza para ver la memoria comprimida, la caché y las apps que más ocupan.");
        return;
    };
    ui.horizontal(|ui| {
        for (name, bytes) in [
            ("Apps y sistema", used),
            ("Comprimida", compressed),
            ("Caché", cached),
            ("Libre", free),
            ("Total", total),
        ] {
            ui.weak(name);
            ui.strong(junk::fmt_bytes(*bytes));
            ui.add_space(16.0);
        }
    });
    ui.add_space(8.0);
    if apps.is_empty() {
        ui.label("Ninguna app de usuario en ejecución.");
        return;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for app in apps {
            ui.horizontal(|ui| {
                let close = ui.add_enabled(!busy, egui::Button::new("Cerrar"));
                if close.clicked() {
                    *confirm = Some(Confirm::Quit {
                        name: app.name.clone(),
                    });
                }
                ui.label(size_text(app.bytes));
                ui.label(&app.name);
                ui.weak(format!("{} comprimida", junk::fmt_bytes(app.compressed)));
            });
        }
    });
}

fn confirm_ui(ctx: &egui::Context, confirm: &Option<Confirm>, busy: bool) -> Option<bool> {
    let Some(confirm) = confirm else {
        return None;
    };
    let mut answer = None;
    let (title, body) = match confirm {
        Confirm::Trash {
            count,
            bytes,
            wipe_trash,
            ..
        } => {
            if *count == 0 {
                (
                    "Nada seleccionado",
                    "Marca al menos un elemento.".to_string(),
                )
            } else {
                let extra = if *wipe_trash {
                    "Lo que ya está en la papelera se borra de verdad; el resto se puede recuperar."
                } else {
                    "Puedes recuperarlos desde la papelera."
                };
                (
                    "Mover a la papelera",
                    format!(
                        "Se moverán {count} elementos ({}). {extra}",
                        junk::fmt_bytes(*bytes)
                    ),
                )
            }
        }
        Confirm::Quit { name } => (
            "Cerrar app",
            format!("¿Cerrar {name}? Si tiene documentos sin guardar, te lo va a preguntar."),
        ),
    };
    let empty = matches!(confirm, Confirm::Trash { count: 0, .. });
    let modal = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
        ui.set_max_width(360.0);
        ui.strong(title);
        ui.label(body);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if !empty {
                let label = if matches!(confirm, Confirm::Quit { .. }) {
                    "Cerrar"
                } else {
                    "Mover a la papelera"
                };
                if ui.add_enabled(!busy, egui::Button::new(label)).clicked() {
                    answer = Some(true);
                }
            }
            if ui.button("Cancelar").clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() {
        answer = Some(false);
    }
    answer
}

fn tally_junk(cats: &[Category]) -> (usize, u64) {
    let mut n = 0;
    let mut bytes = 0;
    for cat in cats {
        for item in &cat.items {
            n += 1;
            bytes += item.bytes;
        }
    }
    (n, bytes)
}
