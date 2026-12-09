use super::{Account, Error, Session};
use gennie_db::{Database, Result, SqliteConnection, params};

const LIVE_SESSION: &str =
    "s.token_hash=?1 AND s.expires_at > strftime('%Y-%m-%dT%H:%M:%fZ','now')";
const PROFILE: &str = "u.username,u.display_name,u.id=1,u.must_change_password";
const SESSION_TTL: &str = "+8 hours";

pub(super) struct User {
    pub id: i64,
    pub password_hash: String,
}

pub(super) fn has_users(db: &Database) -> Result<bool> {
    db.with_connection(|conn| {
        Ok(
            conn.query_row("SELECT EXISTS(SELECT 1 FROM auth_users)", [], |row| {
                row.get(0)
            })?,
        )
    })
}

pub(super) fn seed_admin(db: &Database, username: &str, hash: &str) -> Result<()> {
    db.with_connection(|conn| {
        conn.execute(
            "INSERT INTO auth_users(id,username,password_hash,must_change_password)
             SELECT 1,?1,?2,1 WHERE NOT EXISTS (SELECT 1 FROM auth_users)",
            params![username, hash],
        )?;
        Ok(())
    })
}

pub(super) fn credentials(db: &Database, username: &str) -> Result<Option<User>> {
    read_user(
        db,
        "SELECT id,password_hash FROM auth_users WHERE username=?1",
        Some(username),
        None,
    )
}

pub(super) fn session_credentials(db: &Database, hash: &[u8]) -> Result<Option<User>> {
    read_user(
        db,
        &format!(
            "SELECT u.id,u.password_hash FROM auth_sessions s JOIN auth_users u ON u.id=s.user_id
         WHERE {LIVE_SESSION}"
        ),
        None,
        Some(hash),
    )
}

fn read_user(
    db: &Database,
    sql: &str,
    username: Option<&str>,
    hash: Option<&[u8]>,
) -> Result<Option<User>> {
    db.with_connection(|conn| {
        let mut statement = conn.prepare(sql)?;
        let mut rows = match username {
            Some(username) => statement.query([username])?,
            None => statement.query([hash])?,
        };
        rows.next()?
            .map(|row| {
                Ok(User {
                    id: row.get(0)?,
                    password_hash: row.get(1)?,
                })
            })
            .transpose()
    })
}

pub(super) fn session(db: &Database, hash: &[u8]) -> Result<Option<Session>> {
    db.with_connection(|conn| read_session(conn, hash))
}

fn read_session(conn: &SqliteConnection, hash: &[u8]) -> Result<Option<Session>> {
    let mut sessions = profiles(
        conn,
        &format!(
            "SELECT {PROFILE} FROM auth_sessions s JOIN auth_users u ON u.id=s.user_id WHERE {LIVE_SESSION}"
        ),
        Some(hash),
    )?;
    Ok(sessions.pop())
}

fn profiles(conn: &SqliteConnection, sql: &str, hash: Option<&[u8]>) -> Result<Vec<Session>> {
    let mut statement = conn.prepare(sql)?;
    let mut rows = match hash {
        Some(hash) => statement.query([hash])?,
        None => statement.query([])?,
    };
    let mut profiles = Vec::new();
    while let Some(row) = rows.next()? {
        profiles.push(Session {
            account: Account {
                username: row.get(0)?,
                display_name: row.get(1)?,
                is_admin: row.get(2)?,
            },
            must_change_password: row.get(3)?,
        });
    }
    Ok(profiles)
}

fn active_profile(
    conn: &SqliteConnection,
    hash: &[u8],
) -> Result<std::result::Result<Session, Error>> {
    Ok(match read_session(conn, hash)? {
        None => Err(Error::Unauthenticated),
        Some(session) if session.must_change_password => Err(Error::Forbidden),
        Some(session) => Ok(session),
    })
}

fn check_admin(conn: &SqliteConnection, hash: &[u8]) -> Result<std::result::Result<(), Error>> {
    Ok(active_profile(conn, hash)?.and_then(|session| {
        session
            .account
            .is_admin
            .then_some(())
            .ok_or(Error::Forbidden)
    }))
}

pub(super) fn users(db: &Database, hash: &[u8]) -> std::result::Result<Vec<Session>, Error> {
    db.with_connection(|conn| {
        if let Err(error) = check_admin(conn, hash)? {
            return Ok(Err(error));
        }
        Ok(Ok(profiles(
            conn,
            &format!("SELECT {PROFILE} FROM auth_users u ORDER BY u.id<>1,u.username"),
            None,
        )?))
    })?
}

pub(super) fn create_user(
    db: &Database,
    hash: &[u8],
    username: &str,
    display_name: Option<&str>,
    password_hash: &str,
) -> std::result::Result<Session, Error> {
    db.with_connection(|conn| {
        let tx = conn.transaction()?;
        if let Err(error) = check_admin(&tx, hash)? {
            return Ok(Err(error));
        }
        let inserted = tx.execute(
            "INSERT INTO auth_users(username,display_name,password_hash,must_change_password)
             VALUES(?1,?2,?3,1) ON CONFLICT(username) DO NOTHING",
            params![username, display_name, password_hash],
        )?;
        tx.commit()?;
        Ok(if inserted == 1 {
            Ok(Session {
                account: Account {
                    username: username.to_owned(),
                    display_name: display_name.map(str::to_owned),
                    is_admin: false,
                },
                must_change_password: true,
            })
        } else {
            Err(Error::UsernameTaken)
        })
    })?
}

pub(super) fn update_profile(
    db: &Database,
    hash: &[u8],
    username: &str,
    display_name: Option<&str>,
) -> std::result::Result<Session, Error> {
    db.with_connection(|conn| {
        let tx = conn.transaction()?;
        let mut session = match active_profile(&tx, hash)? {
            Ok(session) => session,
            Err(error) => return Ok(Err(error)),
        };
        let updated = tx.execute(
            "UPDATE auth_users SET username=?2,display_name=?3
             WHERE id=(SELECT user_id FROM auth_sessions WHERE token_hash=?1)
               AND NOT EXISTS (SELECT 1 FROM auth_users AS other WHERE other.username=?2 AND other.id<>auth_users.id)",
            params![hash, username, display_name],
        )?;
        tx.commit()?;
        if updated == 0 {
            return Ok(Err(Error::UsernameTaken));
        }
        session.account.username = username.to_owned();
        session.account.display_name = display_name.map(str::to_owned);
        Ok(Ok(session))
    })?
}

fn insert_session(conn: &SqliteConnection, id: i64, hash: &[u8]) -> Result<()> {
    conn.execute(
        "DELETE FROM auth_sessions WHERE expires_at <= strftime('%Y-%m-%dT%H:%M:%fZ','now')",
        [],
    )?;
    conn.execute(
        "INSERT INTO auth_sessions(token_hash,user_id,expires_at)
         VALUES(?1,?2,strftime('%Y-%m-%dT%H:%M:%fZ','now',?3))",
        params![hash, id, SESSION_TTL],
    )?;
    Ok(())
}

pub(super) fn open_session(
    db: &Database,
    user: &User,
    username: &str,
    hash: &[u8],
) -> std::result::Result<(), Error> {
    let opened = db.with_connection(|conn| {
        let tx = conn.transaction()?;
        let current: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM auth_users WHERE id=?1 AND password_hash=?2 AND username=?3)",
            params![user.id, user.password_hash, username],
            |row| row.get(0),
        )?;
        if current {
            insert_session(&tx, user.id, hash)?;
        }
        tx.commit()?;
        Ok(current)
    })?;
    opened.then_some(()).ok_or(Error::InvalidCredentials)
}

pub(super) fn rotate_password(
    db: &Database,
    user: &User,
    current_session: &[u8],
    password_hash: &str,
    new_session: &[u8],
) -> std::result::Result<(), Error> {
    let updated = db.with_connection(|conn| {
        let tx = conn.transaction()?;
        let updated = tx.execute(
            &format!(
                "UPDATE auth_users SET password_hash=?2,must_change_password=0
                WHERE id=?3 AND password_hash=?4 AND EXISTS (
                    SELECT 1 FROM auth_sessions s WHERE {LIVE_SESSION} AND s.user_id=?3
                )"
            ),
            params![current_session, password_hash, user.id, user.password_hash],
        )?;
        if updated == 1 {
            tx.execute("DELETE FROM auth_sessions WHERE user_id=?1", [user.id])?;
            insert_session(&tx, user.id, new_session)?;
        }
        tx.commit()?;
        Ok(updated == 1)
    })?;
    updated.then_some(()).ok_or(Error::Unauthenticated)
}

pub(super) fn logout(db: &Database, hash: &[u8]) -> Result<()> {
    db.with_connection(|conn| {
        conn.execute("DELETE FROM auth_sessions WHERE token_hash=?1", [hash])?;
        Ok(())
    })
}
