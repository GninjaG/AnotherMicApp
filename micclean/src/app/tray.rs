//! Menu próprio. A janela e seus recursos gráficos só vivem durante o uso.
use super::*;
use windows::Win32::{
    Foundation::{HWND, POINT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
    UI::WindowsAndMessaging::*,
};

impl AmaApp {
    pub(super) fn sync_tray(&self) {
        let Some(menu) = &self.popup else { return };
        let st = self.backend.stats();
        menu.set_muted(st.mute.load(Relaxed));
        menu.set_bypass(st.bypass.load(Relaxed));
        let names = std::iter::once(t!("‹  Voltar", "‹  Back").into())
            .chain(self.names.iter().map(|s| s.as_str().into()))
            .collect();
        menu.set_presets(model(names));
        menu.set_selected(
            self.names
                .iter()
                .position(|s| s == &self.backend.preset.name)
                .map_or(-1, |i| i as i32 + 1),
        );
    }

    pub(super) fn open_tray(&mut self, x: i32, y: i32) {
        if let Some(old) = self.popup.take() {
            let _ = old.hide();
        }
        self.popup_timer.stop();
        let menu = match TrayWindow::new() {
            Ok(menu) => menu,
            Err(e) => {
                log!("menu da bandeja: {e}");
                self.set_hidden(false);
                return;
            }
        };
        menu.global::<Theme>().set_en(i18n::en());
        menu.global::<Theme>().set_motion(self.cfg.app.animations);
        menu.on_dismiss(|| dispatch(|a| a.dismiss_tray()));
        menu.on_choose(|i| dispatch(|a| a.tray_action(i)));
        menu.window().on_close_requested(|| {
            dispatch(|a| a.dismiss_tray());
            slint::CloseRequestResponse::KeepWindowShown
        });
        self.popup = Some(menu.clone_strong());
        self.sync_tray();
        let w = menu.window();
        w.set_position(slint::PhysicalPosition::new(x, y));
        if let Err(e) = menu.show() {
            self.popup = None;
            log!("menu da bandeja: {e}");
            self.set_hidden(false);
            return;
        }
        // A criação do contexto OpenGL pode demorar mais que uma transição.
        // Começa a animação no próximo ciclo, com o relógio do Slint atualizado.
        let weak = menu.as_weak();
        slint::Timer::single_shot(Duration::from_millis(1), move || {
            if let Some(menu) = weak.upgrade() {
                dispatch(|a| a.reveal_tray(&menu, x, y));
            }
        });
    }

    fn reveal_tray(&self, menu: &TrayWindow, x: i32, y: i32) {
        if self.popup.is_none() {
            return;
        }
        if let Some(h) = sys::hwnd_of(menu.window()) {
            position_menu(h, x, y);
            sys::raise(h);
            // O foco do FocusScope pode permanecer no menu ao mudar para outra
            // janela. Só monitora o primeiro plano enquanto o popup está aberto.
            let initial = unsafe { GetForegroundWindow() }.0 as isize;
            let mut activated = initial == h;
            let mut local = active_window() == h;
            self.popup_timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
                let active = unsafe { GetForegroundWindow() }.0 as isize;
                let current = active_window();
                local |= current == h;
                activated |= active == h;
                if (local && current != h) || (active != h && (activated || active != initial)) {
                    dispatch(|a| a.dismiss_tray());
                }
            });
        }
        let _ = menu.get_reveal();
        menu.set_opened(true);
    }

    fn tray_action(&mut self, i: i32) {
        if !self.popup.as_ref().is_some_and(|m| m.get_opened()) {
            return;
        }
        self.dismiss_tray();
        match i {
            0 => self.set_hidden(false),
            1 => self.toggle(0),
            2 => self.toggle(1),
            4 => self.quit(),
            5.. => {
                if let Some(name) = self.names.get((i - 5) as usize).cloned() {
                    self.switch_preset(&name);
                }
            }
            _ => return,
        }
        if !self.stopped {
            self.refresh();
        }
    }

    pub(super) fn dismiss_tray(&mut self) {
        let Some(menu) = &self.popup else { return };
        if !menu.get_opened() {
            self.popup_timer.stop();
            if let Some(menu) = self.popup.take() {
                let _ = menu.hide();
            }
            return;
        }
        menu.set_opened(false);
        // Deixa a transição terminar e sai do callback antes de destruir a janela.
        self.popup_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(if self.cfg.app.animations { 170 } else { 1 }),
            || {
                dispatch(|a| {
                    if let Some(menu) = a.popup.take() {
                        let _ = menu.hide();
                    }
                });
            },
        );
    }
}

fn active_window() -> isize {
    use windows::Win32::System::Threading::GetCurrentThreadId;
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetGUIThreadInfo(GetCurrentThreadId(), &mut info).is_err() {
            return 0;
        }
    }
    info.hwndActive.0 as isize
}

fn position_menu(h: isize, x: i32, y: i32) {
    let hwnd = HWND(h as _);
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut rect = Default::default();
        if !GetMonitorInfoW(monitor, &mut info).as_bool() || GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        let r = info.rcWork;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        let px = (x - width / 2).clamp(r.left, (r.right - width).max(r.left));
        let py = if y >= r.top + height + 5 { y - height - 5 } else { y + 5 };
        let py = py.clamp(r.top, (r.bottom - height).max(r.top));
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        SetWindowLongW(hwnd, GWL_EXSTYLE, (style & !(WS_EX_APPWINDOW.0 as i32)) | WS_EX_TOOLWINDOW.0 as i32);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            px,
            py,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}
