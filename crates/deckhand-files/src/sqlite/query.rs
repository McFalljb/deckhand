//! Running a query that an agent wrote.
//!
//! It never touches a real database. It runs in one in memory that holds copies of the rows its caller may see, so
//! no trick within the query can reach another one, and no error can tell of one. What is left is to keep it from
//! writing, from other files and from running forever.

use rusqlite::{
    Connection, ErrorCode, OpenFlags,
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    types::ValueRef,
};
use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub use rusqlite::types::Value;

/// The functions that a query may use. They only compute, and in a time that follows the length of their text.
/// So `LIKE` and `GLOB` aren't there: a pattern can take them ages in one step, where nothing can stop them.
const FUNCTIONS: &[&str] = &[
    "abs",
    "avg",
    "coalesce",
    "count",
    "date",
    "datetime",
    "group_concat",
    "ifnull",
    "instr",
    "json_array_length",
    "json_extract",
    "json_type",
    "julianday",
    "length",
    "lower",
    "ltrim",
    "max",
    "min",
    "nullif",
    "round",
    "rtrim",
    "strftime",
    "substr",
    "substring",
    "sum",
    "time",
    "trim",
    "typeof",
    "unixepoch",
    "upper",
];

/// Steps between two looks at whether to stop.
const STEPS: u64 = 100;

/// How large a query, its work and its answer may be.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct QueryLimits {
    pub sql_bytes: u32,
    /// Of one value, in the tables, on the way and in the answer.
    pub value_bytes: u32,
    pub columns: u32,
    /// How deep an expression goes.
    pub depth: u32,
    /// `SELECT`s that `UNION` and the like join.
    pub selects: u32,
    /// Steps of SQLite's machine.
    pub steps: u64,
    pub rows: usize,
    /// Of the whole answer: its values as they are given back, and the names of its columns.
    pub bytes: usize,
    /// What SQLite may take for the work: rows to sort, to group or to compare. Rows of a join have no other bound than
    /// `steps` times `value_bytes`. SQLite counts for the whole program, so this is what all of it took meanwhile, and a
    /// query may take up to [`STEPS`] rows more.
    pub memory: usize,
}

/// The rows that match, and whether there were more.
#[derive(Clone, PartialEq, Debug)]
pub struct Answer {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub is_cut: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum QueryError {
    /// Something else than one query that reads.
    NotAllowed(String),
    /// More work than [`QueryLimits::steps`], or more [`QueryLimits::memory`] for it.
    TooMuch,
    /// Its caller stopped it.
    Stopped,
    /// SQLite's word for what is wrong with it.
    Sql(String),
}

impl fmt::Display for QueryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAllowed(what) => write!(f, "only one query that reads is allowed: {what}"),
            Self::TooMuch => f.write_str("the query takes too much work"),
            Self::Stopped => f.write_str("the query was stopped"),
            Self::Sql(error) => f.write_str(error),
        }
    }
}

impl std::error::Error for QueryError {}

impl From<rusqlite::Error> for QueryError {
    fn from(error: rusqlite::Error) -> Self {
        match (error.sqlite_error_code(), &error) {
            (_, rusqlite::Error::MultipleStatement) => Self::NotAllowed("this is more than one".into()),
            (Some(ErrorCode::OperationInterrupted), _) => Self::TooMuch,
            _ => Self::Sql(error.to_string()),
        }
    }
}

/// Copies of rows, to query.
pub struct Snapshot {
    connection: Connection,
    limits: QueryLimits,
    /// Something in the last query wasn't allowed. (SQLite's errors don't always say so.)
    was_refused: Arc<AtomicBool>,
}

impl Snapshot {
    /// Makes `tables`, whose names are in `names`, and lets `fill` put rows into them. After that nothing can
    /// change them.
    pub fn new(tables: &str, names: &'static [&'static str], limits: QueryLimits, fill: impl FnOnce(&Connection) -> rusqlite::Result<()>) -> rusqlite::Result<Self> {
        let mut connection = Connection::open_in_memory_with_flags(super::flags(OpenFlags::SQLITE_OPEN_READ_WRITE))?;
        super::guard(&connection)?;
        let number = |n: u32| i32::try_from(n).unwrap_or(i32::MAX);
        connection.execute_batch("PRAGMA temp_store = memory")?;
        connection.execute_batch(tables)?;
        let transaction = connection.unchecked_transaction()?;
        fill(&transaction)?;
        transaction.commit()?;
        // (so that a value that no query could read fails now, and not some query later)
        for name in names {
            let all = connection.prepare(&format!("SELECT * FROM {name}"))?;
            let is_too_long: Vec<_> = all.column_names().map(|column| format!("octet_length(\"{column}\") > {}", limits.value_bytes)).collect();
            let is_too_long = is_too_long.join(" OR ");
            if connection.query_row(&format!("SELECT EXISTS (SELECT 1 FROM {name} WHERE {is_too_long})"), [], |row| row.get(0))? {
                return Err(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_TOOBIG), Some(format!("a value in {name} is too long"))));
            }
        }
        connection.pragma_update(None, "query_only", true)?;
        for (limit, most) in [
            // (for a value, and for the rows that SQLite makes on the way. The tables' own rows are longer)
            (Limit::SQLITE_LIMIT_LENGTH, limits.value_bytes),
            (Limit::SQLITE_LIMIT_SQL_LENGTH, limits.sql_bytes),
            (Limit::SQLITE_LIMIT_COLUMN, limits.columns),
            (Limit::SQLITE_LIMIT_EXPR_DEPTH, limits.depth),
            (Limit::SQLITE_LIMIT_COMPOUND_SELECT, limits.selects),
        ] {
            connection.set_limit(limit, number(most))?;
        }
        let was_refused = Arc::new(AtomicBool::new(false));
        let refused = was_refused.clone();
        connection.authorizer(Some(move |context: AuthContext<'_>| {
            if may(&context, names) {
                return Authorization::Allow;
            }
            refused.store(true, Ordering::Relaxed);
            Authorization::Deny
        }))?;
        Ok(Self { connection, limits, was_refused })
    }

    /// Runs one query. `stop` is asked before it starts and again and again while it runs: for its time, and for a
    /// caller who has gone.
    pub fn query(&mut self, sql: &str, mut stop: impl FnMut() -> bool + Send + 'static) -> Result<Answer, QueryError> {
        if self.limits.steps == 0 {
            return Err(QueryError::TooMuch);
        }
        if stop() {
            return Err(QueryError::Stopped);
        }
        let (steps, between) = (self.limits.steps, self.limits.steps.min(STEPS));
        let most = memory_used().saturating_add(self.limits.memory);
        let mut done = 0;
        let is_stopped = Arc::new(AtomicBool::new(false));
        let was_stopped = is_stopped.clone();
        self.connection.progress_handler(
            between as i32,
            Some(move || {
                done += between;
                let is_stop = stop();
                is_stopped.fetch_or(is_stop, Ordering::Relaxed);
                is_stop || done >= steps || memory_used() > most
            }),
        )?;
        self.was_refused.store(false, Ordering::Relaxed);
        let answer = self.run(sql);
        self.connection.progress_handler(0, None::<fn() -> bool>)?;
        answer.map_err(|error| match error {
            QueryError::TooMuch if was_stopped.load(Ordering::Relaxed) => QueryError::Stopped,
            QueryError::Sql(error) if self.was_refused.load(Ordering::Relaxed) => QueryError::NotAllowed(error),
            error => error,
        })
    }

    fn run(&self, sql: &str) -> Result<Answer, QueryError> {
        let mut statement = self.connection.prepare(sql)?;
        if !statement.readonly() || statement.is_explain() != 0 || statement.column_count() == 0 {
            return Err(QueryError::NotAllowed("this isn't a SELECT".into()));
        }
        let columns: Vec<String> = statement.column_names().map(str::to_owned).collect();
        let Some(mut left) = self.limits.bytes.checked_sub(columns.iter().map(String::len).sum()) else {
            return Err(QueryError::Sql("the names of the columns are longer than the answer may be".into()));
        };
        let mut answer = Answer { columns, rows: Vec::new(), is_cut: false };
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let mut values = Vec::with_capacity(answer.columns.len());
            let mut bytes = 0;
            for column in 0..answer.columns.len() {
                let value = match row.get_ref(column)? {
                    ValueRef::Text(text) => Value::Text(String::from_utf8_lossy(text).into_owned()),
                    value => value.try_into().map_err(rusqlite::Error::from)?,
                };
                bytes += match &value {
                    Value::Text(text) => text.len(),
                    Value::Blob(bytes) => bytes.len(),
                    _ => size_of::<i64>(),
                };
                values.push(value);
            }
            if answer.rows.len() == self.limits.rows || bytes > left {
                answer.is_cut = true;
                break;
            }
            left -= bytes;
            answer.rows.push(values);
        }
        Ok(answer)
    }
}

/// Bytes that SQLite has in use, in all of this program.
fn memory_used() -> usize {
    // SAFETY: it takes nothing, and may be asked from any thread at any time
    let used = unsafe { rusqlite::ffi::sqlite3_memory_used() };
    usize::try_from(used).unwrap_or(0)
}

/// What a query may do: read the tables that are there for it, and compute.
fn may(context: &AuthContext<'_>, tables: &[&str]) -> bool {
    match context.action {
        AuthAction::Select => true,
        // (nothing can attach a second database or make a table, so a name says which one it is)
        AuthAction::Read { table_name, .. } => tables.iter().any(|table| table.eq_ignore_ascii_case(table_name)),
        AuthAction::Function { function_name } => FUNCTIONS.iter().any(|name| name.eq_ignore_ascii_case(function_name)),
        _ => false,
    }
}
