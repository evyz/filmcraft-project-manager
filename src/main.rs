#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod engine;

use eframe::egui;
use engine::{Cli, Outcome, Sequence, Settings};
use std::{
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    thread,
};

fn main() -> eframe::Result {
    eframe::run_native(
        "FilmCraft Packager",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([920.0, 750.0])
                .with_min_inner_size([640.0, 450.0]),
            ..Default::default()
        },
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))),
    )
}

enum Event {
    Candidate(PathBuf),
    Version(String),
    Connected,
    Sequences(Vec<Sequence>),
    Output(Outcome),
    Log(String),
    Done(std::result::Result<(), String>),
}

struct App {
    settings: Settings,
    resolved_cli: Option<PathBuf>,
    version: String,
    compatibility: String,
    project: Option<PathBuf>,
    sequences: Vec<Sequence>,
    selected: BTreeSet<u64>,
    search: String,
    estimate: Option<u64>,
    status: String,
    error: Option<String>,
    settings_error: Option<String>,
    events: Option<Receiver<Event>>,
    logs: VecDeque<String>,
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let (settings, settings_error) = match Settings::load() {
            Ok(settings) => (settings, None),
            Err(e) => (
                Settings::default(),
                Some(format!("Couldn't load settings: {e}")),
            ),
        };
        let mut app = Self {
            settings,
            settings_error,
            resolved_cli: None,
            version: String::new(),
            compatibility: String::new(),
            project: None,
            sequences: Vec::new(),
            selected: BTreeSet::new(),
            search: String::new(),
            estimate: None,
            status: String::new(),
            error: None,
            events: None,
            logs: VecDeque::new(),
        };
        app.connect(ctx);
        app
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        status: &str,
        work: impl FnOnce(&Sender<Event>, &(dyn Fn(String) + Sync)) -> engine::Result<()>
        + Send
        + 'static,
    ) {
        let (send, receive) = mpsc::channel();
        self.events = Some(receive);
        self.status = status.into();
        self.error = None;
        let ctx = ctx.clone();
        thread::spawn(move || {
            let log = |message| {
                let _ = send.send(Event::Log(message));
                ctx.request_repaint();
            };
            let result = work(&send, &log).map_err(|e| e.to_string());
            let _ = send.send(Event::Done(result));
            ctx.request_repaint();
        });
    }

    fn connect(&mut self, ctx: &egui::Context) {
        self.resolved_cli = None;
        self.version.clear();
        self.compatibility = "Checking compatibility…".into();
        self.estimate = None;
        self.sequences.clear();
        self.selected.clear();
        let manual = self.settings.cli.clone();
        let project = self.project.clone();
        self.start(ctx, "Testing CLI connection…", move |send, log| {
            let path = engine::cli_path(manual)?;
            send.send(Event::Candidate(path.clone())).ok();
            let cli = Cli { path: &path, log };
            let validate = || -> engine::Result<()> {
                send.send(Event::Version(cli.version()?)).ok();
                cli.check()
            };
            validate().map_err(|e| format!(
                "FilmCraft CLI compatibility check failed: {e}. Select an official FilmCraft CLI that supports Project Manager."
            ))?;
            send.send(Event::Connected).ok();
            if let Some(project) = project {
                send.send(Event::Sequences(cli.inspect(&project)?)).ok();
            }
            Ok(())
        });
    }

    fn inspect(&mut self, ctx: &egui::Context) {
        self.sequences.clear();
        self.selected.clear();
        self.search.clear();
        self.estimate = None;
        if let (Some(path), Some(project)) = (self.resolved_cli.clone(), self.project.clone()) {
            self.start(ctx, "Reading project sequences…", move |send, log| {
                let sequences = Cli { path: &path, log }.inspect(&project)?;
                send.send(Event::Sequences(sequences)).ok();
                Ok(())
            });
        }
    }

    fn manage(&mut self, ctx: &egui::Context, dry: bool) {
        let (Some(path), Some(project)) = (self.resolved_cli.clone(), self.project.clone()) else {
            return;
        };
        let settings = self.settings.clone();
        let ids: Vec<_> = self.selected.iter().copied().collect();
        self.start(
            ctx,
            if dry {
                "Calculating output size…"
            } else {
                "Packaging project…"
            },
            move |send, log| {
                let outcome = Cli { path: &path, log }.manage(&project, &settings, &ids, dry)?;
                if settings.open_folder_after_packaging
                    && let Outcome::Package(project_copy, _) = &outcome
                    && let Some(folder) = project_copy.parent()
                    && let Err(error) = open_folder(folder)
                {
                    log(format!("Couldn't open {}: {error}", folder.display()));
                }
                send.send(Event::Output(outcome)).ok();
                Ok(())
            },
        );
    }

    fn receive_events(&mut self) {
        while let Some(receiver) = &self.events {
            match receiver.try_recv() {
                Ok(Event::Candidate(path)) => self.resolved_cli = Some(path),
                Ok(Event::Version(version)) => self.version = version,
                Ok(Event::Connected) => {
                    self.compatibility = "Compatible".into();
                    self.status = "CLI connection verified.".into();
                }
                Ok(Event::Sequences(sequences)) => {
                    self.status = format!("{} sequences loaded.", sequences.len());
                    self.sequences = sequences;
                }
                Ok(Event::Output(Outcome::Estimate(bytes))) => {
                    self.estimate = Some(bytes);
                    self.status = "Size calculation complete.".into();
                }
                Ok(Event::Output(Outcome::Package(path, zip))) => {
                    self.status = format!("Packaged project: {}", path.display());
                    if let Some(zip) = zip {
                        self.status
                            .push_str(&format!("\nZIP archive: {}", zip.display()));
                    }
                }
                Ok(Event::Log(line)) => {
                    if self.logs.len() == 400 {
                        self.logs.pop_front();
                    }
                    self.logs.push_back(line);
                }
                Ok(Event::Done(result)) => {
                    self.events = None;
                    if let Err(e) = result {
                        self.fail(e);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.events = None;
                    self.fail("Background task stopped unexpectedly.".into());
                }
            }
        }
    }

    fn fail(&mut self, error: String) {
        if self.compatibility == "Checking compatibility…" {
            self.compatibility = if self.resolved_cli.is_none() {
                "CLI unavailable".into()
            } else {
                "Incompatible or unable to run".into()
            };
        }
        self.error = Some(error);
        self.status = "Operation failed.".into();
    }

    fn configuration(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Browse for CLI…").clicked() {
                let folder = self
                    .settings
                    .cli
                    .as_deref()
                    .or(self.resolved_cli.as_deref())
                    .and_then(Path::parent);
                let dialog = picker(folder);
                #[cfg(windows)]
                let dialog = dialog.add_filter("Windows executable", &["exe"]);
                if let Some(path) = dialog.pick_file() {
                    self.settings.cli = Some(path);
                    self.connect(ui.ctx());
                }
            }
            if ui
                .add_enabled(
                    self.settings.cli.is_some(),
                    egui::Button::new("Use automatic discovery"),
                )
                .clicked()
            {
                self.settings.cli = None;
                self.connect(ui.ctx());
            }
            if ui.button("Test connection").clicked() {
                self.connect(ui.ctx());
            }
        });
        let mode = if self.settings.cli.is_some() {
            "Manual"
        } else {
            "Automatic"
        };
        ui.label(format!("{mode} · {}", self.compatibility));
        if let Some(path) = self.settings.cli.as_ref().or(self.resolved_cli.as_ref()) {
            ui.label(path.display().to_string());
        }
        if !self.version.is_empty() {
            ui.label(&self.version);
        }
    }

    fn inputs(&mut self, ui: &mut egui::Ui) {
        ui.heading("Source project");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Select project…").clicked() {
                if let Some(path) = picker(self.settings.project_dir.as_deref())
                    .add_filter("FilmCraft project", &["fcproj"])
                    .pick_file()
                {
                    self.settings.project_dir = path.parent().map(Path::to_owned);
                    self.project = Some(path);
                    if self.compatibility == "Compatible" {
                        self.inspect(ui.ctx());
                    } else {
                        self.connect(ui.ctx());
                    }
                }
            }
            if ui
                .add_enabled(
                    self.project.is_some() && self.compatibility == "Compatible",
                    egui::Button::new("Reload sequences"),
                )
                .clicked()
            {
                self.inspect(ui.ctx());
            }
            path_label(ui, self.project.as_deref(), "No project selected");
        });
        ui.add_space(8.0);
        ui.heading("Root sequences");
        ui.horizontal_wrapped(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.search).hint_text("Search sequences"));
            ui.label(format!("{} selected", self.selected.len()));
            if ui.button("Clear selection").clicked() {
                self.selected.clear();
                self.estimate = None;
            }
        });
        let search = self.search.trim().to_lowercase();
        let matches: Vec<_> = self
            .sequences
            .iter()
            .filter(|seq| {
                seq.name.to_lowercase().contains(&search) || seq.id.to_string().contains(&search)
            })
            .collect();
        if matches.is_empty() {
            ui.weak(if self.sequences.is_empty() {
                "No sequences loaded"
            } else {
                "No matching sequences"
            });
        }
        egui::ScrollArea::vertical()
            .id_salt("sequences")
            .max_height(175.0)
            .show_rows(
                ui,
                ui.spacing().interact_size.y,
                matches.len(),
                |ui, range| {
                    for seq in &matches[range] {
                        let mut checked = self.selected.contains(&seq.id);
                        if ui
                            .push_id(seq.id, |ui| {
                                ui.checkbox(&mut checked, format!("{}  ·  #{}", seq.name, seq.id))
                            })
                            .inner
                            .changed()
                        {
                            if checked {
                                self.selected.insert(seq.id);
                            } else {
                                self.selected.remove(&seq.id);
                            }
                            self.estimate = None;
                        }
                    }
                },
            );
        ui.add_space(8.0);
        ui.heading("Output");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Select output folder…").clicked() {
                if let Some(path) = picker(self.settings.output.as_deref()).pick_folder() {
                    self.settings.output = Some(path);
                }
            }
            path_label(
                ui,
                self.settings.output.as_deref(),
                "No output folder selected",
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.settings.exclude_unused, "Exclude unused");
            ui.checkbox(&mut self.settings.proxies, "Include proxies");
            ui.checkbox(&mut self.settings.previews, "Include previews");
            ui.checkbox(&mut self.settings.zip, "Create ZIP");
            ui.checkbox(
                &mut self.settings.open_folder_after_packaging,
                "Open output folder after packaging",
            );
        });
        let ready = self.compatibility == "Compatible"
            && self.settings.output.is_some()
            && !self.selected.is_empty();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(ready, egui::Button::new("Calculate size"))
                .clicked()
            {
                self.manage(ui.ctx(), true);
            }
            if ui
                .add_enabled(
                    ready,
                    egui::Button::new("Package project").fill(egui::Color32::from_rgb(36, 92, 148)),
                )
                .clicked()
            {
                self.manage(ui.ctx(), false);
            }
            if let Some(bytes) = self.estimate {
                ui.label(format!("{} estimated · {bytes} bytes", format_size(bytes)));
            }
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive_events();
        let before = self.settings.clone();
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading(egui::RichText::new("FilmCraft Packager").size(28.0));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().id_salt("main").show(ui, |ui| {
                let busy = self.events.is_some();
                ui.add_enabled_ui(!busy, |ui| {
                    egui::CollapsingHeader::new("FilmCraft CLI settings")
                        .default_open(true)
                        .show(ui, |ui| self.configuration(ui));
                    ui.separator();
                    self.inputs(ui);
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if busy {
                        ui.spinner();
                    }
                    ui.label(&self.status);
                });
                for error in [&self.error, &self.settings_error].into_iter().flatten() {
                    ui.colored_label(egui::Color32::from_rgb(240, 123, 115), error);
                }
                egui::CollapsingHeader::new("Execution log")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::ScrollArea::both()
                            .id_salt("log")
                            .max_height(140.0)
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                for line in &self.logs {
                                    ui.monospace(line);
                                }
                            });
                    });
            });
        });
        if self.settings != before {
            self.estimate = None;
            self.settings_error = self
                .settings
                .save()
                .err()
                .map(|e| format!("Couldn't save settings: {e}"));
        }
    }
}

#[cfg(windows)]
fn open_folder(folder: &Path) -> engine::Result<()> {
    let explorer = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("explorer.exe"))
        .unwrap_or_else(|| PathBuf::from("explorer.exe"));
    std::process::Command::new(explorer).arg(folder).spawn()?;
    Ok(())
}

#[cfg(not(windows))]
fn open_folder(folder: &Path) -> engine::Result<()> {
    let status = std::process::Command::new("/usr/bin/open")
        .arg(folder)
        .status()?;
    if !status.success() {
        return Err(format!("Finder open command returned {status}").into());
    }
    Ok(())
}

fn picker(dir: Option<&Path>) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    match dir {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    }
}

fn path_label(ui: &mut egui::Ui, path: Option<&Path>, placeholder: &str) {
    ui.label(path.map_or_else(|| placeholder.to_owned(), |p| p.display().to_string()));
}

fn format_size(bytes: u64) -> String {
    let mut amount = bytes as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        if amount < 1024.0 || unit == "EiB" {
            return format!("{amount:.2} {unit}");
        }
        amount /= 1024.0;
    }
    String::new()
}
