#![cfg(all(target_os = "linux", feature = "desktop"))]

use base64::{Engine as _, prelude::BASE64_STANDARD};
use gtk::{glib, prelude::*};
use std::{
    thread,
    time::{Duration, Instant},
};
use webkit2gtk::{WebView, WebViewExt};

#[test]
#[ignore = "requires a visible Linux GTK/WebKit window"]
fn pet_webkit_motion_and_input() {
    gtk::init().expect("GTK session");
    let view = WebView::new();
    let window =
        gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Xopilot — pet smoke test");
    window.set_default_size(700, 500);
    window.add(&view);
    window.show_all();

    let atlas = BASE64_STANDARD.encode(include_bytes!(
        "../app/shared/pet_builtin.svg"
    ));
    let page = format!(
        r#"<!doctype html><meta charset="utf-8">
<style>
{css}
body {{ margin: 0; }}
.layout {{ position: relative; margin: 10px; }}
.chat-body {{ height: 390px; }}
</style>
<div class="layout"><main class="main">
    <div class="chat-body"></div>
    <div class="xopilot-pet-layer" data-atlas='{{"columns":6,"width":56,"height":56,"walk":[8,[0,1]],"idle":[4,[2,2,2,2,3]],"sleep":[2,[4,5]]}}'>
        <button class="xopilot-pet-sprite" style="width:56px;height:56px">
            <span style="background-image:url('data:image/svg+xml;base64,{atlas}');background-size:336px 56px"></span>
        </button>
    </div>
</main></div>
<script>{motion}</script>
<script>{checks}</script>"#,
        css = include_str!("../app/shared/pet.css"),
        motion =
            include_str!("../app/shared/pet_motion.js"),
        checks = CHECKS,
    );
    view.load_html(&page, None);

    let context = glib::MainContext::default();
    let deadline = Instant::now() + Duration::from_secs(18);
    let result = loop {
        while context.pending() && Instant::now() < deadline
        {
            context.iteration(false);
        }
        if let Some(title) = view.title()
            && (title == "PASS"
                || title.starts_with("FAIL:"))
        {
            break title.to_string();
        }
        if Instant::now() >= deadline {
            break "FAIL: WebKit did not finish in time"
                .to_owned();
        }
        thread::sleep(Duration::from_millis(10));
    };
    window.close();
    assert_eq!(result, "PASS");
}

// Сценарий выполняется в WebKit, где работают DOM и код движения питомца.
const CHECKS: &str = r#"
(async () => {
    const assert = (value, message) => { if (!value) throw Error(message); };
    const layer = document.querySelector('.xopilot-pet-layer');
    const sprite = layer.querySelector('button');
    const body = document.querySelector('.chat-body');
    const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));
    const until = async (predicate, message) => {
        const deadline = performance.now() + 12000;
        while (!predicate() && performance.now() < deadline) await sleep(40);
        assert(predicate(), `${message}; state=${sprite.dataset.state}, visibility=${document.visibilityState}`);
    };
    const spriteHit = () => {
        const rect = sprite.getBoundingClientRect();
        return sprite.contains(document.elementFromPoint(rect.x + 10, rect.y + 10));
    };
    mountPet(layer);
    await until(() => !document.hidden && spriteHit(), 'sprite must be visible and clickable');
    const rect = layer.getBoundingClientRect();
    assert(document.elementFromPoint(rect.x + 2, rect.y + 2) === body, 'empty overlay intercepts input');
    const img = new Image();
    img.src = getComputedStyle(sprite.firstElementChild).backgroundImage.slice(5, -2);
    await img.decode();
    assert(img.naturalWidth === 288, 'built-in atlas failed to decode');
    await until(() => sprite.dataset.state === 'sleep', 'pet did not fall asleep');
    sprite.click();
    assert(sprite.dataset.state === 'walk', 'accessible click did not wake the pet');
    layer.hidden = true;
    const position = sprite.style.transform;
    await sleep(150);
    assert(!spriteHit() && position === sprite.style.transform, 'hidden sprite should pause and not receive input');
    layer.hidden = false;
    await until(spriteHit, 'shown sprite cannot receive input');
    body.style.height = '180px';
    await until(() => sprite.getBoundingClientRect().bottom <= body.getBoundingClientRect().bottom,
        'sprite escaped the resized chat');
    layer.remove();
    document.title = 'PASS';
})().catch(error => { document.title = 'FAIL: ' + error.message; });
"#;
