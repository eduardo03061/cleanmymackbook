mod apps;
mod junk;
mod memory;
mod safe;

use eframe::egui;
use egui::{Color32, RichText};

use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use apps::{AppEntry, Uninstall};
use junk::{Category, fmt_bytes};

/// Azul de sistema de macOS.
const ACCENT: Color32 = Color32::from_rgb(10, 132, 255);
const ORANGE: Color32 = Color32::from_rgb(255, 159, 10);
const GREEN: Color32 = Color32::from_rgb(48, 209, 88);
const RED: Color32 = Color32::from_rgb(255, 69, 58);
const TRACK: Color32 = Color32::from_gray(38);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 660.0])
            .with_min_inner_size([720.0, 480.0])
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
    use egui::{Stroke, vec2};
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        for font in style.text_styles.values_mut() {
            font.size = 14.0;
        }
        if let Some(h) = style.text_styles.get_mut(&egui::TextStyle::Heading) {
            h.size = 20.0;
        }
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.menu_margin = egui::Margin::same(12);

        let v = &mut style.visuals;
        v.panel_fill = Color32::from_gray(14);
        v.window_fill = Color32::from_gray(22);
        v.error_fg_color = Color32::from_rgb(235, 110, 110);
        v.warn_fg_color = ORANGE;
        v.weak_text_color = Some(Color32::from_gray(135));
        v.selection.bg_fill = Color32::from_rgb(20, 60, 110);
        v.selection.stroke.color = Color32::WHITE;
        v.widgets.noninteractive.bg_stroke = Stroke::NONE;
        v.widgets.noninteractive.fg_stroke.color = Color32::from_gray(200);
        v.widgets.inactive.fg_stroke.color = Color32::from_gray(200);
        v.widgets.inactive.bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_gray(70));
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, Color32::from_gray(120));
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
    /// (total, libre) del disco de arranque.
    disk: Option<(u64, u64)>,
    query: String,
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
        /// Cuántos ya están en la papelera: esos se borran, no se mueven.
        wiped: usize,
        /// Apps abiertas cuyos datos se van a mover.
        open: Vec<String>,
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
        let mut app = Self {
            home: safe::home_dir(),
            tab: Tab::Junk,
            junk: Vec::new(),
            apps: Vec::new(),
            mem: None,
            junk_ready: false,
            apps_ready: false,
            disk: memory::disk(),
            query: String::new(),
            busy: false,
            rx: None,
            confirm: None,
            status: String::new(),
        };
        // Analizar solo lee; nada se borra sin confirmar.
        app.analyze();
        app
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
                self.status = format!("Basura: {}, {}.", plural(n, "elemento"), fmt_bytes(bytes));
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
                self.disk = memory::disk();
                self.status = status;
            }
        }
    }

    fn ready(&self, tab: Tab) -> bool {
        match tab {
            Tab::Junk => self.junk_ready,
            Tab::Apps => self.apps_ready,
            Tab::Memory => self.mem.is_some(),
        }
    }

    fn analyze(&mut self) {
        let home = self.home.clone();
        self.disk = memory::disk();
        match self.tab {
            Tab::Junk => self.spawn(move || Msg::Junk(junk::scan(&home))),
            Tab::Apps => self.spawn(move || Msg::Apps(apps::scan(&home))),
            Tab::Memory => self.spawn(move || Msg::Mem(memory::scan(&home))),
        }
    }

    /// (elementos, bytes) marcados en la pestaña actual.
    fn selection(&self) -> (usize, u64) {
        match self.tab {
            Tab::Junk => self
                .junk
                .iter()
                .flat_map(|c| &c.items)
                .filter(|i| i.checked)
                .fold((0, 0), |(n, b), i| (n + 1, b + i.bytes)),
            Tab::Apps => self.apps.iter().filter(|a| a.checked).fold((0, 0), |(n, b), a| {
                let left = a.leftovers.iter().filter(|l| l.checked);
                (
                    n + 1 + left.clone().count(),
                    b + a.bytes + left.map(|l| l.bytes).sum::<u64>(),
                )
            }),
            Tab::Memory => (0, 0),
        }
    }

    /// Lo que ya está en `~/.Trash` y se puede borrar.
    fn trash_items(&self) -> impl Iterator<Item = &junk::Item> {
        self.junk
            .iter()
            .flat_map(|c| &c.items)
            .filter(|i| i.error.is_none() && safe::is_in_trash(&self.home, &i.path))
    }

    fn ask_empty_trash(&mut self) {
        let paths: Vec<_> = self.trash_items().map(|i| i.path.clone()).collect();
        let bytes = self.trash_items().map(|i| i.bytes).sum();
        self.confirm = Some(Confirm::Trash {
            count: paths.len(),
            bytes,
            wiped: paths.len(),
            open: Vec::new(),
            job: Job::Junk(paths),
        });
    }

    fn ask_trash(&mut self) {
        let (count, bytes) = self.selection();
        match self.tab {
            Tab::Junk => {
                let paths: Vec<_> = self
                    .junk
                    .iter()
                    .flat_map(|c| c.items.iter())
                    .filter(|i| i.checked)
                    .map(|i| i.path.clone())
                    .collect();
                let wiped = paths.iter().filter(|path| safe::is_in_trash(&self.home, path)).count();
                // La carpeta se llama como la app; DerivedData y cache2 cuelgan de Xcode/ y Firefox/.
                let folders: Vec<&str> = paths
                    .iter()
                    .flat_map(|path| {
                        let parents = path.iter().filter_map(|c| c.to_str()).filter(|c| ["Xcode", "Firefox"].contains(c));
                        parents.chain(path.file_name().and_then(|n| n.to_str()))
                    })
                    .collect();
                let open = memory::in_use(folders, &memory::running_apps(&self.home));
                self.confirm = Some(Confirm::Trash {
                    count,
                    bytes,
                    wiped,
                    open,
                    job: Job::Junk(paths),
                });
            }
            Tab::Apps => {
                let items = self
                    .apps
                    .iter()
                    .filter(|app| app.checked)
                    .map(|app| Uninstall {
                        bundle_path: Some(app.path.clone()),
                        bundle_id: app.bundle_id.clone(),
                        match_name: app.match_name.clone(),
                        leftovers: app
                            .leftovers
                            .iter()
                            .filter(|l| l.checked)
                            .map(|l| l.path.clone())
                            .collect(),
                    })
                    .collect();
                let folders = self
                    .apps
                    .iter()
                    .filter(|app| app.checked)
                    .flat_map(|app| [app.bundle_id.as_str(), app.match_name.as_str()]);
                let open = memory::in_use(folders, &memory::running_apps(&self.home));
                self.confirm = Some(Confirm::Trash {
                    count,
                    bytes,
                    wiped: 0,
                    open,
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
            Confirm::Trash { job, bytes, .. } => {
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
                        format!("Hecho: {}.", fmt_bytes(bytes))
                    } else {
                        errors.join(" · ")
                    };
                    if moved {
                        status += " Vacía la Papelera para liberar ese espacio.";
                    }
                    Msg::Done(status, Box::new(fresh))
                });
            }
        }
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let junk_total: u64 = self.junk.iter().flat_map(|c| &c.items).map(|i| i.bytes).sum();
            let tabs = [
                (Tab::Junk, "Basura", self.junk_ready.then(|| fmt_bytes(junk_total))),
                (Tab::Apps, "Apps", self.apps_ready.then(|| self.apps.len().to_string())),
                (Tab::Memory, "Memoria", self.mem.as_ref().filter(|m| m.pressure > 1).map(|m| pressure_name(m.pressure).into())),
            ];
            for (tab, name, badge) in tabs {
                let mut text = egui::text::LayoutJob::default();
                let body = egui::TextFormat::simple(egui::FontId::proportional(15.0), Color32::from_gray(230));
                text.append(name, 0.0, body);
                if let Some(badge) = badge {
                    let weak = egui::TextFormat::simple(egui::FontId::proportional(12.0), Color32::from_gray(140));
                    text.append(&badge, 8.0, weak);
                }
                if ui.selectable_label(self.tab == tab, text).clicked() && self.tab != tab {
                    self.tab = tab;
                    if !self.ready(tab) && !self.busy {
                        self.analyze();
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some((total, free)) = self.disk {
                    let used = total.saturating_sub(free);
                    ui.weak(format!("{} libres de {}", fmt_bytes(free), fmt_bytes(total)));
                    let color = if free < total / 10 { RED } else { ACCENT };
                    bar(ui, 120.0, 8.0, &[(used as f32 / total.max(1) as f32, color)])
                        .on_hover_text("Disco de arranque. macOS puede liberar más espacio purgable por su cuenta.");
                    ui.weak("Disco");
                }
            });
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let label = if self.ready(self.tab) { "Volver a analizar" } else { "Analizar" };
            let analyze = ui
                .add_enabled(!self.busy, egui::Button::new(label))
                .on_hover_text("⌘R");
            if analyze.clicked() {
                self.analyze();
            }
            match self.tab {
                Tab::Memory => {
                    let purge = ui
                        .add_enabled(!self.busy, egui::Button::new("Limpiar caché de disco"))
                        .on_hover_text("Ejecuta purge. Pide tu contraseña y macOS vuelve a llenarla con el uso.");
                    if purge.clicked() {
                        let home = self.home.clone();
                        self.spawn(move || Msg::Mem(memory::purge().and_then(|()| memory::scan(&home))));
                    }
                }
                Tab::Junk | Tab::Apps => {
                    if self.tab == Tab::Apps {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.query)
                                .hint_text("Buscar app…")
                                .desired_width(200.0),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (count, bytes) = self.selection();
                        let text = if count == 0 {
                            "Mover a la papelera".to_string()
                        } else {
                            format!("Mover a la papelera · {}", fmt_bytes(bytes))
                        };
                        if primary(ui, !self.busy && count > 0, &text).clicked() {
                            self.ask_trash();
                        }
                        if self.tab == Tab::Junk {
                            let trash: u64 = self.trash_items().map(|i| i.bytes).sum();
                            if trash > 0 {
                                let empty = ui
                                    .add_enabled(!self.busy, egui::Button::new(format!("Vaciar papelera · {}", fmt_bytes(trash))))
                                    .on_hover_text("Borra para siempre lo que ya está en la papelera.");
                                if empty.clicked() {
                                    self.ask_empty_trash();
                                }
                            }
                        }
                        if count > 0 {
                            ui.weak(plural(count, "seleccionado"));
                        }
                    });
                }
            }
        });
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
        let refresh = ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::R));
        if refresh && !self.busy && self.confirm.is_none() {
            self.analyze();
        }

        let frame = egui::Frame::central_panel(ui.style()).inner_margin(egui::Margin::symmetric(24, 12));
        egui::Panel::top("header").frame(frame).show(ui, |ui| {
            self.header(ui);
            ui.separator();
            self.toolbar(ui);
        });

        egui::Panel::bottom("status").frame(frame).show(ui, |ui| {
            ui.horizontal(|ui| {
                if self.busy {
                    ui.add(egui::Spinner::new().size(14.0));
                }
                ui.weak(&self.status);
            });
        });

        egui::CentralPanel::default().frame(frame).show(ui, |ui| match self.tab {
            Tab::Junk => junk_ui(ui, &mut self.junk, self.junk_ready),
            Tab::Apps => apps_ui(ui, &mut self.apps, self.apps_ready, &self.query, &self.home),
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

fn primary(ui: &mut egui::Ui, enabled: bool, text: &str) -> egui::Response {
    let button = egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
        .fill(ACCENT)
        .stroke(egui::Stroke::NONE);
    ui.add_enabled(enabled, button)
}

/// Barra horizontal con segmentos (fracción del ancho, color) uno tras otro.
fn bar(ui: &mut egui::Ui, width: f32, height: f32, segments: &[(f32, Color32)]) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::hover());
    let radius = height / 2.0;
    let painter = ui.painter();
    painter.rect_filled(rect, radius, TRACK);
    let mut x = rect.left();
    for &(fraction, color) in segments {
        let w = rect.width() * fraction.clamp(0.0, 1.0);
        let seg = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2((x + w).min(rect.right()), rect.bottom()));
        painter.rect_filled(seg, radius, color);
        x += w;
    }
    response
}

fn reveal_menu(response: &egui::Response, path: &Path) {
    response.context_menu(|ui| {
        if ui.button("Mostrar en el Finder").clicked() {
            memory::reveal(path);
            ui.close();
        }
    });
}

/// Ancho fijo para que los tamaños queden en columna.
fn size_text(bytes: u64) -> RichText {
    RichText::new(format!("{:>9} ", fmt_bytes(bytes))).monospace().weak()
}

fn empty_state(ui: &mut egui::Ui, title: &str, body: &str) {
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        ui.heading(title);
        ui.add_space(4.0);
        ui.weak(body);
    });
}

fn junk_ui(ui: &mut egui::Ui, cats: &mut [Category], ready: bool) {
    if !ready {
        empty_state(ui, "Buscando basura…", "Cachés, registros, papelera, Xcode, simuladores, Cargo, npm y Firefox.");
        return;
    }
    if cats.is_empty() {
        empty_state(ui, "Todo limpio", "No hay nada que limpiar ahora.");
        return;
    }
    let blocked = |c: &Category| {
        c.note == junk::NO_ACCESS || c.items.iter().any(|i| i.error.as_deref() == Some(junk::NO_ACCESS))
    };
    if cats.iter().any(blocked) {
        // Desde cargo run, macOS atribuye el acceso a la terminal, no a esta app.
        let bundled = std::env::current_exe().is_ok_and(|exe| exe.to_string_lossy().contains(".app/"));
        let who = if bundled { "Limpiador" } else { "tu terminal" };
        egui::Frame::new()
            .fill(Color32::from_rgb(45, 33, 12))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.colored_label(ui.visuals().warn_fg_color, RichText::new("Hay carpetas que macOS no deja leer").strong());
                        ui.label(format!(
                            "Activa Acceso total al disco para {who} y vuelve a abrir la app. Te llevo directo al ajuste."
                        ));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary(ui, true, "Dar permiso…").clicked() {
                            memory::open_full_disk_access();
                        }
                    });
                });
            });
        ui.add_space(8.0);
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for cat in cats {
            let total: u64 = cat.items.iter().map(|i| i.bytes).sum();
            let id = ui.make_persistent_id(cat.name);
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false)
                .show_header(ui, |ui| {
                    let name = RichText::new(cat.name).strong();
                    let mut usable = cat.items.iter().filter(|i| i.error.is_none()).peekable();
                    if usable.peek().is_none() {
                        ui.label(name);
                    } else {
                        let mut all = usable.all(|i| i.checked);
                        if ui.checkbox(&mut all, name).changed() {
                            for item in &mut cat.items {
                                item.checked = all && item.error.is_none();
                            }
                        }
                    }
                    if !cat.items.is_empty() {
                        ui.weak(format!("{} · {}", fmt_bytes(total), plural(cat.items.len(), "elemento")));
                    }
                    if !cat.note.is_empty() {
                        ui.colored_label(ui.visuals().error_fg_color, &cat.note);
                    }
                })
                .body(|ui| {
                    for item in &mut cat.items {
                        ui.horizontal(|ui| {
                            let row = ui.checkbox(&mut item.checked, (size_text(item.bytes), &item.label));
                            reveal_menu(&row, &item.path);
                            if let Some(err) = &item.error {
                                ui.colored_label(ui.visuals().error_fg_color, err);
                            }
                        });
                    }
                });
        }
        ui.add_space(8.0);
        ui.weak("Clic derecho en un elemento para verlo en el Finder.");
    });
}

fn apps_ui(ui: &mut egui::Ui, apps: &mut [AppEntry], ready: bool, query: &str, home: &Path) {
    if !ready {
        empty_state(ui, "Buscando apps…", "/Applications y ~/Applications, con sus restos en ~/Library.");
        return;
    }
    if apps.is_empty() {
        empty_state(ui, "Sin apps", "No hay apps en /Applications ni en ~/Applications.");
        return;
    }
    let query = query.trim().to_lowercase();
    let matches = |app: &AppEntry| {
        query.is_empty()
            || app.name.to_lowercase().contains(&query)
            || app.bundle_id.to_lowercase().contains(&query)
    };
    if !apps.iter().any(|a| matches(a)) {
        ui.weak("Ninguna app coincide con la búsqueda.");
        return;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for app in apps.iter_mut().filter(|a| matches(a)) {
            ui.horizontal(|ui| {
                let row = ui.checkbox(&mut app.checked, (size_text(app.bytes), RichText::new(&app.name).strong()));
                reveal_menu(&row, &app.path);
                ui.weak(&app.bundle_id);
                if !app.leftovers.is_empty() {
                    let left: u64 = app.leftovers.iter().map(|l| l.bytes).sum();
                    ui.weak(format!("· {}, {}", plural(app.leftovers.len(), "resto"), fmt_bytes(left)));
                }
            });
            if app.checked {
                ui.indent(&app.path, |ui| {
                    if app.leftovers.is_empty() {
                        ui.weak("Sin restos conocidos.");
                    }
                    for left in &mut app.leftovers {
                        // `~/Library/…` en vez de la ruta completa.
                        let shown = left
                            .path
                            .strip_prefix(home)
                            .map(|p| format!("~/{}", p.display()))
                            .unwrap_or_else(|_| left.path.display().to_string());
                        let row = ui.checkbox(&mut left.checked, (size_text(left.bytes), shown));
                        reveal_menu(&row, &left.path);
                    }
                });
                ui.add_space(4.0);
            }
        }
    });
}

fn pressure_name(level: u32) -> &'static str {
    match level {
        4 => "presión crítica",
        2 => "presión alta",
        _ => "presión normal",
    }
}

fn mem_ui(ui: &mut egui::Ui, scan: &Option<memory::MemScan>, busy: bool, confirm: &mut Option<Confirm>) {
    let Some(memory::MemScan { apps, total, used, compressed, cached, free, pressure }) = scan else {
        empty_state(ui, "Leyendo memoria…", "Memoria comprimida, caché y las apps que más ocupan.");
        return;
    };
    let color = match pressure {
        4 => RED,
        2 => ORANGE,
        _ => GREEN,
    };
    ui.horizontal(|ui| {
        ui.heading(format!("{} de RAM", fmt_bytes(*total)));
        ui.colored_label(color, format!("● {}", pressure_name(*pressure)));
    });
    let parts = [
        ("Apps y sistema", *used, ACCENT),
        ("Comprimida", *compressed, ORANGE),
        ("Caché", *cached, Color32::from_gray(110)),
    ];
    let fraction = |b: u64| b as f32 / (*total).max(1) as f32;
    let segments: Vec<_> = parts.iter().map(|&(_, b, c)| (fraction(b), c)).collect();
    let width = ui.available_width();
    bar(ui, width, 14.0, &segments);
    ui.horizontal_wrapped(|ui| {
        for (name, bytes, color) in parts.into_iter().chain([("Libre", *free, TRACK)]) {
            ui.colored_label(color, "■");
            ui.label(name);
            ui.strong(fmt_bytes(bytes));
            ui.add_space(14.0);
        }
    });
    ui.weak("La memoria comprimida solo se libera cerrando apps. La caché la reutiliza macOS sola.");
    ui.add_space(8.0);
    ui.separator();
    if apps.is_empty() {
        ui.label("Ninguna app de usuario en ejecución.");
        return;
    }
    let max = apps.iter().map(|a| a.bytes).max().unwrap_or(1).max(1);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for app in apps {
            ui.horizontal(|ui| {
                let close = ui.add_enabled(!busy, egui::Button::new("Cerrar"));
                if close.clicked() {
                    *confirm = Some(Confirm::Quit { name: app.name.clone() });
                }
                ui.label(size_text(app.bytes));
                bar(ui, 80.0, 6.0, &[(app.bytes as f32 / max as f32, ACCENT)]);
                ui.label(&app.name);
                if app.compressed > 0 {
                    ui.weak(format!("{} comprimida", fmt_bytes(app.compressed)));
                }
            });
        }
    });
}

fn confirm_ui(ctx: &egui::Context, confirm: &Option<Confirm>, busy: bool) -> Option<bool> {
    let confirm = confirm.as_ref()?;
    let mut answer = None;
    let (title, body, action) = match confirm {
        Confirm::Trash { count, bytes, wiped, .. } => {
            let size = fmt_bytes(*bytes);
            if wiped == count {
                (
                    "Vaciar papelera",
                    format!("Se borrarán para siempre {} ({size}). No se puede deshacer.", plural(*count, "elemento")),
                    "Vaciar papelera",
                )
            } else if *wiped == 0 {
                (
                    "Mover a la papelera",
                    format!("Se moverán {} ({size}). Puedes recuperarlos desde la papelera.", plural(*count, "elemento")),
                    "Mover a la papelera",
                )
            } else {
                (
                    "Mover a la papelera",
                    format!(
                        "{count} elementos ({size}). {wiped} ya están en la papelera y se borran para siempre; el resto se puede recuperar."
                    ),
                    "Continuar",
                )
            }
        }
        Confirm::Quit { name } => (
            "Cerrar app",
            format!("¿Cerrar {name}? Si tiene documentos sin guardar, te lo va a preguntar."),
            "Cerrar",
        ),
    };
    let modal = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.heading(title);
        ui.label(body);
        if let Confirm::Trash { open, .. } = confirm
            && !open.is_empty()
        {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                format!("Abiertas ahora: {}. Ciérralas antes para que no fallen; al reabrirlas regeneran lo que necesiten.", open.join(", ")),
            );
        }
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if primary(ui, !busy, action).clicked() {
                answer = Some(true);
            }
            if ui.button("Cancelar").clicked() {
                answer = Some(false);
            }
        });
    });
    if modal.should_close() && answer.is_none() {
        answer = Some(false);
    }
    answer
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

fn tally_junk(cats: &[Category]) -> (usize, u64) {
    cats.iter()
        .flat_map(|c| &c.items)
        .fold((0, 0), |(n, b), i| (n + 1, b + i.bytes))
}
