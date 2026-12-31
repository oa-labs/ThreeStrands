use rusqlite::{params, Connection, OptionalExtension};

use super::{Database, DatabaseError, DbResult};

pub struct OrganizationRecord {
    pub org_id: String,
    pub org_name: String,
    pub logo_png: Option<Vec<u8>>,
    pub manages_updates: bool,
    pub receives_updates: bool,
    pub mail_accounts: Vec<String>,
}

pub(super) fn ensure_organization(
    connection: &Connection,
    org_id: &str,
    org_name: &str,
) -> rusqlite::Result<()> {
    connection.execute(
        "INSERT INTO organizations(org_id, org_name) VALUES (?1, ?2)
         ON CONFLICT(org_id) DO NOTHING",
        params![org_id, org_name],
    )?;
    Ok(())
}

impl Database {
    pub fn list_organizations(&self) -> DbResult<Vec<OrganizationRecord>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT o.org_id, COALESCE(m.org_name, s.org_name, o.org_name),
                        CASE WHEN m.org_id IS NULL AND s.org_id IS NOT NULL
                             THEN s.logo_png ELSE o.logo_png END,
                        m.org_id IS NOT NULL, s.org_id IS NOT NULL
                 FROM organizations o
                 LEFT JOIN managed_org_channels m ON m.org_id = o.org_id
                 LEFT JOIN org_subscriptions s ON s.org_id = o.org_id
                 ORDER BY 2 COLLATE NOCASE, o.org_id",
            )?;
            let mut organizations = statement
                .query_map([], |row| {
                    Ok(OrganizationRecord {
                        org_id: row.get(0)?,
                        org_name: row.get(1)?,
                        logo_png: row.get(2)?,
                        manages_updates: row.get(3)?,
                        receives_updates: row.get(4)?,
                        mail_accounts: Vec::new(),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            let mut accounts = connection.prepare(
                "SELECT l.email FROM mail_account_organizations l
                 JOIN accounts a ON a.email = l.email
                 WHERE l.org_id = ?1 AND a.on_this_device = 1
                 ORDER BY a.sort_order, a.email",
            )?;
            for org in &mut organizations {
                org.mail_accounts = accounts
                    .query_map([&org.org_id], |row| row.get(0))?
                    .collect::<Result<_, _>>()?;
            }
            Ok(organizations)
        })
    }

    pub fn insert_organization(&self, org_id: &str, org_name: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            connection.execute(
                "INSERT INTO organizations(org_id, org_name) VALUES (?1, ?2)",
                params![org_id, org_name],
            )?;
            Ok(())
        })
    }

    pub fn local_organization_name(&self, org_id: &str) -> DbResult<String> {
        self.with_connection(|connection| {
            connection
                .query_row(
                    "SELECT org_name FROM organizations WHERE org_id = ?1
                     AND NOT EXISTS (SELECT 1 FROM org_subscriptions WHERE org_id = ?1)
                     AND NOT EXISTS (SELECT 1 FROM managed_org_channels WHERE org_id = ?1)",
                    [org_id],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| {
                    DatabaseError::invalid("Choose an organization without team updates.")
                })
        })
    }

    pub fn organization_logo(&self, org_id: &str) -> DbResult<Option<Vec<u8>>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT logo_png FROM organizations WHERE org_id = ?1",
                    [org_id],
                    |row| row.get(0),
                )
                .optional()?
                .flatten())
        })
    }

    pub fn set_organization_logo(&self, org_id: &str, logo: Option<&[u8]>) -> DbResult<()> {
        self.with_connection(|connection| {
            let changed = connection.execute(
                "UPDATE organizations SET logo_png = ?2 WHERE org_id = ?1
                 AND (EXISTS (SELECT 1 FROM managed_org_channels WHERE org_id = ?1)
                      OR NOT EXISTS (SELECT 1 FROM org_subscriptions WHERE org_id = ?1))",
                params![org_id, logo],
            )?;
            if changed == 0 {
                return Err(DatabaseError::invalid(
                    "Only the organization administrator can change a shared logo.",
                ));
            }
            Ok(())
        })
    }

    pub fn set_mail_account_organization(&self, email: &str, org_id: Option<&str>) -> DbResult<()> {
        self.with_connection(|connection| {
            if let Some(org_id) = org_id {
                let changed = connection.execute(
                    "INSERT INTO mail_account_organizations(email, org_id)
                     SELECT a.email, o.org_id FROM accounts a CROSS JOIN organizations o
                     WHERE a.email = ?1 AND a.on_this_device = 1 AND o.org_id = ?2
                     ON CONFLICT(email) DO UPDATE SET org_id = excluded.org_id",
                    params![email, org_id],
                )?;
                if changed == 0 {
                    return Err(DatabaseError::invalid(
                        "Choose an organization and a mail account connected on this device.",
                    ));
                }
            } else {
                connection.execute(
                    "DELETE FROM mail_account_organizations WHERE email = ?1",
                    [email],
                )?;
            }
            Ok(())
        })
    }

    pub fn delete_local_organization(&self, org_id: &str) -> DbResult<()> {
        self.with_connection(|connection| {
            let changed = connection.execute(
                "DELETE FROM organizations WHERE org_id = ?1
                 AND NOT EXISTS (SELECT 1 FROM managed_org_channels WHERE org_id = ?1)
                 AND NOT EXISTS (SELECT 1 FROM org_subscriptions WHERE org_id = ?1)",
                [org_id],
            )?;
            if changed == 0 {
                return Err(DatabaseError::invalid(
                    "Stop team updates before removing this organization.",
                ));
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_by_account_id_and_removes_the_link_when_the_account_or_organization_is_deleted() {
        let database = Database::open_memory();
        let work = "work@example.test";
        let personal = "personal@example.test";
        database
            .with_connection(|connection| {
                for email in [work, personal] {
                    connection.execute(
                    "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider)
                     VALUES (?1, '#112233', 'connected', 0, '2026-01-01', 'imap')",
                    [email],
                )?;
                }
                Ok(())
            })
            .unwrap();

        database
            .insert_organization("river", "River Design")
            .unwrap();
        database
            .insert_organization("summit", "Summit Lab")
            .unwrap();
        database
            .set_mail_account_organization(work, Some("river"))
            .unwrap();
        assert_eq!(
            database.list_organizations().unwrap()[0].mail_accounts,
            [work]
        );
        database
            .set_mail_account_organization(work, Some("summit"))
            .unwrap();
        let organizations = database.list_organizations().unwrap();
        assert!(organizations[0].mail_accounts.is_empty());
        assert_eq!(organizations[1].mail_accounts, [work]);

        assert!(database
            .set_mail_account_organization(personal, Some("unknown"))
            .is_err());
        database.remove_account(work).unwrap();
        assert!(database.list_organizations().unwrap()[1]
            .mail_accounts
            .is_empty());

        database
            .set_mail_account_organization(personal, Some("summit"))
            .unwrap();
        database.delete_local_organization("summit").unwrap();
        database
            .insert_organization("summit", "Summit Lab")
            .unwrap();
        assert!(database.list_organizations().unwrap()[1]
            .mail_accounts
            .is_empty());
    }

    #[test]
    fn a_subscriber_cannot_edit_its_shared_logo_and_an_older_update_cannot_restore_it() {
        let database = Database::open_memory();
        database
            .upsert_org_subscription("joined", "River Design", "key", None, false, &[], 3600)
            .unwrap();
        let logo = [1, 2, 3];
        database
            .record_org_subscription_applied(
                "joined",
                "River Design",
                "key",
                None,
                None,
                None,
                1,
                Some(&logo),
            )
            .unwrap();
        assert!(database.set_organization_logo("joined", None).is_err());
        assert_eq!(
            database.list_organizations().unwrap()[0]
                .logo_png
                .as_deref(),
            Some(logo.as_slice())
        );

        database
            .record_org_subscription_applied(
                "joined",
                "River Design",
                "key",
                None,
                None,
                None,
                3,
                None,
            )
            .unwrap();
        database
            .record_org_subscription_applied(
                "joined",
                "River Design",
                "key",
                None,
                None,
                None,
                2,
                Some(&logo),
            )
            .unwrap();
        assert!(database.list_organizations().unwrap()[0].logo_png.is_none());
    }
}
