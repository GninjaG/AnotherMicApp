use super::*;

impl AmaApp {
    pub(super) fn apply_hotkeys(&mut self) {
        let (m, b) = (self.cfg.app.hotkey_mute.clone(), self.cfg.app.hotkey_bypass.clone());
        self.settings.hotkey_err = self.sys.set_hotkeys(&m, &b).err();
        if let Some(e) = &self.settings.hotkey_err {
            log!("atalhos: {e}");
        }
    }

    pub(super) fn toggle(&mut self, which: u8) {
        self.backend.toggle(which);
        self.sync_tray();
    }

    pub(super) fn shutdown(&mut self) {
        if self.stopped {
            return;
        }
        self.stopped = true;
        self.save_preset();
        self.save_cfg();
        self.backend.close_all_editors();
        self.sys.stop_focus();
        self.backend.shutdown();
        log!("AMA encerrado");
    }

    pub(super) fn quit(&mut self) {
        self.shutdown();
        let _ = slint::quit_event_loop();
    }

    pub(super) fn to_tray(&mut self) {
        self.hidden = true;
        self.backend.spectrum(false, &mut []);
        self.save_preset();
        self.set_hidden(true);
    }
}
