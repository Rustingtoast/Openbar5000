//! What plugins add to the window, kept between the plugins and the layout:
//! their layouts (View > Layouts, beside the built-in ones) and their
//! scripts' panels (placed like any panel, drawn by `PluginPanelView`).
//!
//! The plugins side (`mods::app`) sets what's there after every load and
//! whenever a script's panels change; the layout side (`wiring`) listens,
//! to update its menus and redraw. Each panel's place in [`UiExtensions::panels`]
//! is its place in the window's `plugin-panels` too, so a slot finds its
//! content by index.

use crate::layout::{Layout, PanelKind};
use crate::mods::LoadedPanel;
use std::cell::RefCell;
use std::rc::Rc;

/// A layout to choose in View > Layouts.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    /// As the menu shows it: "Compact", or "Big Cover (Neon Pack)" for a
    /// plugin's.
    pub title: String,
    pub layout: Layout,
}

/// See the module's comment.
#[derive(Default)]
pub struct UiExtensions {
    plugin_presets: RefCell<Vec<Preset>>,
    panels: RefCell<Vec<LoadedPanel>>,
    skins: RefCell<Vec<crate::skins::SkinFile>>,
    listeners: RefCell<Vec<Rc<dyn Fn()>>>,
}

impl UiExtensions {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// Calls `listener` whenever the layouts or the panels there are
    /// change (not what a panel shows: see [`Self::set_panels`]).
    pub fn on_change(&self, listener: impl Fn() + 'static) {
        self.listeners.borrow_mut().push(Rc::new(listener));
    }

    fn changed(&self) {
        // Called outside the borrow: a listener may read these.
        let listeners: Vec<_> = self.listeners.borrow().clone();
        for listener in listeners {
            listener();
        }
    }

    /// The plugins' layouts, after a load: (plugin name, layout name,
    /// layout).
    pub fn set_plugin_layouts(&self, layouts: Vec<(String, String, Layout)>) {
        let presets: Vec<Preset> = layouts
            .into_iter()
            .map(|(plugin, name, layout)| Preset { title: format!("{name} ({plugin})"), layout })
            .collect();
        if *self.plugin_presets.borrow() != presets {
            *self.plugin_presets.borrow_mut() = presets;
            self.changed();
        }
    }

    /// The plugins' skins, after a load.
    pub fn set_skins(&self, skins: Vec<crate::skins::SkinFile>) {
        if *self.skins.borrow() != skins {
            *self.skins.borrow_mut() = skins;
            self.changed();
        }
    }

    pub fn skins(&self) -> Vec<crate::skins::SkinFile> {
        self.skins.borrow().clone()
    }

    /// The scripts' panels now. Listeners hear of it only when panels come
    /// or go (or are renamed): a panel showing something new is the
    /// window's `plugin-panels` alone.
    pub fn set_panels(&self, panels: Vec<LoadedPanel>) {
        let names = |panels: &[LoadedPanel]| -> Vec<(PanelKind, String, String)> {
            panels.iter().map(|p| (p.kind, p.content.title.clone(), p.content.tab.clone())).collect()
        };
        let renamed = names(&self.panels.borrow()) != names(&panels);
        *self.panels.borrow_mut() = panels;
        if renamed {
            self.changed();
        }
    }

    /// Every layout View > Layouts offers: the built-in ones, then the
    /// plugins'.
    pub fn presets(&self) -> Vec<Preset> {
        Layout::built_in()
            .into_iter()
            .map(|(name, layout)| Preset { title: name.to_string(), layout })
            .chain(self.plugin_presets.borrow().iter().cloned())
            .collect()
    }

    /// The scripts' panels, in order.
    pub fn panels(&self) -> Vec<LoadedPanel> {
        self.panels.borrow().clone()
    }

    /// Where a plugin panel is among [`Self::panels`]: `None` when it isn't
    /// running.
    pub fn panel_index(&self, kind: PanelKind) -> Option<usize> {
        self.panels.borrow().iter().position(|panel| panel.kind == kind)
    }

    /// The panel at `index`.
    pub fn panel(&self, index: usize) -> Option<LoadedPanel> {
        self.panels.borrow().get(index).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::PluginPanel;
    use crate::mods::script::PanelContent;
    use std::cell::Cell;

    fn panel(id: &str, title: &str) -> LoadedPanel {
        LoadedPanel {
            kind: PanelKind::Plugin(PluginPanel::new("test", id)),
            plugin: 0,
            panel: 0,
            content: PanelContent { id: id.into(), title: title.into(), tab: String::new(), parts: Vec::new() },
        }
    }

    #[test]
    fn listeners_hear_of_new_layouts_and_panels_but_not_new_content() {
        let extensions = UiExtensions::new();
        let heard = Rc::new(Cell::new(0));
        {
            let heard = heard.clone();
            extensions.on_change(move || heard.set(heard.get() + 1));
        }
        let built_in = extensions.presets().len();
        extensions.set_plugin_layouts(vec![("Pack".into(), "Wide".into(), Layout::default_with(true, true))]);
        assert_eq!(heard.get(), 1);
        assert_eq!(extensions.presets().len(), built_in + 1);
        assert_eq!(extensions.presets().last().unwrap().title, "Wide (Pack)");
        // The same again: nothing to hear.
        extensions.set_plugin_layouts(vec![("Pack".into(), "Wide".into(), Layout::default_with(true, true))]);
        assert_eq!(heard.get(), 1);

        extensions.set_panels(vec![panel("clock", "Clock")]);
        assert_eq!(heard.get(), 2);
        let mut showing = panel("clock", "Clock");
        showing.content.parts.push(crate::mods::script::PanelPart {
            kind: crate::mods::script::PartKind::Text,
            text: "12:00".into(),
            style: "",
            value: 0.0,
            action: None,
        });
        extensions.set_panels(vec![showing.clone()]);
        assert_eq!(heard.get(), 2, "new content alone isn't a change of panels");
        assert_eq!(extensions.panel(0), Some(showing));
        assert_eq!(extensions.panel_index(panel("clock", "").kind), Some(0));
        assert_eq!(extensions.panel_index(panel("gone", "").kind), None);
        extensions.set_panels(Vec::new());
        assert_eq!(heard.get(), 3);
    }
}
