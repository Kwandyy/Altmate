//! Події вікна, яких Slint сам не помічає: Ctrl+C і Ctrl+V за будь-якої розкладки клавіатури, згортання.

use slint::platform::WindowEvent as Event;
use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key, KeyCode, PhysicalKey};
use slint::winit_030::{EventResult, WinitWindowAccessor};

/// За української розкладки Ctrl+V приходить як «Ctrl+м», і поля такого не розуміють.
/// Тому разом із Ctrl беремо літеру, яка стоїть на цій клавіші в англійській розкладці.
/// `on_minimized`: вікно згорнули.
pub fn listen(window: &slint::Window, on_minimized: impl Fn() + 'static) {
    let mut ctrl = false;
    window.on_winit_window_event(move |window, event| {
        match event {
            WindowEvent::Resized(size) if size.width == 0 && size.height == 0 => on_minimized(),
            // Ctrl+Alt - це AltGr: ним друкують літери, як-от «ґ».
            WindowEvent::ModifiersChanged(now) => ctrl = now.state().control_key() && !now.state().alt_key(),
            WindowEvent::KeyboardInput { event, is_synthetic: false, .. } if ctrl => {
                let foreign = matches!(&event.logical_key, Key::Character(c) if !c.is_ascii());
                if let Some(letter) = latin(event.physical_key).filter(|_| foreign) {
                    let text = letter.into();
                    window.dispatch_event(match event.state {
                        ElementState::Pressed if event.repeat => Event::KeyPressRepeated { text },
                        ElementState::Pressed => Event::KeyPressed { text },
                        ElementState::Released => Event::KeyReleased { text },
                    });
                    return EventResult::PreventDefault;
                }
            }
            _ => {}
        }
        EventResult::Propagate
    });
}

fn latin(key: PhysicalKey) -> Option<&'static str> {
    let PhysicalKey::Code(code) = key else { return None };
    Some(match code {
        KeyCode::KeyA => "a",
        KeyCode::KeyC => "c",
        KeyCode::KeyV => "v",
        KeyCode::KeyX => "x",
        KeyCode::KeyY => "y",
        KeyCode::KeyZ => "z",
        _ => return None,
    })
}
