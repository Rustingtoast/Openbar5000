//! The colour picker window (`ColorPickerWindow`): any colour, by eye or by
//! hex code, for whatever opened it -- one at a time; opening it again
//! for something else drops the first request.

use crate::theme::parse_hex_color;
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;
use ui::ColorPickerWindow;

/// What a request does with the colour picked.
type OnPick = Box<dyn Fn(slint::Color)>;

pub struct ColorPicker {
    window: ColorPickerWindow,
    /// What to do with the colour picked, for the request open.
    on_pick: RefCell<Option<OnPick>>,
}

impl ColorPicker {
    pub fn new() -> Rc<Self> {
        let picker = Rc::new(Self {
            window: ColorPickerWindow::new().expect("failed to create the colour picker window"),
            on_pick: RefCell::new(None),
        });

        let window = picker.window.as_weak();
        picker.window.on_hex_edited(move |text| {
            if let (Some(window), Some(color)) = (window.upgrade(), parse_hex_color(&text)) {
                window.invoke_take_color(color);
            }
        });
        let weak = Rc::downgrade(&picker);
        picker.window.on_accepted(move |color| {
            if let Some(picker) = weak.upgrade() {
                let on_pick = picker.on_pick.borrow_mut().take();
                picker.close();
                if let Some(on_pick) = on_pick {
                    on_pick(color);
                }
            }
        });
        let weak = Rc::downgrade(&picker);
        picker.window.on_cancelled(move || {
            if let Some(picker) = weak.upgrade() {
                picker.on_pick.borrow_mut().take();
                picker.close();
            }
        });
        picker
    }

    /// For the theme (see `theme::ThemedWindows`).
    pub fn window(&self) -> &ColorPickerWindow {
        &self.window
    }

    /// Opens the picker on `color`, titled `subject`; OK hands the colour
    /// picked to `on_pick`.
    pub fn open(
        &self,
        subject: &str,
        color: slint::Color,
        on_pick: impl Fn(slint::Color) + 'static,
    ) {
        *self.on_pick.borrow_mut() = Some(Box::new(on_pick));
        self.window.set_subject(subject.into());
        self.window.invoke_open_with(color);
        crate::platform::show_in_front(self.window.window());
    }

    /// Closes it, without picking, if it's open (its owner closing).
    pub fn close(&self) {
        self.on_pick.borrow_mut().take();
        let _ = self.window.hide();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// What requests got: `(request, colour)`.
    type Picked = Rc<RefCell<Vec<(&'static str, slint::Color)>>>;

    /// A picker, and what its requests got.
    fn picker() -> (Rc<ColorPicker>, Picked) {
        crate::app_tests::test_backend();
        (ColorPicker::new(), Rc::new(RefCell::new(Vec::new())))
    }

    fn rgb(r: u8, g: u8, b: u8) -> slint::Color {
        slint::Color::from_rgb_u8(r, g, b)
    }

    #[test]
    fn ok_hands_the_colour_to_whoever_asked_and_closes() {
        let (picker, picked) = picker();
        let got = picked.clone();
        picker.open("Accent", rgb(255, 0, 0), move |color| got.borrow_mut().push(("accent", color)));
        assert!(picker.window().window().is_visible());
        assert_eq!(picker.window().get_subject(), "Accent");
        // A hex code typed in is taken; one that isn't a colour is not.
        picker.window().invoke_hex_edited("#00ff00".into());
        assert_eq!(picker.window().get_picked().to_argb_u8(), rgb(0, 255, 0).to_argb_u8());
        picker.window().invoke_hex_edited("not a colour".into());
        assert_eq!(picker.window().get_picked().to_argb_u8(), rgb(0, 255, 0).to_argb_u8());
        picker.window().invoke_accepted(rgb(0, 255, 0));
        assert_eq!(*picked.borrow(), [("accent", rgb(0, 255, 0))]);
        assert!(!picker.window().window().is_visible());
        // Once: OK again (a double click) hands nothing more.
        picker.window().invoke_accepted(rgb(1, 2, 3));
        assert_eq!(picked.borrow().len(), 1);
    }

    #[test]
    fn cancel_or_its_owner_closing_hands_nothing() {
        let (picker, picked) = picker();
        let got = picked.clone();
        picker.open("Label", rgb(1, 1, 1), move |color| got.borrow_mut().push(("label", color)));
        picker.window().invoke_cancelled();
        assert!(!picker.window().window().is_visible());
        picker.window().invoke_accepted(rgb(9, 9, 9));
        let got = picked.clone();
        picker.open("Label", rgb(1, 1, 1), move |color| got.borrow_mut().push(("label", color)));
        picker.close();
        picker.window().invoke_accepted(rgb(9, 9, 9));
        assert!(picked.borrow().is_empty());
    }

    #[test]
    fn opened_for_something_else_the_first_request_is_dropped() {
        let (picker, picked) = picker();
        let first_called = Rc::new(Cell::new(false));
        let called = first_called.clone();
        picker.open("Background", rgb(0, 0, 0), move |_| called.set(true));
        let got = picked.clone();
        picker.open("Text", rgb(255, 255, 255), move |color| got.borrow_mut().push(("text", color)));
        assert_eq!(picker.window().get_subject(), "Text");
        picker.window().invoke_accepted(rgb(10, 20, 30));
        assert!(!first_called.get());
        assert_eq!(*picked.borrow(), [("text", rgb(10, 20, 30))]);
    }

    #[test]
    fn a_picker_dropped_with_a_request_open_doesnt_call_it() {
        let (picker, _) = picker();
        let called = Rc::new(Cell::new(false));
        let set = called.clone();
        picker.open("Accent", rgb(0, 0, 0), move |_| set.set(true));
        let window = picker.window().as_weak();
        drop(picker);
        // The window outlives it a moment (Slint's own handle): its buttons
        // then do nothing.
        if let Some(window) = window.upgrade() {
            window.invoke_accepted(rgb(1, 1, 1));
            window.invoke_cancelled();
        }
        assert!(!called.get());
    }
}
