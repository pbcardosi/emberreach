//! Persistence: accounts and characters.
//!
//! The server talks to storage through [`Store`], so SQLite can be swapped
//! for another database later. [`SqliteStore`] is the implementation.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use emberreach_shared::combat::{EquipSlot, Equipment};
use emberreach_shared::inventory::{INVENTORY_SLOTS, Inventory, ItemStack, VAULT_SLOTS, Vault};
use emberreach_shared::login::AccountId;
use emberreach_shared::map::TilePos;
use emberreach_shared::quests::{QuestLog, QuestProgress};
use emberreach_shared::skills::{Skill, Skills};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Debug)]
pub enum StoreError {
    /// An account with that name (ignoring case) already exists.
    NameTaken,
    Db(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::NameTaken => write!(f, "name taken"),
            StoreError::Db(e) => write!(f, "database error: {e}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Db(e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountRecord {
    pub id: AccountId,
    pub name: String,
    pub password_hash: String,
}

/// Everything about a character that survives logging out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterSave {
    pub account: AccountId,
    pub pos: TilePos,
    pub skills: Skills,
    pub inventory: Inventory,
    pub vault: Vault,
    pub equipment: Equipment,
    pub quests: QuestLog,
}

pub trait Store: Send {
    fn create_account(&mut self, name: &str, password_hash: &str) -> Result<AccountId, StoreError>;
    /// Looks an account up by name, ignoring case.
    fn find_account(&mut self, name: &str) -> Result<Option<AccountRecord>, StoreError>;
    fn load_character(&mut self, account: AccountId) -> Result<Option<CharacterSave>, StoreError>;
    /// Saves a character in one transaction: all of it or none of it.
    fn save_character(&mut self, save: &CharacterSave) -> Result<(), StoreError> {
        self.save_characters(&[save])
    }
    /// Saves several characters in one transaction, e.g. both sides of a trade.
    fn save_characters(&mut self, saves: &[&CharacterSave]) -> Result<(), StoreError>;
    /// The accounts on someone's friends list, with their names.
    fn friends(&mut self, account: AccountId) -> Result<Vec<(AccountId, String)>, StoreError>;
    fn add_friend(&mut self, account: AccountId, friend: AccountId) -> Result<(), StoreError>;
    fn remove_friend(&mut self, account: AccountId, friend: AccountId) -> Result<(), StoreError>;
}

pub struct SqliteStore {
    conn: Connection,
}

/// Schema changes, in order. The database's `user_version` records how many
/// have run. Append new ones; never edit old ones.
const MIGRATIONS: &[&str] = &[
    // 1: accounts and characters
    "CREATE TABLE accounts (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        password_hash TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE characters (
        account_id INTEGER PRIMARY KEY REFERENCES accounts(id),
        x INTEGER NOT NULL,
        y INTEGER NOT NULL,
        saved_at INTEGER NOT NULL
    );
    CREATE TABLE skills (
        account_id INTEGER NOT NULL REFERENCES accounts(id),
        skill TEXT NOT NULL,
        xp INTEGER NOT NULL,
        PRIMARY KEY (account_id, skill)
    );
    CREATE TABLE inventory (
        account_id INTEGER NOT NULL REFERENCES accounts(id),
        slot INTEGER NOT NULL,
        item TEXT NOT NULL,
        qty INTEGER NOT NULL,
        PRIMARY KEY (account_id, slot)
    );",
    // 2: the Cinderhold vault
    "CREATE TABLE vault (
        account_id INTEGER NOT NULL REFERENCES accounts(id),
        slot INTEGER NOT NULL,
        item TEXT NOT NULL,
        qty INTEGER NOT NULL,
        PRIMARY KEY (account_id, slot)
    );",
    // 3: what characters wear
    "CREATE TABLE equipment (
        account_id INTEGER NOT NULL REFERENCES accounts(id),
        slot TEXT NOT NULL,
        item TEXT NOT NULL,
        PRIMARY KEY (account_id, slot)
    );",
    // 4: friends lists and quests
    "CREATE TABLE friends (
        account_id INTEGER NOT NULL REFERENCES accounts(id),
        friend_id INTEGER NOT NULL REFERENCES accounts(id),
        PRIMARY KEY (account_id, friend_id)
    );
    CREATE TABLE quests (
        account_id INTEGER NOT NULL REFERENCES accounts(id),
        quest TEXT NOT NULL,
        step INTEGER NOT NULL,
        kills INTEGER NOT NULL,
        done INTEGER NOT NULL,
        PRIMARY KEY (account_id, quest)
    );",
];

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl SqliteStore {
    /// Opens (or creates) the database and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let conn = Connection::open(path)?;
        // WAL lets the login service read while the game loop writes.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&mut self) -> Result<(), StoreError> {
        let version: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))?;
        let version = usize::try_from(version).unwrap_or(usize::MAX);
        if version > MIGRATIONS.len() {
            return Err(StoreError::Db(format!(
                "database schema version {version} is newer than this server ({}); upgrade the server",
                MIGRATIONS.len()
            )));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)?;
            tx.commit()?;
            log::info!("database migrated to schema version {}", i + 1);
        }
        Ok(())
    }
}

impl Store for SqliteStore {
    fn create_account(&mut self, name: &str, password_hash: &str) -> Result<AccountId, StoreError> {
        let result = self.conn.execute(
            "INSERT INTO accounts (name, password_hash, created_at) VALUES (?1, ?2, ?3)",
            params![name, password_hash, unix_now()],
        );
        match result {
            Ok(_) => Ok(self.conn.last_insert_rowid() as AccountId),
            Err(rusqlite::Error::SqliteFailure(e, _))
                if e.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                Err(StoreError::NameTaken)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn find_account(&mut self, name: &str) -> Result<Option<AccountRecord>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, name, password_hash FROM accounts WHERE name = ?1",
                params![name],
                |r| {
                    Ok(AccountRecord {
                        id: r.get::<_, i64>(0)? as AccountId,
                        name: r.get(1)?,
                        password_hash: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    fn load_character(&mut self, account: AccountId) -> Result<Option<CharacterSave>, StoreError> {
        let id = account as i64;
        let Some((x, y)) = self
            .conn
            .query_row(
                "SELECT x, y FROM characters WHERE account_id = ?1",
                params![id],
                |r| Ok((r.get::<_, u16>(0)?, r.get::<_, u16>(1)?)),
            )
            .optional()?
        else {
            return Ok(None);
        };

        let mut skills = Skills::default();
        let mut stmt = self
            .conn
            .prepare("SELECT skill, xp FROM skills WHERE account_id = ?1")?;
        for row in stmt.query_map(params![id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
        })? {
            let (key, xp) = row?;
            match Skill::from_key(&key) {
                Some(skill) => skills.xp[skill.index()] = xp.max(0) as u64,
                None => log::warn!("account {account}: ignoring unknown skill {key:?}"),
            }
        }

        let inventory = Inventory {
            slots: load_slots(&self.conn, "inventory", account, INVENTORY_SLOTS)?,
        };
        let vault = Vault {
            slots: load_slots(&self.conn, "vault", account, VAULT_SLOTS)?,
        };
        let mut equipment = Equipment::default();
        let mut stmt = self
            .conn
            .prepare("SELECT slot, item FROM equipment WHERE account_id = ?1")?;
        for row in stmt.query_map(params![id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (slot, item) = row?;
            match EquipSlot::from_key(&slot) {
                Some(s) => equipment.slots[s.index()] = Some(item),
                None => log::warn!("account {account}: ignoring unknown equipment slot {slot:?}"),
            }
        }

        let mut quests = QuestLog::new();
        let mut stmt = self
            .conn
            .prepare("SELECT quest, step, kills, done FROM quests WHERE account_id = ?1")?;
        for row in stmt.query_map(params![id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, u32>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })? {
            let (quest, step, kills, done) = row?;
            quests.insert(quest, QuestProgress { step, kills, done });
        }

        Ok(Some(CharacterSave {
            account,
            pos: TilePos::new(x, y),
            skills,
            inventory,
            vault,
            equipment,
            quests,
        }))
    }

    fn save_characters(&mut self, saves: &[&CharacterSave]) -> Result<(), StoreError> {
        let tx = self.conn.transaction()?;
        for save in saves {
            write_character(&tx, save)?;
        }
        tx.commit()?;
        Ok(())
    }

    fn friends(&mut self, account: AccountId) -> Result<Vec<(AccountId, String)>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id, a.name FROM friends f JOIN accounts a ON a.id = f.friend_id
             WHERE f.account_id = ?1 ORDER BY a.name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map(params![account as i64], |r| {
            Ok((r.get::<_, i64>(0)? as AccountId, r.get::<_, String>(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    fn add_friend(&mut self, account: AccountId, friend: AccountId) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT OR IGNORE INTO friends (account_id, friend_id) VALUES (?1, ?2)",
            params![account as i64, friend as i64],
        )?;
        Ok(())
    }

    fn remove_friend(&mut self, account: AccountId, friend: AccountId) -> Result<(), StoreError> {
        self.conn.execute(
            "DELETE FROM friends WHERE account_id = ?1 AND friend_id = ?2",
            params![account as i64, friend as i64],
        )?;
        Ok(())
    }
}

/// Writes one character inside a transaction.
fn write_character(tx: &rusqlite::Transaction<'_>, save: &CharacterSave) -> Result<(), StoreError> {
    let id = save.account as i64;
    tx.execute(
        "INSERT INTO characters (account_id, x, y, saved_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (account_id) DO UPDATE SET x = excluded.x, y = excluded.y, saved_at = excluded.saved_at",
        params![id, save.pos.x, save.pos.y, unix_now()],
    )?;
    tx.execute("DELETE FROM skills WHERE account_id = ?1", params![id])?;
    for skill in Skill::ALL {
        let xp = save.skills.xp(skill);
        if xp > 0 {
            tx.execute(
                "INSERT INTO skills (account_id, skill, xp) VALUES (?1, ?2, ?3)",
                params![id, skill.key(), xp as i64],
            )?;
        }
    }
    save_slots(tx, "inventory", id, &save.inventory.slots)?;
    save_slots(tx, "vault", id, &save.vault.slots)?;
    tx.execute("DELETE FROM equipment WHERE account_id = ?1", params![id])?;
    for slot in EquipSlot::ALL {
        if let Some(item) = save.equipment.get(slot) {
            tx.execute(
                "INSERT INTO equipment (account_id, slot, item) VALUES (?1, ?2, ?3)",
                params![id, slot.key(), item],
            )?;
        }
    }
    tx.execute("DELETE FROM quests WHERE account_id = ?1", params![id])?;
    for (quest, p) in &save.quests {
        tx.execute(
            "INSERT INTO quests (account_id, quest, step, kills, done) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, quest, p.step, p.kills, p.done],
        )?;
    }
    Ok(())
}

/// The tables that hold item slots. Only these names are ever put into SQL.
const SLOT_TABLES: [&str; 2] = ["inventory", "vault"];

fn load_slots(
    conn: &Connection,
    table: &str,
    account: AccountId,
    len: usize,
) -> Result<Vec<Option<ItemStack>>, StoreError> {
    assert!(SLOT_TABLES.contains(&table));
    let mut slots = vec![None; len];
    let mut stmt = conn.prepare(&format!(
        "SELECT slot, item, qty FROM {table} WHERE account_id = ?1"
    ))?;
    let rows = stmt.query_map(params![account as i64], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (slot, item, qty) = row?;
        match usize::try_from(slot).ok().filter(|&s| s < len) {
            Some(slot) if qty > 0 => {
                slots[slot] = Some(ItemStack {
                    item,
                    qty: qty.min(u32::MAX as i64) as u32,
                });
            }
            _ => log::warn!("account {account}: ignoring bad {table} row (slot {slot}, qty {qty})"),
        }
    }
    Ok(slots)
}

fn save_slots(
    tx: &rusqlite::Transaction<'_>,
    table: &str,
    account: i64,
    slots: &[Option<ItemStack>],
) -> Result<(), StoreError> {
    assert!(SLOT_TABLES.contains(&table));
    tx.execute(
        &format!("DELETE FROM {table} WHERE account_id = ?1"),
        params![account],
    )?;
    let mut insert = tx.prepare(&format!(
        "INSERT INTO {table} (account_id, slot, item, qty) VALUES (?1, ?2, ?3, ?4)"
    ))?;
    for (slot, stack) in slots.iter().enumerate() {
        if let Some(stack) = stack {
            insert.execute(params![account, slot as i64, stack.item, stack.qty as i64])?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, SqliteStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = SqliteStore::open(&dir.path().join("test.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn accounts() {
        let (_dir, mut s) = store();
        let id = s.create_account("Ashlyn", "hash").unwrap();
        assert!(matches!(
            s.create_account("ASHLYN", "x"),
            Err(StoreError::NameTaken)
        ));
        let found = s.find_account("ashlyn").unwrap().unwrap();
        assert_eq!(found.id, id);
        assert_eq!(found.name, "Ashlyn", "keeps the original spelling");
        assert_eq!(s.find_account("nobody").unwrap(), None);
    }

    #[test]
    fn characters_round_trip() {
        let (_dir, mut s) = store();
        let id = s.create_account("Bram", "hash").unwrap();
        assert_eq!(s.load_character(id).unwrap(), None);
        let mut save = CharacterSave {
            account: id,
            pos: TilePos::new(10, 12),
            skills: Skills::default(),
            inventory: Inventory::default(),
            vault: Vault::default(),
            equipment: Equipment::default(),
            quests: QuestLog::new(),
        };
        save.quests.insert(
            "beetles".into(),
            QuestProgress {
                step: 1,
                kills: 2,
                done: false,
            },
        );
        save.equipment.slots[EquipSlot::MainHand.index()] = Some("cinder_sword".into());
        save.skills.add_xp(Skill::Timbering, 500);
        save.vault.deposit("cinder_bar", 40);
        save.vault.slots[150] = Some(ItemStack {
            item: "ashfin".into(),
            qty: 3,
        });
        save.inventory.slots[3] = Some(ItemStack {
            item: "ashwood_logs".into(),
            qty: 1,
        });
        s.save_character(&save).unwrap();
        assert_eq!(s.load_character(id).unwrap().unwrap(), save);

        // Saving again replaces, rather than adds to, skills and items.
        save.inventory.slots[3] = None;
        save.pos = TilePos::new(1, 1);
        s.save_character(&save).unwrap();
        assert_eq!(s.load_character(id).unwrap().unwrap(), save);
    }

    #[test]
    fn friends_lists() {
        let (_dir, mut s) = store();
        let a = s.create_account("Ashlyn", "h").unwrap();
        let b = s.create_account("bram", "h").unwrap();
        let c = s.create_account("Cass", "h").unwrap();
        s.add_friend(a, c).unwrap();
        s.add_friend(a, b).unwrap();
        s.add_friend(a, b).unwrap();
        assert_eq!(
            s.friends(a).unwrap(),
            vec![(b, "bram".into()), (c, "Cass".into())],
            "sorted, no repeats"
        );
        assert!(s.friends(b).unwrap().is_empty(), "one-way");
        s.remove_friend(a, b).unwrap();
        assert_eq!(s.friends(a).unwrap(), vec![(c, "Cass".into())]);
    }

    #[test]
    fn reopening_keeps_data_and_skips_migrations() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        let id = SqliteStore::open(&path)
            .unwrap()
            .create_account("Cass", "h")
            .unwrap();
        let mut again = SqliteStore::open(&path).unwrap();
        assert_eq!(again.find_account("cass").unwrap().unwrap().id, id);
    }

    #[test]
    fn newer_schema_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("test.db");
        drop(SqliteStore::open(&path).unwrap());
        let conn = Connection::open(&path).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
        drop(conn);
        assert!(SqliteStore::open(&path).is_err());
    }
}
