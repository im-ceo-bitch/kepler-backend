//! Offline SQLite cutover rehearsal. Never opens a source database for writing.
use rusqlite::{Connection, OpenFlags};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{Read, Write},
    path::Path,
};
type R<T> = Result<T, Box<dyn std::error::Error>>;
macro_rules! sql {
    ($name:literal) => {
        include_str!(concat!("../../../migrations/", $name, ".sql"))
    };
}
const DBS: [(&str, &str, &str, &[&str]); 3] = [
    (
        "HOTELS_DB",
        "hotels",
        sql!("baseline/HOTELS_DB"),
        &[
            sql!("business02"),
            sql!("business03"),
            sql!("business04"),
            sql!("business05"),
            sql!("baseline/team"),
            sql!("business07"),
        ],
    ),
    (
        "BOOKINGS_DB",
        "bookings",
        sql!("baseline/BOOKINGS_DB"),
        &[sql!("business01")],
    ),
    (
        "FLIGHTS_DB",
        "flights",
        sql!("baseline/FLIGHTS_DB"),
        &[sql!("business06")],
    ),
];
fn ro(path: &Path) -> R<Connection> {
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() == 0 {
        return Err("invalid input snapshot".into());
    }
    for ext in ["sqlite-wal", "sqlite-shm", "sqlite-journal"] {
        if path.with_extension(ext).exists() {
            return Err("use a closed, checkpointed snapshot".into());
        }
    }
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;")?;
    Ok(db)
}
fn digest(path: &Path) -> R<String> {
    let mut f = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
fn ensure(db: &Connection) -> R<()> {
    let result: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if result != "ok" || db.prepare("PRAGMA foreign_key_check")?.exists([])? {
        return Err("integrity check failed".into());
    }
    Ok(())
}
fn counts(db: &Connection) -> R<BTreeMap<String, i64>> {
    let mut out = BTreeMap::new();
    let mut stmt = db.prepare(
        "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
    )?;
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let name = row?;
        let count: i64 = db.query_row(
            &format!("SELECT count(*) FROM \"{}\"", name.replace('"', "\"\"")),
            [],
            |r| r.get(0),
        )?;
        out.insert(name, count);
    }
    Ok(out)
}
fn check_role(db: &Connection, anchor: &str) -> R<()> {
    let tables = counts(db)?;
    for (_, key, _, _) in DBS {
        if tables.contains_key(key) != (anchor == key) {
            return Err("wrong database binding".into());
        }
    }
    Ok(())
}
fn migrate(db: &mut Connection, base: &str, scripts: &[&str]) -> R<()> {
    db.execute_batch("PRAGMA foreign_keys=ON;PRAGMA trusted_schema=OFF;")?;
    let tx = db.transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS kepler_migrations_v1(seq INTEGER PRIMARY KEY,hash TEXT NOT NULL)")?;
    for (index, script) in std::iter::once(base)
        .chain(scripts.iter().copied())
        .enumerate()
    {
        let hash = format!("{:x}", Sha256::digest(script.as_bytes()));
        let old: Option<String> = tx.query_row(
            "SELECT max(hash) FROM kepler_migrations_v1 WHERE seq=?1",
            [index],
            |r| r.get(0),
        )?;
        if let Some(old) = old {
            if old != hash {
                return Err("migration history mismatch".into());
            }
            continue;
        }
        if script == sql!("baseline/team") {
            for line in script.lines().filter(|l| l.starts_with("ALTER TABLE")) {
                let col = line
                    .split_whitespace()
                    .nth(5)
                    .ok_or("invalid team column")?;
                if !tx
                    .prepare("SELECT 1 FROM pragma_table_info('team_members') WHERE name=?1")?
                    .exists([col])?
                {
                    tx.execute_batch(line)?;
                }
            }
        } else {
            tx.execute_batch(script)?;
        }
        tx.execute(
            "INSERT INTO kepler_migrations_v1 VALUES(?1,?2)",
            rusqlite::params![index, hash],
        )?;
    }
    ensure(&tx)?;
    tx.commit()?;
    Ok(())
}
fn validate_schema(db: &Connection, base: &str, scripts: &[&str]) -> R<()> {
    let mut reference = Connection::open_in_memory()?;
    migrate(&mut reference, base, scripts)?;
    let mut stmt=reference.prepare("SELECT name FROM sqlite_schema WHERE type IN ('table','view') AND name NOT LIKE 'sqlite_%'")?;
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let name = row?;
        let columns = |c: &Connection| -> rusqlite::Result<Vec<String>> {
            let mut query = c.prepare("SELECT name FROM pragma_table_info(?1)")?;
            let iter = query.query_map([&name], |r| r.get(0))?;
            iter.collect()
        };
        let actual = columns(db)?;
        if columns(&reference)?.iter().any(|key| !actual.contains(key)) {
            return Err(format!("missing schema columns in {name}").into());
        }
    }
    Ok(())
}
fn execute(mode: &str, src: &Path, dst: &Path) -> R<()> {
    if !matches!(mode, "bootstrap" | "upgrade" | "backup" | "restore") {
        return Err("unknown mode".into());
    }
    let manifest = if mode == "restore" {
        Some(fs::read_to_string(src.join("SHA256SUMS"))?)
    } else {
        None
    };
    let mut dir = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        dir.mode(0o700);
    }
    dir.create(dst)?;
    let mut output = String::new();
    for (binding, anchor, base, scripts) in DBS {
        let filename = format!("{binding}.sqlite");
        let target = dst.join(&filename);
        let mut db = Connection::open(&target)?;
        let mut original = BTreeMap::new();
        if mode != "bootstrap" {
            let source = src.join(&filename);
            let input = ro(&source)?;
            let before = digest(&source)?;
            if let Some(ref contents) = manifest {
                if !contents
                    .lines()
                    .any(|l| l == format!("{before}  {filename}"))
                {
                    return Err("backup digest mismatch".into());
                }
            }
            ensure(&input)?;
            check_role(&input, anchor)?;
            original = counts(&input)?;
            rusqlite::backup::Backup::new(&input, &mut db)?.run_to_completion(
                128,
                std::time::Duration::from_millis(5),
                None,
            )?;
            if digest(&source)? != before || counts(&db)? != original {
                return Err("source changed or copy incomplete".into());
            }
        }
        if matches!(mode, "bootstrap" | "upgrade") {
            migrate(&mut db, base, scripts)?;
            validate_schema(&db, base, scripts)?;
        }
        check_role(&db, anchor)?;
        ensure(&db)?;
        let current = counts(&db)?;
        for (table, n) in original {
            if current.get(&table).is_none_or(|x| *x < n) {
                return Err("row count decreased".into());
            }
        }
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode=DELETE;")?;
        drop(db);
        let hash = digest(&target)?;
        output.push_str(&format!("{hash}  {filename}\n"));
        println!("{binding} {} tables verified", current.len());
    }
    let mut file = fs::File::create_new(dst.join("SHA256SUMS"))?;
    file.write_all(output.as_bytes())?;
    file.sync_all()?;
    Ok(())
}
fn main() -> R<()> {
    let args = env::args().collect::<Vec<_>>();
    if args.len() != 4 {
        return Err(
            "kepler-data bootstrap - NEW_DIR | upgrade|backup|restore SOURCE_DIR NEW_DIR".into(),
        );
    }
    execute(&args[1], Path::new(&args[2]), Path::new(&args[3]))
}
