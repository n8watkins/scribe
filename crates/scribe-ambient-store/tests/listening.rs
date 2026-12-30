//! Phrases, dictations and conversations, and reading them.

mod common;

use chrono::TimeDelta;
use common::{at, utc, Room};
use scribe_ambient_store::*;

#[test]
fn a_phrase_waits_for_its_text_and_then_has_it() {
    let mut room = Room::new();
    let id = room.hear("14:02", Arrival::Pending);
    let waiting = room.get(id);
    assert_eq!((waiting.state, waiting.text), (State::Pending, None));
    assert_eq!(room.store.next_pending().unwrap().unwrap().id, id);

    let text = Outcome::Text(" the kettle is on \n".into());
    assert!(room.store.finish_phrase(id, &text).unwrap());
    let done = room.get(id);
    assert_eq!(done.state, State::Done);
    assert_eq!(done.text.as_deref(), Some("the kettle is on"));
    assert_eq!(done.started_at, at("14:02"));
    assert_eq!(done.started_at.offset(), at("14:02").offset());
    assert_eq!(done.ended_at, at("14:02:10"));
    assert!(room.path(&done.audio.unwrap()).exists());
    assert_eq!(room.store.next_pending().unwrap(), None);
}

#[test]
fn each_outcome_has_its_state() {
    let mut room = Room::new();
    let cases = [
        ("09:00", Outcome::Text("green door".into()), State::Done),
        ("09:01", Outcome::Text("  ".into()), State::NoText),
        ("09:02", Outcome::NoText, State::NoText),
        ("09:03", Outcome::Failed, State::Failed),
        (
            "09:04",
            Outcome::Filtered("thanks for watching".into()),
            State::Filtered,
        ),
    ];
    for (time, outcome, state) in cases {
        let id = room.hear(time, Arrival::Pending);
        assert!(room.store.finish_phrase(id, &outcome).unwrap());
        assert_eq!(room.get(id).state, state);
        // A second answer comes too late.
        let late = Outcome::Text("late".into());
        assert!(!room.store.finish_phrase(id, &late).unwrap());
        assert_eq!(room.get(id).state, state);
    }
    // What the engine made up is in no read, but its sound stays.
    assert_eq!(room.texts(), ["green door"]);
    assert!(room.find("watching").is_empty());
    assert!(room.day().phrases[4].audio.is_some());

    assert_eq!(room.store.retry_failed().unwrap(), 1);
    assert_eq!(
        room.store.next_pending().unwrap().unwrap().started_at,
        at("09:03")
    );
}

#[test]
fn a_faint_phrase_is_kept_as_sound_and_never_waits() {
    let mut room = Room::new();
    let id = room.hear("09:00", Arrival::Faint);
    assert_eq!(room.get(id).state, State::NoText);
    assert_eq!(room.store.next_pending().unwrap(), None);
    // It begins no conversation, and is part of one when it is inside it.
    assert!(room.day().conversations.is_empty());
    room.say("09:10", "one");
    let inside = room.hear("09:11", Arrival::Faint);
    assert_eq!(
        room.get(inside).conversation,
        Some(room.day().conversations[0].id)
    );
    assert_eq!(room.day().conversations[0].ended_at, at("09:10:10"));
}

#[test]
fn the_queue_is_in_the_order_things_were_said() {
    let mut room = Room::new();
    assert_eq!(room.store.behind(utc("10:00")).unwrap(), None);
    let second = room.hear("09:01", Arrival::Pending);
    let first = room.hear("09:00", Arrival::Pending);
    let third = room.hear("09:02", Arrival::Pending);
    let behind = room.store.behind(utc("09:04:10")).unwrap().unwrap();
    assert_eq!(behind.phrases, 3);
    assert_eq!(behind.audio, TimeDelta::seconds(30));
    assert_eq!(behind.by, TimeDelta::minutes(4));
    for id in [first, second, third] {
        let next = room.store.next_pending().unwrap().unwrap();
        assert_eq!(next.id, id);
        room.store
            .finish_phrase(id, &Outcome::Text("yes".into()))
            .unwrap();
    }
    assert_eq!(room.store.behind(utc("10:00")).unwrap(), None);
}

#[test]
fn the_same_phrase_twice_is_one() {
    let mut room = Room::new();
    let phrase = room.phrase(at("09:00"), 10, Arrival::Pending);
    let first = room.store.add_phrase(&phrase).unwrap();
    assert_eq!(room.store.add_phrase(&phrase).unwrap(), first);
    assert_eq!(room.day().phrases.len(), 1);
}

#[test]
fn nonsense_is_refused() {
    let mut room = Room::new();
    let good = room.phrase(at("09:00"), 10, Arrival::Pending);
    let backwards = NewPhrase {
        ended_at: utc("08:59"),
        ..good.clone()
    };
    let endless = NewPhrase {
        ended_at: utc("10:01"),
        ..good.clone()
    };
    for bad in [backwards, endless] {
        assert!(matches!(room.store.add_phrase(&bad), Err(Error::BadTimes)));
    }
    let outside = NewPhrase {
        audio: Some("audio/../ambient.sqlite3".into()),
        ..good
    };
    assert!(matches!(
        room.store.add_phrase(&outside),
        Err(Error::BadAudioPath(_))
    ));
    assert!(room.day().phrases.is_empty());
}

#[test]
fn a_saved_dictation_covers_what_was_held() {
    for saved_as in [SavedAs::Text, SavedAs::Note, SavedAs::Audio] {
        let mut room = Room::new();
        room.say("09:00", "before");
        let held = [
            room.hear("09:01", Arrival::Held),
            room.hear("09:02", Arrival::Held),
        ];
        assert_eq!(room.store.next_pending().unwrap(), None);
        assert_eq!(room.texts(), ["before"]);
        assert_eq!(room.day().phrases.len(), 1);

        let dictation = NewDictation {
            history_id: "h1".into(),
            saved_as,
            started_at: at("09:00:55"),
            ended_at: utc("09:02:20"),
            text: "Dear neighbor, the fence is done.".into(),
        };
        let id = match room.store.cover(&dictation, &held).unwrap() {
            Added::Kept(id) => id,
            Added::Deleted => panic!(),
        };
        // Once, with the dictation's text and listening's sound.
        let day = room.day();
        assert_eq!(day.phrases.len(), 1);
        assert_eq!(day.dictations.len(), 1);
        let shown = &day.dictations[0];
        assert_eq!(shown.id, id);
        assert_eq!(shown.history_id, "h1");
        assert_eq!(shown.saved_as, saved_as);
        assert_eq!(shown.text, "Dear neighbor, the fence is done.");
        assert_eq!(shown.audio.len(), 2);
        assert_eq!(room.find("fence"), ["Dear neighbor, the fence is done."]);
        assert!(room.store.held().unwrap().is_empty());
        assert_eq!(
            room.store.phrase(held[0]).unwrap().unwrap().state,
            State::Covered
        );

        // Saved again, the text is replaced.
        let again = NewDictation {
            text: "Dear neighbor, the gate is done.".into(),
            ..dictation
        };
        assert_eq!(room.store.cover(&again, &[]).unwrap(), Added::Kept(id));
        assert!(room.find("fence").is_empty());
        assert_eq!(room.find("gate").len(), 1);
        assert_eq!(room.day().dictations[0].audio.len(), 2);
    }
}

#[test]
fn a_canceled_dictation_gives_the_phrases_back() {
    let mut room = Room::new();
    let held = room.hear("09:01", Arrival::Held);
    room.store.release(&[held]).unwrap();
    assert_eq!(room.get(held).state, State::Pending);
    assert_eq!(room.store.next_pending().unwrap().unwrap().id, held);
    assert!(room.get(held).conversation.is_some());
    // Nothing is held any more, so covering it does nothing to it.
    room.dictate("h1", "09:00", "09:02", "later", &[held]);
    assert_eq!(room.get(held).state, State::Pending);
}

#[test]
fn holding_reaches_back_to_what_was_already_said() {
    let mut room = Room::new();
    let before = room.say("09:00", "before");
    let across = room.say("09:00:55", "and then it");
    let faint = room.hear("09:02", Arrival::Faint);
    let held = room.store.hold_since(utc("09:01")).unwrap();
    assert_eq!(held, [across, faint]);
    assert_eq!(room.texts(), ["before"]);
    assert!(room.find("then").is_empty());
    assert_eq!(room.day().conversations[0].ended_at, at("09:00:10"));
    // Holding again finds nothing new.
    assert!(room.store.hold_since(utc("09:01")).unwrap().is_empty());

    room.store.release(&held).unwrap();
    assert_eq!(room.texts(), ["before", "and then it"]);
    assert_eq!(room.get(faint).state, State::NoText);
    assert_eq!(room.get(across).conversation, room.get(before).conversation);
}

#[test]
fn five_quiet_minutes_end_a_conversation() {
    let mut room = Room::new();
    room.say("09:00", "one");
    room.say("09:05:09", "two");
    room.say("09:10:19", "three");
    assert_eq!(room.talks(), [vec!["one", "two"], vec!["three"]]);
}

#[test]
fn a_dictation_keeps_no_conversation_going() {
    let mut room = Room::new();
    room.say("09:00", "one");
    let held = room.hear("09:03", Arrival::Held);
    room.dictate("h1", "09:02:55", "09:04", "a letter", &[held]);
    room.say("09:07", "two");
    assert_eq!(room.talks(), [vec!["one"], vec!["two"]]);
}

#[test]
fn a_late_phrase_joins_what_it_was_said_between() {
    let mut room = Room::new();
    room.say("09:00", "one");
    room.say("09:08", "three");
    assert_eq!(room.talks().len(), 2);
    room.say("09:04", "two");
    assert_eq!(room.talks(), [vec!["one", "two", "three"]]);
    // Before the first, and not near anything.
    room.say("08:57", "zero");
    room.say("08:30", "early");
    assert_eq!(
        room.talks(),
        [vec!["early"], vec!["zero", "one", "two", "three"]]
    );
}

#[test]
fn a_sound_without_words_holds_nothing_together() {
    let mut room = Room::new();
    room.say("09:00", "one");
    let noise = room.hear("09:04", Arrival::Pending);
    room.say("09:08", "two");
    assert_eq!(room.talks(), [vec!["one", "two"]]);
    room.store.finish_phrase(noise, &Outcome::NoText).unwrap();
    assert_eq!(room.talks(), [vec!["one"], vec!["two"]]);
}

#[test]
fn a_conversation_of_only_noise_is_none() {
    let mut room = Room::new();
    let noise = room.hear("09:04", Arrival::Pending);
    assert_eq!(room.day().conversations.len(), 1);
    room.store.finish_phrase(noise, &Outcome::NoText).unwrap();
    assert!(room.day().conversations.is_empty());
    assert_eq!(room.store.recent_conversation().unwrap(), None);
}

#[test]
fn after_two_hours_it_splits_at_the_longest_pause_of_the_last_hour() {
    let mut room = Room::new();
    // A phrase each minute from 09:00, with pauses of 4 minutes at 09:30
    // (too long ago) and of 3 after 10:20 and 10:40 (the later one counts).
    let mut minute = 0;
    while minute <= 120 {
        let time = format!("{:02}:{:02}", 9 + minute / 60, minute % 60);
        room.say(&time, "yes");
        minute += match minute {
            30 => 4,
            80 | 100 => 3,
            _ => 1,
        };
    }
    let day = room.day();
    assert_eq!(day.conversations.len(), 2);
    assert_eq!(day.conversations[0].ended_at, at("10:40:10"));
    assert_eq!(day.conversations[1].started_at, at("10:43"));
    let total: usize = day.conversations.iter().map(|talk| talk.phrases).sum();
    assert_eq!(total, day.phrases.len());
}

#[test]
fn splitting_and_joining_by_hand_stays() {
    let mut room = Room::new();
    let one = room.say("09:00", "one");
    let two = room.say("09:01", "two");
    let talk = room.get(one).conversation.unwrap();
    room.store.set_title(talk, "Garden", TitleBy::Hand).unwrap();
    assert!(matches!(room.store.split_at(one), Err(Error::NotFound)));

    let second = room.store.split_at(two).unwrap();
    assert_eq!(room.talks(), [vec!["one"], vec!["two"]]);
    let title = |room: &Room, id| room.store.conversation(id).unwrap().unwrap().title;
    assert_eq!(title(&room, talk).as_deref(), Some("Garden"));
    assert_eq!(title(&room, second), None);
    // What is said later does not undo it.
    room.say("09:00:30", "one and a half");
    room.say("09:02", "three");
    assert_eq!(
        room.talks(),
        [vec!["one", "one and a half"], vec!["two", "three"]]
    );

    let far = room.say("11:00", "far");
    let far = room.get(far).conversation.unwrap();
    assert!(matches!(
        room.store.join(talk, far),
        Err(Error::NotNeighbors)
    ));
    assert!(matches!(
        room.store.join(talk, talk),
        Err(Error::NotNeighbors)
    ));
    assert_eq!(room.store.join(far, second).unwrap(), second);
    assert_eq!(room.store.join(talk, second).unwrap(), talk);
    assert_eq!(title(&room, talk).as_deref(), Some("Garden"));
    assert_eq!(room.talks().len(), 1);
    // The pause was joined by hand, so noise turning up in it splits nothing.
    let noise = room.hear("10:00", Arrival::Pending);
    room.store.finish_phrase(noise, &Outcome::NoText).unwrap();
    assert_eq!(room.talks().len(), 1);
}

#[test]
fn a_title_by_hand_is_never_replaced() {
    let mut room = Room::new();
    let one = room.say("09:00", "one");
    let talk = room.get(one).conversation.unwrap();
    let shown = |room: &Room| {
        let talk = room.store.conversation(talk).unwrap().unwrap();
        (talk.title, talk.title_by)
    };
    room.store
        .set_title(talk, "Numbers", TitleBy::Scribe)
        .unwrap();
    assert_eq!(
        shown(&room),
        (Some("Numbers".into()), Some(TitleBy::Scribe))
    );
    room.store.set_title(talk, "Mine", TitleBy::Hand).unwrap();
    room.store
        .set_title(talk, "Numbers", TitleBy::Scribe)
        .unwrap();
    assert_eq!(shown(&room), (Some("Mine".into()), Some(TitleBy::Hand)));
    room.store.set_title(talk, " ", TitleBy::Hand).unwrap();
    assert_eq!(shown(&room), (None, None));
    assert!(matches!(
        room.store.set_title(ConversationId(99), "x", TitleBy::Hand),
        Err(Error::NotFound)
    ));
}

#[test]
fn an_edit_is_what_is_read_and_can_be_taken_back() {
    let mut room = Room::new();
    let id = room.say("09:00", "the read kite");
    let item = Item::Phrase(id);
    room.store.edit(item, "the red kite").unwrap();
    room.store.edit(item, "the red kite flew").unwrap();
    let edited = room.get(id);
    assert_eq!(edited.text.as_deref(), Some("the red kite flew"));
    assert_eq!(edited.original.as_deref(), Some("the read kite"));
    assert!(edited.edited);
    assert_eq!(room.find("flew").len(), 1);
    assert!(room.find("read").is_empty());
    assert!(matches!(room.store.edit(item, " "), Err(Error::Blank)));

    room.store.restore(item).unwrap();
    room.store.restore(item).unwrap();
    let restored = room.get(id);
    assert_eq!(restored.text.as_deref(), Some("the read kite"));
    assert_eq!((restored.original, restored.edited), (None, false));
    assert!(room.find("flew").is_empty());

    // Typing the first wording again is the same as restoring it.
    room.store.edit(item, "the red kite").unwrap();
    room.store.edit(item, "the read kite").unwrap();
    assert!(!room.get(id).edited);

    let copy = Item::Dictation(room.dictate("h1", "10:00", "10:01", "Deer Ann", &[]));
    room.store.edit(copy, "Dear Ann").unwrap();
    assert_eq!(room.find("dear"), ["Dear Ann"]);
    room.store.restore(copy).unwrap();
    assert_eq!(room.day().dictations[0].text, "Deer Ann");
}

#[test]
fn text_typed_for_a_sound_makes_it_talk() {
    let mut room = Room::new();
    for (time, outcome) in [
        ("09:00", None),
        ("10:00", Some(Outcome::NoText)),
        ("11:00", Some(Outcome::Failed)),
        ("12:00", Some(Outcome::Filtered("thanks".into()))),
    ] {
        let id = room.hear(time, Arrival::Pending);
        if let Some(outcome) = outcome {
            room.store.finish_phrase(id, &outcome).unwrap();
        }
        let before = room.get(id);
        room.store.edit(Item::Phrase(id), "hello there").unwrap();
        assert_eq!(room.get(id).state, State::Done);
        assert!(room.get(id).conversation.is_some());
        // The engine's answer comes too late.
        let late = Outcome::Text("jello".into());
        assert!(!room.store.finish_phrase(id, &late).unwrap());
        assert_eq!(room.get(id).text.as_deref(), Some("hello there"));
        room.store.restore(Item::Phrase(id)).unwrap();
        let after = room.get(id);
        assert_eq!((after.state, after.text), (before.state, None));
    }
    // Typing exactly what was filtered says that it was no invention.
    let id = room.hear("13:00", Arrival::Pending);
    let made_up = Outcome::Filtered("thanks".into());
    room.store.finish_phrase(id, &made_up).unwrap();
    for text in ["thank you", "thanks"] {
        room.store.edit(Item::Phrase(id), text).unwrap();
        assert_eq!(room.get(id).text.as_deref(), Some(text));
    }
}

#[test]
fn private_words_are_found_only_when_asked_for() {
    let mut room = Room::new();
    let open = room.say("09:00", "the blue boat");
    let secret = room.say("09:01", "the blue letter");
    let copy = Item::Dictation(room.dictate("h1", "09:02", "09:03", "blue ink", &[]));
    room.store
        .set_private(&[Item::Phrase(secret), copy], true)
        .unwrap();
    let find = |room: &Room, private| -> Vec<String> {
        room.store
            .search(&Search {
                words: "blue",
                from: None,
                to: None,
                private,
                limit: 10,
            })
            .unwrap()
            .into_iter()
            .map(|found| found.text)
            .collect()
    };
    assert_eq!(
        find(&room, true),
        ["blue ink", "the blue letter", "the blue boat"]
    );
    assert_eq!(find(&room, false), ["the blue boat"]);

    let talk = room.get(open).conversation.unwrap();
    room.store.set_conversation_private(talk, true).unwrap();
    let later = room.say("09:04", "the blue door");
    assert!(room.get(open).private && room.get(later).private);
    assert!(find(&room, false).is_empty());
    room.store.set_conversation_private(talk, false).unwrap();
    assert_eq!(find(&room, false).len(), 3);
}

#[test]
fn search_takes_whole_words_and_the_start_of_the_last() {
    let mut room = Room::new();
    room.say("09:00", "Zoé paints the café wall");
    room.say("09:01", "the wall is dry");
    assert_eq!(room.find("wall").len(), 2);
    assert_eq!(room.find("wall").first().unwrap(), "the wall is dry");
    assert_eq!(room.find("CAFE wa"), ["Zoé paints the café wall"]);
    assert_eq!(room.find("wa cafe"), Vec::<String>::new());
    assert_eq!(room.find("dry wall"), ["the wall is dry"]);
    for typed in ["", "  ", "\"", "-", "wall NOT dry", "text:wall", "(", "*"] {
        assert!(room.find(typed).is_empty(), "{typed}");
    }
}

#[test]
fn search_goes_back_through_the_weeks_and_stops_at_the_limit() {
    let mut room = Room::new();
    for week in 0..5 {
        for minute in 0..3 {
            let start = at("09:00") - TimeDelta::weeks(week) + TimeDelta::minutes(minute);
            let phrase = room.phrase(start, 5, Arrival::Pending);
            let Added::Kept(id) = room.store.add_phrase(&phrase).unwrap() else {
                panic!()
            };
            let text = Outcome::Text(format!("rain {week} {minute}"));
            room.store.finish_phrase(id, &text).unwrap();
        }
    }
    let find = |from, to, limit| -> Vec<String> {
        room.store
            .search(&Search {
                words: "rain",
                from,
                to,
                private: true,
                limit,
            })
            .unwrap()
            .into_iter()
            .map(|found| found.text)
            .collect()
    };
    assert_eq!(
        find(None, None, 5),
        ["rain 0 2", "rain 0 1", "rain 0 0", "rain 1 2", "rain 1 1"]
    );
    assert_eq!(find(None, None, 100).len(), 15);
    let from = utc("09:01") - TimeDelta::weeks(3);
    let to = utc("09:01") - TimeDelta::weeks(2);
    assert_eq!(
        find(Some(from), Some(to), 100),
        ["rain 2 0", "rain 3 2", "rain 3 1"]
    );
}

#[test]
fn a_phrase_belongs_to_the_day_it_began() {
    let mut room = Room::new();
    let midnight = at("00:00") + TimeDelta::days(1);
    let phrase = room.phrase(midnight - TimeDelta::seconds(5), 10, Arrival::Pending);
    room.store.add_phrase(&phrase).unwrap();
    assert_eq!(room.day().phrases.len(), 1);
    let next = room
        .store
        .read(midnight.to_utc(), midnight.to_utc() + TimeDelta::days(1))
        .unwrap();
    assert!(next.phrases.is_empty());
}

#[test]
fn the_recent_conversation_is_the_last_talk_not_a_dictation() {
    let mut room = Room::new();
    assert_eq!(room.store.recent_conversation().unwrap(), None);
    room.say("09:00", "one");
    room.say("10:00", "two");
    room.dictate("h1", "11:00", "11:01", "a letter", &[]);
    room.hear("12:00", Arrival::Faint);
    room.hear("12:01", Arrival::Held);
    let recent = room.store.recent_conversation().unwrap().unwrap();
    assert_eq!(recent.started_at, at("10:00"));
}

#[test]
fn a_note_has_the_words_in_order_and_not_the_private_ones() {
    let mut room = Room::new();
    let one = room.say("09:00", "buy seeds");
    let two = room.say("09:01", "and a rake");
    let secret = room.say("09:02", "do not tell");
    let waiting = room.hear("09:03", Arrival::Pending);
    let noise = room.hear("09:04", Arrival::Faint);
    let copy = Item::Dictation(room.dictate("h1", "09:05", "09:06", "Dear Ann", &[]));
    room.store
        .edit(Item::Phrase(two), "and a green rake")
        .unwrap();
    room.store
        .set_private(&[Item::Phrase(secret)], true)
        .unwrap();
    let all: Vec<Item> = [
        copy,
        Item::Phrase(noise),
        Item::Phrase(waiting),
        Item::Phrase(secret),
        Item::Phrase(two),
        Item::Phrase(one),
        Item::Phrase(one),
    ]
    .to_vec();
    let note = room.store.note_text(&all).unwrap();
    assert_eq!(note.text, "buy seeds\nand a green rake\nDear Ann");
    assert_eq!(note.started_at, Some(at("09:00")));
    assert_eq!((note.private, note.missing), (1, 1));
    assert_eq!(note.items, [Item::Phrase(one), Item::Phrase(two), copy]);

    let talk = room.get(one).conversation.unwrap();
    let whole = room.store.conversation_items(talk).unwrap();
    let note = room.store.note_text(&whole).unwrap();
    assert_eq!(note.text, "buy seeds\nand a green rake");

    let nothing = room.store.note_text(&[Item::Phrase(secret)]).unwrap();
    assert_eq!((nothing.text.as_str(), nothing.private), ("", 1));
    assert_eq!(nothing.started_at, None);
}

#[test]
fn stretches_without_talk_have_a_reason() {
    let mut room = Room::new();
    let gap = room
        .store
        .begin_stretch(StretchKind::Gap, Some(Reason::Unplugged), at("09:00"))
        .unwrap();
    assert_eq!(room.store.open_stretches().unwrap().len(), 1);
    assert_eq!(room.day().stretches[0].ended_at, None);
    room.store.end_stretch(gap, utc("09:20")).unwrap();
    assert!(matches!(
        room.store.end_stretch(gap, utc("09:30")),
        Err(Error::NotFound)
    ));
    let shown = &room.day().stretches[0];
    assert_eq!(shown.kind, StretchKind::Gap);
    assert_eq!(shown.reason, Some(Reason::Unplugged));
    assert_eq!(shown.ended_at, Some(at("09:20")));
    // One that reaches into the time asked for is part of it.
    let part = room.store.read(utc("09:10"), utc("09:15")).unwrap();
    assert_eq!(part.stretches.len(), 1);
    let after = room.store.read(utc("09:20"), utc("09:25")).unwrap();
    assert!(after.stretches.is_empty());
}

/// It says something about the talk under it and changes nothing of it.
#[test]
fn a_stretch_nobody_confirmed_lies_over_the_talk() {
    let mut room = Room::new();
    for time in ["09:01", "09:03", "09:05"] {
        room.say(time, time);
    }
    let (from, to) = (at("09:02"), utc("09:04"));
    let add = |room: &mut Room| {
        let added = room
            .store
            .add_stretch(StretchKind::Unconfirmed, None, from, to);
        added.unwrap();
    };
    add(&mut room);
    // Scribe crashed before it knew that it is written.
    add(&mut room);
    let day = room.day();
    assert_eq!(day.stretches.len(), 1);
    let stretch = &day.stretches[0];
    assert_eq!(stretch.kind, StretchKind::Unconfirmed);
    assert_eq!((stretch.started_at, stretch.reason), (from, None));
    assert_eq!(stretch.ended_at, Some(at("09:04")));
    assert_eq!(day.conversations.len(), 1);
    assert_eq!(room.texts(), ["09:01", "09:03", "09:05"]);
}

#[test]
fn what_was_said_since_can_go_first() {
    let mut room = Room::new();
    room.hear("09:01", Arrival::Pending);
    let answer = room.hear("09:03", Arrival::Pending);
    room.hear("09:05", Arrival::Pending);
    let since = |room: &Room, time| {
        let next = room.store.next_pending_since(utc(time)).unwrap();
        next.map(|phrase| phrase.id)
    };
    assert_eq!(since(&room, "09:02"), Some(answer));
    // To the moment it began.
    assert_eq!(since(&room, "09:03"), Some(answer));
    room.store.finish_phrase(answer, &Outcome::NoText).unwrap();
    assert_ne!(since(&room, "09:02"), Some(answer));
    assert_eq!(since(&room, "09:06"), None);
}

#[test]
fn a_faint_phrase_said_during_a_dictation_is_a_faint_one_when_released() {
    let mut room = Room::new();
    let faint = room.hear("09:01", Arrival::HeldFaint);
    assert_eq!(room.get(faint).state, State::Held);
    assert_eq!(room.store.held().unwrap()[0].id, faint);
    room.store.release(&[faint]).unwrap();
    assert_eq!(room.get(faint).state, State::NoText);
    assert_eq!(room.store.next_pending().unwrap(), None);
}

#[test]
fn only_the_phrases_named_are_held() {
    let mut room = Room::new();
    let one = room.say("09:00", "one");
    let two = room.say("09:01", "two");
    let covered = room.hear("09:02", Arrival::Held);
    room.dictate("h1", "09:02", "09:03", "a letter", &[covered]);
    room.store.hold(&[two, covered]).unwrap();
    assert_eq!(room.texts(), ["one"]);
    assert_eq!(room.get(covered).state, State::Covered);
    assert_eq!(room.store.held().unwrap().len(), 1);
    room.store.release(&[two]).unwrap();
    assert_eq!(room.texts(), ["one", "two"]);
    assert_eq!(room.get(one).conversation, room.get(two).conversation);
}

#[test]
fn a_phrase_that_arrives_late_joins_its_dictation() {
    let mut room = Room::new();
    let first = room.hear("09:01", Arrival::Held);
    let id = room.dictate("h1", "09:00", "09:03", "a letter", &[first]);
    room.store
        .edit(Item::Dictation(id), "a letter home")
        .unwrap();
    let late = room.hear("09:02", Arrival::Held);
    room.store.cover_more(id, &[late]).unwrap();
    let day = room.day();
    assert_eq!(day.dictations[0].audio.len(), 2);
    assert_eq!(day.dictations[0].text, "a letter home");
    assert!(day.phrases.is_empty());

    // Also when the dictation is being deleted: they go, or come back, as one.
    let deletion = room.delete(&[Item::Dictation(id)]);
    let later = room.hear("09:02:30", Arrival::Held);
    room.store.cover_more(id, &[later]).unwrap();
    assert!(room.day().dictations.is_empty());
    assert!(room.store.undo(deletion.id).unwrap());
    assert_eq!(room.day().dictations[0].audio.len(), 3);
    let deletion = room.delete(&[Item::Dictation(id)]);
    let _ = room.store.erase(deletion.id).unwrap();
    assert!(matches!(
        room.store.cover_more(id, &[late]),
        Err(Error::NotFound)
    ));
}
