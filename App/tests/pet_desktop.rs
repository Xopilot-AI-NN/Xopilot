#![cfg(all(target_os = "linux", feature = "desktop"))]

#[path = "../app/shared/pet_desktop.rs"]
mod pet_desktop;

use gtk::{gdk, glib, prelude::*};
use pet_desktop::{
    Animation, DesktopPet, Pixbuf, Placement, Unavailable,
};
use std::time::Duration;

#[test]
fn desktop_pet_requires_initialized_gtk_thread() {
    assert_eq!(
        pet_desktop::available(),
        Err(Unavailable::GtkThreadRequired)
    );
}

// Run with --ignored --nocapture. Set XOPILOT_PET_REQUIRE_OVERLAY=1 to
// require a mapped surface, and XOPILOT_PET_MONITOR to select a GDK index.
#[test]
#[ignore = "requires a live GTK session; optionally gtk-layer-shell"]
fn desktop_pet_session() {
    gtk::init().unwrap();
    let display = gdk::Display::default().unwrap();
    let index = std::env::var("XOPILOT_PET_MONITOR")
        .map_or(0, |s| s.parse().unwrap());
    let monitor = display.monitor(index).unwrap();
    let red = Pixbuf::new(
        gtk::gdk_pixbuf::Colorspace::Rgb,
        true,
        8,
        24,
        24,
    )
    .unwrap();
    let green = red.copy().unwrap();
    red.fill(0xff3333ff);
    green.fill(0x33ff33ff);
    let png = red.save_to_bufferv("png", &[]).unwrap();
    let red = pet_desktop::png_frame(&png).unwrap();
    let result = DesktopPet::start_animated(
        &monitor,
        Placement::default(),
        Animation {
            idle: vec![],
            walk: vec![red.clone(), green],
            sleep: vec![],
        },
        |ev| {
            eprintln!("{ev:?}");
        },
    );
    let mut pet = match result {
        Ok(pet) => pet,
        Err(reason) => {
            eprintln!(
                "Desktop pet unavailable: {reason:?}"
            );
            assert_eq!(
                pet_desktop::available(),
                Err(reason)
            );
            assert!(
                gtk::Window::list_toplevels().is_empty()
            );
            assert!(
                std::env::var_os(
                    "XOPILOT_PET_REQUIRE_OVERLAY"
                )
                .is_none()
            );
            return;
        }
    };
    assert_eq!(pet_desktop::available(), Ok(()));
    iterate_for(Duration::from_secs(5));
    assert!(pet.is_running());
    let windows = gtk::Window::list_toplevels();
    assert_eq!(windows.len(), 1);
    assert!(windows[0].is_mapped());
    let surface = windows[0].window().unwrap();
    assert_eq!(
        display.monitor_at_window(&surface).as_ref(),
        Some(&monitor)
    );
    pet.set_frame(red);
    iterate_for(Duration::from_millis(100));
    pet.set_frames(Vec::new());
    iterate_for(Duration::from_millis(100));
    pet.stop();
    pet.stop();
    assert!(!pet.is_running());
    assert!(gtk::Window::list_toplevels().is_empty());
    let mut manual = DesktopPet::start(
        &monitor,
        Placement::default(),
        Vec::new(),
        |_| {},
    )
    .unwrap();
    manual.stop();
}

fn iterate_for(duration: Duration) {
    let main_loop = glib::MainLoop::new(None, false);
    glib::timeout_add_local_once(duration, {
        let main_loop = main_loop.clone();
        move || main_loop.quit()
    });
    main_loop.run();
}
