//! Recorded calls: two sides that overlap in time, one conversation. That
//! nothing of a deleted one is left in any file, and a crash in the middle of
//! deleting one, are in src/erase_tests.rs.

mod common;

use chrono::TimeDelta;
use common::{at, utc, Room};
use scribe_ambient_store::*;
use Side::{Me, Them};

fn line(side: Side, text: &str) -> (Side, String) {
    (side, text.to_string())
}

/// A call from 09:00 to 09:10 in which both sides talk at the same time.
fn small_call(room: &mut Room) -> (Uuid, [PhraseId; 4]) {
    let call = room.call("09:00");
    let ids = [
        room.tell(call, Them, "09:00:05", 20, "hello there"),
        room.tell(call, Me, "09:00:10", 5, "hi"),
        room.tell(call, Them, "09:04", 30, "about the turnips"),
        room.tell(call, Me, "09:04:20", 30, "which turnips"),
    ];
    let ended = room.store.end_call(call, utc("09:10"), CallEnd::Stopped);
    assert!(ended.unwrap());
    (call, ids)
}

// ---- Reading ----

#[test]
fn a_page_has_all_it_shows_of_a_call() {
    let mut room = Room::new();
    let call = room.call("09:00");
    room.store.set_captures(call, Captures::App).unwrap();
    // Told out of order, as two recorders and a queue do.
    room.tell(call, Me, "09:00:10", 5, "hi");
    room.tell(call, Them, "09:00:05", 20, "hello there");
    room.store
        .add_call_gap(call, Them, Reason::Unplugged, at("09:01"), None)
        .unwrap();
    room.store
        .add_call_gap(
            call,
            Them,
            Reason::Unplugged,
            at("09:01"),
            Some(utc("09:02")),
        )
        .unwrap();

    let lasting = room.store.call(call).unwrap().unwrap();
    assert_eq!((lasting.ended_at, lasting.ended_by), (None, None));
    let ended = room.store.end_call(call, utc("09:10"), CallEnd::AppClosed);
    assert!(ended.unwrap());

    let whole = room.store.whole_call(call).unwrap().unwrap();
    let conversation = whole.conversation.unwrap();
    assert_eq!(
        whole.call,
        Call {
            uuid: call,
            app_key: "C:/Apps/Chatter.exe".into(),
            app_name: "Chatter".into(),
            agreed_at: at("08:59:58"),
            started_at: at("09:00"),
            ended_at: Some(at("09:10")),
            ended_by: Some(CallEnd::AppClosed),
            captures: Some(Captures::App),
            conversation: Some(conversation.id),
        }
    );
    assert_eq!(conversation.started_at, at("09:00:05"));
    assert_eq!(conversation.ended_at, at("09:00:25"));
    assert_eq!(
        room.lines(call),
        [line(Them, "hello there"), line(Me, "hi")]
    );
    assert!(whole
        .phrases
        .iter()
        .all(|line| line.phrase.source == Source::Call));
    let [gap] = &whole.gaps[..] else { panic!() };
    assert_eq!((gap.side, gap.gap.reason), (Them, Some(Reason::Unplugged)));
    assert_eq!(gap.gap.started_at, at("09:01"));
    assert_eq!(gap.gap.ended_at, Some(at("09:02")));

    assert_eq!(
        room.store.call_of(conversation.id).unwrap(),
        Some(whole.call)
    );
    let first = whole.phrases[0].phrase.id;
    assert_eq!(room.store.side_of(first).unwrap(), Some((call, Them)));
    let said = room.say("10:00", "in the room");
    assert_eq!(room.store.side_of(said).unwrap(), None);
    let talk = room.get(said).conversation.unwrap();
    assert_eq!(room.store.call_of(talk).unwrap(), None);
    // Ending it again changes nothing.
    assert!(!room
        .store
        .end_call(call, utc("09:05"), CallEnd::Quit)
        .unwrap());
    let again = room.store.call(call).unwrap().unwrap();
    assert_eq!(again.ended_by, Some(CallEnd::AppClosed));
}

#[test]
fn once_everything_was_captured_the_call_says_so() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let captures = |room: &Room| room.store.call(call).unwrap().unwrap().captures;
    assert_eq!(captures(&room), None);
    for (told, shown) in [
        (Captures::App, Captures::App),
        (Captures::Everything, Captures::Everything),
        (Captures::App, Captures::Everything),
    ] {
        room.store.set_captures(call, told).unwrap();
        assert_eq!(captures(&room), Some(shown));
    }
}

#[test]
fn a_day_has_both_sides_in_the_order_they_began() {
    let mut room = Room::new();
    let (call, _) = small_call(&mut room);
    let texts = ["hello there", "hi", "about the turnips", "which turnips"];
    assert_eq!(room.texts(), texts);
    assert_eq!(room.talks(), [texts.to_vec()]);
    // Search has the newest first, whichever side it is.
    assert_eq!(room.find("turnips"), ["which turnips", "about the turnips"]);
    let recent = room.store.recent_conversation().unwrap().unwrap();
    let whole = room.store.call(call).unwrap().unwrap();
    assert_eq!(whole.conversation, Some(recent.id));
}

#[test]
fn a_call_over_midnight_is_in_both_days() {
    let mut room = Room::new();
    let call = room.call("23:55");
    room.tell(call, Them, "23:59:50", 30, "late");
    let phrase = room.call_phrase(call, Me, at("23:59") + TimeDelta::minutes(6), 10);
    let added = room.store.add_call_phrase(call, Me, &phrase).unwrap();
    let Added::Kept(early) = added else { panic!() };
    let midnight = utc("00:00") + TimeDelta::days(1);
    let end = midnight + TimeDelta::minutes(20);
    let _ = room.store.end_call(call, end, CallEnd::Stopped).unwrap();

    let days = [
        (utc("00:00"), midnight),
        (midnight, midnight + TimeDelta::days(1)),
    ];
    for (from, to) in days {
        let day = room.store.read(from, to).unwrap();
        assert_eq!((day.phrases.len(), day.conversations.len()), (1, 1));
        let calls = room.store.calls(from, to).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].conversation, Some(day.conversations[0].id));
    }
    let next = room.store.read(days[1].0, days[1].1).unwrap();
    assert_eq!(next.phrases[0].id, early);
    let later = midnight + TimeDelta::days(1);
    let calls = room.store.calls(later, later + TimeDelta::days(1)).unwrap();
    assert_eq!(calls, []);
}

#[test]
fn what_one_side_missed_is_no_time_without_listening() {
    let mut room = Room::new();
    let call = room.call("09:00");
    for side in Side::BOTH {
        room.store
            .add_call_gap(call, side, Reason::Muted, at("09:01"), None)
            .unwrap();
    }
    assert_eq!(room.day().stretches, []);
    assert_eq!(room.store.open_stretches().unwrap(), []);
    // The same minute without listening in the room is a stretch of its own.
    room.store
        .add_stretch(
            StretchKind::Gap,
            Some(Reason::Muted),
            at("09:01"),
            utc("09:05"),
        )
        .unwrap();
    assert_eq!(room.day().stretches.len(), 1);

    room.store
        .add_call_gap(call, Me, Reason::Muted, at("09:01"), Some(utc("09:02")))
        .unwrap();
    room.tell(call, Me, "09:03", 5, "hello");
    let gaps = |room: &Room| {
        let whole = room.store.whole_call(call).unwrap().unwrap();
        let gaps = whole.gaps.into_iter();
        gaps.map(|gap| (gap.side, gap.gap.ended_at))
            .collect::<Vec<_>>()
    };
    assert_eq!(gaps(&room), [(Me, Some(at("09:02"))), (Them, None)]);

    // The end of the call ends what is still missing, and takes away or cuts
    // what reaches over it.
    let _ = room.store.end_call(call, utc("09:04"), CallEnd::Stopped);
    room.store
        .add_call_gap(call, Me, Reason::Muted, at("09:03:30"), Some(utc("09:09")))
        .unwrap();
    room.store
        .add_call_gap(call, Me, Reason::Muted, at("09:06"), Some(utc("09:09")))
        .unwrap();
    let end = Some(at("09:04"));
    assert_eq!(
        gaps(&room),
        [(Me, Some(at("09:02"))), (Them, end), (Me, end)]
    );
    assert_eq!(room.day().stretches.len(), 1);
}

#[test]
fn a_note_of_a_call_says_who_said_it() {
    let mut room = Room::new();
    let (_, ids) = small_call(&mut room);
    let said = room.say("09:20", "in the room");
    let items: Vec<Item> = ids.into_iter().chain([said]).map(Item::Phrase).collect();
    let note = room.store.note_text(&items).unwrap();
    assert_eq!(
        note.text,
        "Them: hello there\nMe: hi\nThem: about the turnips\nMe: which turnips\nin the room"
    );
}

// ---- One conversation ----

#[test]
fn a_call_is_one_conversation_through_quiet_and_hours() {
    let mut room = Room::new();
    let call = room.call("09:00");
    // Never five minutes of quiet for four hours, then half an hour of it.
    let mut minutes = Vec::new();
    for minute in (0..240).step_by(4) {
        minutes.push(format!("{:02}:{:02}", 9 + minute / 60, minute % 60));
    }
    minutes.push("13:30".into());
    for (n, time) in minutes.iter().enumerate() {
        room.tell(call, Side::BOTH[n % 2], time, 10, &format!("line {n}"));
    }
    assert_eq!(room.day().conversations.len(), 1);
    let ended = room.store.end_call(call, utc("13:31"), CallEnd::Stopped);
    assert!(ended.unwrap());
    let [talk] = &room.day().conversations[..] else {
        panic!()
    };
    assert_eq!(talk.started_at, at("09:00"));
    assert_eq!(talk.ended_at, at("13:30:10"));
    // Nor when a line in the middle turns out to be nothing.
    let quiet = room.call_phrase(call, Me, at("13:20"), 10);
    let added = room.store.add_call_phrase(call, Me, &quiet).unwrap();
    let Added::Kept(id) = added else { panic!() };
    room.store.finish_phrase(id, &Outcome::NoText).unwrap();
    assert_eq!(room.day().conversations.len(), 1);
}

#[test]
fn talk_in_the_room_never_joins_a_call() {
    let mut room = Room::new();
    let before = room.say("08:58", "before");
    let (call, ids) = small_call(&mut room);
    // Said at once after it, and in the middle of it by a clock that was off.
    let after = room.say("09:04:51", "after");
    let inside = room.say("09:02", "inside");
    let of = |room: &Room, id| room.get(id).conversation.unwrap();
    let whole = room.store.call(call).unwrap().unwrap();
    for id in ids {
        assert_eq!(Some(of(&room, id)), whole.conversation);
    }
    // The room's own talk goes on around the call.
    for id in [after, inside] {
        assert_eq!(of(&room, id), of(&room, before));
    }
    assert_eq!(room.day().conversations.len(), 2);

    // A phrase of the call that arrives last goes to the call.
    let late = room.tell(call, Them, "09:03", 5, "late");
    assert_eq!(Some(of(&room, late)), whole.conversation);
    let shown = room.store.conversation(of(&room, before)).unwrap().unwrap();
    assert_eq!(shown.ended_at, at("09:05:01"));
}

#[test]
fn two_calls_in_a_row_are_two_conversations() {
    let mut room = Room::new();
    let one = room.call("09:00");
    room.tell(one, Me, "09:00", 10, "one");
    let _ = room.store.end_call(one, utc("09:00:10"), CallEnd::Stopped);
    let two = room.call("09:00:11");
    room.tell(two, Me, "09:00:12", 10, "two");
    assert_eq!(room.talks(), [vec!["one"], vec!["two"]]);
}

#[test]
fn a_call_is_neither_split_nor_joined_by_hand() {
    let mut room = Room::new();
    let before = room.say("08:30", "before");
    let (_, ids) = small_call(&mut room);
    let after = room.say("09:40", "after");
    assert!(matches!(room.store.split_at(ids[2]), Err(Error::IsACall)));
    let [before, call, after] =
        [before, ids[0], after].map(|id| room.get(id).conversation.unwrap());
    for (one, other) in [(before, call), (call, after)] {
        assert!(matches!(room.store.join(one, other), Err(Error::IsACall)));
    }
    // The room's own can still be, with the call between them.
    room.store.join(before, after).unwrap();
    assert_eq!(room.day().conversations.len(), 2);
    // A title is the user's, as anywhere.
    room.store
        .set_title(call, "Turnips", TitleBy::Hand)
        .unwrap();
    let shown = room.store.conversation(call).unwrap().unwrap();
    assert_eq!(shown.title.as_deref(), Some("Turnips"));
}

#[test]
fn a_sound_before_the_first_words_is_in_the_call_too() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let mut cough = room.call_phrase(call, Them, at("09:00:01"), 2);
    cough.arrives = Arrival::Faint;
    let added = room.store.add_call_phrase(call, Them, &cough).unwrap();
    let Added::Kept(cough) = added else { panic!() };
    assert_eq!(room.get(cough).conversation, None);
    assert_eq!(room.day().conversations, []);
    let hi = room.tell(call, Me, "09:00:10", 5, "hi");
    let talk = room.get(hi).conversation;
    assert_eq!(room.get(cough).conversation, talk);
    assert_eq!(room.day().conversations[0].started_at, at("09:00:10"));
    // And one after it at once, however long after.
    let mut sigh = room.call_phrase(call, Them, at("09:50"), 2);
    sigh.arrives = Arrival::Faint;
    let added = room.store.add_call_phrase(call, Them, &sigh).unwrap();
    let Added::Kept(sigh) = added else { panic!() };
    assert_eq!(room.get(sigh).conversation, talk);
}

// ---- The queue, and dictations ----

#[test]
fn the_queue_takes_both_sides_as_it_takes_others() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let times = [
        (Some(Them), "09:01"),
        (None, "09:00:30"),
        (Some(Me), "09:00:50"),
    ];
    for (side, time) in times {
        match side {
            Some(side) => {
                let phrase = room.call_phrase(call, side, at(time), 20);
                room.store.add_call_phrase(call, side, &phrase).unwrap();
            }
            None => {
                room.hear(time, Arrival::Pending);
            }
        }
    }
    let behind = room.store.behind(utc("09:05")).unwrap().unwrap();
    assert_eq!(behind.phrases, 3);
    let mut order = Vec::new();
    while let Some(next) = room.store.next_pending().unwrap() {
        order.push(next.started_at);
        let text = Outcome::Text("words".into());
        assert!(room.store.finish_phrase(next.id, &text).unwrap());
    }
    assert_eq!(order, ["09:00:30", "09:00:50", "09:01"].map(at));
}

#[test]
fn a_dictation_takes_only_your_own_side() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let mine = room.tell(call, Me, "09:01", 10, "buy leeks");
    let theirs = room.tell(call, Them, "09:01", 10, "anyway");
    // An app that opens the microphone holds nothing of an agreed call.
    let said = room.say("09:01:05", "in the room");
    assert_eq!(room.store.hold_since(utc("09:00")).unwrap(), [said]);

    room.store.hold(&[mine, theirs]).unwrap();
    assert_eq!(room.lines(call), [line(Them, "anyway")]);
    let mut late = room.call_phrase(call, Them, at("09:01:12"), 5);
    late.arrives = Arrival::Held;
    let added = room.store.add_call_phrase(call, Them, &late).unwrap();
    let Added::Kept(late) = added else { panic!() };
    assert_eq!(room.get(late).state, State::Pending);

    let id = room.dictate("h1", "09:01", "09:01:10", "Buy leeks.", &[mine, theirs]);
    let whole = room.store.whole_call(call).unwrap().unwrap();
    let left: Vec<PhraseId> = whole.phrases.iter().map(|line| line.phrase.id).collect();
    assert_eq!(left, [theirs, late]);
    assert_eq!(room.day().dictations[0].id, id);
    assert_eq!(room.day().dictations[0].audio.len(), 1);
}

#[test]
fn a_canceled_dictation_gives_your_side_back_to_the_call() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let mine = room.tell(call, Me, "09:01", 10, "wait");
    room.tell(call, Them, "09:20", 10, "anyway");
    room.store.hold(&[mine]).unwrap();
    room.store.release(&[mine]).unwrap();
    let text = Outcome::Text("wait".into());
    room.store.finish_phrase(mine, &text).unwrap();
    assert_eq!(room.talks(), [["wait", "anyway"]]);
    assert_eq!(room.lines(call)[0], line(Me, "wait"));
}

// ---- Beginning and ending ----

#[test]
fn a_call_needs_a_yes_from_before_it() {
    let mut room = Room::new();
    let new = |agreed| NewCall {
        uuid: Uuid::new_v4(),
        app_key: "chatter",
        app_name: "Chatter",
        agreed_at: utc(agreed),
        started_at: at("09:00"),
    };
    let late = room.store.begin_call(&new("09:00:01"));
    assert!(matches!(late, Err(Error::BadTimes)));
    let call = new("09:00");
    room.store.begin_call(&call).unwrap();
    // Told twice, it is one.
    room.store.begin_call(&call).unwrap();
    assert_eq!(room.store.calls_to_recover().unwrap().len(), 1);
    // And nothing is stored of a call nobody wrote down.
    let nobodys = Uuid::new_v4();
    let phrase = room.call_phrase(nobodys, Me, at("09:00"), 5);
    let added = room.store.add_call_phrase(nobodys, Me, &phrase);
    assert!(matches!(added, Err(Error::NotFound)));
    let ended = room.store.end_call(nobodys, utc("09:00"), CallEnd::Stopped);
    assert!(matches!(ended, Err(Error::NotFound)));
}

#[test]
fn a_file_belongs_to_one_side_of_one_call() {
    let mut room = Room::new();
    let (call, other) = (room.call("09:00"), room.call("09:00"));
    let theirs = room.call_phrase(call, Them, at("09:01"), 5);
    let rooms = room.phrase(at("09:01"), 5, Arrival::Pending);
    let refused = [
        room.store.add_call_phrase(call, Me, &theirs),
        room.store.add_call_phrase(other, Them, &theirs),
        room.store.add_phrase(&theirs),
        room.store.add_call_phrase(call, Me, &rooms),
    ];
    for added in refused {
        assert!(matches!(added, Err(Error::BadAudioPath(_))));
    }
    let added = room.store.add_call_phrase(call, Them, &theirs).unwrap();
    assert!(matches!(added, Added::Kept(_)));
}

#[test]
fn what_was_said_after_the_end_is_erased_on_both_sides() {
    let mut room = Room::new();
    let call = room.call("09:00");
    room.tell(call, Me, "09:01", 10, "bye");
    room.tell(call, Them, "09:02:56", 10, "across, mostly after");
    room.tell(call, Me, "09:02:54", 10, "across, mostly before");
    let after = [
        room.tell(call, Me, "09:03:10", 10, "rutabaga"),
        room.tell(call, Them, "09:04", 10, "to somebody else"),
    ];
    let files = after.map(|id| room.get(id).audio.unwrap());
    // The app had let go of the microphone when the minute began.
    let end = utc("09:03");
    assert!(room.store.end_call(call, end, CallEnd::AppLetGo).unwrap());
    assert_eq!(
        room.lines(call),
        [line(Me, "bye"), line(Me, "across, mostly before")]
    );
    assert!(!room.on_disk("rutabaga"));
    assert!(files.iter().all(|file| !room.path(file).exists()));
    let talk = &room.day().conversations[0];
    assert_eq!(talk.ended_at, at("09:03:04"));

    // One that arrives now is asked the same.
    for (time, kept) in [("09:02", true), ("09:03:20", false)] {
        let late = room.call_phrase(call, Them, at(time), 10);
        let added = room.store.add_call_phrase(call, Them, &late).unwrap();
        assert_eq!(matches!(added, Added::Kept(_)), kept, "{time}");
        assert_eq!(room.path(&late.audio.unwrap()).exists(), kept, "{time}");
    }
    // The room has nothing to do with it.
    room.say("09:03:30", "still here");
    assert_eq!(room.find("still"), ["still here"]);
}

#[test]
fn a_call_in_which_nobody_spoke_is_not_kept() {
    let mut room = Room::new();
    let call = room.call("09:00");
    room.store
        .add_call_gap(call, Me, Reason::Muted, at("09:00"), None)
        .unwrap();
    std::fs::create_dir_all(room.path(&call_folder(call, Me))).unwrap();
    let ended = room.store.end_call(call, utc("09:05"), CallEnd::Stopped);
    assert!(ended.unwrap());
    assert_eq!(room.store.call(call).unwrap(), None);
    assert!(!room.path(&format!("calls/{call}")).exists());
    assert!(!room.on_disk("Chatter"));
    // It is gone for good, also for whoever has not heard of it.
    let late = room.call_phrase(call, Me, at("09:01"), 5);
    let added = room.store.add_call_phrase(call, Me, &late).unwrap();
    assert_eq!(added, Added::Deleted);
    assert!(!room.path(&late.audio.unwrap()).exists());
    room.store.set_captures(call, Captures::App).unwrap();
    let gap = room
        .store
        .add_call_gap(call, Me, Reason::Muted, at("09:00"), None);
    gap.unwrap();
    let ended = room.store.end_call(call, utc("09:05"), CallEnd::Stopped);
    assert!(!ended.unwrap());
}

// ---- Deleting ----

#[test]
fn a_whole_call_goes_at_once_and_undo_brings_all_of_it_back() {
    let mut room = Room::new();
    room.say("08:59", "in the room");
    let (call, ids) = small_call(&mut room);
    room.store
        .add_call_gap(
            call,
            Them,
            Reason::Unplugged,
            at("09:06"),
            Some(utc("09:07")),
        )
        .unwrap();
    let talk = room.get(ids[0]).conversation.unwrap();
    room.store
        .set_title(talk, "Turnips", TitleBy::Hand)
        .unwrap();
    let (day, whole) = (room.day(), room.store.whole_call(call).unwrap());

    let what = What::Call(call);
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert_eq!(deletion.phrases, 4);
    assert_eq!(room.texts(), ["in the room"]);
    assert_eq!(room.day().conversations.len(), 1);
    assert!(room.find("turnips").is_empty());
    assert_eq!(room.store.whole_call(call).unwrap(), None);
    assert_eq!(room.store.call_of(talk).unwrap(), None);
    let calls = room.store.calls(utc("00:00"), utc("23:00")).unwrap();
    assert_eq!(calls, []);
    // Only once.
    assert_eq!(room.store.delete(what, utc("10:00")).unwrap(), None);

    // A cough and a line that were still under way come back with it.
    let mut cough = room.call_phrase(call, Them, at("09:08"), 2);
    cough.arrives = Arrival::Faint;
    let late = room.call_phrase(call, Me, at("09:07"), 5);
    for (side, phrase) in [(Them, &cough), (Me, &late)] {
        let added = room.store.add_call_phrase(call, side, phrase).unwrap();
        assert!(matches!(added, Added::Kept(_)));
    }
    assert_eq!(room.day().phrases.len(), 1);
    assert!(room.store.undo(deletion.id).unwrap());
    let back = room.store.whole_call(call).unwrap().unwrap();
    assert_eq!(back.phrases.len(), 6);
    assert!(back
        .phrases
        .iter()
        .all(|line| line.phrase.conversation == Some(talk)));
    let late = [back.phrases[4].phrase.id, back.phrases[5].phrase.id];
    let deletion = room.delete(&late.map(Item::Phrase));
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert_eq!(room.day(), day);
    assert_eq!(room.store.whole_call(call).unwrap(), whole);
}

#[test]
fn erasing_a_call_leaves_nothing_of_it() {
    let mut room = Room::new();
    room.say("08:59", "in the room");
    let (call, _) = small_call(&mut room);
    let stray = room.path(&format!("calls/{call}/them/audio/2026-12-28/half.part"));
    std::fs::write(stray, "turnips").unwrap();
    assert!(room.on_disk("turnips") && room.on_disk("Chatter"));
    let what = What::Call(call);
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert!(room.store.erase(deletion.id).unwrap().finished);
    for words in ["turnips", "hello there", "Chatter"] {
        assert!(!room.on_disk(words), "{words}");
    }
    assert!(!room.path(&format!("calls/{call}")).exists());
    assert!(room.path("calls").exists());
    assert!(!room.store.undo(deletion.id).unwrap());
    assert_eq!(room.store.delete(what, utc("10:00")).unwrap(), None);
    assert_eq!(room.texts(), ["in the room"]);
    // What still comes of it goes the same way.
    let late = room.call_phrase(call, Them, at("09:05"), 5);
    let added = room.store.add_call_phrase(call, Them, &late).unwrap();
    assert_eq!(added, Added::Deleted);
    assert!(!room.path(&late.audio.unwrap()).exists());
}

#[test]
fn a_dictation_outlives_the_call_it_was_made_in() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let mine = room.tell(call, Me, "09:01", 10, "buy leeks");
    room.tell(call, Them, "09:01", 10, "anyway");
    room.store.hold(&[mine]).unwrap();
    room.dictate("h1", "09:01", "09:01:10", "Buy leeks.", &[mine]);
    let _ = room.store.end_call(call, utc("09:05"), CallEnd::Stopped);
    let what = What::Call(call);
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert_eq!(deletion.dictations, []);
    // Its sound is the call's, so it is out of reach at once.
    assert_eq!(room.day().dictations[0].audio, Vec::<String>::new());
    assert!(room.store.undo(deletion.id).unwrap());
    assert_eq!(room.day().dictations[0].audio.len(), 1);
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert!(room.store.erase(deletion.id).unwrap().finished);
    assert_eq!(room.day().dictations[0].text, "Buy leeks.");
    assert!(!room.path(&format!("calls/{call}")).exists());
}

#[test]
fn the_last_minutes_of_a_call_go_on_both_sides() {
    let mut room = Room::new();
    let call = room.call("09:00");
    room.tell(call, Me, "09:01", 10, "stays");
    room.tell(call, Them, "09:09:55", 10, "across the start");
    room.tell(call, Me, "09:12", 10, "mine");
    room.tell(call, Them, "09:12:05", 10, "theirs");
    let what = What::Range(utc("09:10"), utc("09:20"));
    let deletion = room.store.delete(what, utc("09:20")).unwrap().unwrap();
    assert_eq!(deletion.phrases, 3);
    assert_eq!(room.lines(call), [line(Me, "stays")]);
    // Still being said when it was pressed.
    let late = room.call_phrase(call, Them, at("09:19:55"), 20);
    let _ = room.store.add_call_phrase(call, Them, &late).unwrap();
    assert_eq!(room.lines(call).len(), 1);
    assert!(room.store.undo(deletion.id).unwrap());
    assert_eq!(room.day().phrases.len(), 5);

    let deletion = room.store.delete(what, utc("09:20")).unwrap().unwrap();
    assert!(room.store.erase(deletion.id).unwrap().finished);
    let later = room.call_phrase(call, Me, at("09:19:50"), 5);
    let added = room.store.add_call_phrase(call, Me, &later).unwrap();
    assert_eq!(added, Added::Deleted);
    // The call goes on.
    room.tell(call, Me, "09:21", 5, "and so");
    assert_eq!(room.lines(call), [line(Me, "stays"), line(Me, "and so")]);
}

#[test]
fn a_call_goes_with_the_last_that_was_said_on_it() {
    let mut room = Room::new();
    let (call, ids) = small_call(&mut room);
    let first = room.delete_range("08:59", "09:01");
    let second = room.delete(&[Item::Phrase(ids[2]), Item::Phrase(ids[3])]);
    // Nothing shows that there was one, but it can come back.
    assert_eq!(room.store.call(call).unwrap(), None);
    assert!(room.store.erase(first.id).unwrap().finished);
    assert!(room.store.undo(second.id).unwrap());
    assert_eq!(room.lines(call).len(), 2);
    let second = room.delete(&[Item::Phrase(ids[2]), Item::Phrase(ids[3])]);
    assert!(room.store.erase(second.id).unwrap().finished);
    assert!(!room.on_disk("Chatter"));
    assert!(!room.path(&format!("calls/{call}")).exists());
}

#[test]
fn deletions_that_overlap_on_a_call_undo_one_by_one() {
    let mut room = Room::new();
    let (call, ids) = small_call(&mut room);
    let before = room.day();
    let range = room.delete_range("09:00", "09:01");
    let item = room.delete(&[Item::Phrase(ids[2])]);
    let what = What::Call(call);
    let whole = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert_eq!(whole.phrases, 1);

    // The call still hides what the others give back.
    for id in [range.id, item.id] {
        assert!(room.store.undo(id).unwrap());
        assert_eq!(room.day().phrases, []);
    }
    assert!(room.store.undo(whole.id).unwrap());
    assert_eq!(room.day(), before);

    // The other way round: the call comes back without them.
    let range = room.delete_range("09:00", "09:01");
    let whole = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert!(room.store.undo(whole.id).unwrap());
    assert_eq!(room.lines(call).len(), 2);
    // And a call that is erased takes along what others hide.
    let whole = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    assert!(room.store.erase(whole.id).unwrap().finished);
    assert!(!room.on_disk("hello there"));
    assert!(room.store.undo(range.id).unwrap());
    assert_eq!(room.day(), Timeline::default());
}

#[test]
fn a_line_that_comes_back_joins_no_talk_in_the_room() {
    let mut room = Room::new();
    let (_, ids) = small_call(&mut room);
    room.say("09:05", "in the room");
    let before = room.day();
    let deletion = room.delete(&[Item::Phrase(ids[3])]);
    assert!(room.store.undo(deletion.id).unwrap());
    assert_eq!(room.day(), before);
    assert_eq!(before.conversations.len(), 2);
}

#[test]
fn a_sound_that_arrives_while_its_call_is_deleted_comes_back_to_it() {
    let mut room = Room::new();
    let (call, ids) = small_call(&mut room);
    let what = What::Call(call);
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    let mut cough = room.call_phrase(call, Them, at("09:08"), 2);
    cough.arrives = Arrival::Faint;
    let added = room.store.add_call_phrase(call, Them, &cough).unwrap();
    let Added::Kept(cough) = added else { panic!() };
    assert!(room.store.undo(deletion.id).unwrap());
    let talk = room.get(ids[0]).conversation;
    assert_eq!(room.get(cough).conversation, talk);
}

#[test]
fn a_call_may_end_while_it_is_being_deleted() {
    let mut room = Room::new();
    let call = room.call("09:00");
    room.tell(call, Me, "09:01", 10, "stays");
    room.tell(call, Me, "09:08", 10, "after the end");
    let what = What::Call(call);
    let deletion = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    let ended = room.store.end_call(call, utc("09:05"), CallEnd::Stopped);
    assert!(ended.unwrap());
    assert_eq!(room.store.call(call).unwrap(), None);
    assert!(room.store.undo(deletion.id).unwrap());
    assert_eq!(room.lines(call), [line(Me, "stays")]);
}

// ---- The Keep setting ----

#[test]
fn keeping_a_month_goes_for_calls_too() {
    let mut room = Room::new();
    let (call, _) = small_call(&mut room);
    let keep = Keep {
        text: KeepFor::Days(30),
        audio: KeepFor::Forever,
    };
    let days = |days| utc("12:00") + TimeDelta::days(days);
    assert!(room.store.keep(keep, days(29)).unwrap().finished);
    assert_eq!(room.lines(call).len(), 4);
    // What comes across the limit goes in part.
    let middle = utc("09:02") + TimeDelta::days(30);
    assert!(room.store.keep(keep, middle).unwrap().finished);
    assert_eq!(room.lines(call).len(), 2);
    assert!(room.store.keep(keep, days(30)).unwrap().finished);
    for words in ["turnips", "Chatter"] {
        assert!(!room.on_disk(words), "{words}");
    }
    assert!(!room.path(&format!("calls/{call}")).exists());
}

#[test]
fn with_audio_off_the_files_of_a_call_go_once_their_text_exists() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let done = room.tell(call, Them, "09:01", 10, "done");
    let waiting = room.call_phrase(call, Me, at("09:01"), 10);
    let added = room.store.add_call_phrase(call, Me, &waiting).unwrap();
    let Added::Kept(waiting) = added else {
        panic!()
    };
    let file = room.path(&room.get(done).audio.unwrap());
    let off = Keep {
        text: KeepFor::Forever,
        audio: KeepFor::Days(0),
    };
    assert!(room.store.keep(off, utc("09:05")).unwrap().finished);
    assert!(!file.exists());
    assert_eq!(room.get(done).audio, None);
    assert!(room.get(waiting).audio.is_some());
    // The text stays, and with it the call.
    let _ = room.store.end_call(call, utc("09:05"), CallEnd::Stopped);
    assert_eq!(room.lines(call), [line(Them, "done")]);
}

// ---- After a crash ----

#[test]
fn a_call_that_a_crash_cut_off_ends_with_the_last_thing_known_of_it() {
    let mut room = Room::new();
    let call = room.call("09:00");
    room.tell(call, Me, "09:01", 10, "hello");
    room.store
        .add_call_gap(call, Me, Reason::Unplugged, at("09:03"), None)
        .unwrap();
    let mut room = room.restart();
    let left = room.store.calls_to_recover().unwrap();
    assert_eq!((left.len(), left[0].uuid), (1, call));
    // What the audio side found in its folder.
    let found = room.call_phrase(call, Them, at("09:04"), 20);
    let added = room.store.add_call_phrase(call, Them, &found).unwrap();
    assert!(matches!(added, Added::Kept(_)));
    room.store.end_crashed_call(call).unwrap();
    let whole = room.store.whole_call(call).unwrap().unwrap();
    assert_eq!(whole.call.ended_by, Some(CallEnd::Crashed));
    assert_eq!(whole.call.ended_at, Some(at("09:04:20")));
    assert_eq!(whole.gaps[0].gap.ended_at, Some(at("09:04:20")));

    // A file that was held by another program is found at the next start:
    // the call went on for longer.
    let mut room = room.restart();
    let later = room.call_phrase(call, Me, at("09:06"), 10);
    let added = room.store.add_call_phrase(call, Me, &later).unwrap();
    assert!(matches!(added, Added::Kept(_)));
    room.store.end_crashed_call(call).unwrap();
    let whole = room.store.whole_call(call).unwrap().unwrap();
    assert_eq!(whole.call.ended_at, Some(at("09:06:10")));
    assert_eq!(whole.phrases.len(), 3);
    assert!(room.store.recover().unwrap().erased);
    assert_eq!(room.store.whole_call(call).unwrap(), Some(whole));
}

#[test]
fn a_crash_before_anybody_spoke_leaves_no_call() {
    let mut room = Room::new();
    let silent = room.call("09:00");
    // Of this one there is sound, but nobody can read it.
    let damaged = room.call("09:30");
    let broken = room.call_phrase(damaged, Me, at("09:31"), 5).audio.unwrap();
    let mut room = room.restart();
    for call in [silent, damaged] {
        room.store.end_crashed_call(call).unwrap();
    }
    assert!(room.store.recover().unwrap().erased);
    assert!(room.path(&broken).exists());
    // Not shown, but still asked for, should it be readable one day.
    assert_eq!(room.store.call(damaged).unwrap(), None);
    let left = room.store.calls_to_recover().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].uuid, damaged);
    // The Keep setting ends the waiting.
    let keep = Keep {
        text: KeepFor::Days(30),
        audio: KeepFor::Forever,
    };
    let later = utc("12:00") + TimeDelta::days(30);
    assert!(room.store.keep(keep, later).unwrap().finished);
    assert!(!room.path(&broken).exists() && !room.on_disk("Chatter"));
}

#[test]
fn only_calls_of_the_last_days_are_looked_at_again() {
    let mut room = Room::new();
    let mut calls = Vec::new();
    for days in [10, 2, 0] {
        let uuid = Uuid::new_v4();
        let started_at = at("09:00") - TimeDelta::days(days);
        room.store
            .begin_call(&NewCall {
                uuid,
                app_key: "chatter",
                app_name: "Chatter",
                agreed_at: started_at.to_utc(),
                started_at,
            })
            .unwrap();
        let phrase = room.call_phrase(uuid, Me, started_at, 10);
        room.store.add_call_phrase(uuid, Me, &phrase).unwrap();
        calls.push(uuid);
    }
    let asked = |room: &Room| {
        let calls = room.store.calls_to_recover().unwrap();
        calls.into_iter().map(|call| call.uuid).collect::<Vec<_>>()
    };
    // One without an end is looked at however old it is.
    assert_eq!(asked(&room), calls);
    for call in &calls {
        room.store.end_crashed_call(*call).unwrap();
    }
    assert_eq!(asked(&room), calls[1..]);
}

#[test]
fn quitting_before_the_time_to_undo_is_over_erases_the_call() {
    let mut room = Room::new();
    let (call, _) = small_call(&mut room);
    let what = What::Call(call);
    let _ = room.store.delete(what, utc("10:00")).unwrap().unwrap();
    let mut room = room.restart();
    assert_eq!(room.store.calls_to_recover().unwrap(), []);
    assert!(room.store.recover().unwrap().erased);
    assert!(!room.on_disk("turnips") && !room.on_disk("Chatter"));
    assert!(!room.path(&format!("calls/{call}")).exists());

    // Its folder turns up again, from a backup say.
    let back = room.call_phrase(call, Me, at("09:01"), 5).audio.unwrap();
    // One nobody knows is not ours to erase.
    let unknown = room.call_phrase(Uuid::new_v4(), Me, at("09:01"), 5);
    std::fs::create_dir_all(room.path("calls/notes")).unwrap();
    assert_eq!(room.store.recover().unwrap().deleted, 1);
    assert!(!room.path(&back).exists());
    assert!(room.path(&unknown.audio.unwrap()).exists());
    assert!(room.path("calls/notes").exists());
}

#[test]
fn a_call_file_from_deleted_minutes_is_erased_unread() {
    let mut room = Room::new();
    let call = room.call("09:00");
    room.tell(call, Me, "09:01", 10, "hello");
    let deletion = room.delete_range("09:05", "09:10");
    assert!(room.store.erase(deletion.id).unwrap().finished);
    let inside = room.call_phrase(call, Them, at("09:06"), 5).audio.unwrap();
    let outside = room.call_phrase(call, Them, at("09:12"), 5).audio.unwrap();
    assert_eq!(room.store.recover().unwrap().deleted, 1);
    assert!(!room.path(&inside).exists() && room.path(&outside).exists());
}

#[test]
fn sound_of_a_call_that_was_out_of_reach_waits_again() {
    let mut room = Room::new();
    let call = room.call("09:00");
    let phrase = room.call_phrase(call, Them, at("09:01"), 10);
    let added = room.store.add_call_phrase(call, Them, &phrase).unwrap();
    let Added::Kept(id) = added else { panic!() };
    let path = phrase.audio.unwrap();
    std::fs::remove_file(room.path(&path)).unwrap();
    assert_eq!(room.store.recover().unwrap().lost, 1);
    assert_eq!(room.get(id).audio, None);
    room.write_sound(&path);
    assert_eq!(room.store.recover().unwrap().back, 1);
    assert_eq!(room.get(id).audio, Some(path));
    assert_eq!(room.store.next_pending().unwrap().unwrap().id, id);
}
