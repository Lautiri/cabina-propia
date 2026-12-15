use rusqlite::OptionalExtension;
use serde::{de::DeserializeOwned, Serialize};

use super::{Db, DbError};

impl Db {
    pub fn get_setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, DbError> {
        let raw: Option<String> = self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        raw.map(|s| serde_json::from_str(&s)).transpose().map_err(Into::into)
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<(), DbError> {
        let json = serde_json::to_string(value)?;
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = datetime('now')",
            (key, json),
        )?;
        Ok(())
    }

    pub fn get_setting_json(&self, key: &str) -> Result<Option<serde_json::Value>, DbError> {
        self.get_setting(key)
    }

    pub fn set_setting_json(&self, key: &str, value: &serde_json::Value) -> Result<(), DbError> {
        self.set_setting(key, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[test]
    fn missing_key_is_none() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(db.get_setting::<String>("nope").unwrap(), None);
    }

    #[test]
    fn roundtrips_typed_values() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting("mirror", &true).unwrap();
        db.set_setting("name", &"cabina".to_string()).unwrap();
        db.set_setting("n", &7_u32).unwrap();
        assert_eq!(db.get_setting::<bool>("mirror").unwrap(), Some(true));
        assert_eq!(db.get_setting::<String>("name").unwrap().as_deref(), Some("cabina"));
        assert_eq!(db.get_setting::<u32>("n").unwrap(), Some(7));
    }

    #[test]
    fn roundtrips_structs() {
        #[derive(Serialize, Deserialize, PartialEq, Debug)]
        struct Cfg {
            w: u32,
            h: u32,
        }
        let db = Db::open_in_memory().unwrap();
        db.set_setting("res", &Cfg { w: 1920, h: 1080 }).unwrap();
        assert_eq!(db.get_setting::<Cfg>("res").unwrap(), Some(Cfg { w: 1920, h: 1080 }));
    }

    #[test]
    fn set_overwrites_and_bumps_updated_at_not_created_at() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting("k", &1_i32).unwrap();
        db.conn().execute("UPDATE settings SET created_at='2000-01-01 00:00:00', updated_at='2000-01-01 00:00:00'", []).unwrap();
        db.set_setting("k", &2_i32).unwrap();
        assert_eq!(db.get_setting::<i32>("k").unwrap(), Some(2));
        let (c, u): (String, String) = db
            .conn()
            .query_row("SELECT created_at, updated_at FROM settings WHERE key='k'", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(c, "2000-01-01 00:00:00");
        assert_ne!(u, c);
    }

    #[test]
    fn wrong_type_is_an_error() {
        let db = Db::open_in_memory().unwrap();
        db.set_setting("k", &"text".to_string()).unwrap();
        assert!(db.get_setting::<u32>("k").is_err());
    }
}
