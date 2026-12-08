pub mod channels;
// Datos del escritorio. La presentación vive en frontend y no posee SQLite.
mod answer;
pub mod assistants;
pub mod avatar;
pub mod delegation;
mod execution_notices;
pub mod history;
pub mod narration;
mod provider_context;
pub mod replies;
pub mod tool_evidence;
use gennie_core::{AppModule, AppState, Migration, Result};
use std::sync::{Arc, atomic::AtomicU64};
#[derive(Default)]
pub struct PresenceModule {
    revision: Arc<AtomicU64>,
}
impl PresenceModule {
    pub fn revision(&self) -> Arc<AtomicU64> {
        self.revision.clone()
    }
    pub fn conversation_journal(
        &self,
        db: gennie_db::Database,
    ) -> Arc<dyn gennie_llm::ConversationJournal> {
        Arc::new(history::Journal {
            db,
            revision: self.revision.clone(),
        })
    }
}
impl AppModule for PresenceModule {
    fn name(&self) -> &'static str {
        "presence"
    }
    fn optional_dependencies(&self) -> &'static [&'static str] {
        &["transcription", "llm", "tts"]
    }
    fn migrations(&self) -> &'static [Migration] {
        &[
            Migration {
                version: 1,
                sql: include_str!("../migrations/0001_preferences.sql"),
            },
            Migration {
                version: 2,
                sql: include_str!("../migrations/0002_history.sql"),
            },
            Migration {
                version: 3,
                sql: include_str!("../migrations/0003_remove_memory_activity.sql"),
            },
            Migration {
                version: 4,
                sql: include_str!("../migrations/0004_appearance.sql"),
            },
            Migration {
                version: 5,
                sql: include_str!("../migrations/0005_appearance_defaults.sql"),
            },
            Migration {
                version: 6,
                sql: include_str!("../migrations/0006_appearance_defaults.sql"),
            },
            Migration {
                version: 7,
                sql: include_str!("../migrations/0007_floating_visibility.sql"),
            },
            Migration {
                version: 8,
                sql: include_str!("../migrations/0008_conversations.sql"),
            },
            Migration {
                version: 9,
                sql: include_str!("../migrations/0009_conversation_actions.sql"),
            },
            Migration {
                version: 10,
                sql: include_str!("../migrations/0010_title_generation.sql"),
            },
            Migration {
                version: 11,
                sql: include_str!("../migrations/0011_plugin_messages.sql"),
            },
            Migration {
                version: 12,
                sql: include_str!("../migrations/0012_assistant_identity.sql"),
            },
            Migration {
                version: 13,
                sql: include_str!("../migrations/0013_message_replies.sql"),
            },
            Migration {
                version: 14,
                sql: include_str!("../migrations/0014_assistant_avatar.sql"),
            },
            Migration {
                version: 15,
                sql: include_str!("../migrations/0015_tool_evidence.sql"),
            },
            Migration {
                version: 16,
                sql: include_str!("../migrations/0016_delegation_messages.sql"),
            },
            Migration {
                version: 17,
                sql: include_str!("../migrations/0017_execution_messages.sql"),
            },
            Migration {
                version: 18,
                sql: include_str!("../migrations/0018_provider_context.sql"),
            },
            Migration {
                version: 19,
                sql: include_str!("../migrations/0019_interrupted_responses.sql"),
            },
            Migration {
                version: 20,
                sql: include_str!("../migrations/0020_tool_failure_reason.sql"),
            },
            Migration {
                version: 21,
                sql: include_str!("../migrations/0021_channel_conversations.sql"),
            },
            Migration {
                version: 22,
                sql: include_str!("../migrations/0022_concise_channel_outputs.sql"),
            },
        ]
    }
    fn start(&self, state: &AppState) -> Result<()> {
        provider_context::recover(&state.db)?;
        if tool_evidence::recover(&state.db)? {
            self.revision
                .fetch_add(1, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }
    fn stop(&self, _: &AppState) -> Result<()> {
        Ok(())
    }
}
pub fn speech_text(raw: &str) -> String {
    answer::prepare(raw).text
}

pub fn reduced_motion(db: &gennie_db::Database) -> Result<bool> {
    db.with_connection(|c| {
        Ok(c.query_row(
            "SELECT reduced_motion FROM presence_preferences WHERE id=1",
            [],
            |r| r.get(0),
        )?)
    })
}
pub fn save_reduced_motion(db: &gennie_db::Database, value: bool) -> Result<()> {
    db.with_connection(|c|{c.execute("UPDATE presence_preferences SET reduced_motion=?1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=1",[value])?;Ok(())})
}
