use crate::models::BeatMarker;

/// Sample-accurate beat-locked woodblock/studio metronome synthesizer.
pub struct MetronomeSynth {
    sample_rate: f32,
    active_click_phase: f32,
    active_click_freq: f32,
    active_click_env: f32,
    active_click_decay: f32,
    last_song_sec: f64,
}

impl MetronomeSynth {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8000) as f32,
            active_click_phase: 0.0,
            active_click_freq: 1000.0,
            active_click_env: 0.0,
            active_click_decay: 0.9985,
            last_song_sec: -1.0,
        }
    }

    pub fn reset(&mut self) {
        self.active_click_env = 0.0;
        self.last_song_sec = -1.0;
    }

    pub fn trigger(&mut self, is_downbeat: bool, is_subdivision: bool) {
        self.active_click_phase = 0.0;
        if is_downbeat {
            self.active_click_freq = 1480.0;
            self.active_click_env = 1.0;
            self.active_click_decay = (-1.0 / (0.036 * self.sample_rate)).exp();
        } else if is_subdivision {
            self.active_click_freq = 780.0;
            self.active_click_env = 0.45;
            self.active_click_decay = (-1.0 / (0.022 * self.sample_rate)).exp();
        } else {
            self.active_click_freq = 1046.5;
            self.active_click_env = 0.78;
            self.active_click_decay = (-1.0 / (0.028 * self.sample_rate)).exp();
        }
    }

    /// Mixes beat-locked metronome clicks into `left`/`right` based on song time progression `[start_sec, end_sec)`.
    pub fn mix_block(
        &mut self,
        left: &mut [f32],
        right: &mut [f32],
        block_start_sec: f64,
        tempo_ratio: f32,
        beats: &[BeatMarker],
        subdivision: u8,
        volume: f32,
    ) {
        let frames = left.len().min(right.len());
        if frames == 0 || volume <= 0.001 || beats.is_empty() {
            self.last_song_sec = block_start_sec;
            return;
        }

        let dt_song = (tempo_ratio.clamp(0.25, 2.0) as f64) / self.sample_rate as f64;
        let subdiv = subdivision.clamp(1, 2);

        // Handle seek or loop jump cleanly
        if self.last_song_sec < 0.0 || (block_start_sec - self.last_song_sec).abs() > 0.25 {
            self.last_song_sec = block_start_sec - dt_song;
        }

        for i in 0..frames {
            let prev_t = self.last_song_sec;
            let curr_t = block_start_sec + i as f64 * dt_song;
            self.last_song_sec = curr_t;

            // Check if any beat (or eighth-note midpoint when subdivision == 2) crossed (prev_t, curr_t]
            if curr_t >= prev_t {
                for (b_idx, b) in beats.iter().enumerate() {
                    if b.time_sec > prev_t && b.time_sec <= curr_t {
                        self.trigger(b.is_downbeat, false);
                        break;
                    }
                    if subdiv == 2 {
                        if let Some(next_b) = beats.get(b_idx + 1) {
                            let mid = 0.5 * (b.time_sec + next_b.time_sec);
                            if mid > prev_t && mid <= curr_t {
                                self.trigger(false, true);
                                break;
                            }
                        }
                    }
                }
            }

            let click = self.next_sample() * volume * 0.42;
            left[i] += click;
            right[i] += click;
        }
    }

    #[inline]
    pub fn next_sample(&mut self) -> f32 {
        if self.active_click_env < 1e-4 {
            return 0.0;
        }
        let p = self.active_click_phase;
        // Crisp studio woodblock tone (fundamental + transient second harmonic)
        let s = (p.sin() + 0.35 * (2.4 * p).sin() * self.active_click_env) * self.active_click_env;
        self.active_click_phase += std::f32::consts::TAU * self.active_click_freq / self.sample_rate;
        if self.active_click_phase > std::f32::consts::TAU {
            self.active_click_phase -= std::f32::consts::TAU;
        }
        self.active_click_env *= self.active_click_decay;
        s
    }
}
