//! An effect that does nothing.

use plugin_api::Dsp;

/// A no-op effect used as a placeholder slot in the DSP chain and in tests.
#[derive(Default)]
pub struct PassthroughDsp;

impl Dsp for PassthroughDsp {
    fn name(&self) -> &str {
        "Passthrough"
    }

    fn process(&mut self, _samples: &mut [f32], _channels: u16) {}

    fn reset(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_leaves_the_sound_alone() {
        let mut effect = PassthroughDsp;
        let mut samples = [0.3f32, -1.0, f32::MAX];
        effect.process(&mut samples, 2);
        effect.reset();
        assert_eq!(samples, [0.3, -1.0, f32::MAX]);
        assert_eq!(effect.name(), "Passthrough");
    }
}
