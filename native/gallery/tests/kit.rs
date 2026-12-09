//! What the kit's controls do, beyond how they look: `FlowText` keeps its
//! words and its link inside its own bounds, `Tabs` moves the keyboard
//! focus with the open tab, and `InlineNotice` is a live region. Driven on
//! the gallery's headless platform in the bundled fonts (`KitProbe` in
//! `ui/gallery.slint`), with real key events, and read through the
//! element tree. Each test runs on its own thread, so each has its own
//! Slint platform.

use i_slint_backend_testing::{AccessibleLiveness, AccessibleRole, ElementHandle, ElementRoot};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::rc::Rc;

use scribe_native_gallery::KitProbe;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::platform::{Key, WindowEvent};
use slint::{ModelRc, SharedString, VecModel};

/// `FlowText`'s top in the probe (`y` there).
const FLOW_Y: f32 = 10.0;
/// Its default line box (`Theme.text-small` times `Theme.line-height`; the
/// probe's `flow-line`, checked in `set_flow`).
const LINE: f32 = 12.5 * 1.45;

const KEEP: &str = "Save each dictation so you can search it in History.";
const PARAKEET: &str =
    "Not used by Parakeet. Kept for Whisper models. Replacements work with every model.";
const LINK_NAME: &str = "More about Keep history";

/// A box: x, y, width, height.
type Box = (f32, f32, f32, f32);

thread_local! {
    static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

/// The probe, showing; this thread's `settle` draws its window.
fn kit_probe() -> (KitProbe, Rc<MinimalSoftwareWindow>) {
    let (ui, window) = scribe_native_gallery::kit_probe().unwrap();
    WINDOW.with(|w| *w.borrow_mut() = Some(window.clone()));
    (ui, window)
}

/// Runs what is due and draws, as the event loop does after a change.
fn settle() {
    WINDOW.with(|w| scribe_native_gallery::settle(w.borrow().as_ref().expect("a probe")));
}

fn set_flow(ui: &KitProbe, text: &str, words: &[&str], link: &str, label: &str, strong: i32) {
    assert!((ui.get_flow_line() - LINE).abs() < 0.001);
    let words: Vec<SharedString> = words.iter().map(|w| SharedString::from(*w)).collect();
    ui.set_flow_text(text.into());
    ui.set_flow_words(ModelRc::new(VecModel::from(words)));
    ui.set_flow_link(link.into());
    ui.set_flow_link_label(label.into());
    ui.set_flow_strong(strong);
    settle();
}

fn split(text: &str) -> Vec<&str> {
    text.split(' ').collect()
}

fn bounds(e: &ElementHandle) -> Box {
    let p = e.absolute_position();
    let s = e.size();
    (p.x, p.y, s.width, s.height)
}

/// The words laid out one by one, in order (none when the paragraph is
/// drawn as one text). Element names and types exist only in a build with
/// debug assertions (`build.rs` keeps Slint's debug info there), so these
/// tests run under `cargo test`, not `cargo test --release`.
fn word_boxes(ui: &KitProbe) -> Vec<Box> {
    let flow = ElementHandle::find_by_element_id(ui, "FlowText::flow")
        .next()
        .expect(
            "FlowText's flexbox by its name: Slint keeps element names only in a build with \
             debug assertions (gallery/build.rs), so run these tests without --release",
        );
    flow.query_descendants()
        .match_type_name("Label")
        .find_all()
        .iter()
        .filter(|e| e.id().as_deref() != Some("LinkButton::label"))
        .map(bounds)
        .collect()
}

fn link_button(ui: &KitProbe, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::Button))
}

/// Every word laid out and the link lie inside the component, on a whole
/// line from its top; returns how many lines they take.
fn assert_inside(ui: &KitProbe, width: f32) -> usize {
    let height = ui.get_flow_height();
    let mut lines = 0;
    let mut boxes: Vec<(String, Box)> = word_boxes(ui)
        .into_iter()
        .enumerate()
        .map(|(i, b)| (format!("word {i}"), b))
        .collect();
    if let Some(link) = link_button(ui, LINK_NAME).or_else(|| link_button(ui, "Change model")) {
        boxes.push(("the link".into(), bounds(&link)));
    }
    for (what, (_, y, _, h)) in boxes {
        let top = y - FLOW_Y;
        assert!(
            top >= -0.5 && top + h.min(LINE) <= height + 1.0,
            "at {width} px, {what} is drawn at {top} px in a paragraph {height} px tall"
        );
        lines = lines.max(((top + 1.0) / LINE).floor() as usize + 1);
    }
    lines
}

/// A description that wraps with its link after the last word on the
/// second line: the link is drawn on that line, inside the paragraph.
/// (Before the fix the flexbox gave each word the height of `Label`'s
/// hidden measuring text, eight times the size, and the second line went
/// about 117 px down.)
#[test]
fn flow_text_keeps_a_wrapped_link_inside_its_bounds() {
    let (ui, _window) = kit_probe();
    set_flow(&ui, KEEP, &split(KEEP), "More", LINK_NAME, 0);
    // 220 px: two lines, "More" after "History." on the second.
    ui.set_flow_width(220.0);
    settle();
    assert_eq!(ui.get_flow_height(), 2.0 * LINE, "two lines at 220 px");
    let words = word_boxes(&ui);
    assert_eq!(words.len(), 10, "laid out word by word");
    let (hx, hy, hw, _) = words[9];
    let (lx, ly, _, lh) = bounds(&link_button(&ui, LINK_NAME).expect("the link"));
    assert!(
        (hy - (FLOW_Y + LINE)).abs() <= 1.0,
        "History. is on the second line: {hy}"
    );
    assert!(
        (ly - (FLOW_Y + LINE)).abs() <= 1.0,
        "the link is on the second line: at {ly}, the line at {}",
        FLOW_Y + LINE
    );
    assert!(lx > hx + hw, "the link follows the last word");
    assert!(
        ly + lh.min(LINE) <= FLOW_Y + ui.get_flow_height() + 1.0,
        "the link is inside the paragraph"
    );
    // And at every width from a word or two a line to one line.
    let mut width = 90.0;
    while width <= 420.0 {
        ui.set_flow_width(width);
        settle();
        assert_inside(&ui, width);
        width += 3.0;
    }
}

/// When the paragraph is measured taller than the lines the flexbox makes
/// (here the text is longer than the words given), the lines keep to the
/// top, one line box each, instead of spreading over the height.
#[test]
fn flow_text_keeps_fewer_lines_at_the_top() {
    let (ui, _window) = kit_probe();
    // The text of three lines with the link on the third, the words of two.
    let text = format!("{KEEP} Each one stays on this computer.");
    set_flow(&ui, &text, &split(KEEP), "More", LINK_NAME, 0);
    ui.set_flow_width(220.0);
    settle();
    let height = ui.get_flow_height();
    assert_eq!(height, 3.0 * LINE, "the text takes three lines");
    let words = word_boxes(&ui);
    assert_eq!(words.len(), 10, "laid out word by word");
    for (i, (_, y, _, _)) in words.iter().enumerate() {
        let line = if i < 6 { 0.0 } else { 1.0 };
        assert!(
            (y - FLOW_Y - line * LINE).abs() <= 1.0,
            "word {i} on line {line} from the top: {}",
            y - FLOW_Y
        );
    }
    let (_, ly, _, _) = bounds(&link_button(&ui, LINK_NAME).unwrap());
    assert!(
        (ly - FLOW_Y - LINE).abs() <= 1.0,
        "the link follows them on the second line: {}",
        ly - FLOW_Y
    );
}

/// `strong-words`: the first words are drawn bold (wider than the same
/// word at 400), the rest are not; bold words lay out word by word even on
/// one line with no link; and the paragraph is as tall as the lines the
/// bold words make, at every width.
#[test]
fn flow_text_draws_strong_words_bold() {
    let (ui, _window) = kit_probe();
    ui.set_flow_width(300.0);
    set_flow(
        &ui,
        PARAKEET,
        &split(PARAKEET),
        "Change model",
        "Change model",
        3,
    );
    let three = word_boxes(&ui);
    set_flow(
        &ui,
        PARAKEET,
        &split(PARAKEET),
        "Change model",
        "Change model",
        4,
    );
    let four = word_boxes(&ui);
    assert_eq!((three.len(), four.len()), (13, 13), "laid out word by word");
    assert!(
        four[3].2 > three[3].2 + 1.0,
        "Parakeet. is bold as a strong word: {} px wide, {} px at 400",
        four[3].2,
        three[3].2
    );
    assert!((four[0].2 - three[0].2).abs() < 0.01, "Not is bold in both");
    assert!(
        (four[6].2 - three[6].2).abs() < 0.01,
        "Whisper stays at 400"
    );

    // One line, no link: still word by word, bold first.
    set_flow(
        &ui,
        "Not used by Parakeet.",
        &split("Not used by Parakeet."),
        "",
        "",
        2,
    );
    ui.set_flow_width(400.0);
    settle();
    assert_eq!(ui.get_flow_height(), LINE);
    let bold = word_boxes(&ui);
    set_flow(
        &ui,
        "Not used by Parakeet.",
        &split("Not used by Parakeet."),
        "",
        "",
        1,
    );
    let plain = word_boxes(&ui);
    assert_eq!((bold.len(), plain.len()), (4, 4));
    assert!(
        bold[1].2 > plain[1].2 + 0.5,
        "used is bold: {} px, {} px at 400",
        bold[1].2,
        plain[1].2
    );

    // Every word and the link inside, and no empty line, at every width.
    set_flow(
        &ui,
        PARAKEET,
        &split(PARAKEET),
        "Change model",
        "Change model",
        4,
    );
    let mut width = 110.0;
    while width <= 600.0 {
        ui.set_flow_width(width);
        settle();
        let lines = assert_inside(&ui, width);
        let height = ui.get_flow_height();
        assert!(
            (height - lines as f32 * LINE).abs() < 0.5,
            "at {width} px the words take {lines} lines and the paragraph is {height} px"
        );
        width += 5.0;
    }
}

/// The link carries its own accessible name ("More about Keep history"),
/// on one line (the text in one piece) and after a wrapped line (word by
/// word), and still opens from a screen reader.
#[test]
fn flow_text_names_its_link() {
    let (ui, _window) = kit_probe();
    set_flow(&ui, KEEP, &split(KEEP), "More", LINK_NAME, 0);
    for (width, chained) in [(600.0, false), (220.0, true)] {
        ui.set_flow_width(width);
        settle();
        assert_eq!(
            !word_boxes(&ui).is_empty(),
            chained,
            "word by word at {width} px"
        );
        let link =
            link_button(&ui, LINK_NAME).unwrap_or_else(|| panic!("the link's name at {width} px"));
        assert!(
            link_button(&ui, "More").is_none(),
            "no link named by its bare text at {width} px"
        );
        let before = ui.get_link_clicks();
        link.invoke_accessible_default_action();
        settle();
        assert_eq!(
            ui.get_link_clicks(),
            before + 1,
            "the link opens at {width} px"
        );
    }
}

/// An error notice is an assertive live region and the others polite, so
/// a notice that appears (a refused save) is read out.
#[test]
fn inline_notice_is_a_live_region() {
    let (ui, _window) = kit_probe();
    ui.set_notice_shown(true);
    settle();
    let live = |label: &str| {
        ElementHandle::find_by_accessible_label(&ui, label)
            .find(|e| e.accessible_role() == Some(AccessibleRole::Text))
            .unwrap_or_else(|| panic!("the notice \"{label}\""))
            .accessible_live_region()
    };
    assert_eq!(
        live("Could not save the setting."),
        Some(AccessibleLiveness::Assertive)
    );
    assert_eq!(live("Loading models"), Some(AccessibleLiveness::Polite));
}

/// A description that fits on one line (the text in one piece, the link
/// placed after it): the link is found by its accessible name and is a Tab
/// stop that Enter opens, as on a wrapped description.
#[test]
fn flow_text_one_line_link_takes_tab_and_is_found() {
    let (ui, window) = kit_probe();
    set_flow(&ui, KEEP, &split(KEEP), "More", LINK_NAME, 0);
    ui.set_flow_width(600.0);
    settle();
    assert_eq!(ui.get_flow_height(), LINE, "one line at 600 px");
    assert!(
        word_boxes(&ui).is_empty(),
        "drawn as one text, not word by word"
    );
    let link = link_button(&ui, LINK_NAME).expect("the one-line link by its accessible name");
    let (lx, ly, lw, lh) = bounds(&link);
    assert!(lw > 0.0 && lh > 0.0, "the link has a size: {lw} x {lh}");
    assert!(
        ly >= FLOW_Y - 1.0 && ly + lh.min(LINE) <= FLOW_Y + LINE + 1.0 && lx + lw <= 10.0 + 600.0,
        "the link is inside the line: {lx}, {ly}, {lw} x {lh}"
    );
    // The link is the probe's first Tab stop.
    press(&window, Key::Tab);
    press(&window, Key::Return);
    assert_eq!(
        ui.get_link_clicks(),
        1,
        "Tab reaches the one-line link and Enter opens it"
    );
}

/// The same in a `SettingRow`, as pages use it: one line and wrapped.
#[test]
fn setting_row_link_takes_tab_and_is_found() {
    let (ui, window) = kit_probe();
    set_flow(&ui, KEEP, &split(KEEP), "More", LINK_NAME, 0);
    ui.set_row_shown(true);
    for (width, clicks) in [(600.0, 1), (250.0, 2)] {
        ui.set_flow_width(width);
        settle();
        let link = link_button(&ui, LINK_NAME)
            .unwrap_or_else(|| panic!("the row's link by its name at {width} px"));
        let (_, _, lw, lh) = bounds(&link);
        assert!(lw > 0.0 && lh > 0.0, "the link has a size at {width} px");
        // The row's link is the first stop (at 250 px the one-line link
        // that had the focus is gone, so Tab starts again).
        press(&window, Key::Tab);
        press(&window, Key::Return);
        assert_eq!(
            ui.get_row_more_clicks(),
            clicks,
            "Tab reaches the row's link and Enter opens it at {width} px"
        );
    }
}

fn press(window: &MinimalSoftwareWindow, text: impl Into<SharedString>) {
    let text = text.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    settle();
}

/// Shift+Tab as Windows sends it: Shift held, then Tab (never
/// `Key::Backtab`).
fn shift_tab(window: &MinimalSoftwareWindow) {
    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Shift.into(),
    });
    press(window, Key::Tab);
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Shift.into(),
    });
    settle();
}

/// Tab from nothing to "Before", then to the open tab.
fn into_tabs(window: &MinimalSoftwareWindow) {
    press(window, Key::Tab);
    press(window, Key::Tab);
}

/// Right moves the open tab and the focus with it: Tab then leaves the bar
/// for the stop after it (before the fix it stopped on the open tab, the
/// focus having stayed on the old one).
#[test]
fn tabs_right_then_tab_lands_after_the_bar() {
    let (ui, window) = kit_probe();
    into_tabs(&window);
    press(&window, Key::RightArrow);
    assert_eq!(ui.get_tab_current(), 1);
    press(&window, Key::Tab);
    press(&window, " ");
    assert_eq!(
        ui.get_after_clicks(),
        1,
        "Tab after Right reaches \"After\""
    );
    assert_eq!(ui.get_tab_current(), 1, "the open tab stays");
}

/// Left, then Shift+Tab: the stop before the bar.
#[test]
fn tabs_left_then_shift_tab_lands_before_the_bar() {
    let (ui, window) = kit_probe();
    ui.set_tab_current(1);
    settle();
    into_tabs(&window);
    press(&window, Key::LeftArrow);
    assert_eq!(ui.get_tab_current(), 0);
    shift_tab(&window);
    press(&window, " ");
    assert_eq!(
        ui.get_before_clicks(),
        1,
        "Shift+Tab after Left reaches \"Before\""
    );
    assert_eq!(ui.get_tab_current(), 0, "the open tab stays");
}

/// After each arrow the focused tab is the open one: Enter there keeps it
/// open (before the fix Enter reopened the tab the focus was left on).
#[test]
fn tabs_focus_follows_each_arrow() {
    let (ui, window) = kit_probe();
    into_tabs(&window);
    let steps = [
        (Key::RightArrow, 1),
        (Key::RightArrow, 2),
        (Key::RightArrow, 0),
        (Key::LeftArrow, 2),
        (Key::LeftArrow, 1),
    ];
    for (key, open) in steps {
        press(&window, key);
        assert_eq!(ui.get_tab_current(), open, "the arrow opens tab {open}");
        press(&window, Key::Return);
        assert_eq!(
            ui.get_tab_current(),
            open,
            "Enter on the focused tab keeps tab {open} open"
        );
    }
    assert_eq!(ui.get_before_clicks() + ui.get_after_clicks(), 0);
}

/// A description that wraps to several lines, as Models' "Keep the speech
/// model loaded".
const KEEP_LOADED: &str = "Keeps the speech model in memory between dictations, so each one starts at once. It uses more memory while Scribe runs.";

/// Whether walking every element of the tree (not the search by name)
/// meets a button named `label`. (One item can be met more than once, at
/// each level of the components it is the root of.)
fn walk_finds_button(ui: &KitProbe, label: &str) -> bool {
    ui.root_element()
        .visit_descendants(|e| {
            if e.accessible_role() == Some(AccessibleRole::Button)
                && e.accessible_label().as_deref() == Some(label)
            {
                std::ops::ControlFlow::Break(())
            } else {
                std::ops::ControlFlow::Continue(())
            }
        })
        .is_some()
}

/// A row whose description wraps to several lines: its link is in the
/// element tree, by name and by walking every element, and Tab reaches it.
#[test]
fn setting_row_multi_line_link_is_in_the_tree() {
    let (ui, window) = kit_probe();
    set_flow(&ui, KEEP_LOADED, &split(KEEP_LOADED), "More", LINK_NAME, 0);
    ui.set_row_shown(true);
    ui.set_flow_width(300.0);
    settle();
    // The bare paragraph beside the row has the same text at the same width.
    let lines = ui.get_flow_height() / ui.get_flow_line();
    assert!(
        lines >= 2.9,
        "the description takes three lines or more: {lines}"
    );
    assert!(
        link_button(&ui, LINK_NAME).is_some(),
        "the multi-line row's link by its name"
    );
    assert!(
        walk_finds_button(&ui, LINK_NAME),
        "the multi-line row's link, walking every element"
    );
    press(&window, Key::Tab);
    press(&window, Key::Return);
    assert_eq!(
        ui.get_row_more_clicks(),
        1,
        "Tab reaches the multi-line row's link and Enter opens it"
    );
}

/// The same on Slint's testing backend with its stand-in font metrics, the
/// platform the shell's page tests (`native/tests`) run on.
#[test]
fn setting_row_multi_line_link_is_in_the_tree_on_the_testing_backend() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = KitProbe::new().unwrap();
    ui.show().unwrap();
    let words: Vec<SharedString> = split(KEEP_LOADED)
        .into_iter()
        .map(SharedString::from)
        .collect();
    ui.set_flow_text(KEEP_LOADED.into());
    ui.set_flow_words(ModelRc::new(VecModel::from(words)));
    ui.set_flow_link("More".into());
    ui.set_flow_link_label(LINK_NAME.into());
    ui.set_row_shown(true);
    for width in [600.0, 400.0, 300.0, 200.0] {
        ui.set_flow_width(width);
        slint::platform::update_timers_and_animations();
        println!(
            "{width} px: {} lines",
            ui.get_flow_height() / ui.get_flow_line()
        );
        assert!(
            walk_finds_button(&ui, LINK_NAME),
            "the row's link at {width} px, walking every element"
        );
        assert!(
            link_button(&ui, LINK_NAME).is_some(),
            "the row's link by its name at {width} px"
        );
    }
}
