use super::*;

impl AmaApp {
    pub(super) fn start_update(&mut self, r: update::Release) {
        let (tx, rx) = std::sync::mpsc::channel();

        self.upd = Upd::Installing(r.tag.clone());
        std::thread::spawn(move || {
            let _ = tx.send(match update::install(&r) {
                Ok(p) => UpdMsg::Installed(p),
                Err(e) => UpdMsg::Failed(e),
            });
            super::wake();
        });
        self.upd_rx = Some(rx);
    }

    pub(super) fn poll_update(&mut self) {
        let Some(rx) = &self.upd_rx else { return };
        let m = match rx.try_recv() {
            Ok(m) => m,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.upd_rx = None;
                self.upd = Upd::None;
                return;
            }
        };
        self.upd_rx = None;
        match m {
            UpdMsg::Found(r) => self.upd = Upd::Available(r),
            UpdMsg::Installed(exe) => {
                self.upd = Upd::None;
                match std::process::Command::new(&exe).arg("--after-update").spawn() {
                    Ok(_) => self.quit(),
                    Err(e) => self.note(
                        tr!(
                            "Atualizado, mas não consegui abrir de novo: {e}. Abra o AMA outra vez.",
                            "Updated, but could not restart: {e}. Open AMA again."
                        ),
                        true,
                    ),
                }
            }
            UpdMsg::Failed(e) => {
                self.upd = Upd::None;
                self.note(tr!("A atualização falhou: {e}", "The update failed: {e}"), true);
            }
        }
    }
}
