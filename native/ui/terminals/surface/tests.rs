//! Use GPUI's in-memory clipboard and the actual key interceptor on either host.
use super::*;
use gpui::{Modifiers, PlatformInfo, PlatformTarget, TestAppContext, VisualTestContext};

fn terminal(
    cx: &mut TestAppContext,
    os: OperatingSystem,
) -> (
    VisualTestContext,
    session::Session,
    async_channel::Receiver<Vec<u8>>,
    Size<Pixels>,
) {
    cx.set_platform_info(PlatformInfo {
        os,
        target: PlatformTarget::Native,
    });
    cx.update(gpui::init);
    let (session, writes) = session::Session::fixture();
    let style = TerminalStyle::new("Consolas", px(14.));
    let window = cx.add_window(|w, cx| View::new(session.clone(), style, w, cx));
    let view = window.root(cx).unwrap();
    let cx = VisualTestContext::from_window(window.into(), cx);
    cx.run_until_parked();
    let cell = view.read_with(&cx, |v, _| v.cell);
    (cx, session, writes, cell)
}

#[gpui::test]
fn windows_clipboard_and_interrupt(cx: &mut TestAppContext) {
    let (mut cx, session, writes, cell) = terminal(cx, OperatingSystem::Windows);
    let pos = |x: f32| point(cell.width * x, cell.height * 0.5);
    session.with_grid(|g| g.feed("草稿.txt\x1b[?2004h".as_bytes()));
    let drag = |cx: &mut VisualTestContext, modifiers| {
        cx.simulate_mouse_down(pos(7.6), MouseButton::Left, modifiers);
        cx.simulate_mouse_move(pos(0.3), MouseButton::Left, modifiers);
        cx.simulate_mouse_up(pos(0.3), MouseButton::Left, modifiers);
    };
    drag(&mut cx, Modifiers::default());
    cx.simulate_keystrokes("ctrl-c");
    assert!(writes.is_empty());
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().unwrap().text())
            .as_deref(),
        Some("草稿.txt")
    );
    cx.simulate_keystrokes("ctrl-c ctrl-v");
    assert_eq!(writes.try_recv().unwrap(), b"\x03");
    assert_eq!(
        writes.try_recv().unwrap(),
        "\x1b[200~草稿.txt\x1b[201~".as_bytes()
    );
    assert!(writes.is_empty());

    // A copy-only chord without a selection must never interrupt the shell.
    cx.simulate_keystrokes("ctrl-shift-c");
    assert!(writes.is_empty());

    session.with_grid(|g| g.feed(b"\x1b[?1000h\x1b[?1006h\x1b[?2004l"));
    drag(&mut cx, Modifiers::default());
    assert_eq!(writes.try_recv().unwrap(), b"\x1b[<0;8;1M");
    assert_eq!(writes.try_recv().unwrap(), b"\x1b[<0;1;1m");
    cx.update(|_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string("old".into())));
    drag(
        &mut cx,
        Modifiers {
            shift: true,
            ..Default::default()
        },
    );
    cx.simulate_keystrokes("ctrl-shift-c ctrl-shift-v");
    assert_eq!(writes.try_recv().unwrap(), "草稿.txt".as_bytes());
    assert!(writes.is_empty());
}

#[gpui::test]
fn mac_copy_paste_and_ctrl_c(cx: &mut TestAppContext) {
    let (mut cx, session, writes, cell) = terminal(cx, OperatingSystem::Mac);
    session.with_grid(|g| g.feed("first\r\n草稿".as_bytes()));
    let start = point(cell.width * 1.5, cell.height * 0.5);
    let end = point(cell.width * 3.5, cell.height * 1.5);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    cx.simulate_keystrokes("cmd-c ctrl-c cmd-v");
    assert_eq!(writes.try_recv().unwrap(), b"\x03");
    assert_eq!(writes.try_recv().unwrap(), "irst\r草稿".as_bytes());
    assert!(writes.is_empty());
}
