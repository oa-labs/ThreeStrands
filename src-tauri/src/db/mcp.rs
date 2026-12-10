//! MCP server storage: settings, connected clients, and activity. All three
//! are device-local security grants, never part of the encrypted settings
//! export and never replicated. Activity holds identifiers and counts only,
//! like `ai_activity`: never message text, queries, or note content.

use super::{Database, DatabaseError, DbResult};
use crate::mcp::policy::{
    check_client_name as policy_client_name, ACTIVITY_MAX_ROWS, ACTIVITY_RETENTION_DAYS,
};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// What an assistant may do. `ReadOrganize` is the default once enabled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpAccessLevel {
    ReadOnly,
    #[default]
    ReadOrganize,
    ReadOrganizeSend,
}

impl McpAccessLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::ReadOrganize => "read_organize",
            Self::ReadOrganizeSend => "read_organize_send",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "read_only" => Some(Self::ReadOnly),
            "read_organize" => Some(Self::ReadOrganize),
            "read_organize_send" => Some(Self::ReadOrganizeSend),
            _ => None,
        }
    }
}

/// What a connected assistant may see. `visible_accounts` is stored only
/// once the user changes it: `None` means every account is visible, so a
/// new account starts visible until one is unchecked, then hidden.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSettings {
    pub enabled: bool,
    pub access_level: McpAccessLevel,
    pub visible_accounts: Option<BTreeSet<String>>,
    pub calendar_enabled: bool,
    pub tasks_enabled: bool,
    pub notes_enabled: bool,
    pub contacts_enabled: bool,
}

impl Default for McpSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            access_level: McpAccessLevel::ReadOrganize,
            visible_accounts: None,
            calendar_enabled: true,
            tasks_enabled: true,
            notes_enabled: true,
            contacts_enabled: true,
        }
    }
}

/// A stored answer for a claimed client name. `Denied` is a saved
/// denial that blocks new sessions using the name until Forget.
/// `Allowed` is legacy: rows written by older builds still read, but a
/// stored allow grants no access — approval is per live session,
/// because any program can claim any name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpClientDecision {
    Allowed,
    Denied,
}

impl McpClientDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::Denied => "denied",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "allowed" => Some(Self::Allowed),
            "denied" => Some(Self::Denied),
            _ => None,
        }
    }
}

/// One client the app has seen, with its decision once the user makes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpClient {
    pub name: String,
    pub decision: Option<McpClientDecision>,
    pub first_seen_at: String,
    pub last_seen_at: String,
}

/// How one tool call ended. Refusals and timeouts are recorded, not dropped,
/// so the Settings list shows what was asked and what happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum McpActivityOutcome {
    Ok,
    Refused,
    Error,
    Approved,
    Declined,
    TimedOut,
}

impl McpActivityOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Refused => "refused",
            Self::Error => "error",
            Self::Approved => "approved",
            Self::Declined => "declined",
            Self::TimedOut => "timed_out",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ok" => Some(Self::Ok),
            "refused" => Some(Self::Refused),
            "error" => Some(Self::Error),
            "approved" => Some(Self::Approved),
            "declined" => Some(Self::Declined),
            "timed_out" => Some(Self::TimedOut),
            _ => None,
        }
    }
}

/// One activity row to record: tool, subject identifiers, outcome, and
/// result count. No text fields exist to hold mail or note content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpActivityEntry {
    pub session_id: String,
    pub client_name: String,
    pub tool_name: String,
    pub account_id: Option<String>,
    pub thread_id: Option<String>,
    pub draft_id: Option<String>,
    pub task_id: Option<String>,
    pub outcome: McpActivityOutcome,
    pub result_count: Option<i64>,
}

/// A recorded activity row, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpActivityRow {
    pub at: String,
    pub session_id: String,
    pub client_name: String,
    pub tool_name: String,
    pub account_id: Option<String>,
    pub thread_id: Option<String>,
    pub draft_id: Option<String>,
    pub task_id: Option<String>,
    pub outcome: McpActivityOutcome,
    pub result_count: Option<i64>,
}

/// The accounts an assistant may see among `account_ids`. With no stored
/// selection every account is visible; once one is unchecked, accounts not
/// in the stored set stay hidden.
pub fn effective_visible_accounts(
    settings: &McpSettings,
    account_ids: &[String],
) -> BTreeSet<String> {
    match &settings.visible_accounts {
        None => account_ids.iter().cloned().collect(),
        Some(visible) => account_ids
            .iter()
            .filter(|id| visible.contains(id.as_str()))
            .cloned()
            .collect(),
    }
}

impl Database {
    /// The MCP settings with defaults for anything not stored yet.
    pub fn mcp_settings(&self) -> DbResult<McpSettings> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare("SELECT key, value FROM mcp_settings")?;
            let rows = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut stored = std::collections::HashMap::new();
            for row in rows {
                let (key, value) = row?;
                stored.insert(key, value);
            }
            settings_from_map(&stored)
        })
    }

    /// Stores the whole MCP settings, replacing any earlier selection.
    /// `visible_accounts: None` clears the stored selection.
    pub fn set_mcp_settings(&self, settings: &McpSettings) -> DbResult<()> {
        if let Some(visible) = &settings.visible_accounts {
            if visible.iter().any(|id| id.trim().is_empty()) {
                return Err(DatabaseError::invalid("account id is empty"));
            }
        }
        let visible_json = settings
            .visible_accounts
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(super::serialization_error)?;
        let pairs: [(&str, String); 6] = [
            ("enabled", bool_text(settings.enabled)),
            ("access_level", settings.access_level.as_str().to_string()),
            ("calendar_enabled", bool_text(settings.calendar_enabled)),
            ("tasks_enabled", bool_text(settings.tasks_enabled)),
            ("notes_enabled", bool_text(settings.notes_enabled)),
            ("contacts_enabled", bool_text(settings.contacts_enabled)),
        ];
        self.with_transaction(|transaction| {
            for (key, value) in &pairs {
                transaction.execute(
                    "INSERT INTO mcp_settings(key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    params![key, value],
                )?;
            }
            match visible_json.as_deref() {
                Some(value) => transaction.execute(
                    "INSERT INTO mcp_settings(key, value) VALUES ('visible_accounts', ?1)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    [value],
                )?,
                None => transaction
                    .execute("DELETE FROM mcp_settings WHERE key='visible_accounts'", [])?,
            };
            Ok(())
        })
    }

    /// Notes a connection from `name`, stamping first use once and last use
    /// on every connection. It does not decide anything: `None` decision.
    pub fn record_mcp_client_seen(&self, name: &str) -> DbResult<()> {
        check_client_name(name)?;
        let now = chrono::Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO mcp_clients(name, decision, first_seen_at, last_seen_at)
                 VALUES (?1, NULL, ?2, ?2)
                 ON CONFLICT(name) DO UPDATE SET last_seen_at=excluded.last_seen_at",
                params![name, now],
            )?;
            Ok(())
        })
    }

    /// Records a saved denial for `name` (the only decision still
    /// stored by name), creating the row if the client connected and
    /// vanished before the user decided. Approval is never stored
    /// here; it marks the live session in memory instead.
    pub fn set_mcp_client_decision(&self, name: &str, decision: McpClientDecision) -> DbResult<()> {
        check_client_name(name)?;
        let now = chrono::Utc::now().to_rfc3339();
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO mcp_clients(name, decision, first_seen_at, last_seen_at)
                 VALUES (?1, ?2, ?3, ?3)
                 ON CONFLICT(name) DO UPDATE SET decision=excluded.decision,
                    last_seen_at=excluded.last_seen_at",
                params![name, decision.as_str(), now],
            )?;
            Ok(())
        })
    }

    /// Forgets `name`: the row goes, so the next connection asks again. A
    /// denied client stays refused until this runs.
    pub fn forget_mcp_client(&self, name: &str) -> DbResult<()> {
        check_client_name(name)?;
        self.with_connection(|connection| {
            connection.execute("DELETE FROM mcp_clients WHERE name=?1", [name])?;
            Ok(())
        })
    }

    /// One client by name, or `None` when the app has never seen it.
    pub fn mcp_client(&self, name: &str) -> DbResult<Option<McpClient>> {
        check_client_name(name)?;
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT name, decision, first_seen_at, last_seen_at
                     FROM mcp_clients WHERE name=?1",
                    [name],
                    client_from_row,
                )
                .optional()?)
        })
    }

    /// Every known client, most recently seen first.
    pub fn mcp_clients(&self) -> DbResult<Vec<McpClient>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT name, decision, first_seen_at, last_seen_at
                 FROM mcp_clients ORDER BY last_seen_at DESC, name ASC",
            )?;
            let rows = statement.query_map([], client_from_row)?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Records one activity row and prunes rows older than the retention
    /// window or beyond the row limit, keeping the newest.
    pub fn record_mcp_activity(&self, entry: &McpActivityEntry) -> DbResult<()> {
        self.record_mcp_activity_at(entry, chrono::Utc::now())
    }

    /// Newest activity first.
    pub fn mcp_activity(&self, limit: usize) -> DbResult<Vec<McpActivityRow>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT at, session_id, client_name, tool_name, account_id,
                        thread_id, draft_id, task_id, outcome, result_count
                 FROM mcp_activity ORDER BY at DESC, id DESC LIMIT ?1",
            )?;
            let rows = statement.query_map(
                [i64::try_from(limit).unwrap_or(i64::MAX)],
                activity_from_row,
            )?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// The cached labels for one account, sorted by name. The Tauri
    /// `list_labels` command writes this cache through after a successful
    /// provider listing; the MCP `list_labels` tool reads only the cache,
    /// so a closed-world read tool never reaches the provider.
    pub fn cached_account_labels(&self, account_id: &str) -> DbResult<Vec<crate::models::Label>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT label_id, name, kind FROM account_labels
                 WHERE account_id = ?1 ORDER BY name ASC, label_id ASC",
            )?;
            let rows = statement.query_map([account_id], |row| {
                Ok(crate::models::Label {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    kind: row.get(2)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    fn record_mcp_activity_at(
        &self,
        entry: &McpActivityEntry,
        now: chrono::DateTime<chrono::Utc>,
    ) -> DbResult<()> {
        check_client_name(&entry.client_name)?;
        if entry.session_id.trim().is_empty() {
            return Err(DatabaseError::invalid("session id is empty"));
        }
        if entry.tool_name.trim().is_empty() {
            return Err(DatabaseError::invalid("tool name is empty"));
        }
        for id in [
            &entry.account_id,
            &entry.thread_id,
            &entry.draft_id,
            &entry.task_id,
        ]
        .into_iter()
        .flatten()
        {
            if id.trim().is_empty() {
                return Err(DatabaseError::invalid("subject id is empty"));
            }
        }
        if entry.result_count.is_some_and(|count| count < 0) {
            return Err(DatabaseError::invalid("result count is negative"));
        }
        let cutoff = now - chrono::Duration::days(ACTIVITY_RETENTION_DAYS);
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO mcp_activity(
                     at, session_id, client_name, tool_name, account_id,
                     thread_id, draft_id, task_id, outcome, result_count)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    now.to_rfc3339(),
                    entry.session_id,
                    entry.client_name,
                    entry.tool_name,
                    entry.account_id,
                    entry.thread_id,
                    entry.draft_id,
                    entry.task_id,
                    entry.outcome.as_str(),
                    entry.result_count,
                ],
            )?;
            connection.execute(
                "DELETE FROM mcp_activity WHERE at < ?1 OR id NOT IN
                    (SELECT id FROM mcp_activity ORDER BY at DESC, id DESC LIMIT ?2)",
                params![cutoff.to_rfc3339(), ACTIVITY_MAX_ROWS],
            )?;
            Ok(())
        })
    }
}

fn bool_text(value: bool) -> String {
    if value {
        "1".to_string()
    } else {
        "0".to_string()
    }
}

fn check_client_name(name: &str) -> DbResult<()> {
    policy_client_name(name).map_err(DatabaseError::invalid)
}

fn settings_from_map(stored: &std::collections::HashMap<String, String>) -> DbResult<McpSettings> {
    let mut settings = McpSettings::default();
    if let Some(value) = stored.get("enabled") {
        settings.enabled = parse_bool("enabled", value)?;
    }
    if let Some(value) = stored.get("access_level") {
        settings.access_level =
            McpAccessLevel::parse(value).ok_or_else(|| corrupt("access_level", value))?;
    }
    if let Some(value) = stored.get("visible_accounts") {
        let parsed: Vec<String> = serde_json::from_str(value)
            .map_err(|error| DatabaseError::corrupt(error.to_string()))?;
        if parsed.iter().any(|id| id.trim().is_empty()) {
            return Err(DatabaseError::corrupt(format!(
                "invalid visible_accounts: {value}"
            )));
        }
        settings.visible_accounts = Some(parsed.into_iter().collect());
    }
    for (key, field) in [
        ("calendar_enabled", &mut settings.calendar_enabled),
        ("tasks_enabled", &mut settings.tasks_enabled),
        ("notes_enabled", &mut settings.notes_enabled),
        ("contacts_enabled", &mut settings.contacts_enabled),
    ] {
        if let Some(value) = stored.get(key) {
            *field = parse_bool(key, value)?;
        }
    }
    Ok(settings)
}

fn parse_bool(key: &str, value: &str) -> DbResult<bool> {
    match value {
        "1" => Ok(true),
        "0" => Ok(false),
        _ => Err(corrupt(key, value)),
    }
}

fn corrupt(key: &str, value: &str) -> DatabaseError {
    DatabaseError::corrupt(format!("invalid {key}: {value}"))
}

fn client_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<McpClient> {
    let stored: Option<String> = row.get(1)?;
    let decision = match stored.as_deref() {
        None => None,
        Some(value) => Some(McpClientDecision::parse(value).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "unknown mcp client decision",
                )),
            )
        })?),
    };
    Ok(McpClient {
        name: row.get(0)?,
        decision,
        first_seen_at: row.get(2)?,
        last_seen_at: row.get(3)?,
    })
}

fn activity_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<McpActivityRow> {
    let outcome: String = row.get(8)?;
    Ok(McpActivityRow {
        at: row.get(0)?,
        session_id: row.get(1)?,
        client_name: row.get(2)?,
        tool_name: row.get(3)?,
        account_id: row.get(4)?,
        thread_id: row.get(5)?,
        draft_id: row.get(6)?,
        task_id: row.get(7)?,
        outcome: McpActivityOutcome::parse(&outcome).ok_or_else(|| {
            rusqlite::Error::FromSqlConversionFailure(
                8,
                rusqlite::types::Type::Text,
                Box::new(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "unknown mcp activity outcome",
                )),
            )
        })?,
        result_count: row.get(9)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Database;

    fn test_entry(tool: &str) -> McpActivityEntry {
        McpActivityEntry {
            session_id: "s1".to_string(),
            client_name: "Claude Desktop".to_string(),
            tool_name: tool.to_string(),
            account_id: Some("a@example.com".to_string()),
            thread_id: Some("a@example.com:thread-1".to_string()),
            draft_id: None,
            task_id: None,
            outcome: McpActivityOutcome::Ok,
            result_count: Some(2),
        }
    }

    fn activity_count(database: &Database) -> i64 {
        database
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM mcp_activity", [], |row| row.get(0))
            .unwrap()
    }

    #[test]
    fn settings_default_to_off_and_read_organize() {
        let database = Database::open_memory();
        let settings = database.mcp_settings().unwrap();
        assert_eq!(settings, McpSettings::default());
        assert!(!settings.enabled);
        assert_eq!(settings.access_level, McpAccessLevel::ReadOrganize);
        assert_eq!(settings.visible_accounts, None);
    }

    #[test]
    fn settings_round_trip_and_new_accounts_stay_hidden_once_one_is_unchecked() {
        let database = Database::open_memory();
        let accounts = ["a@example.com", "b@example.com", "new@example.com"]
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        // Never stored: every account is visible.
        let settings = database.mcp_settings().unwrap();
        assert_eq!(
            effective_visible_accounts(&settings, &accounts),
            accounts.iter().cloned().collect::<BTreeSet<_>>()
        );
        // The user unchecked one: a stored selection hides the new one.
        let visible = ["a@example.com"]
            .iter()
            .map(ToString::to_string)
            .collect::<BTreeSet<_>>();
        let stored = McpSettings {
            enabled: true,
            access_level: McpAccessLevel::ReadOnly,
            visible_accounts: Some(visible),
            calendar_enabled: false,
            tasks_enabled: true,
            notes_enabled: true,
            contacts_enabled: true,
        };
        database.set_mcp_settings(&stored).unwrap();
        let settings = database.mcp_settings().unwrap();
        assert_eq!(settings, stored);
        assert_eq!(
            effective_visible_accounts(&settings, &accounts),
            ["a@example.com".to_string()]
                .into_iter()
                .collect::<BTreeSet<_>>()
        );
        // Clearing the selection makes every account visible again,
        // including ones added since.
        database.set_mcp_settings(&McpSettings::default()).unwrap();
        assert_eq!(database.mcp_settings().unwrap(), McpSettings::default());
    }

    #[test]
    fn corrupt_settings_are_refused_instead_of_guessed() {
        let database = Database::open_memory();
        database
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO mcp_settings(key, value) VALUES ('access_level', 'everything')",
                [],
            )
            .unwrap();
        let error = database.mcp_settings().unwrap_err();
        assert!(matches!(error, DatabaseError::Corrupt(_)));
    }

    #[test]
    fn clients_are_seen_decided_forgotten_and_listed_with_first_and_last_use() {
        let database = Database::open_memory();
        assert_eq!(database.mcp_client("Claude Desktop").unwrap(), None);

        database.record_mcp_client_seen("Claude Desktop").unwrap();
        let client = database
            .mcp_client("Claude Desktop")
            .unwrap()
            .expect("just seen");
        assert_eq!(client.decision, None);
        assert!(!client.first_seen_at.is_empty());
        assert_eq!(client.first_seen_at, client.last_seen_at);

        database
            .set_mcp_client_decision("Claude Desktop", McpClientDecision::Denied)
            .unwrap();
        let denied = database
            .mcp_client("Claude Desktop")
            .unwrap()
            .expect("still listed");
        assert_eq!(denied.decision, Some(McpClientDecision::Denied));
        // A later connection keeps the denial and stamps last use.
        database.record_mcp_client_seen("Claude Desktop").unwrap();
        let still_denied = database
            .mcp_client("Claude Desktop")
            .unwrap()
            .expect("denial survives sessions");
        assert_eq!(still_denied.decision, Some(McpClientDecision::Denied));
        assert_eq!(still_denied.first_seen_at, client.first_seen_at);

        database
            .set_mcp_client_decision("Cursor", McpClientDecision::Allowed)
            .unwrap();
        let clients = database.mcp_clients().unwrap();
        assert_eq!(clients.len(), 2);

        database.forget_mcp_client("Claude Desktop").unwrap();
        assert_eq!(database.mcp_client("Claude Desktop").unwrap(), None);
        assert_eq!(database.mcp_clients().unwrap().len(), 1);

        // Client input is validated at the boundary.
        assert!(database.record_mcp_client_seen("").is_err());
        assert!(database.record_mcp_client_seen("   ").is_err());
        assert!(database
            .record_mcp_client_seen(&"a".repeat(crate::mcp::policy::MAX_CLIENT_NAME_CHARS + 1))
            .is_err());
        assert!(database
            .set_mcp_client_decision("", McpClientDecision::Allowed)
            .is_err());
        assert!(database.forget_mcp_client("").is_err());
        assert!(database.mcp_client("").is_err());
    }

    #[test]
    fn activity_is_recorded_newest_first_with_every_outcome() {
        let database = Database::open_memory();
        let outcomes = [
            McpActivityOutcome::Ok,
            McpActivityOutcome::Refused,
            McpActivityOutcome::Error,
            McpActivityOutcome::Approved,
            McpActivityOutcome::Declined,
            McpActivityOutcome::TimedOut,
        ];
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-04T10:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        for (index, outcome) in outcomes.iter().enumerate() {
            let mut entry = test_entry(&format!("tool_{index}"));
            entry.outcome = *outcome;
            database
                .record_mcp_activity_at(&entry, now + chrono::Duration::seconds(index as i64 + 1))
                .unwrap();
        }
        let rows = database.mcp_activity(10).unwrap();
        assert_eq!(rows.len(), outcomes.len());
        for (index, row) in rows.iter().enumerate() {
            let expected = outcomes[outcomes.len() - 1 - index];
            assert_eq!(row.outcome, expected);
            assert_eq!(row.client_name, "Claude Desktop");
            assert_eq!(row.account_id.as_deref(), Some("a@example.com"));
            assert_eq!(row.thread_id.as_deref(), Some("a@example.com:thread-1"));
            assert_eq!(row.result_count, Some(2));
            if index > 0 {
                assert!(rows[index - 1].at >= row.at);
            }
        }
        // The audit table holds identifiers and counts only.
        let connection = database.connection().unwrap();
        let mut statement = connection
            .prepare("SELECT name FROM pragma_table_info('mcp_activity') ORDER BY cid")
            .unwrap();
        let columns = statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            columns,
            [
                "id",
                "at",
                "session_id",
                "client_name",
                "tool_name",
                "account_id",
                "thread_id",
                "draft_id",
                "task_id",
                "outcome",
                "result_count"
            ]
        );
    }

    #[test]
    fn activity_validates_client_input() {
        let database = Database::open_memory();
        let mut entry = test_entry("search_threads");
        entry.session_id = "  ".to_string();
        assert!(database.record_mcp_activity(&entry).is_err());
        entry = test_entry("search_threads");
        entry.tool_name = String::new();
        assert!(database.record_mcp_activity(&entry).is_err());
        entry = test_entry("search_threads");
        entry.client_name = String::new();
        assert!(database.record_mcp_activity(&entry).is_err());
        entry = test_entry("search_threads");
        entry.thread_id = Some(String::new());
        assert!(database.record_mcp_activity(&entry).is_err());
        entry = test_entry("search_threads");
        entry.result_count = Some(-1);
        assert!(database.record_mcp_activity(&entry).is_err());
        assert_eq!(activity_count(&database), 0);
    }

    #[test]
    fn activity_prunes_below_at_and_above_the_age_limit() {
        let database = Database::open_memory();
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-04T10:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        // Old rows from before this test's "now": one older than the
        // 30-day window, one exactly on its edge, one inside it.
        let connection = database.connection().unwrap();
        for (tool, age) in [("old", 31), ("at_limit", 30), ("fresh", 29)] {
            connection
                .execute(
                    "INSERT INTO mcp_activity(
                         at, session_id, client_name, tool_name, account_id,
                         thread_id, draft_id, task_id, outcome, result_count)
                     VALUES (?1, 's1', 'Claude Desktop', ?2, NULL, NULL, NULL, NULL, 'ok', NULL)",
                    params![(now - chrono::Duration::days(age)).to_rfc3339(), tool],
                )
                .unwrap();
        }
        drop(connection);
        // Recording as of "now" prunes only the 31-day row.
        database
            .record_mcp_activity_at(&test_entry("now"), now)
            .unwrap();
        assert_eq!(activity_count(&database), 3);
        let tools: Vec<String> = database
            .mcp_activity(10)
            .unwrap()
            .into_iter()
            .map(|row| row.tool_name)
            .collect();
        assert_eq!(tools, ["now", "fresh", "at_limit"]);
    }

    #[test]
    fn removing_an_account_purges_its_activity_rows_only() {
        let database = Database::open_memory();
        database.adopt_account("removed@example.com").unwrap();
        database.adopt_account("kept@example.com").unwrap();
        for account in ["removed@example.com", "kept@example.com"] {
            let mut entry = test_entry("search_threads");
            entry.account_id = Some(account.to_string());
            database.record_mcp_activity(&entry).unwrap();
        }
        database.remove_account("removed@example.com").unwrap();
        let rows = database.mcp_activity(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].account_id.as_deref(), Some("kept@example.com"));
    }

    #[test]
    fn activity_prunes_below_at_and_above_the_row_limit() {
        let database = Database::open_memory();
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-04T10:00:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        // One below the limit keeps everything.
        for index in 0..ACTIVITY_MAX_ROWS - 1 {
            database
                .record_mcp_activity_at(
                    &test_entry(&format!("tool_{index:05}")),
                    now + chrono::Duration::seconds(index),
                )
                .unwrap();
        }
        assert_eq!(activity_count(&database), ACTIVITY_MAX_ROWS - 1);
        // At the limit everything is kept; the next record drops the oldest.
        database
            .record_mcp_activity_at(
                &test_entry("tool_04999"),
                now + chrono::Duration::seconds(ACTIVITY_MAX_ROWS),
            )
            .unwrap();
        assert_eq!(activity_count(&database), ACTIVITY_MAX_ROWS);
        database
            .record_mcp_activity_at(
                &test_entry("tool_05000"),
                now + chrono::Duration::seconds(ACTIVITY_MAX_ROWS + 1),
            )
            .unwrap();
        assert_eq!(activity_count(&database), ACTIVITY_MAX_ROWS);
        let tools: Vec<String> = database
            .mcp_activity(1)
            .unwrap()
            .into_iter()
            .map(|row| row.tool_name)
            .collect();
        assert_eq!(tools, ["tool_05000"]);
        let connection = database.connection().unwrap();
        let oldest: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM mcp_activity WHERE tool_name='tool_00000'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(oldest, 0);
    }
}
