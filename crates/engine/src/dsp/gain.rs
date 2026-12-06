//! The volume.

use plugin_api::Dsp;

/// The always-present volume stage at the end of the DSP chain (see the
/// milestone plan: volume is a built-in, not a plugin extension point).
pub struct GainDsp {
    gain: f32,
}

impl GainDsp {
    /// At `initial_volume`, 0.0 to 1.0 (silent if it isn't a number).
    pub fn new(initial_volume: f32) -> Self {
        let mut gain = Self { gain: 0.0 };
        gain.set_volume(initial_volume);
        gain
    }

    /// The volume from now on, 0.0 to 1.0. Not a number, it stays as it
    /// was: `clamp` keeps a NaN, which would make every sample one.
    pub fn set_volume(&mut self, volume: f32) {
        if !volume.is_nan() {
            self.gain = volume.clamp(0.0, 1.0);
        }
    }
}

impl Dsp for GainDsp {
    fn name(&self) -> &str {
        "Volume"
    }

    fn process(&mut self, samples: &mut [f32], _channels: u16) {
        if self.gain == 1.0 {
            return;
        }
        for sample in samples.iter_mut() {
            *sample *= self.gain;
        }
    }

    fn reset(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(gain: &mut GainDsp) -> [f32; 3] {
        let mut samples = [1.0, -0.5, 0.25];
        gain.process(&mut samples, 1);
        samples
    }

    #[test]
    fn the_volume_scales_every_sample_within_silence_and_full() {
        let mut gain = GainDsp::new(1.0);
        assert_eq!(gain.name(), "Volume");
        assert_eq!(through(&mut gain), [1.0, -0.5, 0.25]);
        gain.set_volume(0.5);
        assert_eq!(through(&mut gain), [0.5, -0.25, 0.125]);
        gain.reset();
        assert_eq!(through(&mut gain), [0.5, -0.25, 0.125]);
        // Out of range: held to it.
        gain.set_volume(7.0);
        assert_eq!(through(&mut gain), [1.0, -0.5, 0.25]);
        gain.set_volume(f32::NEG_INFINITY);
        assert_eq!(through(&mut gain), [0.0, -0.0, 0.0]);
        assert_eq!(through(&mut GainDsp::new(-3.0)), [0.0, -0.0, 0.0]);
    }

    #[test]
    fn a_volume_that_isnt_a_number_changes_nothing() {
        let mut gain = GainDsp::new(0.5);
        gain.set_volume(f32::NAN);
        assert_eq!(through(&mut gain), [0.5, -0.25, 0.125]);
        // Made with one: silent, not NaN.
        assert_eq!(through(&mut GainDsp::new(f32::NAN)), [0.0, -0.0, 0.0]);
    }
}
