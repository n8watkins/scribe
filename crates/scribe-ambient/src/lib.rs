//! The engine of all-day listening: it joins the microphone side
//! (`scribe-ambient-audio`), the database (`scribe-ambient-store`) and the
//! speech engine that dictation uses, and lives beside dictation.
//!
//! **What the app gives it:** [`App`] (may it listen, which microphone, what
//! became of a dictation, notifications), [`Speech`] (the speech engine), and
//! the free space and clock the audio side asks for. The engine knows nothing
//! else about Scribe.
//!
//! **What the app calls:** [`Running::start`] once; [`Engine::toggle`] for the
//! key; the four `dictation_...` calls; [`Engine::set_away`],
//! [`Engine::sleep`], [`Engine::wake`] and [`Engine::device_changed`] when
//! Windows says so; [`Engine::microphone_users`] when another app opens the
//! microphone or lets it go; [`Engine::screen`] when the screen goes off or
//! on; [`Engine::someone_is_here`], [`Engine::stay`] and [`Engine::answer`]
//! for what the user clicks; [`Engine::prompt_begins`] and
//! [`Engine::prompt_ends`] around what Scribe says out loud; and what
//! `timeline.rs` has for the page.
//!
//! **Three questions.** Two keep it from listening until they are answered.
//! The third, whether anybody is still there, ends it when nobody answers.
//! [`Engine::question`] says which is asked. `questions.rs` and
//! `still_there.rs` have the rules.
//!
//! **Recording a call** (docs/CALLS.md) is one more answer to the question
//! about it, [`Answer::RecordThisCall`]. It is refused until
//! [`App::records_calls`] says yes, and no app says so yet. From then on
//! [`Engine::recording`] has what must be shown, [`Engine::stop_recording`]
//! and [`Engine::still_on_the_call`] are its buttons, and
//! [`Engine::delete_call`] deletes one. `recording.rs` has the sound of both
//! sides.
//!
//! **Threads.** Nearly every call may block: the listening thread answers
//! within ten seconds or not at all, and erasing a phrase holds the database
//! for up to five. So no call belongs on the thread that draws the window,
//! except [`Engine::status`], [`Engine::question`], [`Engine::recording`] and
//! [`Engine::space`]. The
//! dictation calls belong on one thread of their own, in the order things
//! happened; the background text stops at the very beginning of
//! [`Engine::dictation_started`], before anything that waits. The listening
//! thread itself never waits for the database: what it tells is put in line.
//!
//! **Every spoken phrase ends up once:** as talk, in a dictation, or deleted.
//! `core.rs` says how that is decided. **Every moment is heard or has a
//! reason:** a crash becomes "Scribe was not running" at the next start, from
//! the last moment the listener vouched for.
//!
//! **After a crash** [`Engine::open`] puts things right in a fixed order; it
//! is written there.

mod app;
mod calls;
mod core;
mod ears;
mod engine;
mod memory;
mod questions;
mod recording;
mod running;
mod still_there;
mod text;
mod timeline;

pub use app::{
    App, CallApp, Dictated, MayListen, News, NoText, OnCaptures, Phrase, Said, Speech, Stop,
};
pub use calls::recover_calls;
pub use ears::{on_a_thread, Ears, Hire, OnEvent};
pub use engine::{Away, Engine, Error, Parts, Problem, Status, Turned};
pub use questions::{About, Answer, MicrophoneUser, Question, QuestionId};
pub use recording::{Heard, LetGo, RecordedCall};
pub use running::Running;
pub use still_there::Stay;
pub use timeline::{Day, Open};

pub use scribe_ambient_audio as audio;
pub use scribe_ambient_store as store;
