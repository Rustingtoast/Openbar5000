//! Preferences > Output: which device plays the audio. The default follows
//! the system's default output (and its changes); picking a device sticks
//! to it, falling back to the default while it's unplugged. The switching
//! itself happens in the engine (`EngineCommand::SetOutputDevice`).
//!
//! Also even loudness across songs (see [`wire_loudness`]) and crossfading
//! (see [`wire_crossfade`]).

use crate::settings::Settings;
use crate::store::Store;
use engine::{CrossfadeSettings, EngineCommand, LoudnessMode, OutputDeviceInfo, PlaybackEngine};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use ui::SettingsWindow;

/// What the dropdown offers, in order: the system default first.
#[derive(Debug, Clone, PartialEq)]
enum Choice {
    SystemDefault,
    Device(OutputDeviceInfo),
    /// The saved device, currently not connected.
    Missing { id: String, name: String },
}

/// The dropdown's entries for `devices`, with the saved choice
/// (`selected`) kept even when it isn't connected, and which one is
/// selected.
fn choices(
    devices: Vec<OutputDeviceInfo>,
    default_name: Option<&str>,
    selected: Option<(&str, &str)>,
) -> (Vec<Choice>, Vec<String>, usize) {
    let mut choices = vec![Choice::SystemDefault];
    choices.extend(devices.into_iter().map(Choice::Device));
    let index = match selected {
        None => 0,
        Some((id, name)) => match choices
            .iter()
            .position(|c| matches!(c, Choice::Device(d) if d.id == id))
        {
            Some(index) => index,
            None => {
                choices.push(Choice::Missing { id: id.to_string(), name: name.to_string() });
                choices.len() - 1
            }
        },
    };
    let labels = choices
        .iter()
        .map(|choice| match choice {
            Choice::SystemDefault => match default_name {
                Some(name) => format!("System default ({name})"),
                None => "System default".to_string(),
            },
            Choice::Device(device) => device.name.clone(),
            Choice::Missing { name, .. } => format!("{name} (not connected)"),
        })
        .collect();
    (choices, labels, index)
}

pub struct AudioOutput {
    preferences: slint::Weak<SettingsWindow>,
    engine: Rc<PlaybackEngine>,
    store: Rc<Store>,
    settings: Rc<RefCell<Settings>>,
    choices: RefCell<Vec<Choice>>,
    /// A listing of the devices under way (see `refresh`), and the timer
    /// that waits for it.
    listing: RefCell<Option<crossbeam_channel::Receiver<Listing>>>,
    listing_timer: slint::Timer,
    me: RefCell<std::rc::Weak<Self>>,
}

/// The devices, and the system default's name.
type Listing = (Vec<OutputDeviceInfo>, Option<String>);

fn list_devices() -> Listing {
    (engine::output_devices(), engine::default_output_device().map(|d| d.name))
}

/// The modes in Preferences > Output's "Even out" box, in its order.
const LOUDNESS_MODES: [LoudnessMode; 3] = [LoudnessMode::Off, LoudnessMode::Track, LoudnessMode::Album];

/// Even loudness: the engine told the saved mode and every song measured
/// before (before any song plays, so the first is already at its level),
/// and the box in Preferences.
fn wire_loudness(preferences: &SettingsWindow, engine: &Rc<PlaybackEngine>, store: &Rc<Store>, settings: &Rc<RefCell<Settings>>) {
    let mode = settings.borrow().loudness;
    engine.send(EngineCommand::SetLoudnessMode(mode));
    engine.send(EngineCommand::KnownLoudness(store.known_loudness()));
    preferences.set_loudness_index(LOUDNESS_MODES.iter().position(|m| *m == mode).unwrap_or(1) as i32);
    let (engine, store, settings) = (engine.clone(), store.clone(), settings.clone());
    preferences.on_loudness_chosen(move |index| {
        let Some(&mode) = usize::try_from(index).ok().and_then(|i| LOUDNESS_MODES.get(i)) else {
            return;
        };
        settings.borrow_mut().loudness = mode;
        settings.borrow().save(&store);
        engine.send(EngineCommand::SetLoudnessMode(mode));
    });
}

/// The engine's crossfade settings from the saved ones.
pub(crate) fn crossfade_settings(settings: &Settings) -> CrossfadeSettings {
    // Off: no fade (the length is kept for turning it on again).
    let seconds = if settings.crossfade { settings.crossfade_seconds as f32 } else { 0.0 };
    CrossfadeSettings { seconds, within_albums: settings.crossfade_within_albums }
}

/// Crossfading: the engine told the saved settings (before any song plays),
/// and Preferences' switch, fade length and same-album box.
fn wire_crossfade(preferences: &SettingsWindow, engine: &Rc<PlaybackEngine>, store: &Rc<Store>, settings: &Rc<RefCell<Settings>>) {
    engine.send(EngineCommand::SetCrossfade(crossfade_settings(&settings.borrow())));
    preferences.set_crossfade_max_seconds(engine::MAX_CROSSFADE_SECONDS as i32);
    preferences.set_crossfade(settings.borrow().crossfade);
    preferences.set_crossfade_seconds(settings.borrow().crossfade_seconds as i32);
    preferences.set_crossfade_within_albums(settings.borrow().crossfade_within_albums);
    let apply = {
        let (engine, store, settings) = (engine.clone(), store.clone(), settings.clone());
        move || {
            settings.borrow().save(&store);
            engine.send(EngineCommand::SetCrossfade(crossfade_settings(&settings.borrow())));
        }
    };
    {
        let (settings, apply, weak) = (settings.clone(), apply.clone(), preferences.as_weak());
        preferences.on_crossfade_seconds_changed(move |seconds| {
            let seconds = (seconds.max(1) as u32).min(engine::MAX_CROSSFADE_SECONDS as u32);
            settings.borrow_mut().crossfade_seconds = seconds;
            apply();
            // Typed past the ends: shown as kept.
            if let Some(preferences) = weak.upgrade() {
                preferences.set_crossfade_seconds(seconds as i32);
            }
        });
    }
    {
        let (settings, apply, weak) = (settings.clone(), apply.clone(), preferences.as_weak());
        preferences.on_crossfade_toggled(move |on| {
            settings.borrow_mut().crossfade = on;
            apply();
            if let Some(preferences) = weak.upgrade() {
                preferences.set_crossfade(on);
            }
        });
    }
    let settings = settings.clone();
    preferences.on_crossfade_within_albums_toggled(move |on| {
        settings.borrow_mut().crossfade_within_albums = on;
        apply();
    });
}

impl AudioOutput {
    pub fn wire(
        preferences: &SettingsWindow,
        engine: Rc<PlaybackEngine>,
        store: Rc<Store>,
        settings: Rc<RefCell<Settings>>,
    ) -> Rc<Self> {
        let output = Rc::new(Self {
            preferences: preferences.as_weak(),
            engine,
            store,
            settings,
            choices: RefCell::new(Vec::new()),
            listing: RefCell::new(None),
            listing_timer: slint::Timer::default(),
            me: RefCell::new(std::rc::Weak::new()),
        });
        *output.me.borrow_mut() = Rc::downgrade(&output);
        let saved = output.settings.borrow().output_device.clone();
        output.engine.send(EngineCommand::SetOutputDevice(saved));
        wire_loudness(preferences, &output.engine, &output.store, &output.settings);
        wire_crossfade(preferences, &output.engine, &output.store, &output.settings);
        output.refresh();

        let weak = Rc::downgrade(&output);
        preferences.on_output_device_chosen(move |index| {
            if let Some(output) = weak.upgrade() {
                output.choose(index);
            }
        });
        let weak = Rc::downgrade(&output);
        preferences.on_output_refresh_clicked(move || {
            if let Some(output) = weak.upgrade() {
                output.refresh();
            }
        });
        output
    }

    /// Re-lists the devices (also done whenever Preferences opens, so
    /// newly plugged-in ones show up) -- in the background: asking the
    /// system takes a while (20 ms here, more on some systems), which the
    /// window would otherwise spend frozen, the record mid-turn.
    pub fn refresh(&self) {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let started = crate::platform::spawn("openbar5000-devices", move || {
            let _ = tx.send(list_devices());
        });
        if !started {
            let (devices, default_name) = list_devices();
            self.show_devices(devices, default_name);
            return;
        }
        *self.listing.borrow_mut() = Some(rx);
        let me = self.me.borrow().clone();
        self.listing_timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(10), move || {
            let Some(output) = me.upgrade() else { return };
            let received = output.listing.borrow().as_ref().map(|rx| rx.try_recv());
            match received {
                Some(Err(crossbeam_channel::TryRecvError::Empty)) => {}
                Some(Ok((devices, default_name))) => {
                    output.listing.borrow_mut().take();
                    output.listing_timer.stop();
                    output.show_devices(devices, default_name);
                }
                _ => {
                    output.listing.borrow_mut().take();
                    output.listing_timer.stop();
                }
            }
        });
    }

    /// Shows `devices` in Preferences, the saved choice selected.
    fn show_devices(&self, devices: Vec<OutputDeviceInfo>, default_name: Option<String>) {
        let settings = self.settings.borrow();
        let selected = settings
            .output_device
            .as_deref()
            .map(|id| (id, settings.output_device_name.as_str()));
        let (choices, labels, index) = choices(devices, default_name.as_deref(), selected);
        drop(settings);
        *self.choices.borrow_mut() = choices;
        if let Some(preferences) = self.preferences.upgrade() {
            preferences.set_output_devices(ModelRc::from(Rc::new(VecModel::from(
                labels.into_iter().map(SharedString::from).collect::<Vec<_>>(),
            ))));
            preferences.set_output_device_index(index as i32);
        }
    }

    fn choose(&self, index: i32) {
        let Some(choice) = usize::try_from(index).ok().and_then(|i| self.choices.borrow().get(i).cloned())
        else {
            return;
        };
        let (id, name) = match choice {
            Choice::SystemDefault => (None, String::new()),
            Choice::Device(device) => (Some(device.id), device.name),
            // Already the saved choice.
            Choice::Missing { .. } => return,
        };
        {
            let mut settings = self.settings.borrow_mut();
            if settings.output_device == id {
                return;
            }
            settings.output_device = id.clone();
            settings.output_device_name = name;
            settings.save(&self.store);
        }
        self.engine.send(EngineCommand::SetOutputDevice(id));
        self.refresh();
    }

    /// The engine moved playback to another device.
    pub fn device_changed(&self, name: &str, fallback: bool) {
        let status = if fallback {
            format!(
                // Unplugged, or there but not playing (a monitor's
                // speakers while it's asleep).
                "Playing through {name}: {} isn\u{2019}t available.",
                self.settings.borrow().output_device_name
            )
        } else {
            format!("Playing through {name}.")
        };
        if let Some(preferences) = self.preferences.upgrade() {
            preferences.set_output_status(status.into());
        }
        // The default's name in the list may be out of date.
        self.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, name: &str) -> OutputDeviceInfo {
        OutputDeviceInfo { id: id.into(), name: name.into() }
    }

    #[test]
    fn the_system_default_comes_first_and_names_the_current_device() {
        let (_, labels, index) = choices(
            vec![device("a", "Speakers"), device("b", "Headphones")],
            Some("Speakers"),
            None,
        );
        assert_eq!(labels, ["System default (Speakers)", "Speakers", "Headphones"]);
        assert_eq!(index, 0);
    }

    #[test]
    fn a_chosen_device_is_selected_and_kept_while_unplugged() {
        let devices = vec![device("a", "Speakers"), device("b", "Headphones")];
        let (_, _, index) = choices(devices.clone(), Some("Speakers"), Some(("b", "Headphones")));
        assert_eq!(index, 2);

        let (choices, labels, index) = choices(vec![device("a", "Speakers")], None, Some(("b", "Headphones")));
        assert_eq!(labels.last().unwrap(), "Headphones (not connected)");
        assert_eq!(index, 2);
        assert!(matches!(&choices[2], Choice::Missing { id, .. } if id == "b"));
    }
}
