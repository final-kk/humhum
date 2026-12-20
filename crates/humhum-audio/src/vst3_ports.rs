use humhum_worker_ipc::{AUX_BUSES, BusInput, IpcRtError, Vst3WorkerProcess};

#[derive(Clone, Copy)]
pub(crate) struct Port<const N: usize> {
    pub left: [f32; N],
    pub right: [f32; N],
}

pub(crate) struct Ports<const N: usize> {
    pub mask: u16,
    pub audio: [Port<N>; AUX_BUSES],
}

impl<const N: usize> Default for Ports<N> {
    fn default() -> Self {
        Self {
            mask: 0,
            audio: [Port {
                left: [0.0; N],
                right: [0.0; N],
            }; AUX_BUSES],
        }
    }
}

impl<const N: usize> Ports<N> {
    pub fn views<'a>(
        &'a self,
        output: &'a mut [BusInput<'a>; AUX_BUSES],
        frames: usize,
    ) -> &'a [BusInput<'a>] {
        let mut count = 0;
        for (idx, bus) in self.audio.iter().enumerate() {
            if self.mask & (2 << idx) != 0 {
                output[count] = BusInput {
                    index: idx as u16 + 1,
                    left: &bus.left[..frames],
                    right: &bus.right[..frames],
                };
                count += 1;
            }
        }
        &output[..count]
    }

    pub fn clear(&mut self, mask: u16, frames: usize) {
        self.mask = mask;
        for (idx, bus) in self.audio.iter_mut().enumerate() {
            if mask & (2 << idx) != 0 {
                bus.left[..frames].fill(0.0);
                bus.right[..frames].fill(0.0);
            }
        }
    }

    // Sole slot owner calls immediately after polling its completed sequence.
    pub unsafe fn collect(
        &mut self,
        worker: &Vst3WorkerProcess,
        slot: usize,
        mask: u16,
        frames: usize,
    ) -> Result<(), IpcRtError> {
        self.mask = mask;
        for (idx, bus) in self.audio.iter_mut().enumerate() {
            if mask & (2 << idx) != 0 {
                unsafe {
                    worker.read_aux_output(
                        slot,
                        idx as u16 + 1,
                        &mut bus.left[..frames],
                        &mut bus.right[..frames],
                    )?;
                }
            }
        }
        Ok(())
    }
}
