//! The Timeline's model onto Slint (`ui/pages/timeline.slint`, through its
//! `TimelineData` global) and the page's controls back to the controller.
//! Runs on the interface thread; the controller's changes arrive from its
//! engine threads and are drawn through the event loop.

use std::time::Duration;

use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

use super::fixtures::{FixtureTimeline, Scene, now_named};
use super::model::{
    Editing, Kind, Main, Mark, MenuItem, MenuOf, Row, Tag, TimelineModel, clock_short,
    conversation_of, day_text, local,
};
use super::{LOOK_AGAIN, TimelineController, engine::Side};
use crate::on_screen::NoticeKind;
use crate::pages::history::model::Tab;
use crate::pages::history::show::{date, day};
use crate::question_window::card_answer;
use crate::ui::{
    CardAnswer, ScribeWindow, TimelineData, TimelineKind, TimelineMain, TimelineMark,
    TimelineMenuItem, TimelineRow, TimelineSaid, TimelineSide, TimelineTag, TimelineWarning,
};

/// How long a list takes to have its new rows, before one of them can be
/// asked to come into view.
const ROWS_ARE_THERE: Duration = Duration::from_millis(30);

fn mark(mark: Mark) -> TimelineMark {
    match mark {
        Mark::None => TimelineMark::None,
        Mark::Listening => TimelineMark::Listening,
        Mark::Paused => TimelineMark::Paused,
        Mark::Away => TimelineMark::Away,
        Mark::Answer => TimelineMark::Answer,
        Mark::Problem => TimelineMark::Problem,
        Mark::Recording => TimelineMark::Recording,
    }
}

fn row(row: Row) -> TimelineRow {
    TimelineRow {
        id: row.id.into(),
        kind: match row.kind {
            Kind::Conversation => TimelineKind::Conversation,
            Kind::Phrase => TimelineKind::Phrase,
            Kind::More => TimelineKind::More,
            Kind::Dictation => TimelineKind::Dictation,
            Kind::Gap => TimelineKind::Gap,
            Kind::Found => TimelineKind::Found,
            Kind::Missing => TimelineKind::Missing,
            Kind::End => TimelineKind::End,
        },
        inside: row.inside,
        last: row.last,
        time: row.time.into(),
        text: row.text.into(),
        duration: row.duration.into(),
        badge: row.badge.into(),
        mark: mark(row.mark),
        tag: match row.tag {
            Tag::Dictation => TimelineTag::Dictation,
            Tag::Note => TimelineTag::Note,
            Tag::Audio => TimelineTag::Audio,
        },
        on: row.on,
        faint: row.faint,
        has_sound: row.has_sound,
        playing: row.playing,
        can_edit: row.can_edit,
        side: match row.side {
            None => TimelineSide::None,
            Some(Side::Me) => TimelineSide::Me,
            Some(Side::Them) => TimelineSide::Them,
        },
        call: row.call,
        live: row.live,
    }
}

/// Brings the list to `rows`. Rows before and after what changed keep their
/// elements, and with them the focus: a phrase that arrives while somebody
/// reads takes nothing away.
fn sync(list: &ModelRc<TimelineRow>, rows: Vec<TimelineRow>) -> Option<ModelRc<TimelineRow>> {
    let Some(model) = list.as_any().downcast_ref::<VecModel<TimelineRow>>() else {
        return Some(ModelRc::new(VecModel::from(rows)));
    };
    let old: Vec<SharedString> = model.iter().map(|row| row.id).collect();
    let first = rows
        .iter()
        .zip(&old)
        .take_while(|(new, old)| new.id == **old)
        .count();
    let last = rows[first..]
        .iter()
        .rev()
        .zip(old[first..].iter().rev())
        .take_while(|(new, old)| new.id == **old)
        .count();
    if first + last == 0 {
        model.set_vec(rows);
        return None;
    }
    for _ in first..old.len() - last {
        model.remove(first);
    }
    let after = rows.len() - last;
    for (at, row) in rows.into_iter().enumerate() {
        if (first..after).contains(&at) {
            model.insert(at, row);
        } else if model.row_data(at).as_ref() != Some(&row) {
            model.set_row_data(at, row);
        }
    }
    None
}

/// A list that is drawn anew when anything in it changed.
fn anew<T: Clone + PartialEq + 'static>(list: &ModelRc<T>, rows: Vec<T>) -> Option<ModelRc<T>> {
    let same = list.row_count() == rows.len() && list.iter().eq(rows.iter().cloned());
    (!same).then(|| ModelRc::new(VecModel::from(rows)))
}

fn menu_rows(items: Vec<MenuItem>) -> Vec<TimelineMenuItem> {
    let mut headed = false;
    items
        .into_iter()
        .map(|item| {
            let heading = item.choice.is_none();
            headed = heading || (headed && !item.rule);
            TimelineMenuItem {
                text: item.text.into(),
                note: item.note.into(),
                heading,
                indent: headed && !heading,
                rule: item.rule,
                danger: item.danger,
            }
        })
        .collect()
}

fn text(value: Option<&str>) -> SharedString {
    value.unwrap_or_default().into()
}

/// Draws `model`.
pub fn show(ui: &ScribeWindow, model: &TimelineModel) {
    let data = ui.global::<TimelineData>();
    let header = model.header();
    data.set_mark(mark(header.mark));
    data.set_status(header.text.into());
    data.set_main(match header.main {
        Main::None => TimelineMain::None,
        Main::Pause => TimelineMain::Pause,
        Main::Resume => TimelineMain::Resume,
        Main::TurnOn => TimelineMain::TurnOn,
        Main::SetUp => TimelineMain::SetUp,
        Main::TryAgain => TimelineMain::TryAgain,
        Main::StopRecording => TimelineMain::StopRecording,
    });
    data.set_behind(model.behind_text().into());
    data.set_key(model.key_text().into());
    data.set_can_delete_last(model.now.can_read);
    let question = model.question();
    let question = question.as_ref();
    data.set_question_words(text(question.map(|question| question.words.as_str())));
    let choices = question.map_or(&[][..], |question| &question.answers);
    let answers: Vec<CardAnswer> = choices.iter().map(card_answer).collect();
    data.set_question_explained(choices.iter().any(|choice| !choice.does.is_empty()));
    if let Some(answers) = anew(&data.get_question_answers(), answers) {
        data.set_question_answers(answers);
    }
    data.set_question_tip(text(question.map(|question| question.tip)));
    data.set_question_failed(model.answer_failed().into());
    data.set_question(text(question.map(|question| question.title.as_str())));
    show_recording(&data, model);

    data.set_day_text(day_text(model.day, model.today()).into());
    let shown = day(Some(model.day));
    if data.get_day() != shown {
        data.set_day(shown);
    }
    data.set_today(day(Some(model.today())));
    data.set_is_today(model.is_today());
    // What is typed keeps its spaces.
    if data.get_query().trim() != model.query {
        data.set_query(model.query.as_str().into());
    }

    data.set_error(text(model.error.as_deref()));
    data.set_empty(text(model.empty_text().as_deref()));
    data.set_empty_help(text(model.empty_help()));
    data.set_list_label(model.list_label().into());
    let rows = model.rows().into_iter().map(row).collect();
    if let Some(list) = sync(&data.get_rows(), rows) {
        data.set_rows(list);
    }
    data.set_cut(model.cut_text().into());
    data.set_ticked(model.ticked_text().into());

    if let Some(menu) = model.menu {
        data.set_menu_label(match menu {
            MenuOf::Pause => "More ways to pause".into(),
            MenuOf::Conversation(_) => "More for this conversation".into(),
            MenuOf::Ticked => "More for the selected phrases".into(),
        });
        if let Some(items) = anew(&data.get_menu(), menu_rows(model.menu_items())) {
            data.set_menu(items);
        }
    }
    data.set_menu_open(model.menu.is_some());

    let edit = model.edit.as_ref();
    let words = edit.map_or("", |edit| edit.text.as_str());
    if data.get_edit_text() != words {
        data.set_edit_text(words.into());
    }
    data.set_edit_heard(text(edit.and_then(|edit| edit.heard.as_deref())));
    data.set_edit_busy(edit.is_some_and(|edit| edit.busy));
    data.set_edit_error(text(edit.and_then(|edit| edit.error.as_deref())));
    if let Some(edit) = edit {
        data.set_edit_is_title(matches!(edit.what, Editing::Title(_)));
    }
    data.set_edit_open(edit.is_some());

    show_last(&data, model);
}

/// What is being saved of the call that is recorded, and what the user should
/// know about it.
fn show_recording(data: &TimelineData<'_>, model: &TimelineModel) {
    let recording = model.recording();
    data.set_recording_saves(text(recording.map(|recording| recording.saves.as_str())));
    data.set_recording_stops(
        recording.is_some_and(|recording| model.stopping == Some(recording.id)),
    );
    let notices = recording.map_or(&[][..], |recording| &recording.notices);
    let warnings = notices
        .iter()
        .map(|notice| TimelineWarning {
            title: notice.title.as_str().into(),
            words: notice.words.as_str().into(),
            // The other ones only put the card on the screen away.
            button: match notice.kind {
                NoticeKind::StillOnTheCall => notice.button.into(),
                _ => SharedString::new(),
            },
        })
        .collect();
    if let Some(warnings) = anew(&data.get_recording_warnings(), warnings) {
        data.set_recording_warnings(warnings);
    }
}

/// "Delete the last 10 minutes?"
fn show_last(data: &TimelineData<'_>, model: &TimelineModel) {
    let last = model.last.as_ref();
    let said = last
        .and_then(|last| last.said.as_deref())
        .unwrap_or_default()
        .iter()
        .map(|said| TimelineSaid {
            time: clock_short(local(said.at.to_utc(), model.zone)).into(),
            text: said.text.as_str().into(),
        })
        .collect();
    if let Some(list) = anew(&data.get_last_said(), said) {
        data.set_last_said(list);
    }
    data.set_last_text(model.last_text().into());
    data.set_last_nothing(model.no_delete());
    // Until the range was read the question can't say what goes; when that
    // failed it says so, and Delete still deletes.
    data.set_last_ready(last.is_some_and(|last| last.said.is_some() || last.error.is_some()));
    data.set_last_shown(last.is_some_and(|last| last.open));
    data.set_last_dictations(last.map_or(0, |last| last.dictations() as i32));
    data.set_last_in_history(last.is_some_and(|last| last.in_history));
    data.set_last_busy(last.is_some_and(|last| last.busy));
    data.set_last_error(text(last.and_then(|last| last.error.as_deref())));
    data.set_last_open(last.is_some());
}

/// The page closed: nothing of what was said stays behind in the window.
pub fn clear(ui: &ScribeWindow) {
    let data = ui.global::<TimelineData>();
    data.set_rows(ModelRc::default());
    data.set_menu(ModelRc::default());
    data.set_query("".into());
    data.set_reveal("".into());
    show(ui, &TimelineModel::default());
}

/// Draws the controller's model, and brings the row that was asked for into
/// view once it is there.
pub fn show_page(ui: &ScribeWindow, controller: &TimelineController) {
    show(ui, &controller.model());
    ui.global::<TimelineData>()
        .set_recording_time(controller.recorded_for().into());
    let Some(row) = controller.take_reveal() else {
        return;
    };
    ui.global::<TimelineData>().set_reveal("".into());
    let weak = ui.as_weak();
    Timer::single_shot(ROWS_ARE_THERE, move || {
        if let Some(ui) = weak.upgrade() {
            ui.global::<TimelineData>().set_reveal(row.into());
        }
    });
}

/// A proof run's request for the page (`timeline <request>` in the window's
/// request file), on its fixture engine:
///
/// - `scene off|quiet|day|long|call|call-later|call-over`: what is on the
///   Timeline;
/// - `now <state>`: how listening is doing ([`now_named`]);
/// - `asks-when-away on|off`: whether Scribe asks "Are you still here?";
/// - `say <words>`: somebody says something now;
/// - `pass <seconds>`: the clock goes on;
/// - `hold on|off`: the engine takes long;
/// - `fail <message>`: the engine's next command fails;
/// - `too-late on|off`: whether a delete can't be undone any more;
/// - `sent-to <name>`: part of what is deleted next went there.
///
/// `timeline ask-last` is the window's own: the question as the key asks it
/// (`MainWindow::ask_delete_last_minutes`).
pub fn proof_request(fixture: &FixtureTimeline, page: Option<&TimelineController>, words: &[&str]) {
    match words {
        ["scene", name] => match Scene::named(name) {
            Some(scene) => fixture.set_scene(scene),
            None => log::warn!("Proof run: no Timeline scene {name}"),
        },
        ["now", name] => match now_named(name) {
            Some(now) => fixture.set_now(now),
            None => log::warn!("Proof run: no such state of listening: {name}"),
        },
        ["asks-when-away", on] => fixture.set_asks_when_away(*on == "on"),
        ["say", said @ ..] => fixture.say(&said.join(" ")),
        ["pass", seconds] => fixture.pass(seconds.parse().unwrap_or(0)),
        ["hold", on] => fixture.hold_calls(*on == "on"),
        ["fail", message @ ..] => fixture.fail_next(&message.join(" ")),
        ["too-late", on] => fixture.set_too_late(*on == "on"),
        ["sent-to", name @ ..] => fixture.sent_to(&name.join(" ")),
        _ => log::warn!("Proof run: no such Timeline request: {}", words.join(" ")),
    }
    if let Some(page) = page {
        page.refresh();
    }
}

/// Wires the open page to `controller`: what it shows follows the model, and
/// its controls reach the controller. `in_history` opens History on a tab.
/// The page looks for news while the timer that comes back is kept.
#[must_use = "the page looks for news only while its timer is kept"]
pub fn bind(
    ui: &ScribeWindow,
    controller: &TimelineController,
    in_history: impl Fn(Tab) + 'static,
    set_up: impl Fn() + 'static,
) -> Timer {
    let data = ui.global::<TimelineData>();
    data.set_rows(ModelRc::new(VecModel::default()));
    data.set_reveal("".into());
    show_page(ui, controller);
    let weak_ui = ui.as_weak();
    let weak = controller.downgrade();
    controller.on_change(move || {
        let weak = weak.clone();
        let _ = weak_ui.upgrade_in_event_loop(move |ui| {
            if let Some(controller) = weak.upgrade() {
                show_page(&ui, &controller);
            }
        });
    });

    // A callback without a value, straight to the controller.
    let act = |run: fn(&TimelineController)| {
        let weak = controller.downgrade();
        move || {
            if let Some(controller) = weak.upgrade() {
                run(&controller);
            }
        }
    };
    data.on_pause(act(TimelineController::pause));
    data.on_resume(act(TimelineController::resume));
    data.on_set_up(set_up);
    data.on_stop_recording(act(TimelineController::stop_recording));
    data.on_still_on_the_call(act(TimelineController::still_on_the_call));
    // The page's own timer, which is there only while a call is recorded.
    let (weak, weak_ui) = (controller.downgrade(), ui.as_weak());
    data.on_count(move || {
        if let (Some(controller), Some(ui)) = (weak.upgrade(), weak_ui.upgrade()) {
            ui.global::<TimelineData>()
                .set_recording_time(controller.recorded_for().into());
        }
    });
    data.on_pause_menu(act(|page| page.open_menu(MenuOf::Pause)));
    data.on_ticked_menu(act(|page| page.open_menu(MenuOf::Ticked)));
    data.on_close_menu(act(TimelineController::close_menu));
    data.on_earlier(act(TimelineController::earlier));
    data.on_later(act(TimelineController::later));
    data.on_go_to_today(act(TimelineController::go_to_today));
    data.on_retry(act(TimelineController::retry));
    data.on_note_ticked(act(TimelineController::note_ticked));
    data.on_copy_ticked(act(TimelineController::copy_ticked));
    data.on_delete_ticked(act(TimelineController::delete_ticked));
    data.on_save_edit(act(TimelineController::save_edit));
    data.on_restore_edit(act(TimelineController::restore));
    data.on_close_edit(act(TimelineController::close_edit));
    data.on_ask_delete_last(act(TimelineController::ask_last_minutes_now));
    data.on_delete_last(act(TimelineController::delete_last_minutes));
    data.on_keep_last(act(TimelineController::keep_last_minutes));

    // One with a row's id or with words.
    let with = |run: fn(&TimelineController, &str)| {
        let weak = controller.downgrade();
        move |value: SharedString| {
            if let Some(controller) = weak.upgrade() {
                run(&controller, &value);
            }
        }
    };
    data.on_search(with(TimelineController::search));
    data.on_toggle(with(TimelineController::toggle_open));
    data.on_tick(with(TimelineController::tick));
    data.on_play(with(TimelineController::play));
    data.on_edit(with(TimelineController::edit));
    data.on_open_found(with(TimelineController::open_found));
    data.on_edit_typed(with(TimelineController::type_text));
    data.on_row_menu(with(|page, row| {
        if let Some(id) = conversation_of(row) {
            page.open_menu(MenuOf::Conversation(id));
        }
    }));

    let on = |run: fn(&TimelineController, bool)| {
        let weak = controller.downgrade();
        move |on: bool| {
            if let Some(controller) = weak.upgrade() {
                run(&controller, on);
            }
        }
    };
    data.on_show_said(on(TimelineController::show_what_was_heard));
    data.on_also_in_history(on(TimelineController::also_in_history));

    let weak = controller.downgrade();
    data.on_go_to(move |chosen| {
        if let (Some(controller), Some(day)) = (weak.upgrade(), date(&chosen)) {
            controller.go_to(day);
        }
    });
    let weak = controller.downgrade();
    data.on_answer(move |index| {
        if let (Some(controller), Ok(index)) = (weak.upgrade(), usize::try_from(index)) {
            controller.answer(index);
        }
    });
    let weak = controller.downgrade();
    data.on_choose(move |index| {
        if let (Some(controller), Ok(index)) = (weak.upgrade(), usize::try_from(index)) {
            controller.choose(index);
        }
    });
    let weak = controller.downgrade();
    data.on_in_history(move |row| {
        if let Some(tab) = weak.upgrade().and_then(|page| page.history_tab(&row)) {
            in_history(tab);
        }
    });

    let news = Timer::default();
    news.start(
        TimerMode::Repeated,
        LOOK_AGAIN,
        act(TimelineController::refresh),
    );
    news
}
