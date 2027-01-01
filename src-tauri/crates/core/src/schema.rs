//! Database schema and migration ownership.
//!
//! Connection lifecycle and locking belong to `db`; all changes to the shape
//! of persisted data belong here so the current schema and its upgrade path
//! are reviewed together.

use chrono::Utc;
use rusqlite::Connection;

mod v075_v100;
mod v101_v125;
mod v126_v158;
mod v159;
mod v160;
mod v161;
mod v162;
mod v163;
mod v164;
mod v165;
mod v166;
mod v167;
mod v168;
mod v169;
mod v170;
mod v171;
mod v172;
mod v173;
mod v174;

/// The version `INITIAL_SCHEMA` builds: the fully-migrated v74 baseline. A
/// database older than this is refused (see [`migrate`]); a fresh one starts
/// here and runs every migration above it.
pub const BASELINE_VERSION: i64 = 74;

/// A schema change above the baseline: the version it upgrades a database
/// to, and the change, run inside [`migrate`]'s transaction.
type Migration = (i64, fn(&rusqlite::Transaction) -> Result<(), String>);

const IMAP_BODY_CACHE_VERSION: i64 = 139;

/// Every schema change above the baseline, in order. A new schema change adds
/// a step here, numbered one above the last; [`LATEST_VERSION`] follows.
const MIGRATIONS: &[Migration] = &[
    (75, v075_v100::to_v75),
    (76, v075_v100::to_v76),
    (77, v075_v100::to_v77),
    (78, v075_v100::to_v78),
    (79, v075_v100::to_v79),
    (80, v075_v100::to_v80),
    (81, v075_v100::to_v81),
    (82, v075_v100::to_v82),
    (83, v075_v100::to_v83),
    (84, v075_v100::to_v84),
    (85, v075_v100::to_v85),
    (86, v075_v100::to_v86),
    (87, v075_v100::to_v87),
    (88, v075_v100::to_v88),
    (89, v075_v100::to_v89),
    (90, v075_v100::to_v90),
    (91, v075_v100::to_v91),
    (92, v075_v100::to_v92),
    (93, v075_v100::to_v93),
    (94, v075_v100::to_v94),
    (95, v075_v100::to_v95),
    (96, v075_v100::to_v96),
    (97, v075_v100::to_v97),
    (98, v075_v100::to_v98),
    (99, v075_v100::to_v99),
    (100, v075_v100::to_v100),
    (101, v101_v125::to_v101),
    (102, v101_v125::to_v102),
    (103, v101_v125::to_v103),
    (104, v101_v125::to_v104),
    (105, v101_v125::to_v105),
    (106, v101_v125::to_v106),
    (107, v101_v125::to_v107),
    (108, v101_v125::to_v108),
    (109, v101_v125::to_v109),
    (110, v101_v125::to_v110),
    (111, v101_v125::to_v111),
    (112, v101_v125::to_v112),
    (113, v101_v125::to_v113),
    (114, v101_v125::to_v114),
    (115, v101_v125::to_v115),
    (116, v101_v125::to_v116),
    (117, v101_v125::to_v117),
    (118, v101_v125::to_v118),
    (119, v101_v125::to_v119),
    (120, v101_v125::to_v120),
    (121, v101_v125::to_v121),
    (122, v101_v125::to_v122),
    (123, v101_v125::to_v123),
    (124, v101_v125::to_v124),
    (125, v101_v125::to_v125),
    (126, v126_v158::to_v126),
    (127, v126_v158::to_v127),
    (128, v126_v158::to_v128),
    (129, v126_v158::to_v129),
    (130, v126_v158::to_v130),
    (131, v126_v158::to_v131),
    (132, v126_v158::to_v132),
    (133, v126_v158::to_v133),
    (134, v126_v158::to_v134),
    (135, v126_v158::to_v135),
    (136, v126_v158::to_v136),
    (137, v126_v158::to_v137),
    (138, v126_v158::to_v138),
    (IMAP_BODY_CACHE_VERSION, v126_v158::to_v139),
    (140, v126_v158::to_v140),
    (141, v126_v158::to_v141),
    (142, v126_v158::to_v142),
    (143, v126_v158::to_v143),
    (144, v126_v158::to_v144),
    (145, v126_v158::to_v145),
    (146, v126_v158::to_v146),
    (147, v126_v158::to_v147),
    (148, v126_v158::to_v148),
    (149, v126_v158::to_v149),
    (150, v126_v158::to_v150),
    (151, v126_v158::to_v151),
    (152, v126_v158::to_v152),
    (153, v126_v158::to_v153),
    (154, v126_v158::to_v154),
    (155, v126_v158::to_v155),
    (156, v126_v158::to_v156),
    (157, v126_v158::to_v157),
    (158, v126_v158::to_v158),
    (159, v159::to_v159),
    (160, v160::to_v160),
    (161, v161::to_v161),
    (162, v162::to_v162),
    (163, v163::to_v163),
    (164, v164::to_v164),
    (165, v165::to_v165),
    (166, v166::to_v166),
    (167, v167::to_v167),
    (168, v168::to_v168),
    (169, v169::to_v169),
    (170, v170::to_v170),
    (171, v171::to_v171),
    (172, v172::to_v172),
    (173, v173::to_v173),
    (174, v174::to_v174),
];

// Steps number consecutively from the baseline, so a gap or a repeat fails to
// compile instead of skipping a change or stamping a version too early.
const _: () = {
    let mut index = 0;
    while index < MIGRATIONS.len() {
        assert!(MIGRATIONS[index].0 == BASELINE_VERSION + 1 + index as i64);
        index += 1;
    }
};

/// The current schema version: the last migration's.
pub const LATEST_VERSION: i64 = MIGRATIONS[MIGRATIONS.len() - 1].0;

/// The fully-migrated v74 baseline and connection PRAGMAs used on open.
pub const INITIAL_SCHEMA: &str = include_str!("schema/baseline.sql");

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(any(test, feature = "test-support"))]
pub fn migrate(connection: &mut Connection) -> Result<(), String> {
    migrate_with_imap_cache(connection, |_| Ok(()))
}

pub fn migrate_with_imap_cache(
    connection: &mut Connection,
    copy_imap_bodies: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(error)?;
    let stored: i64 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(error)?;
    // INITIAL_SCHEMA builds the fully-migrated v74 baseline but does NOT stamp
    // user_version itself (stamping on every open would clobber an existing
    // database's version). The historical 0->74 migration chain has been
    // retired: this build only creates databases at the baseline and applies
    // migrations ABOVE it. A database older than the baseline must be
    // converted out of band.
    //
    //   version == 0              -> a brand-new baseline database; its tables
    //                                match the baseline, so migrate from there.
    //   0 < version < BASELINE    -> created by a build predating the squash;
    //                                refuse, pointing at the converter.
    //   BASELINE <= version       -> apply each migration above it.
    //   version >  LATEST         -> created by a newer build; refuse rather
    //                                than silently run against unknown schema.
    let version = if stored == 0 {
        BASELINE_VERSION
    } else {
        stored
    };
    if version < BASELINE_VERSION {
        return Err(format!(
            "database schema v{version} predates the v{BASELINE_VERSION} baseline and can \
             no longer be upgraded in-app; convert it with threestrands-cli before opening"
        ));
    }
    if version > LATEST_VERSION {
        return Err(format!(
            "database schema v{version} is newer than this build's v{LATEST_VERSION} \
             schema; update the application"
        ));
    }
    if version < IMAP_BODY_CACHE_VERSION {
        copy_imap_bodies(&tx)?;
    }
    for &(target, step) in MIGRATIONS {
        if version < target {
            step(&tx)?;
        }
    }
    if stored == 0 {
        // Only new installations get the 90-day default. Existing databases
        // without a retention setting still mean Forever. Keep the default
        // separate from a chosen value so joining sync cannot publish it as
        // a concurrent settings change.
        tx.execute(
            "INSERT OR IGNORE INTO compose_settings(key, value) VALUES ('retention_days_default', '90')",
            [],
        ).map_err(error)?;
    }
    if version < LATEST_VERSION || stored == 0 {
        tx.pragma_update(None, "user_version", LATEST_VERSION)
            .map_err(error)?;
    }
    tx.commit().map_err(error)?;

    post_open_outbox_fixups(connection)
}

/// Earlier migrations use the current note reader while rebuilding indexes.
/// Ensure its new column exists before they read pre-star note rows.
fn ensure_note_starred_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name='starred')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists {
        tx.execute_batch("ALTER TABLE notes ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;")
            .map_err(|error| error.to_string())?;
    }
    ensure_note_exclude_from_ai_column(tx)?;
    Ok(())
}

fn ensure_note_exclude_from_ai_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name='exclude_from_ai')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE notes ADD COLUMN exclude_from_ai INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// `note_tasks.origin` (v150), ensured here too because an upgrade through
/// v106 reindexes notes before v150 runs (see `ensure_note_starred_column`).
fn ensure_note_task_origin_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let table_exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='note_tasks')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !table_exists {
        return Ok(());
    }
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_tasks') WHERE name='origin')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE note_tasks ADD COLUMN origin TEXT")
            .map_err(error)?;
    }
    Ok(())
}

/// `note_search.body_prose` (v159), ensured before earlier migrations that
/// reindex `note_search` (v103 `reconcile_titles`, v144 `rebuild_search_index`).
pub(super) fn ensure_note_search_schema(tx: &rusqlite::Transaction) -> Result<(), String> {
    let has_prose: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_search') WHERE name='body_prose')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !has_prose {
        tx.execute_batch(
            "DROP TABLE IF EXISTS note_search;
             CREATE VIRTUAL TABLE note_search USING fts5(
                 note_id UNINDEXED,
                 title,
                 body_prose,
                 body,
                 tokenize = 'unicode61 remove_diacritics 2'
             );",
        )
        .map_err(error)?;
    }
    Ok(())
}

/// Rebuilds every note's derived task and link rows from its stored text,
/// without editing a note or publishing a change.
fn reindex_notes(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_starred_column(tx)?;
    ensure_note_task_origin_column(tx)?;
    let ids = {
        let mut q = tx.prepare("SELECT id FROM notes").map_err(error)?;
        let rows = q
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        rows
    };
    for id in ids {
        let note = crate::db::notes::get(tx, &id).map_err(error)?.unwrap();
        crate::db::note_entities::index(tx, &note).map_err(error)?;
    }
    Ok(())
}

/// Outbox reconciliation that runs on every open, independent of schema
/// version: a send interrupted mid-flight is marked uncertain, an undo window
/// is re-armed briefly, and an overdue scheduled send is surfaced.
fn post_open_outbox_fixups(connection: &Connection) -> Result<(), String> {
    connection.execute("UPDATE outbox_messages SET state='uncertain', error='Application stopped during delivery. Check sent mail before sending again.' WHERE state='sending'", []).map_err(error)?;
    connection
        .execute(
            "UPDATE outbox_messages SET deadline=?1 WHERE state='undo_pending'",
            [Utc::now().timestamp_millis() + 10_000],
        )
        .map_err(error)?;
    connection
        .execute(
            "UPDATE outbox_messages SET state='overdue' WHERE state='scheduled' AND deadline<?1",
            [Utc::now().timestamp_millis()],
        )
        .map_err(error)?;
    Ok(())
}

#[cfg(test)]
mod tests;
