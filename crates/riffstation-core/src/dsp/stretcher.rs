const GRAIN_LEN: usize = 1764; // 40ms @ 44.1kHz
const SYNTH_HOP: usize = 882; // 20ms @ 44.1kHz (50% Hann overlap -> exact 1.0 unity sum)
const SEARCH_RADIUS: isize = 480; // +-10.9ms WSOLA waveform alignment search

/// Stereo phase-locked WSOLA time-stretcher (`0.25x..2.0x`) + 4-point Hermite pitch shifter
/// (`-12..+12` semitones & `-100..+100` cents) operating directly over random-access PCM buffers.
pub struct StereoTimePitchStretcher {
    window: Vec<f32>,
    accum_l: Vec<f32>,
    accum_r: Vec<f32>,
    ready_l: Vec<f32>,
    ready_r: Vec<f32>,
    ready_read: usize,
    prev_grain_src_pos: Option<f64>,
    ref_tail_mono: Vec<f32>,
}

impl StereoTimePitchStretcher {
    pub fn new() -> Self {
        // Periodic Hann window of length GRAIN_LEN: w[n] + w[n + GRAIN_LEN/2] == 1.000000
        let window: Vec<f32> = (0..GRAIN_LEN)
            .map(|n| 0.5 * (1.0 - (std::f32::consts::TAU * n as f32 / GRAIN_LEN as f32).cos()))
            .collect();

        Self {
            window,
            accum_l: vec![0.0; GRAIN_LEN],
            accum_r: vec![0.0; GRAIN_LEN],
            ready_l: vec![0.0; SYNTH_HOP],
            ready_r: vec![0.0; SYNTH_HOP],
            ready_read: SYNTH_HOP,
            prev_grain_src_pos: None,
            ref_tail_mono: vec![0.0; 256],
        }
    }

    pub fn reset(&mut self) {
        self.accum_l.fill(0.0);
        self.accum_r.fill(0.0);
        self.ready_l.fill(0.0);
        self.ready_r.fill(0.0);
        self.ready_read = SYNTH_HOP;
        self.prev_grain_src_pos = None;
        self.ref_tail_mono.fill(0.0);
    }

    #[inline]
    pub fn pitch_factor(semitones: i32, cents: f32) -> f64 {
        let total_semis = semitones as f64 + (cents as f64 / 100.0);
        2.0_f64.powf(total_semis / 12.0).clamp(0.45, 2.25)
    }

    /// Renders `out_l.len()` stereo samples at `INTERNAL_SAMPLE_RATE`, advancing `playhead_frame`
    /// by `tempo_ratio` per output frame (wrapping seamlessly around `[loop_start, loop_end)` if `loop_enabled`).
    /// Returns `(reached_end, loop_wrapped_count)`.
    pub fn render_block(
        &mut self,
        src_l: &[f32],
        src_r: &[f32],
        playhead_frame: &mut f64,
        tempo_ratio: f32,
        semitones: i32,
        cents: f32,
        loop_enabled: bool,
        loop_start_frame: usize,
        loop_end_frame: usize,
        out_l: &mut [f32],
        out_r: &mut [f32],
    ) -> (bool, u32) {
        let total_src = src_l.len().min(src_r.len());
        let n_out = out_l.len().min(out_r.len());
        if total_src < 8 || n_out == 0 {
            out_l[..n_out].fill(0.0);
            out_r[..n_out].fill(0.0);
            return (true, 0);
        }

        let tempo = (tempo_ratio as f64).clamp(0.25, 2.0);
        let pitch = Self::pitch_factor(semitones, cents);
        let is_unity = (tempo - 1.0).abs() < 1e-4 && (pitch - 1.0).abs() < 1e-4;

        let valid_loop = loop_enabled && loop_end_frame > loop_start_frame + 2048 && loop_end_frame <= total_src;
        let l_start = loop_start_frame as f64;
        let l_end = loop_end_frame.min(total_src) as f64;
        let mut loop_wraps = 0_u32;
        let mut reached_end = false;

        if is_unity {
            // Bit-transparent fast path when Tempo = 100% and Pitch = 0 st / 0 cents
            self.prev_grain_src_pos = None;
            for i in 0..n_out {
                if valid_loop && *playhead_frame >= l_end {
                    *playhead_frame = l_start + (*playhead_frame - l_end).rem_euclid(l_end - l_start);
                    loop_wraps += 1;
                } else if *playhead_frame >= (total_src - 1) as f64 {
                    out_l[i..n_out].fill(0.0);
                    out_r[i..n_out].fill(0.0);
                    reached_end = true;
                    break;
                }

                let idx = (*playhead_frame as usize).min(total_src - 1);
                out_l[i] = src_l[idx];
                out_r[i] = src_r[idx];
                *playhead_frame += 1.0;
            }
            return (reached_end, loop_wraps);
        }

        for i in 0..n_out {
            if self.ready_read >= SYNTH_HOP {
                if !valid_loop && *playhead_frame >= (total_src - 1) as f64 {
                    out_l[i..n_out].fill(0.0);
                    out_r[i..n_out].fill(0.0);
                    reached_end = true;
                    break;
                }

                self.synthesize_next_hop(src_l, src_r, *playhead_frame, pitch);

                // Advance musical playhead by one synthesis hop scaled by tempo
                *playhead_frame += SYNTH_HOP as f64 * tempo;
                if valid_loop && *playhead_frame >= l_end {
                    *playhead_frame = l_start + (*playhead_frame - l_end).rem_euclid(l_end - l_start);
                    // Force fresh phase lock at loop boundary while keeping overlap tail smooth!
                    self.prev_grain_src_pos = None;
                    loop_wraps += 1;
                } else if !valid_loop && *playhead_frame >= total_src as f64 {
                    *playhead_frame = total_src as f64;
                }
            }

            out_l[i] = self.ready_l[self.ready_read];
            out_r[i] = self.ready_r[self.ready_read];
            self.ready_read += 1;
        }

        (reached_end, loop_wraps)
    }

    fn synthesize_next_hop(
        &mut self,
        src_l: &[f32],
        src_r: &[f32],
        target_src_pos: f64,
        pitch: f64,
    ) {
        let total_src = src_l.len().min(src_r.len());
        let max_start = (total_src as f64 - (GRAIN_LEN as f64 * pitch) - 4.0).max(0.0);
        let clamped_target = target_src_pos.clamp(0.0, max_start);

        // WSOLA similarity search: align new grain with natural continuation of previous grain
        let chosen_start = if self.prev_grain_src_pos.is_some() {
            self.find_best_wsola_offset(src_l, src_r, clamped_target, max_start, pitch)
        } else {
            clamped_target
        };

        // Overlap-add Hann-windowed pitch-resampled stereo grain
        for n in 0..GRAIN_LEN {
            let src_pos = chosen_start + (n as f64) * pitch;
            let (sl, sr) = sample_hermite_stereo(src_l, src_r, src_pos);
            let w = self.window[n];
            self.accum_l[n] += sl * w;
            self.accum_r[n] += sr * w;
        }

        // Record natural continuation reference right at SYNTH_HOP for the next grain's correlation search
        let next_natural = chosen_start + (SYNTH_HOP as f64) * pitch;
        for (k, slot) in self.ref_tail_mono.iter_mut().enumerate() {
            let p = next_natural + (k as f64 * 2.0) * pitch;
            let (sl, sr) = sample_hermite_stereo(src_l, src_r, p);
            *slot = 0.5 * (sl + sr);
        }
        self.prev_grain_src_pos = Some(chosen_start);

        // Emit SYNTH_HOP samples and shift overlap buffer
        self.ready_l.copy_from_slice(&self.accum_l[..SYNTH_HOP]);
        self.ready_r.copy_from_slice(&self.accum_r[..SYNTH_HOP]);
        self.accum_l.copy_within(SYNTH_HOP..GRAIN_LEN, 0);
        self.accum_r.copy_within(SYNTH_HOP..GRAIN_LEN, 0);
        self.accum_l[GRAIN_LEN - SYNTH_HOP..].fill(0.0);
        self.accum_r[GRAIN_LEN - SYNTH_HOP..].fill(0.0);
        self.ready_read = 0;
    }

    fn find_best_wsola_offset(
        &self,
        src_l: &[f32],
        src_r: &[f32],
        target: f64,
        max_start: f64,
        pitch: f64,
    ) -> f64 {
        let total = src_l.len().min(src_r.len());
        let ref_energy: f32 = self.ref_tail_mono.iter().map(|x| x * x).sum();
        if ref_energy < 1e-6 {
            return target;
        }

        let mut best_delta = 0_isize;
        let mut best_corr = f32::NEG_INFINITY;

        // Coarse search (step 4 samples) across +-SEARCH_RADIUS
        let mut d = -SEARCH_RADIUS;
        while d <= SEARCH_RADIUS {
            let cand = target + d as f64;
            if cand >= 1.0 && cand <= max_start {
                let c = corr_at(src_l, src_r, total, cand, pitch, &self.ref_tail_mono);
                // Slight bias toward 0 offset when correlation is tied
                let penalty = 0.00005 * (d.abs() as f32);
                if c - penalty > best_corr {
                    best_corr = c - penalty;
                    best_delta = d;
                }
            }
            d += 4;
        }

        // Fine refinement (+-3 samples around coarse winner)
        let center = best_delta;
        for fine in (center - 3)..=(center + 3) {
            let cand = target + fine as f64;
            if cand >= 1.0 && cand <= max_start {
                let c = corr_at(src_l, src_r, total, cand, pitch, &self.ref_tail_mono);
                if c > best_corr {
                    best_corr = c;
                    best_delta = fine;
                }
            }
        }

        (target + best_delta as f64).clamp(0.0, max_start)
    }
}

#[inline]
fn corr_at(
    src_l: &[f32],
    src_r: &[f32],
    total: usize,
    cand_start: f64,
    pitch: f64,
    ref_mono: &[f32],
) -> f32 {
    let mut dot = 0.0_f32;
    let mut energy = 1e-6_f32;
    for (k, &r_val) in ref_mono.iter().enumerate() {
        let idx = (cand_start + (k as f64 * 2.0) * pitch) as usize;
        if idx >= total {
            break;
        }
        let m = 0.5 * (src_l[idx] + src_r[idx]);
        dot += r_val * m;
        energy += m * m;
    }
    dot / energy.sqrt()
}

#[inline]
pub fn sample_hermite_stereo(src_l: &[f32], src_r: &[f32], pos: f64) -> (f32, f32) {
    let total = src_l.len().min(src_r.len());
    if total == 0 {
        return (0.0, 0.0);
    }
    let max_idx = (total - 1) as isize;
    let idx = pos.floor() as isize;
    let frac = (pos - idx as f64) as f32;

    let i0 = (idx - 1).clamp(0, max_idx) as usize;
    let i1 = idx.clamp(0, max_idx) as usize;
    let i2 = (idx + 1).clamp(0, max_idx) as usize;
    let i3 = (idx + 2).clamp(0, max_idx) as usize;

    let interp = |y0: f32, y1: f32, y2: f32, y3: f32| -> f32 {
        let c0 = y1;
        let c1 = 0.5 * (y2 - y0);
        let c2 = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
        let c3 = 0.5 * (y3 - y0) + 1.5 * (y1 - y2);
        ((c3 * frac + c2) * frac + c1) * frac + c0
    };

    (
        interp(src_l[i0], src_l[i1], src_l[i2], src_l[i3]),
        interp(src_r[i0], src_r[i1], src_r[i2], src_r[i3]),
    )
}
