//! Joins the files of recorded calls and the database, above all after a
//! crash. The design is in docs/CALLS.md, and `recording.rs` runs a call.

use crate::{
    audio::{self, Clock, Rules, Scorer, Track},
    core::{moment, utc},
    memory,
    store::{self, Added, AmbientStore, Arrival, CallEnd, NewPhrase, PhraseId, Side, Source, Uuid},
};

/// Finishes the calls that a crash cut off: their files, their phrases and
/// their rows. Returns how many phrases it found.
///
/// [`Engine::open`](crate::Engine::open) does it before [`AmbientStore::recover`]:
/// that one erases files of deleted calls and gives up phrases without a file.
/// Nothing may be recording a call. Doing it again finds nothing new.
///
/// A call whose folder can't be read keeps no end and is tried again at the
/// next start. The rest go on.
pub fn recover_calls(
    store: &mut AmbientStore,
    clock: &dyn Clock,
    rules: &Rules,
    scorer: &mut dyn Scorer,
) -> store::Result<usize> {
    let folder = store.folder().to_path_buf();
    let let_go = memory::let_go(store)?;
    let mut stored = 0;
    for call in store.calls_to_recover()? {
        let known = |uuid| {
            store.knows(uuid).unwrap_or_else(|error| {
                // Better found at the next start than taken in though it was
                // deleted.
                log::error!("A call's phrase can't be looked up: {error}");
                true
            })
        };
        let found = audio::recover_call(&folder, call.uuid, clock, rules, scorer, &known);
        let found = match found {
            Ok(found) => found,
            Err(error) => {
                log::error!("The files of a call can't be looked through: {error}");
                continue;
            }
        };
        for (track, phrase) in &found {
            match add_phrase(store, call.uuid, *track, phrase) {
                Ok(Added::Kept(_)) => stored += 1,
                Ok(Added::Deleted) => {}
                Err(error) => log::error!("A call's phrase can't be stored: {error}"),
            }
        }
        // Its app had let go of the microphone, and nobody had said yet that
        // the call goes on. A crash is no yes.
        if let Some((_, at)) = let_go.filter(|(uuid, _)| *uuid == call.uuid) {
            store.end_call(call.uuid, utc(at), CallEnd::AppLetGo)?;
        }
        store.end_crashed_call(call.uuid)?;
    }
    Ok(stored)
}

/// Stores a phrase that belongs to nothing but its call.
fn add_phrase(
    store: &mut AmbientStore,
    call: Uuid,
    track: Track,
    phrase: &audio::Phrase,
) -> store::Result<Added<PhraseId>> {
    let side = side(track);
    let arrives = match phrase.worth_text {
        true => Arrival::Pending,
        false => Arrival::Faint,
    };
    store.add_call_phrase(call, side, &new_phrase(call, side, phrase, arrives))
}

pub(crate) fn new_phrase(
    call: Uuid,
    side: Side,
    phrase: &audio::Phrase,
    arrives: Arrival,
) -> NewPhrase {
    // The audio side knows only the folder of its own track.
    let folder = store::call_folder(call, side);
    NewPhrase {
        uuid: phrase.id,
        source: Source::Call,
        started_at: moment(phrase.start, phrase.utc_offset),
        ended_at: utc(phrase.end),
        arrives,
        audio: Some(format!("{folder}/{}", phrase.path)),
    }
}

pub(crate) fn side(track: Track) -> Side {
    match track {
        Track::Me => Side::Me,
        Track::Them => Side::Them,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two crates write the name of the same folder.
    #[test]
    fn both_crates_mean_the_same_folder() {
        let (root, call) = (std::path::Path::new("store"), Uuid::from_u128(7));
        for track in Track::BOTH {
            assert_eq!(
                audio::side_folder(root, call, track),
                root.join(store::call_folder(call, side(track)))
            );
        }
    }
}
