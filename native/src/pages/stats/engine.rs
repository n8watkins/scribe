//! What the Stats page asks of the engine: the daily totals
//! (`scribe_core::usage_stats`), what to call the replacements and models
//! in them, and the switch. [`CoreStats`] is the real engine; a proof run
//! gets `fixtures::FixtureStats`.

use scribe_core::{core::Core, error::CommandError};

use super::model::Read;

/// The engine's calls behind the page. Every call blocks; the page runs
/// them on its own thread (`StatsController`).
pub trait StatsEngine: Send + Sync + 'static {
    fn read(&self) -> Result<Read, CommandError>;
    /// "Keep usage stats" on Your data, on.
    fn turn_on(&self) -> Result<(), CommandError>;
}

pub struct CoreStats(pub Core);

// Not in the web demo (`native/web-demo`), which has no engine.
#[cfg(not(target_arch = "wasm32"))]
impl StatsEngine for CoreStats {
    fn read(&self) -> Result<Read, CommandError> {
        let state = self.0.backend();
        // It takes the database itself, so nothing may hold it here.
        let stats = scribe_core::usage_stats::read(&self.0)?;
        let rules = self.0.replacements().current().rows;
        let db = state.db()?;
        let models = scribe_core::model_manager::list_models(
            self.0.host().as_ref(),
            &db,
            state.model_downloads(),
        )?;
        let paste_again = db.get_settings()?.hotkeys.paste_last_transcript;
        Ok(Read {
            today: chrono::Local::now().date_naive(),
            since: stats
                .since
                .map(|since| since.with_timezone(&chrono::Local).date_naive()),
            rules: rules
                .into_iter()
                .map(|rule| {
                    let key = scribe_core::usage_stats::replacement_key(&rule.from);
                    (key, (rule.from, rule.to))
                })
                .collect(),
            models: models.into_iter().map(|m| (m.id, m.name)).collect(),
            paste_again: paste_again.replace("Backquote", "~"),
            stats,
        })
    }

    fn turn_on(&self) -> Result<(), CommandError> {
        let mut patch = serde_json::Map::new();
        patch.insert("keepUsageStats".into(), true.into());
        scribe_core::settings_store::patch_settings_now(&self.0, &patch).map(drop)
    }
}
