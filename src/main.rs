mod apps;
mod battery;
mod junk;
mod large;
mod memory;
mod safe;
mod startup;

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
const TRACK: Color32 = Color32::from_gray(48);
const BG: Color32 = Color32::from_gray(20);
const SIDEBAR: Color32 = Color32::from_gray(27);
const CARD: Color32 = Color32::from_gray(30);
const LINE: Color32 = Color32::from_gray(44);
const TEXT: Color32 = Color32::from_gray(232);
const WEAK: Color32 = Color32::from_gray(145);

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

/// SF Pro, la fuente del sistema; si no está, se queda la de egui.
fn system_font(ctx: &egui::Context) {
    let Ok(bytes) = std::fs::read("/System/Library/Fonts/SFNS.ttf") else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert("sf".into(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "sf".into());
    ctx.set_fonts(fonts);
}

fn dark_theme(ctx: &egui::Context) {
    use egui::{Stroke, TextStyle, vec2};
    system_font(ctx);
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        for (text_style, size) in [
            (TextStyle::Body, 14.0),
            (TextStyle::Button, 14.0),
            (TextStyle::Monospace, 13.0),
            (TextStyle::Small, 12.0),
            (TextStyle::Heading, 24.0),
        ] {
            if let Some(font) = style.text_styles.get_mut(&text_style) {
                font.size = size;
            }
        }
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(14.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.menu_margin = egui::Margin::same(12);

        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = Color32::from_gray(32);
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = egui::CornerRadius::same(14);
        v.extreme_bg_color = Color32::from_gray(36);
        v.error_fg_color = Color32::from_rgb(255, 120, 110);
        v.warn_fg_color = ORANGE;
        v.weak_text_color = Some(WEAK);
        v.selection.bg_fill = ACCENT;
        v.selection.stroke.color = Color32::WHITE;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.noninteractive.fg_stroke.color = TEXT;
        for (w, fill) in [
            (&mut v.widgets.inactive, 52),
            (&mut v.widgets.hovered, 64),
            (&mut v.widgets.active, 76),
        ] {
            w.fg_stroke.color = TEXT;
            w.bg_fill = Color32::from_gray(fill);
            w.weak_bg_fill = Color32::from_gray(fill);
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = egui::CornerRadius::same(7);
            w.expansion = 0.0;
        }
    });
}

struct CleanerApp {
    home: std::path::PathBuf,
    tab: Tab,
    junk: Vec<Category>,
    large: Vec<Category>,
    startup: Vec<Category>,
    apps: Vec<AppEntry>,
    mem: Option<memory::MemScan>,
    /// Lectura continua de Memoria y CPU mientras esa pestaña está abierta; `Err` si no arrancó.
    live: Option<Result<memory::Live, String>>,
    battery: Option<battery::Battery>,
    battery_ready: bool,
    junk_ready: bool,
    large_ready: bool,
    startup_ready: bool,
    apps_ready: bool,
    /// (total, libre) del disco de arranque.
    disk: Option<(u64, u64)>,
    query: String,
    /// Memoria: ordenar apps por CPU en vez de RAM.
    by_cpu: bool,
    busy: bool,
    rx: Option<Receiver<Msg>>,
    confirm: Option<Confirm>,
    status: String,
    /// Se cambió a una pestaña sin datos mientras otra analizaba: analizarla al terminar.
    queued: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Junk,
    Large,
    Startup,
    Apps,
    Memory,
    Battery,
}

enum Msg {
    Junk(Vec<Category>),
    Large(Vec<Category>),
    Startup(Vec<Category>),
    Apps(Vec<AppEntry>),
    Mem(Result<memory::MemScan, String>),
    Battery(Option<battery::Battery>),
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
    Large(Vec<std::path::PathBuf>),
    Startup(Vec<std::path::PathBuf>),
    Uninstall(Vec<Uninstall>),
}

impl CleanerApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        dark_theme(&cc.egui_ctx);
        let mut app = Self {
            home: safe::home_dir(),
            tab: Tab::Junk,
            junk: Vec::new(),
            large: Vec::new(),
            startup: Vec::new(),
            apps: Vec::new(),
            mem: None,
            live: None,
            battery: None,
            battery_ready: false,
            junk_ready: false,
            large_ready: false,
            startup_ready: false,
            apps_ready: false,
            disk: memory::disk(),
            query: String::new(),
            by_cpu: false,
            busy: false,
            rx: None,
            confirm: None,
            status: String::new(),
            queued: false,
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
                if std::mem::take(&mut self.queued) && !self.ready(self.tab) {
                    self.analyze();
                }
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
            Msg::Large(cats) => {
                let (n, bytes) = tally_junk(&cats);
                self.large = cats;
                self.large_ready = true;
                self.status = format!("{}, {}.", plural(n, "archivo grande"), fmt_bytes(bytes));
            }
            Msg::Startup(cats) => {
                let orphans = cats.iter().filter(|c| c.name == "Huérfanos").map(|c| c.items.len()).sum();
                self.status = format!("{} de inicio, {}.", plural(tally_junk(&cats).0, "elemento"), plural(orphans, "huérfano"));
                self.startup = cats;
                self.startup_ready = true;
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
            Msg::Battery(battery) => {
                self.status = match &battery {
                    Some(b) => format!("Batería: salud {}, {}.", b.health.to_lowercase(), plural(b.cycles as usize, "ciclo")),
                    None => "No se encontró batería.".into(),
                };
                self.battery = battery;
                self.battery_ready = true;
            }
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
            Tab::Large => self.large_ready,
            Tab::Startup => self.startup_ready,
            Tab::Apps => self.apps_ready,
            Tab::Memory => self.mem.is_some(),
            Tab::Battery => self.battery_ready,
        }
    }

    fn analyze(&mut self) {
        let home = self.home.clone();
        self.disk = memory::disk();
        match self.tab {
            Tab::Junk => self.spawn(move || Msg::Junk(junk::scan(&home))),
            Tab::Large => self.spawn(move || Msg::Large(large::scan(&home))),
            Tab::Startup => self.spawn(move || Msg::Startup(startup::scan(&home))),
            Tab::Apps => self.spawn(move || Msg::Apps(apps::scan(&home))),
            Tab::Memory => self.spawn(move || Msg::Mem(memory::scan(&home))),
            Tab::Battery => self.spawn(|| Msg::Battery(battery::scan())),
        }
    }

    /// (elementos, bytes) marcados en la pestaña actual.
    fn selection(&self) -> (usize, u64) {
        match self.tab {
            Tab::Junk => tally_junk_checked(&self.junk),
            Tab::Large => tally_junk_checked(&self.large),
            Tab::Startup => tally_junk_checked(&self.startup),
            Tab::Apps => self.apps.iter().filter(|a| a.checked).fold((0, 0), |(n, b), a| {
                let left = a.leftovers.iter().filter(|l| l.checked);
                (
                    n + 1 + left.clone().count(),
                    b + a.bytes + left.map(|l| l.bytes).sum::<u64>(),
                )
            }),
            Tab::Memory | Tab::Battery => (0, 0),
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
            Tab::Large | Tab::Startup => {
                let cats = if self.tab == Tab::Large { &self.large } else { &self.startup };
                let paths = cats.iter().flat_map(|c| &c.items).filter(|i| i.checked).map(|i| i.path.clone()).collect();
                let job = if self.tab == Tab::Large { Job::Large(paths) } else { Job::Startup(paths) };
                self.confirm = Some(Confirm::Trash { count, bytes, wiped: 0, open: Vec::new(), job });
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
            Tab::Memory | Tab::Battery => {}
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
                    const EMPTY: &str = " Vacía la Papelera para liberar ese espacio.";
                    let (note, errors, fresh) = match job {
                        Job::Junk(paths) => (
                            if paths.iter().all(|path| safe::is_in_trash(&home, path)) { "" } else { EMPTY },
                            junk::trash_paths(&home, &paths, safe::is_junk_item),
                            Msg::Junk(junk::scan(&home)),
                        ),
                        Job::Large(paths) => (
                            EMPTY,
                            junk::trash_paths(&home, &paths, safe::is_large_file),
                            Msg::Large(large::scan(&home)),
                        ),
                        // launchd los tiene cargados hasta cerrar sesión.
                        Job::Startup(paths) => (
                            " Dejan de arrancar desde tu próximo inicio de sesión.",
                            junk::trash_paths(&home, &paths, safe::is_user_agent),
                            Msg::Startup(startup::scan(&home)),
                        ),
                        Job::Uninstall(items) => (
                            EMPTY,
                            apps::trash_uninstalls(&home, &items),
                            Msg::Apps(apps::scan(&home)),
                        ),
                    };
                    let mut status = match (errors.is_empty(), bytes) {
                        (false, _) => errors.join(" · "),
                        (true, 0) => "Hecho.".into(),
                        (true, _) => format!("Hecho: {}.", fmt_bytes(bytes)),
                    };
                    status += note;
                    Msg::Done(status, Box::new(fresh))
                });
            }
        }
    }

    fn select_tab(&mut self, tab: Tab) {
        if self.tab == tab {
            return;
        }
        self.tab = tab;
        if !self.busy {
            self.status.clear();
        }
        if !self.ready(tab) {
            if self.busy {
                self.queued = true;
            } else {
                self.analyze();
            }
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.label(RichText::new("Limpiador").size(18.0).strong());
        ui.add_space(18.0);

        let junk_total: u64 = self.junk.iter().flat_map(|c| &c.items).map(|i| i.bytes).sum();
        let large_total = tally_junk(&self.large).1;
        let tabs = [
            (Tab::Junk, "🗑", "Basura", self.junk_ready.then(|| format!("{} recuperables", fmt_bytes(junk_total)))),
            (Tab::Large, "📁", "Archivos grandes", self.large_ready.then(|| fmt_bytes(large_total))),
            (Tab::Startup, "🚀", "Inicio", self.startup_ready.then(|| plural(tally_junk(&self.startup).0, "elemento"))),
            (Tab::Apps, "📦", "Apps", self.apps_ready.then(|| plural(self.apps.len(), "app"))),
            (Tab::Memory, "⚡", "Memoria y CPU", self.mem.as_ref().map(|m| format!("Presión {} · CPU {:.0}%", pressure_name(m.pressure), m.cpu))),
            (Tab::Battery, "🔋", "Batería", self.battery.as_ref().map(|b| match b.max_capacity {
                Some(max) => format!("Salud {} · {max}%", b.health.to_lowercase()),
                None => format!("Salud {}", b.health.to_lowercase()),
            })),
        ];
        for (tab, icon, name, sub) in tabs {
            if nav_item(ui, self.tab == tab, icon, name, sub.as_deref()).clicked() {
                self.select_tab(tab);
            }
            ui.add_space(2.0);
        }

        // De abajo arriba: el disco queda pegado al pie de la barra.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let Some((total, free)) = self.disk else {
                return;
            };
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.label(RichText::new(format!("de {}", fmt_bytes(total))).small().weak());
            let used = total.saturating_sub(free);
            let color = if free < total / 10 { RED } else { ACCENT };
            let width = ui.available_width();
            bar(ui, width, 6.0, &[(used as f32 / total.max(1) as f32, color)])
                .on_hover_text("Disco de arranque. macOS puede liberar más espacio purgable por su cuenta.");
            ui.label(RichText::new(format!("{} libres", fmt_bytes(free))).strong());
            ui.label(RichText::new("DISCO").small().weak());
        });
    }

    fn title_bar(&mut self, ui: &mut egui::Ui) {
        let (title, subtitle) = match self.tab {
            Tab::Junk => ("Basura", "Cachés, registros y archivos que se regeneran solos."),
            Tab::Large => ("Archivos grandes", "Lo pesado o sin abrir en Descargas, Escritorio, Documentos y Películas."),
            Tab::Startup => ("Inicio", "Agentes que se lanzan solos al iniciar sesión o arrancar el Mac."),
            Tab::Apps => ("Apps", "Desinstala apps junto con lo que dejan en ~/Library."),
            Tab::Memory => ("Memoria y CPU", "Qué ocupa la RAM y la CPU, y qué apps conviene cerrar."),
            Tab::Battery => ("Batería", "Cuánto ha envejecido y si conviene cambiarla."),
        };
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.heading(RichText::new(title).strong());
                ui.weak(subtitle);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if self.ready(self.tab) { "Volver a analizar" } else { "Analizar" };
                if ui.add_enabled(!self.busy, egui::Button::new(label)).on_hover_text("⌘R").clicked() {
                    self.analyze();
                }
                match self.tab {
                    Tab::Memory => {
                        let purge = ui
                            .add_enabled(!self.busy, egui::Button::new("Liberar caché de RAM"))
                            .on_hover_text("Vacía la caché de archivos que macOS guarda en la RAM (ejecuta purge). La primera vez pide tu contraseña; después ya no. macOS vuelve a llenarla con el uso.");
                        if purge.clicked() {
                            let home = self.home.clone();
                            self.spawn(move || Msg::Mem(memory::purge().and_then(|()| memory::scan(&home))));
                        }
                        match &self.live {
                            Some(Ok(_)) => {
                                ui.colored_label(GREEN, "● En vivo")
                                    .on_hover_text("Se actualiza cada 2 segundos mientras esta sección está abierta.");
                            }
                            Some(Err(e)) => {
                                ui.colored_label(ui.visuals().warn_fg_color, "Sin lectura en vivo").on_hover_text(e.as_str());
                            }
                            None => {}
                        }
                    }
                    Tab::Apps => {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.query)
                                .hint_text("🔍 Buscar app")
                                .desired_width(200.0)
                                .margin(egui::Margin::symmetric(10, 6)),
                        );
                    }
                    Tab::Startup => {
                        if ui.button("Ítems de inicio…").on_hover_text("Abre Ajustes del Sistema, donde están los de las apps modernas.").clicked() {
                            startup::open_login_items();
                        }
                    }
                    Tab::Junk | Tab::Large | Tab::Battery => {}
                }
            });
        });
    }

    /// Pie fijo: estado a la izquierda, acciones a la derecha.
    fn action_bar(&mut self, ui: &mut egui::Ui) {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 34.0),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if !matches!(self.tab, Tab::Memory | Tab::Battery) {
                    let (count, bytes) = self.selection();
                    let text = if count == 0 || bytes == 0 {
                        "Mover a la papelera".to_string()
                    } else {
                        format!("Mover a la papelera · {}", fmt_bytes(bytes))
                    };
                    if filled(ui, !self.busy && count > 0, &text, ACCENT).clicked() {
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
                        ui.label(plural(count, "seleccionado"));
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    if self.busy {
                        ui.add(egui::Spinner::new().size(14.0));
                    }
                    ui.weak(&self.status);
                });
            },
        );
    }
}

impl eframe::App for CleanerApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if self.tab != Tab::Memory {
            self.live = None;
        } else {
            let live = self.live.get_or_insert_with(|| memory::live(&self.home));
            if let Ok(live) = live {
                while let Ok(fresh) = live.rx.try_recv() {
                    // Mientras otra tarea trabaja (purge, cerrar app) manda su propio resultado.
                    if let Ok(scan) = fresh
                        && !self.busy
                    {
                        self.mem = Some(scan);
                    }
                }
                ctx.request_repaint_after(Duration::from_millis(500));
            }
        }
        if self.busy {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let refresh = ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::R));
        if refresh && !self.busy && self.confirm.is_none() {
            self.analyze();
        }

        egui::Panel::left("nav")
            .exact_size(210.0)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(SIDEBAR).inner_margin(egui::Margin::symmetric(12, 16)))
            .show(ui, |ui| self.sidebar(ui));

        egui::Panel::bottom("actions")
            .frame(egui::Frame::new().fill(BG).inner_margin(egui::Margin::symmetric(28, 10)))
            .show(ui, |ui| self.action_bar(ui));

        let margin = egui::Margin { left: 28, right: 28, top: 22, bottom: 12 };
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(margin))
            .show(ui, |ui| {
                self.title_bar(ui);
                ui.add_space(18.0);
                match self.tab {
                    Tab::Junk => junk_ui(ui, &mut self.junk, self.junk_ready),
                    Tab::Large => large_ui(ui, &mut self.large, self.large_ready),
                    Tab::Startup => startup_ui(ui, &mut self.startup, self.startup_ready),
                    Tab::Apps => apps_ui(ui, &mut self.apps, self.apps_ready, &self.query, &self.home),
                    Tab::Memory => mem_ui(ui, &self.mem, self.busy, &mut self.confirm, &mut self.by_cpu),
                    Tab::Battery => battery_ui(ui, &self.battery, self.battery_ready),
                }
            });

        let answer = confirm_ui(ui.ctx(), &self.confirm, self.busy);
        if answer == Some(true) {
            self.run_confirm();
        } else if answer == Some(false) {
            self.confirm = None;
        }
    }
}

fn nav_item(ui: &mut egui::Ui, selected: bool, icon: &str, name: &str, sub: Option<&str>) -> egui::Response {
    use egui::{Align2, FontId, pos2, vec2};
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, selected, name));
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 9, Color32::from_gray(48));
    } else if response.hovered() {
        painter.rect_filled(rect, 9, Color32::from_gray(36));
    }
    let icon_color = if selected { ACCENT } else { WEAK };
    painter.text(pos2(rect.left() + 22.0, rect.center().y), Align2::CENTER_CENTER, icon, FontId::proportional(17.0), icon_color);
    let x = rect.left() + 42.0;
    match sub {
        Some(sub) => {
            painter.text(pos2(x, rect.center().y - 8.0), Align2::LEFT_CENTER, name, FontId::proportional(14.0), TEXT);
            painter.text(pos2(x, rect.center().y + 9.0), Align2::LEFT_CENTER, sub, FontId::proportional(12.0), WEAK);
        }
        None => {
            painter.text(pos2(x, rect.center().y), Align2::LEFT_CENTER, name, FontId::proportional(14.0), TEXT);
        }
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn filled(ui: &mut egui::Ui, enabled: bool, text: &str, fill: Color32) -> egui::Response {
    let button = egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
        .fill(fill)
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

/// Contenedor redondeado para listas; las filas van pegadas y separadas por líneas.
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(12)
        .inner_margin(egui::Margin::symmetric(14, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        });
}

fn divider(ui: &mut egui::Ui) {
    ui.add(egui::Separator::default().spacing(1.0));
}

/// Fila de lista de alto fijo: `right` se pega a la derecha, `left` ocupa el resto y se recorta.
fn row(ui: &mut egui::Ui, right: impl FnOnce(&mut egui::Ui), left: impl FnOnce(&mut egui::Ui)) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 38.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            right(ui);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                left(ui);
            });
        },
    );
}

fn size_text(bytes: u64) -> RichText {
    RichText::new(fmt_bytes(bytes)).color(Color32::from_gray(200))
}

fn empty_state(ui: &mut egui::Ui, loading: bool, title: &str, body: &str) {
    ui.add_space(90.0);
    ui.vertical_centered(|ui| {
        if loading {
            ui.add(egui::Spinner::new().size(26.0));
            ui.add_space(14.0);
        }
        ui.label(RichText::new(title).size(18.0).strong());
        ui.add_space(2.0);
        ui.weak(body);
    });
}

/// Número grande con su explicación al lado.
fn stat(ui: &mut egui::Ui, value: &str, caption: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(value).size(32.0).strong());
        ui.add_space(-2.0);
        ui.weak(caption);
    });
}

fn junk_ui(ui: &mut egui::Ui, cats: &mut [Category], ready: bool) {
    if !ready {
        empty_state(ui, true, "Buscando basura…", "Cachés, registros, papelera, Xcode, simuladores, Cargo, npm y Firefox.");
        return;
    }
    if cats.is_empty() {
        empty_state(ui, false, "Todo limpio", "No hay nada que limpiar ahora.");
        return;
    }
    let (_, total) = tally_junk(cats);
    stat(ui, &fmt_bytes(total), "que puedes recuperar");
    ui.add_space(10.0);

    let blocked = |c: &Category| {
        c.note == junk::NO_ACCESS || c.items.iter().any(|i| i.error.as_deref() == Some(junk::NO_ACCESS))
    };
    if cats.iter().any(blocked) {
        // Desde cargo run, macOS atribuye el acceso a la terminal, no a esta app.
        let steps = if memory::own_bundle().is_some() {
            "Se abren Ajustes y el Finder con Limpiador seleccionada. Arrástrala a la lista de \
             Acceso total al disco, actívala y vuelve a abrir la app."
        } else {
            "Desde cargo run, macOS da el permiso a tu terminal, no a Limpiador. \
             Ábrela con ./bundle.sh para que puedas añadir Limpiador a la lista."
        };
        egui::Frame::new()
            .fill(Color32::from_rgb(52, 38, 14))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(16, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if filled(ui, true, "Dar permiso…", ACCENT).clicked() {
                            memory::open_full_disk_access();
                        }
                        ui.add_space(8.0);
                        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.colored_label(ORANGE, RichText::new("⚠ Hay carpetas que macOS no deja leer").strong());
                            ui.label(steps);
                        });
                    });
                });
            });
        ui.add_space(12.0);
    }

    category_list(ui, cats, "Nada sale marcado: eliges tú. Clic derecho en una fila para verla en el Finder.");
}

fn large_ui(ui: &mut egui::Ui, cats: &mut [Category], ready: bool) {
    if !ready {
        empty_state(ui, true, "Buscando archivos grandes…", "Descargas, Escritorio, Documentos y Películas.");
        return;
    }
    if cats.is_empty() {
        empty_state(ui, false, "Nada pesado", "Ningún instalador, archivo de más de 500 MB ni archivo viejo de más de 100 MB.");
        return;
    }
    stat(ui, &fmt_bytes(tally_junk(cats).1), "en archivos que quizá ya no necesitas");
    ui.add_space(10.0);
    category_list(ui, cats, "Son tus archivos: revísalos antes de moverlos. Clic derecho en una fila para verla en el Finder.");
}

fn startup_ui(ui: &mut egui::Ui, cats: &mut [Category], ready: bool) {
    if !ready {
        empty_state(ui, true, "Buscando agentes de inicio…", "~/Library/LaunchAgents, /Library/LaunchAgents y /Library/LaunchDaemons.");
        return;
    }
    if cats.is_empty() {
        empty_state(ui, false, "Nada arranca solo", "No hay agentes de inicio. Los de apps modernas están en Ítems de inicio.");
        return;
    }
    category_list(
        ui,
        cats,
        "Huérfanos: el programa que lanzan ya no existe, se pueden quitar sin miedo. \
         Los del sistema solo se ven. Clic derecho para ver el .plist en el Finder.",
    );
}

/// Categorías plegables con casillas, de `junk_ui` y `large_ui`.
fn category_list(ui: &mut egui::Ui, cats: &mut [Category], footer: &str) {
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        card(ui, |ui| {
            for (n, cat) in cats.iter_mut().enumerate() {
                if n > 0 {
                    divider(ui);
                }
                let total: u64 = cat.items.iter().map(|i| i.bytes).sum();
                let (note, count) = (cat.note.clone(), cat.items.len());
                let id = ui.make_persistent_id(cat.name);
                let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
                row(
                    ui,
                    |ui| {
                        if !note.is_empty() {
                            ui.colored_label(ui.visuals().error_fg_color, note);
                        } else if count > 0 {
                            if total > 0 {
                                ui.label(size_text(total).strong());
                            }
                            ui.weak(plural(count, "elemento"));
                        }
                    },
                    |ui| {
                        let (_, toggle) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::click());
                        toggle.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, cat.name));
                        egui::collapsing_header::paint_default_icon(ui, state.openness(ui.ctx()), &toggle);
                        if toggle.clicked() {
                            state.toggle(ui);
                        }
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
                    },
                );
                state.show_body_unindented(ui, |ui| {
                    ui.spacing_mut().indent = 32.0;
                    ui.indent(id, |ui| {
                        for item in &mut cat.items {
                            divider(ui);
                            row(
                                ui,
                                |ui| {
                                    if item.bytes > 0 {
                                        ui.label(size_text(item.bytes));
                                    }
                                    if let Some(err) = &item.error {
                                        ui.colored_label(ui.visuals().error_fg_color, err);
                                    }
                                },
                                |ui| {
                                    let check = ui.add_enabled(item.error.is_none(), egui::Checkbox::new(&mut item.checked, &item.label));
                                    reveal_menu(&check, &item.path);
                                },
                            );
                        }
                    });
                });
            }
        });
        ui.add_space(10.0);
        ui.weak(footer);
    });
}

fn apps_ui(ui: &mut egui::Ui, apps: &mut [AppEntry], ready: bool, query: &str, home: &Path) {
    if !ready {
        empty_state(ui, true, "Buscando apps…", "/Applications y ~/Applications, con sus restos en ~/Library.");
        return;
    }
    if apps.is_empty() {
        empty_state(ui, false, "Sin apps", "No hay apps en /Applications ni en ~/Applications.");
        return;
    }
    let query = query.trim().to_lowercase();
    let matches = |app: &AppEntry| {
        query.is_empty()
            || app.name.to_lowercase().contains(&query)
            || app.bundle_id.to_lowercase().contains(&query)
    };
    if !apps.iter().any(|a| matches(a)) {
        empty_state(ui, false, "Sin resultados", "Ninguna app coincide con la búsqueda.");
        return;
    }
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        card(ui, |ui| {
            for (n, app) in apps.iter_mut().filter(|a| matches(a)).enumerate() {
                if n > 0 {
                    divider(ui);
                }
                row(
                    ui,
                    |ui| {
                        ui.label(size_text(app.bytes).strong());
                        if !app.leftovers.is_empty() {
                            let left: u64 = app.leftovers.iter().map(|l| l.bytes).sum();
                            ui.weak(format!("+{} en restos", fmt_bytes(left)));
                        }
                    },
                    |ui| {
                        let check = ui.checkbox(&mut app.checked, RichText::new(&app.name).strong());
                        reveal_menu(&check, &app.path);
                        ui.weak(&app.bundle_id);
                    },
                );
                if app.checked {
                    ui.indent(&app.path, |ui| {
                        if app.leftovers.is_empty() {
                            divider(ui);
                            row(ui, |_| {}, |ui| {
                                ui.weak("Sin restos conocidos.");
                            });
                        }
                        for left in &mut app.leftovers {
                            divider(ui);
                            // `~/Library/…` en vez de la ruta completa.
                            let shown = left
                                .path
                                .strip_prefix(home)
                                .map(|p| format!("~/{}", p.display()))
                                .unwrap_or_else(|_| left.path.display().to_string());
                            row(
                                ui,
                                |ui| {
                                    ui.label(size_text(left.bytes));
                                },
                                |ui| {
                                    let check = ui.checkbox(&mut left.checked, RichText::new(shown).color(WEAK));
                                    reveal_menu(&check, &left.path);
                                },
                            );
                        }
                    });
                }
            }
        });
        ui.add_space(10.0);
        ui.weak("Al marcar una app se listan sus restos. Clic derecho para verla en el Finder.");
    });
}

fn pressure_name(level: u32) -> &'static str {
    match level {
        4 => "crítica",
        2 => "alta",
        _ => "normal",
    }
}

fn mem_ui(ui: &mut egui::Ui, scan: &Option<memory::MemScan>, busy: bool, confirm: &mut Option<Confirm>, by_cpu: &mut bool) {
    let Some(memory::MemScan { apps, total, used, compressed, cached, free, pressure, cpu }) = scan else {
        empty_state(ui, true, "Leyendo memoria…", "Memoria comprimida, caché y las apps que más ocupan.");
        return;
    };
    let color = match pressure {
        4 => RED,
        2 => ORANGE,
        _ => GREEN,
    };
    ui.horizontal(|ui| {
        stat(ui, &fmt_bytes(*total), "de RAM");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::Frame::new()
                .fill(color.gamma_multiply(0.18))
                .corner_radius(20)
                .inner_margin(egui::Margin::symmetric(12, 5))
                .show(ui, |ui| {
                    ui.colored_label(color, RichText::new(format!("● Presión {}", pressure_name(*pressure))).strong());
                });
        });
    });
    ui.add_space(6.0);
    let parts = [
        ("Apps y sistema", *used, ACCENT),
        ("Comprimida", *compressed, ORANGE),
        ("Caché", *cached, Color32::from_gray(120)),
    ];
    let fraction = |b: u64| b as f32 / (*total).max(1) as f32;
    let segments: Vec<_> = parts.iter().map(|&(_, b, c)| (fraction(b), c)).collect();
    let width = ui.available_width();
    bar(ui, width, 12.0, &segments);
    ui.add_space(12.0);
    ui.columns(4, |cols| {
        for (col, (name, bytes, color)) in cols.iter_mut().zip(parts.into_iter().chain([("Libre", *free, TRACK)])) {
            col.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, color);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.weak(name);
                    ui.label(RichText::new(fmt_bytes(bytes)).size(16.0).strong());
                });
            });
        }
    });
    ui.add_space(6.0);
    ui.weak("La memoria comprimida solo se libera cerrando apps. La caché la reutiliza macOS sola.");
    ui.add_space(18.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Apps en ejecución").size(15.0).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.selectable_value(by_cpu, true, "CPU");
            ui.selectable_value(by_cpu, false, "Memoria");
            ui.weak("Ordenar por");
            ui.add_space(12.0);
            ui.weak(format!("CPU del Mac: {cpu:.0}%"))
                .on_hover_text("Uso de todos los núcleos en los últimos 2 segundos, como en Monitor de Actividad.");
        });
    });
    ui.add_space(6.0);
    if apps.is_empty() {
        ui.weak("Ninguna app de usuario en ejecución.");
        return;
    }
    let mut apps: Vec<_> = apps.iter().collect();
    if *by_cpu {
        apps.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    }
    let max = apps.iter().map(|a| a.bytes).max().unwrap_or(1).max(1);
    let max_cpu = apps.iter().map(|a| a.cpu).fold(1.0, f32::max);
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        card(ui, |ui| {
            for (n, app) in apps.into_iter().enumerate() {
                if n > 0 {
                    divider(ui);
                }
                row(
                    ui,
                    |ui| {
                        let close = ui.add_enabled(!busy, egui::Button::new("Cerrar").small());
                        if close.clicked() {
                            *confirm = Some(Confirm::Quit { name: app.name.clone() });
                        }
                        ui.add_space(6.0);
                        let ram = size_text(app.bytes);
                        let cpu = RichText::new(format!("{:.0}% CPU", app.cpu));
                        // La métrica por la que se ordena va en negrita, junto a su barra.
                        if *by_cpu {
                            ui.weak(ram);
                            ui.label(cpu.strong());
                            bar(ui, 90.0, 6.0, &[(app.cpu / max_cpu, ORANGE)]);
                        } else {
                            ui.weak(cpu);
                            ui.label(ram.strong());
                            bar(ui, 90.0, 6.0, &[(app.bytes as f32 / max as f32, ACCENT)]);
                        }
                    },
                    |ui| {
                        ui.label(&app.name);
                        if app.compressed > 0 {
                            ui.weak(format!("{} comprimida", fmt_bytes(app.compressed)));
                        }
                    },
                );
            }
        });
    });
}

fn battery_ui(ui: &mut egui::Ui, battery: &Option<battery::Battery>, ready: bool) {
    if !ready {
        empty_state(ui, true, "Leyendo batería…", "Capacidad, ciclos y estado, como en Ajustes del Sistema.");
        return;
    }
    let Some(b) = battery else {
        empty_state(ui, false, "Sin batería", "Este Mac no tiene batería o macOS no dio sus datos.");
        return;
    };
    // Apple considera la batería gastada por debajo del 80 % de su capacidad original.
    let worn = b.max_capacity.is_some_and(|m| m < 80);
    let color = if !b.healthy { RED } else if worn { ORANGE } else { GREEN };
    ui.horizontal(|ui| {
        match b.max_capacity {
            Some(max) => stat(ui, &format!("{max}%"), "de su capacidad original"),
            None => stat(ui, &format!("{}", b.cycles), "ciclos de carga"),
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            egui::Frame::new()
                .fill(color.gamma_multiply(0.18))
                .corner_radius(20)
                .inner_margin(egui::Margin::symmetric(12, 5))
                .show(ui, |ui| {
                    ui.colored_label(color, RichText::new(format!("● Salud {}", b.health.to_lowercase())).strong());
                });
        });
    });
    if let Some(max) = b.max_capacity {
        ui.add_space(6.0);
        let width = ui.available_width();
        bar(ui, width, 12.0, &[(max as f32 / 100.0, color)]);
    }
    ui.add_space(18.0);
    let state = match (b.charging, b.plugged) {
        (true, _) => "Cargando",
        (false, true) => "Conectada, sin cargar",
        (false, false) => "Con batería",
    };
    let cycles = match b.cycle_limit {
        Some(limit) => format!("{} de {limit}", b.cycles),
        None => b.cycles.to_string(),
    };
    let rows = [
        ("Carga", format!("{}%", b.charge)),
        ("Estado", state.to_string()),
        ("Ciclos", cycles),
        ("Salud", b.health.clone()),
    ];
    card(ui, |ui| {
        for (n, (name, value)) in rows.into_iter().enumerate() {
            if n > 0 {
                divider(ui);
            }
            row(ui, |ui| { ui.label(RichText::new(value).strong()); }, |ui| { ui.weak(name); });
        }
    });
    ui.add_space(10.0);
    ui.weak(if !b.healthy || worn {
        "macOS recomienda revisarla: dura menos que nueva. Un servicio técnico de Apple puede cambiarla."
    } else {
        "La capacidad baja con los ciclos. Por debajo del 80 % conviene cambiarla."
    });
}

fn confirm_ui(ctx: &egui::Context, confirm: &Option<Confirm>, busy: bool) -> Option<bool> {
    let confirm = confirm.as_ref()?;
    let mut answer = None;
    // Rojo solo cuando no se puede deshacer.
    let (title, body, action, fill) = match confirm {
        Confirm::Trash { count, bytes, wiped, .. } => {
            let size = if *bytes > 0 { fmt_bytes(*bytes) } else { "sin espacio que liberar".into() };
            if wiped == count {
                (
                    "¿Vaciar la papelera?",
                    format!("Se borrarán para siempre {} ({size}). No se puede deshacer.", plural(*count, "elemento")),
                    "Vaciar papelera",
                    RED,
                )
            } else if *wiped == 0 {
                (
                    "¿Mover a la papelera?",
                    format!("Se moverán {} ({size}). Puedes recuperarlos desde la papelera.", plural(*count, "elemento")),
                    "Mover a la papelera",
                    ACCENT,
                )
            } else {
                (
                    "¿Mover a la papelera?",
                    format!(
                        "{count} elementos ({size}). {wiped} ya están en la papelera y se borran para siempre; el resto se puede recuperar."
                    ),
                    "Continuar",
                    RED,
                )
            }
        }
        Confirm::Quit { name } => (
            "¿Cerrar app?",
            format!("Se cerrará {name}. Si tiene documentos sin guardar, te lo va a preguntar."),
            "Cerrar",
            ACCENT,
        ),
    };
    let modal = egui::Modal::new(egui::Id::unique("confirm"))
        .frame(egui::Frame::popup(&ctx.global_style()).inner_margin(22))
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(title).size(18.0).strong());
            ui.add_space(4.0);
            ui.label(body);
            if let Confirm::Trash { open, .. } = confirm
                && !open.is_empty()
            {
                ui.add_space(4.0);
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("Abiertas ahora: {}. Ciérralas antes para que no fallen; al reabrirlas regeneran lo que necesiten.", open.join(", ")),
                );
            }
            ui.add_space(14.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if filled(ui, !busy, action, fill).clicked() {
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

fn tally_junk_checked(cats: &[Category]) -> (usize, u64) {
    cats.iter()
        .flat_map(|c| &c.items)
        .filter(|i| i.checked)
        .fold((0, 0), |(n, b), i| (n + 1, b + i.bytes))
}

fn tally_junk(cats: &[Category]) -> (usize, u64) {
    cats.iter()
        .flat_map(|c| &c.items)
        .fold((0, 0), |(n, b), i| (n + 1, b + i.bytes))
}
