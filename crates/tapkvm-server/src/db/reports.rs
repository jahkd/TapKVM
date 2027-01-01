//! What the devices said about their stream, kept after they left (D263). Only for a person who
//! allows it in the settings of this box. They go with the device, after [`KEEP_DAYS`], and when
//! the person withdraws the consent.

use super::*;

/// The newest connections of each device.
pub const KEEP_SESSIONS: i64 = 10;
pub const KEEP_DAYS: i64 = 30;

/// One connection of a device.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceReport {
    /// ms since 1970.
    pub started: i64,
    pub ended: i64,
    /// How many stream reports came.
    pub reports: i64,
    #[serde(flatten)]
    pub body: serde_json::Value,
}

impl Db {
    /// Save the connection that `r` describes, or its newer state. A device that is gone saves nothing.
    /// Connections without a report are short. Only the newest of them stays: many of them in a
    /// row do not push out the ones that say something.
    pub fn save_device_report(&self, device: i64, r: &DeviceReport) -> Result<()> {
        let mut c = self.c();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO device_reports (device_id, started, ended, reports, body)
             SELECT id, ?2, ?3, ?4, ?5 FROM devices WHERE id=?1
             ON CONFLICT (device_id, started) DO UPDATE SET ended=excluded.ended, reports=excluded.reports, body=excluded.body",
            params![device, r.started, r.ended, r.reports, r.body.to_string()],
        )?;
        tx.execute(
            "DELETE FROM device_reports WHERE device_id=?1 AND reports=0
             AND started < (SELECT MAX(started) FROM device_reports WHERE device_id=?1 AND reports=0)",
            [device],
        )?;
        tx.execute(
            "DELETE FROM device_reports WHERE device_id=?1 AND id NOT IN
             (SELECT id FROM device_reports WHERE device_id=?1 ORDER BY started DESC LIMIT ?2)",
            [device, KEEP_SESSIONS],
        )?;
        Ok(tx.commit()?)
    }

    /// The newest first.
    pub fn device_reports(&self, device: i64) -> Result<Vec<DeviceReport>> {
        let c = self.c();
        let mut st = c.prepare("SELECT started, ended, reports, body FROM device_reports WHERE device_id=?1 ORDER BY started DESC")?;
        let rows = st.query_map([device], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, String>(3)?)))?;
        rows.map(|r| {
            let (started, ended, reports, body) = r?;
            Ok(DeviceReport { started, ended, reports, body: serde_json::from_str(&body)? })
        })
        .collect()
    }

    /// The person does not allow it any more. Says how many connections it deleted. The file on the
    /// disk follows soon, as after a security change.
    pub fn forget_device_reports(&self, device: i64) -> Result<usize> {
        let n = self.c().execute("DELETE FROM device_reports WHERE device_id=?1", [device])?;
        if n > 0 {
            self.mark_critical();
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(started: i64, reports: i64) -> DeviceReport {
        DeviceReport { started, ended: started + 5, reports, body: json!({ "about": { "app": format!("a{started}") } }) }
    }
    fn starts(db: &Db, d: i64) -> Vec<i64> {
        db.device_reports(d).unwrap().iter().map(|r| r.started).collect()
    }

    #[test]
    fn a_device_keeps_its_last_ten_connections() {
        let db = Db::open_in_memory().unwrap();
        let u = db.create_user("ann", "h", "viewer", "").unwrap();
        let (d, other) = (db.upsert_device(u, "tab", "android", "").unwrap().id, db.upsert_device(u, "tv", "linux", "").unwrap().id);
        db.save_device_report(other, &one(1, 3)).unwrap();
        for i in 1..=12 {
            db.save_device_report(d, &one(i, 3)).unwrap();
        }
        assert_eq!(starts(&db, d), (3..=12).rev().collect::<Vec<_>>());
        // The same connection, an hour later.
        let later = DeviceReport { ended: 99, reports: 40, ..one(12, 0) };
        db.save_device_report(d, &later).unwrap();
        assert_eq!(db.device_reports(d).unwrap()[0], later);
        assert_eq!(starts(&db, d).len(), 10);
        // Twenty short connections take one place.
        for i in 20..40 {
            db.save_device_report(d, &one(i, 0)).unwrap();
        }
        assert_eq!(starts(&db, d), [39, 12, 11, 10, 9, 8, 7, 6, 5, 4]);
        assert_eq!(starts(&db, other), [1], "each device has its own");
        let list = db.list_devices().unwrap();
        assert_eq!(list.iter().find(|x| x.id == d).unwrap().reports, 10);

        assert_eq!(db.forget_device_reports(d).unwrap(), 10);
        assert_eq!(db.forget_device_reports(d).unwrap(), 0);
        assert!(starts(&db, d).is_empty() && starts(&db, other) == [1]);
        db.delete_device(other).unwrap();
        assert!(starts(&db, other).is_empty(), "they go with the device");
        db.save_device_report(other, &one(2, 1)).unwrap();
        assert!(starts(&db, other).is_empty(), "a device that is gone saves nothing");
    }

    #[test]
    fn they_go_after_thirty_days_if_the_clock_is_right() {
        let db = Db::open_in_memory().unwrap();
        let u = db.create_user("ann", "h", "viewer", "").unwrap();
        let d = db.upsert_device(u, "tab", "android", "").unwrap().id;
        let (now, day) = (1_800_000_000, 86_400);
        for age in [29, 31] {
            db.save_device_report(d, &one((now - age * day) * 1000, 1)).unwrap();
        }
        db.prune(90, 1000, 365, false, now).unwrap();
        assert_eq!(starts(&db, d).len(), 2, "a wrong clock deletes nothing");
        db.prune(90, 1000, 365, true, now).unwrap();
        assert_eq!(starts(&db, d), [(now - 29 * day) * 1000]);
    }
}
