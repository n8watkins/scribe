//! The History page's real engine (`CoreHistory`) on the real engine started
//! headless in a temporary folder, as `main` starts it, with invented
//! transcripts saved through the engine's own database: search with its
//! filters, the clip, combine and save, delete, and clearing notes and
//! history. The commands that reach the system (the clipboard, pasting,
//! opening an editor) are left to the Windows proof.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, mpsc};

use chrono::{Duration, Utc};
use scribe_core::{
    host::Flavor,
    transcript::{Transcript, TranscriptSort},
};
use scribe_native::{
    data_folder::Folders,
    engine,
    host::{NativeHost, NoWindow},
    pages::history::{
        HistoryController,
        engine::{CoreHistory, HistoryEngine, SearchQuery},
        fixtures::FixturePlayer,
        player::tone_wav,
        words,
    },
    shutdown::EngineShutdown,
    state::ShellState,
};

fn query(text: Option<&str>, notes_only: bool) -> SearchQuery {
    SearchQuery {
        query: text.map(str::to_string),
        notes_only,
        from: None,
        to: None,
        sort: TranscriptSort::NewestFirst,
        limit: 25,
        offset: 0,
    }
}

/// A local LLM on the loopback address that says when it is asked and
/// answers once told to; its address.
fn slow_llm(asked: mpsc::Sender<()>, answered: mpsc::Receiver<()>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0u8; 8192]);
        let _ = asked.send(());
        let _ = answered.recv();
        let body = r#"{"choices":[{"message":{"content":"A summary."}}]}"#;
        let reply = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(reply.as_bytes());
    });
    format!("http://127.0.0.1:{port}/v1")
}

#[test]
fn the_page_runs_on_the_real_engine() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let host = Arc::new(
        NativeHost::new(
            Folders::under(root).paths(),
            Flavor::Dev,
            Arc::new(ShellState::new()),
            Box::new(NoWindow),
            false,
        )
        .unwrap(),
    );
    let core = engine::start(host).expect("the engine starts");

    // Three invented entries: a dictation with a clip, a note, a dictation.
    let clip = root.join("clip.wav");
    std::fs::write(&clip, tone_wav(0.25)).unwrap();
    let texts = [
        ("Water the fern on the windowsill.", false, true),
        ("Note: buy string for the kite.", true, false),
        ("Return the library book about lighthouses.", false, false),
    ];
    let mut ids = Vec::new();
    {
        let db = core.backend().db().unwrap();
        for (i, (text, note, with_clip)) in texts.iter().enumerate() {
            let mut t =
                Transcript::new_last_buffer(*text, Some(1_200), Some("small.en-q5_1".into()), None)
                    .unwrap();
            t.created_at = Utc::now() - Duration::minutes(10 * (i as i64 + 1));
            t.is_note = *note;
            t.audio_path = with_clip.then(|| clip.to_string_lossy().to_string());
            db.save_last_transcript_with_history(&t, true).unwrap();
            ids.push(t.id.clone());
        }
    }
    let page = CoreHistory(core.clone());

    let settings = page.settings().unwrap();
    assert!(settings.history_enabled);

    // Search: everything, by text, notes only, sorted, and paged.
    let all = page.search(&query(None, false)).unwrap();
    assert_eq!(all.total, 3);
    assert_eq!(all.transcripts[0].id, ids[0], "newest first");
    let kite = page.search(&query(Some("KITE"), false)).unwrap();
    assert_eq!(
        (kite.total, kite.transcripts[0].id.as_str()),
        (1, ids[1].as_str())
    );
    let notes = page.search(&query(None, true)).unwrap();
    assert_eq!(notes.total, 1);
    let mut oldest = query(None, false);
    oldest.sort = TranscriptSort::OldestFirst;
    oldest.limit = 1;
    oldest.offset = 1;
    let paged = page.search(&oldest).unwrap();
    assert_eq!((paged.total, paged.transcripts.len()), (3, 1));
    assert_eq!(paged.transcripts[0].id, ids[1]);
    // A date range that ends before them finds none.
    let mut before = query(None, false);
    before.to = Some(
        (Utc::now() - Duration::days(2))
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string(),
    );
    assert_eq!(page.search(&before).unwrap().total, 0);

    // The clip is the file's bytes; an entry with none says so.
    assert_eq!(page.clip(&ids[0]).unwrap(), std::fs::read(&clip).unwrap());
    assert_eq!(
        page.clip(&ids[2]).unwrap_err().code,
        "transcript_audio_missing"
    );

    // Copy audio reaches the engine: an entry with no recording says what
    // Play says. The copy itself is the Windows proof's (a real clipboard);
    // here the engine says this system can't.
    #[cfg(not(windows))]
    assert_eq!(
        page.copy_audio(&ids[0]).unwrap_err().code,
        "file_clipboard_unsupported"
    );
    #[cfg(windows)]
    assert_eq!(
        page.copy_audio(&ids[2]).unwrap_err().code,
        "transcript_audio_missing"
    );
    let voice_file = |t: &Transcript| {
        let mut t = t.clone();
        t.audio_path = Some(clip.to_string_lossy().to_string());
        scribe_core::voice_files::make(core.backend().dirs(), &t).unwrap()
    };
    let copies: Vec<_> = all.transcripts.iter().map(voice_file).collect();
    assert_eq!(
        copies[0].file_name().unwrap(),
        "Water the fern on the windowsill.wav"
    );

    let joined = page.combine(&[ids[0].clone(), ids[2].clone()]).unwrap();
    assert_eq!(joined, format!("{}\n\n{}", texts[2].0, texts[0].0));
    page.save_combined(&joined).unwrap();
    assert_eq!(page.search(&query(None, false)).unwrap().total, 4);
    assert!(page.save_combined("  ").is_err());

    // Delete one; clear the notes; clear the history (notes are kept).
    // Each takes the copies of its recordings that were made for pasting.
    page.delete(&ids[2..]).unwrap();
    assert_eq!([0, 1, 2].map(|n| copies[n].exists()), [true, true, false]);
    assert_eq!(page.search(&query(None, false)).unwrap().total, 3);
    page.clear_notes(Utc::now()).unwrap();
    assert_eq!([0, 1].map(|n| copies[n].exists()), [true, false]);
    assert_eq!(page.search(&query(None, true)).unwrap().total, 0);
    page.clear_history(Utc::now()).unwrap();
    assert!(!copies[0].exists());
    assert_eq!(page.search(&query(None, false)).unwrap().total, 0);

    // An entry that is gone cannot be analyzed, and the engine says which.
    assert_eq!(
        page.analyze(&ids[0]).unwrap_err().code,
        "transcript_not_found"
    );

    // A note deleted while the LLM thinks about it, with the page closed at
    // once: it goes before the LLM answers, and the answer brings nothing
    // back and touches no other note.
    let (asked, heard) = mpsc::channel();
    let (answer, answered) = mpsc::channel::<()>();
    let endpoint = slow_llm(asked, answered);
    let (thought_of, other) = {
        let db = core.backend().db().unwrap();
        let mut settings = db.get_settings().unwrap();
        settings.notes_analysis_enabled = true;
        settings.notes_analysis_endpoint = endpoint;
        settings.notes_analysis_model = "invented-small".into();
        db.save_settings(&settings).unwrap();
        let note = |text: &str| {
            let mut t = Transcript::new_last_buffer(text, None, None, None).unwrap();
            t.is_note = true;
            db.save_note_transcript(&t).unwrap();
            t.id
        };
        (note("Note: oil the gate."), note("Note: sand the bench."))
    };
    let page = Arc::new(page);
    let analysis = {
        let (page, id) = (page.clone(), thought_of.clone());
        std::thread::spawn(move || page.analyze(&id).map_err(|e| e.code))
    };
    let wait = std::time::Duration::from_secs(20);
    heard.recv_timeout(wait).expect("the LLM is asked");
    let shown = HistoryController::new(page.clone(), Arc::new(FixturePlayer::new(None, true)));
    let (done, gone) = mpsc::channel();
    shown.delete(std::slice::from_ref(&thought_of), move || {
        done.send(()).unwrap();
    });
    drop(shown);
    gone.recv_timeout(wait).expect("the delete did not wait");
    assert_eq!(page.search(&query(None, true)).unwrap().total, 1);
    answer.send(()).unwrap();
    assert_eq!(
        analysis.join().unwrap().unwrap_err(),
        "transcript_not_found"
    );
    let left = page.search(&query(None, true)).unwrap().transcripts;
    assert_eq!(left.len(), 1);
    assert_eq!((&left[0].id, &left[0].analysis), (&other, &None));

    // A word fixed, made a rule, put back twice and turned on again.
    let dictate = |text: &str, minutes: i64| {
        let mut t = Transcript::new_last_buffer(text, Some(900), None, None).unwrap();
        t.created_at = Utc::now() + Duration::minutes(minutes);
        let db = core.backend().db().unwrap();
        db.save_last_transcript_with_history(&t, true).unwrap();
        t.id
    };
    let heard = "Ask Zo\u{eb} \u{1f33b} about the fern wick plans.";
    let first = dictate(heard, -5);
    let place = words::place(heard, 4, 5).unwrap();
    let fixed = page.fix(&first, &place, "Fernwick").unwrap();
    assert_eq!(
        fixed.text,
        "Ask Zo\u{eb} \u{1f33b} about the Fernwick plans."
    );
    let again = page.fix(&first, &place, "Fernwick").unwrap_err();
    assert_eq!(again.code, "entry_changed", "the words are gone");
    let effect = page.preview("fern wick", "Fernwick").unwrap();
    assert!(!effect.is_rule && effect.of >= 1);
    assert_eq!(
        page.preview("fern", "fern").unwrap_err().code,
        "not_a_replacement"
    );
    page.every_time(&first, "fern wick", "Fernwick").unwrap();
    assert!(page.preview("fern wick", "Fernwick").unwrap().is_rule);
    // The rule is newer than the first entry, so it can't have written it.
    let at = "The ".len();
    assert!(page.written_by(&first, place.start).unwrap().is_empty());
    for (text, turns_off) in [("The Fernwick map.", false), ("The Fernwick gate.", true)] {
        let id = dictate(text, 1);
        let rules = page.written_by(&id, at).unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].heard, "fern wick");
        let (entry, is_off) = page.put_back(&id, &rules[0]).unwrap();
        assert!(entry.text.starts_with("The fern wick "));
        assert_eq!(is_off, turns_off);
        if is_off {
            assert!(!page.preview("fern wick", "Fernwick").unwrap().is_rule);
            page.turn_on(&rules[0].suggestion_id).unwrap();
            assert!(page.preview("fern wick", "Fernwick").unwrap().is_rule);
        }
    }

    // The audio only, of some entries and of a whole tab: every text stays,
    // and so does each recording that was not asked for.
    let clips = core.backend().dirs().clips();
    std::fs::create_dir_all(&clips).unwrap();
    let record = |text: &str, is_note: bool| {
        let mut t = Transcript::new_last_buffer(text, Some(900), None, None).unwrap();
        t.is_note = is_note;
        let clip = clips.join(format!("{}.wav", t.id));
        std::fs::write(&clip, tone_wav(0.25)).unwrap();
        t.audio_path = Some(clip.to_string_lossy().to_string());
        let db = core.backend().db().unwrap();
        db.save_last_transcript_with_history(&t, true).unwrap();
        (t.id, clip)
    };
    let (first, first_clip) = record("Wax the skis.", false);
    let (second, second_clip) = record("Fold the paper boats.", false);
    let (_, third_clip) = record("Wind the old clock.", false);
    let (note, note_clip) = record("Note: post the seed list.", true);
    let bytes = std::fs::metadata(&first_clip).unwrap().len();
    let audio = || {
        let space = page.space().unwrap();
        assert!(space.text > 0);
        (space.dictation_audio, space.note_audio)
    };
    let total = || page.search(&query(None, false)).unwrap().total;
    let entries = total();
    assert_eq!(audio(), (3 * bytes, bytes));
    assert_eq!(
        page.recording_sizes(&[note.clone(), "nobody".into(), first.clone()])
            .unwrap(),
        [Some(bytes), None, Some(bytes)]
    );
    // A dictation made a note takes its audio along, and back.
    assert_eq!(page.set_kind(&first, true).unwrap(), first);
    assert_eq!(audio(), (2 * bytes, 2 * bytes));
    assert_eq!(page.set_kind(&first, false).unwrap(), first);
    assert_eq!((total(), audio()), (entries, (3 * bytes, bytes)));
    assert!(first_clip.exists());
    assert_eq!(
        page.set_kind("nobody", true).unwrap_err().code,
        "transcript_not_found"
    );
    page.delete_audio(std::slice::from_ref(&first)).unwrap();
    assert!(!first_clip.exists() && second_clip.exists() && note_clip.exists());
    assert_eq!((total(), audio()), (entries, (2 * bytes, bytes)));
    for gone in [
        page.show_file(&first).unwrap_err(),
        page.clip(&first).unwrap_err(),
    ] {
        assert_eq!(gone.code, "transcript_audio_missing");
    }
    page.delete(&[first, second]).unwrap();
    assert!(!second_clip.exists() && third_clip.exists());
    assert_eq!((total(), audio()), (entries - 2, (bytes, bytes)));
    page.clear_history_audio(Utc::now()).unwrap();
    assert!(!third_clip.exists() && note_clip.exists());
    assert_eq!((total(), audio()), (entries - 2, (0, bytes)));
    page.clear_notes_audio(Utc::now()).unwrap();
    assert!(!note_clip.exists());
    assert_eq!((total(), audio()), (entries - 2, (0, 0)));

    let shutdown = EngineShutdown::new(move || core.shutdown());
    let _ = shutdown.run("test");
}
