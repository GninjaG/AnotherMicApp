#[macro_use]
pub mod i18n;
pub mod cable;
mod cards;
mod desktop;
mod dialogs;
mod edits;
mod fields;
mod graph;
mod meters;
mod preset_actions;
mod settings;
pub mod sys;
mod tray;
mod update;
mod updates;
mod wizard;

slint::include_modules!();
use crate::backend::{Backend, Boot, presets};
use fields::*;
use graph::{Graph, Meter, Spectrum};
use micclean::{
    config::Config,
    fx::{
        chain::{Kind, Preset},
        eapo, vst,
    },
    log,
    stats::{get, take_peak},
};
use settings::Settings;
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};
use sys::{Sys, SysEv};
fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(v)).into()
}

enum Upd {
    None,
    Available(update::Release),
    Installing(String),
}

enum UpdMsg {
    Found(update::Release),
    Installed(std::path::PathBuf),
    Failed(String),
}

enum NameKind {
    New,
    Duplicate,
    Rename,
}

enum Dialog {
    Name(NameKind, String),
    Info(String, Vec<String>),
    Settings,
    Wizard,
    Close,
}

struct AmaApp {
    ui: Option<AmaWindow>,
    popup: Option<TrayWindow>,
    popup_timer: Timer,
    position: Option<slint::PhysicalPosition>,
    maximized: bool,
    split: f32,
    scroll_y: f32,
    start: Instant,
    last_status: f64,
    timer: Timer,
    cfg: Config,
    cfg_path: PathBuf,
    backend: Backend,
    names: Vec<String>,
    meters: BTreeMap<u32, f32>,
    meter_times: BTreeMap<u32, f64>,
    auto_from: Option<String>,
    wizard: wizard::Wizard,
    upd: Upd,
    upd_rx: Option<std::sync::mpsc::Receiver<UpdMsg>>,
    graph: Graph,
    spec: Option<Spectrum>,
    spec_tmp: Vec<f32>,
    m_in: Meter,
    m_out: Meter,
    settings: Settings,
    sys: Sys,
    sel: Option<u32>,
    dirty_cfg: bool,
    remember: bool,
    dialog: Option<Dialog>,
    toast: Option<(String, f64, bool)>,
    show_request: Option<sys::ShowRequest>,
    stopped: bool,
    hidden: bool,
    scan: Option<Vec<PathBuf>>,
    open: BTreeSet<u32>,
    armed: Option<(u32, f64)>,
    menu: Vec<(String, String)>,
    blocks: Rc<VecModel<Block>>,
    levels: Rc<VecModel<Reading>>,
    form: Rc<VecModel<Field>>,
}

thread_local! { static ACTIVE:RefCell<Weak<RefCell<AmaApp>>>=RefCell::default(); }
fn dispatch(f: impl FnOnce(&mut AmaApp)) {
    if let Some(app) = ACTIVE.with(|w| w.borrow().upgrade()) {
        if let Ok(mut a) = app.try_borrow_mut() {
            f(&mut a);
        }
    }
}
fn wake() {
    let _ = slint::invoke_from_event_loop(|| dispatch(AmaApp::tick));
}

pub fn run(b: Boot) -> Result<(), slint::PlatformError> {
    slint::BackendSelector::new().select()?;
    let hidden = b.start_hidden;
    let names = b.store.list();
    let mut sys = Sys::new();
    sys.build_tray();
    let (backend, cfg, cfg_path) = Backend::new(b);
    let mut app = AmaApp {
        ui: None,
        popup: None,
        popup_timer: Timer::default(),
        position: None,
        maximized: false,
        split: 519.,
        scroll_y: 0.,
        start: Instant::now(),
        last_status: -1.,
        timer: Timer::default(),
        backend,
        cfg,
        cfg_path,
        names,
        sel: None,
        open: Default::default(),
        armed: None,
        menu: vec![],
        blocks: Default::default(),
        levels: Default::default(),
        form: Default::default(),
        graph: Default::default(),
        spec: None,
        spec_tmp: Vec::new(),
        m_in: Meter::new(),
        m_out: Meter::new(),
        settings: Default::default(),
        sys,
        meters: Default::default(),
        meter_times: Default::default(),
        dirty_cfg: false,
        remember: false,
        dialog: None,
        toast: None,
        show_request: sys::ShowRequest::listen(),
        stopped: false,
        hidden,
        scan: None,
        auto_from: None,
        wizard: Default::default(),
        upd: Upd::None,
        upd_rx: None,
    };
    if app.cfg.app.check_updates {
        let (tx, rx) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            match update::check() {
                Ok(Some(r)) => {
                    log!("atualização disponível: {}", r.tag);
                    let _ = tx.send(UpdMsg::Found(r));
                }
                Ok(None) => {}
                Err(e) => log!("procurar atualização: {e}"),
            }
            wake();
        });
        app.upd_rx = Some(rx);
    }

    app.sys.set_focus_watch(app.cfg.app.auto_preset);
    app.apply_hotkeys();
    if let Some(e) = app.settings.hotkey_err.clone() {
        app.note(e, true);
    }

    if app.cfg.app.setup_pending {
        app.start_wizard();
    }
    if !hidden || app.sys.tray.is_none() {
        app.show_window()?;
    }

    let state = Rc::new(RefCell::new(app));
    ACTIVE.with(|w| *w.borrow_mut() = Rc::downgrade(&state));
    state
        .borrow()
        .timer
        .start(TimerMode::Repeated, Duration::from_millis(33), || dispatch(AmaApp::tick));
    state.borrow_mut().tick();
    let result = slint::run_event_loop_until_quit();
    state.borrow_mut().shutdown();
    result
}
impl AmaApp {
    fn window(&self) -> AmaWindow {
        self.ui.as_ref().expect("janela ativa").clone_strong()
    }

    fn create_window(&mut self) -> Result<(), slint::PlatformError> {
        let ui = AmaWindow::new()?;
        let size = self.cfg.app.window;
        ui.window().set_size(slint::LogicalSize::new(size[0].max(960.), size[1].max(600.)));
        ui.set_app_icon(slint::Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
            &sys::icon_rgba(64),
            64,
            64,
        )));
        ui.set_blocks(self.blocks.clone().into());
        ui.set_levels(self.levels.clone().into());
        ui.set_fields(self.form.clone().into());
        Graph::init(&ui);
        ui.global::<Theme>()
            .on_act(|key, id, v, text| dispatch(|a| a.action(&key, id, v, &text)));
        ui.global::<Monitor>()
            .on_point(|ev, x, y, w, h| dispatch(|a| a.point(&ev, x, y, w, h)));
        ui.on_hotkey(|event| dispatch(|a| a.hotkey(&event.text, event.modifiers.control, event.modifiers.alt, event.modifiers.shift)));
        ui.window().on_close_requested(|| {
            dispatch(AmaApp::close);
            slint::CloseRequestResponse::KeepWindowShown
        });

        ui.global::<Theme>()
            .on_options(|field, id, x, y, w| dispatch(|a| a.window().invoke_show_options(field, id, x, y, w)));
        ui.set_split(self.split);
        if let Some(p) = self.position {
            ui.window().set_position(p);
        }
        self.ui = Some(ui);
        Ok(())
    }

    fn set_hidden(&mut self, hidden: bool) {
        if hidden {
            if self.settings.capture.take().is_some() {
                self.apply_hotkeys();
            }
            self.hidden = true;
            self.sys.hwnd.store(0, Relaxed);
            if let Some(ui) = self.ui.take() {
                self.maximized = ui.window().is_maximized();
                if !self.maximized && !ui.window().is_minimized() {
                    self.position = Some(ui.window().position());
                }
                self.split = ui.get_split();
                self.scroll_y = ui.get_scroll_y();
                let _ = ui.hide();
            }
            self.meters.clear();
            self.meter_times.clear();
            self.m_in = Meter::new();
            self.m_out = Meter::new();
            self.graph = Graph::default();
            self.spec = None;
            self.spec_tmp = Vec::new();
            self.blocks.set_vec(vec![]);
            self.levels.set_vec(vec![]);
            self.form.set_vec(vec![]);
            self.menu = Vec::new();
            self.armed = None;
            self.scan = None;
        } else if let Err(e) = self.show_window() {
            log!("Slint: {e}");
            self.hidden = true;
            if self.sys.tray.is_none() {
                self.quit();
            }
        }
    }

    fn show_window(&mut self) -> Result<(), slint::PlatformError> {
        self.dismiss_tray();
        let fresh = self.ui.is_none();
        if fresh {
            self.create_window()?;
        }
        self.hidden = false;
        let ui = self.window();
        self.last_status = -1.;
        self.refresh();
        if fresh {
            ui.set_scroll_y(self.scroll_y);
        }
        ui.show()?;
        if fresh && self.maximized {
            ui.window().set_maximized(true);
        }
        ui.window().set_minimized(false);
        let hwnd = sys::hwnd_of(ui.window()).unwrap_or_default();
        self.sys.hwnd.store(hwnd, Relaxed);
        sys::dark_title(hwnd);
        sys::raise(hwnd);
        Ok(())
    }

    fn note(&mut self, s: impl Into<String>, err: bool) {
        let s = s.into();
        log!("{s}");
        self.toast = Some((s, self.backend.last_t, err));
    }

    fn save_cfg(&mut self) {
        if let Err(e) = self.cfg.save(&self.cfg_path) {
            log!("ama.toml: {e}");
        }
        self.dirty_cfg = false;
    }
    fn tick(&mut self) {
        if self.stopped {
            return;
        }
        let now = self.start.elapsed().as_secs_f64();
        let dt = ((now - self.backend.last_t) as f32).min(0.1);
        self.backend.begin_frame(now);
        if self.show_request.as_ref().is_some_and(sys::ShowRequest::take) {
            self.set_hidden(false);
        }
        while let Ok(ev) = self.sys.rx.try_recv() {
            match ev {
                SysEv::Show => {
                    self.set_hidden(false);
                    continue;
                }
                SysEv::Mute => self.toggle(0),
                SysEv::Bypass => self.toggle(1),
                SysEv::Tray(x, y) => {
                    self.open_tray(x, y);
                    continue;
                }
                SysEv::Focus(exe) => {
                    let previous = self.backend.preset.name.clone();
                    self.on_focus(&exe);
                    if self.backend.preset.name == previous {
                        continue;
                    }
                }
            }
            self.refresh();
        }
        self.poll_update();
        if self.stopped {
            return;
        }
        for n in self.backend.service() {
            self.note(
                tr!("o plugin {n} falhou e foi desligado", "plugin {n} failed and was turned off"),
                true,
            );
            self.refresh();
        }
        if self.backend.save_due() {
            self.save_preset();
        }
        if self.dirty_cfg {
            self.save_cfg();
        }
        let concealed = self.hidden || self.ui.as_ref().is_none_or(|ui| ui.window().is_minimized());
        let wait = if concealed && !self.backend.busy() {
            1000
        } else if concealed
            || (!self.cfg.app.show_spectrum
                && !self.cfg.app.show_meters
                && self.meters.is_empty()
                && !self.backend.busy()
                && self.dialog.is_none())
        {
            200
        } else {
            33
        };
        let duration = Duration::from_millis(wait);
        if self.timer.interval() != duration {
            self.timer.set_interval(duration);
        }
        if concealed {
            self.backend.spectrum(false, &mut []);
            if let Some(s) = self.spec.as_mut() {
                s.reset();
            }
            return;
        }
        let ui = self.window();
        if !ui.window().is_maximized() {
            let size = ui.window().size().to_logical(ui.window().scale_factor());
            if size.width >= 900. && size.height >= 560. {
                self.cfg.app.window = [size.width.round(), size.height.round()];
            }
        }
        if self.armed.is_some_and(|(_, t)| now - t > 2.) {
            self.armed = None;
            ui.set_armed(-1);
        }
        if self.toast.as_ref().is_some_and(|(_, t, _)| now - t > 4.) {
            self.toast = None;
            ui.set_toast(Default::default());
        }
        if let Some((s, _, err)) = &self.toast {
            if ui.get_toast().as_str() != s {
                ui.set_toast(s.as_str().into());
            }
            ui.set_failed(*err);
        }
        if self.cfg.app.show_spectrum && self.spec_tmp.is_empty() {
            self.spec_tmp.resize(graph::NFFT, 0.);
        }
        let n = self.backend.spectrum(self.cfg.app.show_spectrum, &mut self.spec_tmp);
        if n > 0 {
            self.spec.get_or_insert_with(Spectrum::new).push(&self.spec_tmp[..n]);
        } else if self.cfg.app.show_spectrum && !self.backend.stats().mic_ok.load(Relaxed) {
            if let Some(s) = self.spec.as_mut() {
                s.reset();
            }
            let mon = ui.global::<Monitor>();
            if !mon.get_signal().is_empty() {
                mon.set_signal(Default::default());
            }
        }
        self.update_block_meters();
        self.display_levels(&ui, now, dt);
        if self.cfg.app.show_spectrum || self.cfg.app.show_curve {
            self.graph.draw(
                &ui,
                &self.backend.preset.blocks,
                self.sel,
                self.backend.volume_db(),
                self.spec.as_ref().filter(|_| n > 0),
            );
        }
        self.poll_wizard(now);
        if now - self.last_status >= 0.2 {
            self.last_status = now;
            self.status(&ui);
            self.poll_settings();
            ui.set_banner(match &self.upd {
                Upd::None => Default::default(),
                Upd::Available(r) => tr!(
                    "AMA {} disponível (você tem a {})",
                    "AMA {} available (you have {})",
                    r.tag,
                    env!("CARGO_PKG_VERSION")
                )
                .into(),
                Upd::Installing(tag) => tr!("Baixando o AMA {tag}…", "Downloading AMA {tag}…").into(),
            });
            ui.set_installing(matches!(self.upd, Upd::Installing(_)));
        }
    }
}
/// Abre a pasta no Explorer.
pub fn open_folder(p: &Path) {
    let _ = std::fs::create_dir_all(p);
    let _ = std::process::Command::new("explorer").arg(p).spawn();
}
