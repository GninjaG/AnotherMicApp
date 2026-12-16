//! A thread do áudio apenas consulta a flag e escreve quadros inteiros, sem esperar pela UI.
use crate::FRAME;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

pub(super) struct Writer {
    enabled: Arc<AtomicBool>,
    tx: Producer<f32>,
}

pub(super) struct Reader {
    enabled: Arc<AtomicBool>,
    rx: Mutex<Consumer<f32>>,
}

pub(super) fn channel(capacity: usize) -> (Writer, Reader) {
    let (tx, rx) = RingBuffer::new(capacity);
    let enabled = Arc::new(AtomicBool::new(false));
    (
        Writer {
            enabled: enabled.clone(),
            tx,
        },
        Reader { enabled, rx: Mutex::new(rx) },
    )
}

impl Writer {
    pub fn push(&mut self, frame: &[f32; FRAME]) {
        if !self.enabled.load(Relaxed) {
            return;
        }
        if let Ok(mut chunk) = self.tx.write_chunk(FRAME) {
            let (a, b) = chunk.as_mut_slices();
            a.copy_from_slice(&frame[..a.len()]);
            b.copy_from_slice(&frame[a.len()..]);
            chunk.commit_all();
        }
    }
}

impl Reader {
    // Um único consumidor. Ao reativar, descarta dados que sobraram antes da pausa.
    pub fn read(&self, enabled: bool, dst: &mut [f32]) -> usize {
        if !enabled {
            if self.enabled.load(Relaxed) {
                self.enabled.store(false, Relaxed);
            }
            return 0;
        }
        let mut rx = self.rx.lock().unwrap();
        let avail = rx.slots();
        if !self.enabled.load(Relaxed) {
            if avail > 0 {
                rx.read_chunk(avail).unwrap().commit_all();
            }
            self.enabled.store(true, Relaxed);
            return 0;
        }
        if avail == 0 {
            return 0;
        }
        let chunk = rx.read_chunk(avail).unwrap();
        let (a, b) = chunk.as_slices();
        let n = avail.min(dst.len());
        let nb = n.min(b.len());
        let na = n - nb;
        dst[..na].copy_from_slice(&a[a.len() - na..]);
        dst[na..n].copy_from_slice(&b[b.len() - nb..]);
        chunk.commit_all();
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_discards_backlog_and_skips_writes() {
        let (mut tx, rx) = channel(FRAME);
        let mut dst = [0.0; FRAME];
        tx.push(&[1.0; FRAME]);
        assert_eq!(tx.tx.slots(), FRAME);
        assert_eq!(rx.read(true, &mut dst), 0);
        tx.push(&[2.0; FRAME]);
        rx.read(false, &mut []);
        assert_eq!(rx.read(true, &mut dst), 0);
        assert_eq!(rx.read(true, &mut dst), 0);
        tx.push(&[3.0; FRAME]);
        assert_eq!(rx.read(true, &mut dst), FRAME);
        assert_eq!(dst, [3.0; FRAME]);
    }

    #[test]
    fn newest_samples_survive_wrap_and_full_queue() {
        let (mut tx, rx) = channel(FRAME * 2 + 7);
        let mut dst = [0.0; FRAME + 20];
        rx.read(true, &mut dst);
        tx.push(&[1.0; FRAME]);
        assert_eq!(rx.read(true, &mut dst), FRAME);
        tx.push(&[2.0; FRAME]);
        tx.push(&[3.0; FRAME]);
        tx.push(&[4.0; FRAME]);
        assert_eq!(rx.read(true, &mut dst), dst.len());
        assert_eq!(dst[..20], [2.0; 20]);
        assert_eq!(dst[20..], [3.0; FRAME]);
        assert_eq!(rx.read(true, &mut dst), 0);
    }
}
