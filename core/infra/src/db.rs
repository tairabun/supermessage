use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::ErrorKind,
    os::unix::fs::OpenOptionsExt,
    panic::{self, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
};

use crossbeam_channel::{Sender, bounded, unbounded};
use rusqlite::{
    Connection, MAIN_DB, OpenFlags, Transaction, TransactionBehavior, backup::NO_PROGRESS,
};

use crate::{InfraError, MIGRATIONS, Migration, Paths, lock};

const READERS: usize = 4;

type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// A handle to the app database; clones share one writer thread and one read pool.
#[derive(Clone)]
pub struct Db(Arc<Inner>);

struct Inner {
    closing: Mutex<()>,
    writer: Mutex<Option<Writer>>,
    readers: Mutex<Readers>,
    returned: Condvar,
}

struct Writer {
    jobs: Sender<Job>,
    thread: JoinHandle<Result<(), InfraError>>,
}

struct Readers {
    idle: Vec<Connection>,
    closed: bool,
}

/// Returns its read connection to the pool even when `f` panics.
struct Lease<'a>(&'a Inner, Option<Connection>);

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        lock(&self.0.readers).idle.extend(self.1.take());
        self.0.returned.notify_all();
    }
}

impl Db {
    pub fn open(paths: &Paths) -> Result<Db, InfraError> {
        Self::open_with(paths, MIGRATIONS)
    }

    fn open_with(paths: &Paths, migrations: &[Migration]) -> Result<Db, InfraError> {
        create_private(&paths.db)?;
        let mut writer = connect(&paths.db, OpenFlags::default())?;
        migrate(&mut writer, paths, migrations)?;
        let idle = (0..READERS)
            .map(|_| {
                connect(
                    &paths.db,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
                )
            })
            .collect::<Result<_, _>>()?;
        let (jobs, queue) = unbounded::<Job>();
        let thread = thread::Builder::new()
            .name("sm-db-writer".into())
            .spawn(move || {
                for job in queue {
                    // The job's caller re-raises the panic; the writer keeps serving.
                    let _ = panic::catch_unwind(AssertUnwindSafe(|| job(&mut writer)));
                }
                writer.close().map_err(|(_, error)| error.into())
            })?;
        Ok(Db(Arc::new(Inner {
            closing: Mutex::new(()),
            writer: Mutex::new(Some(Writer { jobs, thread })),
            readers: Mutex::new(Readers {
                idle,
                closed: false,
            }),
            returned: Condvar::new(),
        })))
    }

    pub fn read<T, E: From<InfraError>>(
        &self,
        f: impl FnOnce(&Transaction) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut lease = self.lease()?;
        let connection = lease
            .1
            .as_mut()
            .expect("a lease holds its connection until dropped");
        f(&connection.transaction().map_err(InfraError::from)?)
    }

    pub fn write<T, E>(
        &self,
        f: impl FnOnce(&Transaction) -> Result<T, E> + Send + 'static,
    ) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<InfraError> + Send + 'static,
    {
        let (done, result) = bounded(1);
        let job: Job = Box::new(move |connection| {
            let _ = done.send(run_write(connection, f));
        });
        let jobs = lock(&self.0.writer)
            .as_ref()
            .map(|writer| writer.jobs.clone())
            .ok_or(InfraError::Closed)?;
        jobs.send(job).map_err(|_| InfraError::Closed)?;
        result.recv().expect("the write closure panicked")
    }

    pub fn close(self) -> Result<(), InfraError> {
        // Concurrent callers queue here, so every return means the writer and readers are closed.
        let _closing = lock(&self.0.closing);
        let writer = lock(&self.0.writer).take();
        if let Some(Writer { jobs, thread }) = writer {
            drop(jobs);
            thread
                .join()
                .expect("the writer thread catches job panics")?;
        }
        let mut readers = lock(&self.0.readers);
        if std::mem::replace(&mut readers.closed, true) {
            return Ok(());
        }
        let mut readers = self
            .0
            .returned
            .wait_while(readers, |readers| readers.idle.len() < READERS)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for connection in readers.idle.drain(..) {
            connection.close().map_err(|(_, error)| error)?;
        }
        Ok(())
    }

    /// Validates a staged copy before touching `db`. The old `-wal` and `-shm` go before the
    /// rename, so a crash in between can never replay the old WAL onto the restored file.
    pub fn restore_recovery_copy(paths: &Paths) -> Result<(), InfraError> {
        let staged = sidecar(&paths.db, "-restore");
        let result = stage(&paths.recovery_copy, &staged).and_then(|()| {
            for suffix in ["-wal", "-shm"] {
                match fs::remove_file(sidecar(&paths.db, suffix)) {
                    Err(error) if error.kind() != ErrorKind::NotFound => return Err(error.into()),
                    _ => {}
                }
            }
            Ok(fs::rename(&staged, &paths.db)?)
        });
        if result.is_err() {
            let _ = fs::remove_file(&staged);
        }
        result
    }

    fn lease(&self) -> Result<Lease<'_>, InfraError> {
        let readers = lock(&self.0.readers);
        let mut readers = self
            .0
            .returned
            .wait_while(readers, |readers| {
                !readers.closed && readers.idle.is_empty()
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if readers.closed {
            return Err(InfraError::Closed);
        }
        Ok(Lease(&self.0, readers.idle.pop()))
    }
}

fn run_write<T, E: From<InfraError>>(
    connection: &mut Connection,
    f: impl FnOnce(&Transaction) -> Result<T, E>,
) -> Result<T, E> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(InfraError::from)?;
    let value = f(&tx)?;
    tx.commit().map_err(InfraError::from)?;
    Ok(value)
}

fn connect(path: &Path, flags: OpenFlags) -> Result<Connection, InfraError> {
    let connection = Connection::open_with_flags(path, flags)?;
    connection.execute_batch(
        "PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA busy_timeout = 5000;",
    )?;
    Ok(connection)
}

/// Upgrades all-or-nothing after saving the starting version as the recovery copy.
fn migrate(
    connection: &mut Connection,
    paths: &Paths,
    migrations: &[Migration],
) -> Result<(), InfraError> {
    let found: u32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let known = migrations.len() as u32;
    if found > known {
        return Err(InfraError::NewerSchema { found, known });
    }
    if found == known {
        return Ok(());
    }
    create_private(&paths.recovery_copy)?;
    connection.backup(MAIN_DB, &paths.recovery_copy, NO_PROGRESS)?;
    let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for migration in &migrations[found as usize..] {
        tx.execute_batch(migration.sql)?;
    }
    tx.pragma_update(None, "user_version", known)?;
    tx.commit()?;
    Ok(())
}

fn stage(copy: &Path, staged: &Path) -> Result<(), InfraError> {
    fs::copy(copy, staged)?;
    let connection = Connection::open(staged)?;
    let check: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    connection.close().map_err(|(_, error)| error)?;
    match check.as_str() {
        "ok" => Ok(()),
        _ => Err(InfraError::Sqlite(rusqlite::ErrorCode::DatabaseCorrupt)),
    }
}

/// Creates `path` as `0600` if missing; SQLite gives its `-wal` and `-shm` files the same mode.
fn create_private(path: &Path) -> Result<(), InfraError> {
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?;
    Ok(())
}

fn sidecar(db: &Path, suffix: &str) -> PathBuf {
    let mut path = OsString::from(db);
    path.push(suffix);
    path.into()
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::PermissionsExt,
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        time::Duration,
    };

    use tempfile::TempDir;

    use super::*;

    type Result<T> = std::result::Result<T, InfraError>;

    fn temp_paths() -> (TempDir, Paths) {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::resolve_in(home.path(), "app.test").unwrap();
        (home, paths)
    }

    fn user_version(db: &Db) -> u32 {
        db.read(|tx| {
            Ok::<_, InfraError>(tx.pragma_query_value(None, "user_version", |row| row.get(0))?)
        })
        .unwrap()
    }

    fn table_exists(db: &Db, name: &'static str) -> bool {
        db.read(|tx| {
            Ok::<_, InfraError>(
                tx.query_row(
                    "SELECT count(*) FROM sqlite_schema WHERE name = ?1",
                    [name],
                    |row| row.get::<_, i64>(0),
                )? == 1,
            )
        })
        .unwrap()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    const SYNTHETIC: [Migration; 4] = [
        Migration {
            number: 1,
            name: "a",
            sql: "CREATE TABLE a (id INTEGER PRIMARY KEY) STRICT;",
        },
        Migration {
            number: 2,
            name: "b",
            sql: "CREATE TABLE b (id INTEGER PRIMARY KEY) STRICT;",
        },
        Migration {
            number: 3,
            name: "c",
            sql: "CREATE TABLE c (id INTEGER PRIMARY KEY) STRICT;",
        },
        Migration {
            number: 4,
            name: "broken",
            sql: "CREATE TABLE d (id INTEGER PRIMARY KEY) STRICT; SELECT * FROM missing;",
        },
    ];

    #[test]
    fn migrations_are_numbered_in_order() {
        assert!(!MIGRATIONS.is_empty());
        for (index, migration) in MIGRATIONS.iter().enumerate() {
            assert_eq!(migration.number as usize, index + 1);
            assert!(
                migration.sql.starts_with("-- Owner: "),
                "{} names its owner",
                migration.name
            );
        }
        assert_eq!(MIGRATIONS[0].name, "message_store_init");
    }

    #[test]
    fn fresh_open_applies_every_migration_with_private_files() {
        let (_home, paths) = temp_paths();
        let db = Db::open(&paths).unwrap();
        assert_eq!(user_version(&db), MIGRATIONS.len() as u32);
        let violations = db.read(|tx| {
            Ok::<_, InfraError>(
                tx.prepare("PRAGMA foreign_key_check")?
                    .query_map([], |_| Ok(()))?
                    .count(),
            )
        });
        assert_eq!(violations.unwrap(), 0);
        for path in [
            &paths.db,
            &paths.recovery_copy,
            &sidecar(&paths.db, "-wal"),
            &sidecar(&paths.db, "-shm"),
        ] {
            assert_eq!(mode(path), 0o600, "{}", path.display());
        }
        db.close().unwrap();
    }

    #[test]
    fn every_connection_sets_the_storage_pragmas() {
        let (_home, paths) = temp_paths();
        let db = Db::open(&paths).unwrap();
        let read = |tx: &Transaction| -> Result<(i64, String, i64, i64)> {
            Ok((
                tx.pragma_query_value(None, "foreign_keys", |row| row.get(0))?,
                tx.pragma_query_value(None, "journal_mode", |row| row.get(0))?,
                tx.pragma_query_value(None, "synchronous", |row| row.get(0))?,
                tx.pragma_query_value(None, "busy_timeout", |row| row.get(0))?,
            ))
        };
        let expected = (1, "wal".to_owned(), 1, 5000);
        assert_eq!(db.read(read).unwrap(), expected);
        assert_eq!(db.write(move |tx| read(tx)).unwrap(), expected);
    }

    #[test]
    fn bundled_sqlite_has_fts5() {
        let (_home, paths) = temp_paths();
        let db = Db::open(&paths).unwrap();
        let hits = db.write(|tx| {
            tx.execute_batch("CREATE VIRTUAL TABLE probe USING fts5 (body); INSERT INTO probe VALUES ('hello world');")?;
            Ok::<i64, InfraError>(tx.query_row("SELECT count(*) FROM probe WHERE probe MATCH 'hello'", [], |row| row.get(0))?)
        });
        assert_eq!(hits.unwrap(), 1);
        assert!(rusqlite::version_number() >= 3_038_000);
    }

    #[test]
    fn upgrades_from_every_prior_version() {
        for start in 0..MIGRATIONS.len() {
            let (_home, paths) = temp_paths();
            Db::open_with(&paths, &MIGRATIONS[..start])
                .unwrap()
                .close()
                .unwrap();
            let db = Db::open(&paths).unwrap();
            assert_eq!(user_version(&db), MIGRATIONS.len() as u32, "from {start}");
            db.close().unwrap();
            let copy = Connection::open(&paths.recovery_copy).unwrap();
            let copied: u32 = copy
                .pragma_query_value(None, "user_version", |row| row.get(0))
                .unwrap();
            assert_eq!(
                copied, start as u32,
                "the recovery copy holds the starting version"
            );
        }
    }

    #[test]
    fn newer_schema_is_refused_unchanged() {
        let (_home, paths) = temp_paths();
        Db::open_with(&paths, &SYNTHETIC[..3])
            .unwrap()
            .close()
            .unwrap();
        fs::remove_file(&paths.recovery_copy).unwrap();
        let result = Db::open_with(&paths, &SYNTHETIC[..2]);
        assert!(matches!(
            result,
            Err(InfraError::NewerSchema { found: 3, known: 2 })
        ));
        assert!(!paths.recovery_copy.exists());
        let db = Db::open_with(&paths, &SYNTHETIC[..3]).unwrap();
        assert_eq!(user_version(&db), 3);
    }

    #[test]
    fn a_failed_upgrade_leaves_the_starting_version() {
        let (_home, paths) = temp_paths();
        Db::open_with(&paths, &SYNTHETIC[..2])
            .unwrap()
            .close()
            .unwrap();
        assert!(matches!(
            Db::open_with(&paths, &SYNTHETIC),
            Err(InfraError::Sqlite(_))
        ));
        let db = Db::open_with(&paths, &SYNTHETIC[..2]).unwrap();
        assert_eq!(user_version(&db), 2);
        assert!(table_exists(&db, "b"));
        assert!(!table_exists(&db, "c") && !table_exists(&db, "d"));
    }

    #[test]
    fn the_recovery_copy_restores_the_previous_schema() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..2]).unwrap();
        db.write(|tx| {
            tx.execute("INSERT INTO b (id) VALUES (7)", [])
                .map_err(InfraError::from)
        })
        .unwrap();
        db.close().unwrap();
        Db::open_with(&paths, &SYNTHETIC[..3])
            .unwrap()
            .close()
            .unwrap();
        assert_eq!(mode(&paths.recovery_copy), 0o600);
        Db::restore_recovery_copy(&paths).unwrap();
        let db = Db::open_with(&paths, &SYNTHETIC[..2]).unwrap();
        assert_eq!(user_version(&db), 2);
        assert!(!table_exists(&db, "c"));
        let kept = db.read(|tx| {
            Ok::<i64, InfraError>(tx.query_row("SELECT id FROM b", [], |row| row.get(0))?)
        });
        assert_eq!(kept.unwrap(), 7);
    }

    #[test]
    fn concurrent_writers_never_interleave() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let active = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..8)
            .map(|writer| {
                let (db, active) = (db.clone(), active.clone());
                thread::spawn(move || {
                    for step in 0..10 {
                        let active = active.clone();
                        db.write(move |tx| {
                            assert_eq!(
                                active.fetch_add(1, Ordering::SeqCst),
                                0,
                                "another write is running"
                            );
                            tx.execute("INSERT INTO a (id) VALUES (?1)", [writer * 100 + step])?;
                            thread::sleep(Duration::from_micros(200));
                            active.fetch_sub(1, Ordering::SeqCst);
                            Ok::<_, InfraError>(())
                        })
                        .unwrap();
                    }
                })
            })
            .collect();
        threads
            .into_iter()
            .for_each(|thread| thread.join().unwrap());
        let rows = db.read(|tx| {
            Ok::<i64, InfraError>(tx.query_row("SELECT count(*) FROM a", [], |row| row.get(0))?)
        });
        assert_eq!(rows.unwrap(), 80);
    }

    #[test]
    fn writes_run_in_arrival_order_and_roll_back_on_err() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let failed = db.write(|tx| {
            tx.execute("INSERT INTO a (id) VALUES (1)", [])?;
            Err::<(), _>(InfraError::Closed)
        });
        assert!(matches!(failed, Err(InfraError::Closed)));
        for id in 2..=4 {
            db.write(move |tx| {
                tx.execute("INSERT INTO a (id) VALUES (?1)", [id])
                    .map_err(InfraError::from)
            })
            .unwrap();
        }
        let ids = db.read(|tx| {
            let mut statement = tx.prepare("SELECT id FROM a ORDER BY rowid")?;
            Ok::<Vec<i64>, InfraError>(
                statement
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
            )
        });
        assert_eq!(ids.unwrap(), [2, 3, 4]);
    }

    #[test]
    fn a_panicking_write_rolls_back_and_the_writer_survives() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let panicking = db.clone();
        let result = thread::spawn(move || {
            panicking.write(|tx| -> Result<()> {
                tx.execute("INSERT INTO a (id) VALUES (1)", [])?;
                panic!("write failed");
            })
        })
        .join();
        assert!(result.is_err(), "the caller sees the panic");
        db.write(|tx| {
            tx.execute("INSERT INTO a (id) VALUES (2)", [])
                .map_err(InfraError::from)
        })
        .unwrap();
        let rows = db.read(|tx| {
            Ok::<i64, InfraError>(tx.query_row("SELECT sum(id) FROM a", [], |row| row.get(0))?)
        });
        assert_eq!(rows.unwrap(), 2);
    }

    #[test]
    fn a_read_sees_one_snapshot_while_a_write_commits() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let count = |tx: &Transaction| -> Result<i64> {
            Ok(tx.query_row("SELECT count(*) FROM a", [], |row| row.get(0))?)
        };
        let (before, after) = db
            .read(|tx| {
                let before = count(tx)?;
                db.write(|tx| {
                    tx.execute("INSERT INTO a (id) VALUES (1)", [])
                        .map_err(InfraError::from)
                })?;
                Ok::<_, InfraError>((before, count(tx)?))
            })
            .unwrap();
        assert_eq!((before, after), (0, 0));
        assert_eq!(db.read(count).unwrap(), 1);
    }

    #[test]
    fn read_connections_cannot_write() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let result = db.read(|tx| {
            tx.execute("INSERT INTO a (id) VALUES (1)", [])
                .map_err(InfraError::from)
        });
        assert!(matches!(
            result,
            Err(InfraError::Sqlite(rusqlite::ErrorCode::ReadOnly))
        ));
    }

    #[test]
    fn close_finishes_queued_writes_then_refuses_new_ones() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let (started, running) = bounded::<()>(0);
        let (release, gate) = bounded::<()>(0);
        let insert = |id: i64| {
            move |tx: &Transaction| {
                tx.execute("INSERT INTO a (id) VALUES (?1)", [id])
                    .map_err(InfraError::from)
            }
        };
        let mut writers = vec![thread::spawn({
            let db = db.clone();
            move || {
                db.write(move |tx| {
                    started.send(()).unwrap();
                    gate.recv().unwrap();
                    insert(0)(tx)
                })
            }
        })];
        running.recv().unwrap();
        for id in 1..=3 {
            let queued = db.clone();
            writers.push(thread::spawn(move || queued.write(insert(id))));
            while lock(&db.0.writer).as_ref().unwrap().jobs.len() < id as usize {
                thread::yield_now();
            }
        }
        let other = db.clone();
        let closing = thread::spawn(move || db.close());
        release.send(()).unwrap();
        closing.join().unwrap().unwrap();
        assert!(
            writers
                .into_iter()
                .all(|writer| writer.join().unwrap().is_ok())
        );
        assert!(matches!(
            other.write(|_| Ok::<_, InfraError>(())),
            Err(InfraError::Closed)
        ));
        assert!(matches!(
            other.read(|_| Ok::<_, InfraError>(())),
            Err(InfraError::Closed)
        ));
        other.close().unwrap();
        let reopened = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let ids = reopened.read(|tx| {
            let mut statement = tx.prepare("SELECT id FROM a ORDER BY rowid")?;
            Ok::<Vec<i64>, InfraError>(
                statement
                    .query_map([], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
            )
        });
        assert_eq!(ids.unwrap(), [0, 1, 2, 3]);
    }
    #[test]
    fn a_missing_or_corrupt_recovery_copy_leaves_the_database_intact() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        db.write(|tx| {
            tx.execute("INSERT INTO a (id) VALUES (7)", [])
                .map_err(InfraError::from)
        })
        .unwrap();
        db.close().unwrap();
        fs::remove_file(&paths.recovery_copy).unwrap();
        let missing = Db::restore_recovery_copy(&paths);
        assert!(matches!(missing, Err(InfraError::Io(ErrorKind::NotFound))));
        fs::write(&paths.recovery_copy, vec![0x5a; 8192]).unwrap();
        assert!(matches!(
            Db::restore_recovery_copy(&paths),
            Err(InfraError::Sqlite(_))
        ));
        assert!(!sidecar(&paths.db, "-restore").exists());
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let kept = db.read(|tx| {
            Ok::<i64, InfraError>(tx.query_row("SELECT id FROM a", [], |row| row.get(0))?)
        });
        assert_eq!(kept.unwrap(), 7);
    }

    #[test]
    fn concurrent_closes_all_return_after_the_writer_stops() {
        let (_home, paths) = temp_paths();
        let db = Db::open_with(&paths, &SYNTHETIC[..1]).unwrap();
        let (started, running) = bounded::<()>(0);
        let (release, gate) = bounded::<()>(0);
        let finished = Arc::new(AtomicBool::new(false));
        let writer = thread::spawn({
            let (db, finished) = (db.clone(), finished.clone());
            move || {
                db.write(move |_| {
                    started.send(()).unwrap();
                    gate.recv().unwrap();
                    finished.store(true, Ordering::SeqCst);
                    Ok::<_, InfraError>(())
                })
            }
        });
        running.recv().unwrap();
        let closers: Vec<_> = (0..2)
            .map(|_| {
                let (db, finished) = (db.clone(), finished.clone());
                thread::spawn(move || {
                    db.close().unwrap();
                    finished.load(Ordering::SeqCst)
                })
            })
            .collect();
        thread::sleep(Duration::from_millis(50));
        release.send(()).unwrap();
        assert!(closers.into_iter().all(|closer| closer.join().unwrap()));
        writer.join().unwrap().unwrap();
        db.close().unwrap();
    }
}
