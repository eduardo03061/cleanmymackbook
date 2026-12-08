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

struct CleanerApp {
    home: std::path::PathBuf,
    tab: Tab,
    junk: Vec<Category>,
    apps: Vec<AppEntry>,
    mem: Vec<memory::MemApp>,
    junk_ready: bool,
    apps_ready: bool,
    mem_ready: bool,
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
    Mem(Result<Vec<memory::MemApp>, String>),
    Done(Vec<String>),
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
    fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        Self {
            home: safe::home_dir(),
            tab: Tab::Junk,
            junk: Vec::new(),
            apps: Vec::new(),
            mem: Vec::new(),
            junk_ready: false,
            apps_ready: false,
            mem_ready: false,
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
            Msg::Mem(Ok(apps)) => {
                let n = apps.len();
                self.mem = apps;
                self.mem_ready = true;
                self.status = format!("{n} apps en ejecución.");
            }
            Msg::Mem(Err(e)) => self.status = e,
            Msg::Done(errors) => {
                self.status = if errors.is_empty() {
                    "Hecho.".into()
                } else {
                    errors.join(" · ")
                };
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
                let known = self.mem.iter().any(|app| app.name == name);
                if !known {
                    self.status = "Esa app ya no está en la lista.".into();
                    return;
                }
                self.spawn(move || match memory::quit(&name) {
                    Ok(()) => Msg::Done(Vec::new()),
                    Err(e) => Msg::Done(vec![e]),
                });
            }
            Confirm::Trash { job, .. } => {
                let home = self.home.clone();
                self.spawn(move || {
                    let errors = match job {
                        Job::Junk(paths) => junk::trash_paths(&home, &paths),
                        Job::Uninstall(items) => apps::trash_uninstalls(&home, &items),
                    };
                    Msg::Done(errors)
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
        egui::Panel::top("tabs").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Junk, "Basura");
                ui.selectable_value(&mut self.tab, Tab::Apps, "Apps");
                ui.selectable_value(&mut self.tab, Tab::Memory, "Memoria");
                ui.separator();
                let analyze = ui.add_enabled(!self.busy, egui::Button::new("Analizar"));
                if analyze.clicked() {
                    self.analyze();
                }
                if self.tab != Tab::Memory {
                    let trash = ui.add_enabled(!self.busy, egui::Button::new("Mover a la papelera"));
                    if trash.clicked() {
                        self.ask_trash();
                    }
                }
            });
        });

        egui::Panel::bottom("status").show(ui, |ui| {
            ui.label(&self.status);
        });

        egui::CentralPanel::default().show(ui, |ui| match self.tab {
            Tab::Junk => junk_ui(ui, &mut self.junk, self.junk_ready),
            Tab::Apps => apps_ui(ui, &mut self.apps, self.apps_ready),
            Tab::Memory => mem_ui(ui, &self.mem, self.mem_ready, self.busy, &mut self.confirm),
        });

        let answer = confirm_ui(ui.ctx(), &self.confirm, self.busy);
        if answer == Some(true) {
            self.run_confirm();
        } else if answer == Some(false) {
            self.confirm = None;
        }
    }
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
    egui::ScrollArea::vertical().show(ui, |ui| {
        for cat in cats {
            ui.heading(cat.name);
            if !cat.note.is_empty() {
                ui.colored_label(egui::Color32::from_rgb(200, 80, 80), &cat.note);
            }
            for item in &mut cat.items {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut item.checked, "");
                    ui.monospace(junk::fmt_bytes(item.bytes));
                    ui.label(&item.label);
                    if let Some(err) = &item.error {
                        ui.colored_label(egui::Color32::from_rgb(200, 80, 80), err);
                    }
                });
            }
            ui.separator();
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
    egui::ScrollArea::vertical().show(ui, |ui| {
        for app in apps {
            ui.horizontal(|ui| {
                ui.checkbox(&mut app.checked, "");
                ui.monospace(junk::fmt_bytes(app.bytes));
                ui.strong(&app.name);
                ui.weak(&app.bundle_id);
            });
            if app.checked {
                if app.leftovers.is_empty() {
                    ui.label("    Sin restos conocidos.");
                }
                for left in &mut app.leftovers {
                    ui.horizontal(|ui| {
                        ui.add_space(28.0);
                        ui.checkbox(&mut left.checked, "");
                        ui.monospace(junk::fmt_bytes(left.bytes));
                        ui.label(left.path.display().to_string());
                    });
                }
            }
        }
    });
}

fn mem_ui(
    ui: &mut egui::Ui,
    apps: &[memory::MemApp],
    ready: bool,
    busy: bool,
    confirm: &mut Option<Confirm>,
) {
    ui.label("Cerrar la app es lo único que libera RAM de forma real. macOS vuelve a llenar la caché si la tiras.");
    if !ready {
        ui.label("Analiza para ver las apps de usuario ordenadas por memoria.");
        return;
    }
    if apps.is_empty() {
        ui.label("Ninguna app de usuario en ejecución.");
        return;
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        for app in apps {
            ui.horizontal(|ui| {
                ui.monospace(junk::fmt_bytes(app.rss_bytes));
                ui.label(&app.name);
                let close = ui.add_enabled(!busy, egui::Button::new("Cerrar"));
                if close.clicked() {
                    *confirm = Some(Confirm::Quit {
                        name: app.name.clone(),
                    });
                }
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
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.label(body);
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
