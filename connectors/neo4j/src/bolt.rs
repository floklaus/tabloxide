//! The Bolt protocol of Neo4j: the handshake, the message frames, the requests, and
//! the answers.
//!
//! The connector supports Bolt 5.0 to 5.8, thus Neo4j 5 and newer. A message is a
//! PackStream structure in chunks: each chunk has a 2-byte size, and a chunk with
//! the size 0 ends the message.

use crate::packstream::{self, DecodeError, Value, map};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The first bytes of a Bolt connection.
const MAGIC: [u8; 4] = [0x60, 0x60, 0xB0, 0x17];
/// The versions that the connector asks for: 5.8 and the 8 minor versions below it.
/// The bytes are: not used, the range, the minor version, the major version.
const VERSIONS: [u8; 16] = [0, 8, 8, 5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
/// The largest chunk of a message.
const MAX_CHUNK: usize = 0xFFFF;
/// The largest message that the connector reads. It protects the memory of the
/// connector from a server that sends too much.
const MAX_MESSAGE: usize = 256 * 1024 * 1024;
/// The size of one read from the connection.
const READ_SIZE: usize = 64 * 1024;

const HELLO: u8 = 0x01;
const GOODBYE: u8 = 0x02;
const RESET: u8 = 0x0F;
const RUN: u8 = 0x10;
const BEGIN: u8 = 0x11;
const COMMIT: u8 = 0x12;
const DISCARD: u8 = 0x2F;
const PULL: u8 = 0x3F;
const LOGON: u8 = 0x6A;
const SUCCESS: u8 = 0x70;
const RECORD: u8 = 0x71;
const IGNORED: u8 = 0x7E;
const FAILURE: u8 = 0x7F;

/// The failure of a request, as the server sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// For example `Neo.ClientError.Statement.SyntaxError`.
    pub code: String,
    pub message: String,
}

/// One answer of the server.
#[derive(Debug, Clone, PartialEq)]
pub enum Response {
    /// The end of a request. The map has its data, for example the column names.
    Success(Value),
    /// One row of a result.
    Record(Vec<Value>),
    /// The server did not do the request, because a request before it failed.
    Ignored,
    Failure(Failure),
}

#[derive(Debug, thiserror::Error)]
pub enum BoltError {
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Decode(#[from] DecodeError),
    #[error("The server did not answer as the Bolt protocol requires: {0}")]
    Protocol(String),
    #[error(
        "The server does not support Bolt 5. The connector needs Neo4j 5 or newer, or a \
         different server with Bolt 5."
    )]
    Version,
    #[error("{}", .0.message)]
    Failure(Failure),
}

pub trait Io: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Io for T {}

/// One Bolt connection.
pub struct Bolt {
    io: Box<dyn Io>,
    /// Bytes that came from the server and are not a complete message yet.
    input: Vec<u8>,
    /// The buffer of one read. A read that stops for a cancel changes only this
    /// buffer, so that `input` keeps only bytes that came.
    scratch: Box<[u8]>,
    /// Requests that are not sent yet.
    output: Vec<u8>,
    /// The requests whose last answer did not come yet.
    pending: usize,
    /// The minor version of Bolt 5.
    minor: u8,
    /// `true` after a failure of the connection. Then it cannot send requests.
    broken: bool,
    /// `true` while a write runs. A write that stops halfway, for example for a
    /// cancel, leaves part of a message on the connection. Then it is broken.
    is_writing: bool,
}

impl Bolt {
    /// Sends the handshake and reads the version that the server selected.
    ///
    /// # Errors
    ///
    /// Returns an error if the connection fails or the server has no Bolt 5.
    pub async fn handshake(mut io: Box<dyn Io>) -> Result<Self, BoltError> {
        io.write_all(&MAGIC).await?;
        io.write_all(&VERSIONS).await?;
        io.flush().await?;
        let mut version = [0_u8; 4];
        io.read_exact(&mut version).await?;
        // The answer is: not used, not used, the minor version, the major version.
        if version[3] != 5 {
            return Err(BoltError::Version);
        }
        Ok(Self {
            io,
            input: Vec::new(),
            scratch: vec![0; READ_SIZE].into_boxed_slice(),
            output: Vec::new(),
            pending: 0,
            minor: version[2],
            broken: false,
            is_writing: false,
        })
    }

    /// Logs on. `credentials` is the user and the password, or `None` for a server
    /// without authentication. Returns the data of the server, for example
    /// `{"server": "Neo4j/5.26.0"}`.
    ///
    /// # Errors
    ///
    /// Returns the failure of the server, for example a wrong password.
    pub async fn hello(
        &mut self,
        user_agent: &str,
        credentials: Option<(&str, &str)>,
    ) -> Result<Value, BoltError> {
        let auth = match credentials {
            Some((user, password)) => vec![
                ("scheme", Value::from("basic")),
                ("principal", Value::from(user)),
                ("credentials", Value::from(password)),
            ],
            None => vec![("scheme", Value::from("none"))],
        };
        let mut hello = vec![("user_agent", Value::from(user_agent))];
        // Bolt 5.3 and newer need the agent. Bolt 5.0 has the authentication in HELLO.
        if self.minor >= 3 {
            hello.push(("bolt_agent", map([("product", Value::from(user_agent))])));
        }
        if self.minor == 0 {
            hello.extend(auth.iter().cloned());
        }
        self.queue(HELLO, vec![pairs(hello)]);
        if self.minor >= 1 {
            self.queue(LOGON, vec![pairs(auth)]);
        }
        self.flush().await?;
        let server = self.expect_success().await?;
        if self.minor >= 1 {
            self.expect_success().await?;
        }
        Ok(server)
    }

    /// Reads one answer, which must be a success.
    async fn expect_success(&mut self) -> Result<Value, BoltError> {
        match self.read().await? {
            Response::Success(data) => Ok(data),
            Response::Failure(failure) => Err(BoltError::Failure(failure)),
            other => Err(BoltError::Protocol(format!("{other:?}"))),
        }
    }

    /// Adds a statement to the requests. `extra` has the database, the access mode,
    /// and the transaction timeout.
    pub fn run(&mut self, statement: &str, parameters: Value, extra: Value) {
        self.queue(RUN, vec![Value::from(statement), parameters, extra]);
    }

    /// Adds the start of an explicit transaction. `extra` has the database and the
    /// access mode. A RUN in the transaction has an empty `extra`.
    pub fn begin(&mut self, extra: Value) {
        self.queue(BEGIN, vec![extra]);
    }

    /// Adds the commit of the explicit transaction. A RESET undoes the transaction.
    pub fn commit(&mut self) {
        self.queue(COMMIT, Vec::new());
    }

    /// Adds a request for the next `count` rows of the result. `-1` is all rows.
    pub fn pull(&mut self, count: i64) {
        self.queue(PULL, vec![map([("n", Value::Integer(count))])]);
    }

    /// Adds a request that ends the result without its other rows.
    pub fn discard(&mut self) {
        self.queue(DISCARD, vec![map([("n", Value::Integer(-1))])]);
    }

    /// Adds a message to the requests. The message is in chunks of the maximum size.
    fn queue(&mut self, tag: u8, fields: Vec<Value>) {
        let mut message = Vec::new();
        packstream::encode(&mut message, &Value::Struct { tag, fields });
        for chunk in message.chunks(MAX_CHUNK) {
            let size = u16::try_from(chunk.len()).unwrap_or(u16::MAX);
            self.output.extend_from_slice(&size.to_be_bytes());
            self.output.extend_from_slice(chunk);
        }
        self.output.extend_from_slice(&[0, 0]);
        // GOODBYE has no answer.
        if tag != GOODBYE {
            self.pending += 1;
        }
    }

    /// Sends the requests.
    ///
    /// # Errors
    ///
    /// Returns an error if the connection fails.
    pub async fn flush(&mut self) -> Result<(), BoltError> {
        if self.is_writing {
            self.broken = true;
        }
        if self.broken {
            return Err(closed());
        }
        let output = std::mem::take(&mut self.output);
        self.is_writing = true;
        let result = async {
            self.io.write_all(&output).await?;
            self.io.flush().await
        }
        .await;
        self.is_writing = false;
        result.map_err(|error| self.fail(error.into()))
    }

    /// Reads the next answer.
    ///
    /// The read can stop at an `await`, for example for a cancel, without a loss:
    /// the bytes that came stay in the buffer for the next call.
    ///
    /// # Errors
    ///
    /// Returns an error if the connection fails or a message is not valid.
    pub async fn read(&mut self) -> Result<Response, BoltError> {
        if self.broken {
            return Err(closed());
        }
        loop {
            match take_message(&self.input) {
                Err(error) => return Err(self.fail(error)),
                Ok(Some((message, used))) => {
                    self.input.drain(..used);
                    // An empty message is a sign of life of the server, not an answer.
                    if message.is_empty() {
                        continue;
                    }
                    let response = response(&message).map_err(|error| self.fail(error))?;
                    if !matches!(response, Response::Record(_)) {
                        self.pending = self.pending.saturating_sub(1);
                    }
                    return Ok(response);
                }
                Ok(None) => {
                    let count = match self.io.read(&mut self.scratch).await {
                        Ok(count) => count,
                        Err(error) => return Err(self.fail(error.into())),
                    };
                    if count == 0 {
                        return Err(self.fail(closed()));
                    }
                    self.input.extend_from_slice(&self.scratch[..count]);
                }
            }
        }
    }

    /// Sends RESET and reads each answer that is open. After it, the connection is
    /// ready for a new statement. A RESET also stops a statement that runs.
    ///
    /// # Errors
    ///
    /// Returns an error if the connection fails, or if the server refuses the RESET.
    pub async fn reset(&mut self) -> Result<(), BoltError> {
        self.queue(RESET, Vec::new());
        self.flush().await?;
        let mut last = Response::Ignored;
        while self.pending > 0 {
            last = self.read().await?;
        }
        match last {
            Response::Success(_) => Ok(()),
            Response::Failure(failure) => Err(self.fail(BoltError::Failure(failure))),
            other => Err(self.fail(BoltError::Protocol(format!("{other:?}")))),
        }
    }

    /// Reads the answers until the last answer of the requests. Returns the last
    /// answer. A record is not kept.
    ///
    /// # Errors
    ///
    /// Returns an error if the connection fails.
    pub async fn finish(&mut self) -> Result<Response, BoltError> {
        let mut last = Response::Ignored;
        while self.pending > 0 {
            last = self.read().await?;
        }
        Ok(last)
    }

    /// The number of requests whose last answer did not come yet.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// `true` after a failure of the connection.
    #[must_use]
    pub fn is_broken(&self) -> bool {
        self.broken || self.is_writing
    }

    /// Marks the connection as broken and returns the error.
    fn fail(&mut self, error: BoltError) -> BoltError {
        self.broken = true;
        error
    }

    /// Says goodbye to the server. The server then closes the connection.
    pub async fn goodbye(&mut self) {
        if self.broken {
            return;
        }
        self.queue(GOODBYE, Vec::new());
        let _ = self.flush().await;
        self.broken = true;
    }
}

fn closed() -> BoltError {
    BoltError::Io(std::io::Error::new(
        std::io::ErrorKind::ConnectionAborted,
        "The connection to the server closed.",
    ))
}

/// Makes a map from pairs with names.
fn pairs(pairs: Vec<(&str, Value)>) -> Value {
    Value::Map(
        pairs
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// Takes one complete message from the start of `input`. Returns the message and the
/// number of bytes that it used, or `None` if the message is not complete.
fn take_message(input: &[u8]) -> Result<Option<(Vec<u8>, usize)>, BoltError> {
    // First find the end of the message from the chunk headers, without a copy. A
    // large message comes in many reads, and each read looks for its end again.
    let mut chunks = Vec::new();
    let mut position = 0;
    let mut length = 0;
    loop {
        let Some(header) = input.get(position..position + 2) else {
            return Ok(None);
        };
        let size = usize::from(u16::from_be_bytes([header[0], header[1]]));
        position += 2;
        if size == 0 {
            break;
        }
        length += size;
        if length > MAX_MESSAGE {
            return Err(BoltError::Protocol("a message is too large".to_owned()));
        }
        if input.len() < position + size {
            return Ok(None);
        }
        chunks.push(position..position + size);
        position += size;
    }
    let mut message = Vec::with_capacity(length);
    for chunk in chunks {
        message.extend_from_slice(&input[chunk]);
    }
    Ok(Some((message, position)))
}

/// Reads one answer from the bytes of a message.
fn response(message: &[u8]) -> Result<Response, BoltError> {
    let Value::Struct { tag, mut fields } = packstream::decode(message)? else {
        return Err(BoltError::Protocol(
            "an answer is not a structure".to_owned(),
        ));
    };
    let first = || fields.first().cloned().unwrap_or(Value::Null);
    Ok(match tag {
        SUCCESS => Response::Success(first()),
        RECORD => match fields.pop() {
            Some(Value::List(values)) => Response::Record(values),
            _ => return Err(BoltError::Protocol("a record has no values".to_owned())),
        },
        IGNORED => Response::Ignored,
        FAILURE => {
            let data = first();
            let text = |key: &str| data.get(key).and_then(Value::as_str).map(str::to_owned);
            // Bolt 5.7 renamed `code` to `neo4j_code`.
            Response::Failure(Failure {
                code: text("neo4j_code")
                    .or_else(|| text("code"))
                    .unwrap_or_default(),
                message: text("message").unwrap_or_default(),
            })
        }
        other => {
            return Err(BoltError::Protocol(format!(
                "the message 0x{other:02X} is not known"
            )));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream, duplex};

    /// The number of complete messages at the start of `bytes`.
    fn take_messages(bytes: &[u8]) -> usize {
        let mut count = 0;
        let mut rest = bytes;
        while let Ok(Some((_, used))) = take_message(rest) {
            count += 1;
            rest = &rest[used..];
        }
        count
    }

    /// Writes one message in chunks of `chunk` bytes.
    fn frame(value: &Value, chunk: usize) -> Vec<u8> {
        let mut message = Vec::new();
        packstream::encode(&mut message, value);
        let mut out = Vec::new();
        for part in message.chunks(chunk) {
            out.extend_from_slice(&u16::try_from(part.len()).unwrap().to_be_bytes());
            out.extend_from_slice(part);
        }
        out.extend_from_slice(&[0, 0]);
        out
    }

    fn success(data: Value) -> Value {
        Value::Struct {
            tag: SUCCESS,
            fields: vec![data],
        }
    }

    /// A connection with a server that runs in a task. The server reads the
    /// handshake and answers with `version`.
    async fn connected(version: [u8; 4]) -> (Bolt, DuplexStream) {
        let (client, mut server) = duplex(1 << 16);
        let handshake = tokio::spawn(async move {
            let mut first = [0_u8; 20];
            server.read_exact(&mut first).await.unwrap();
            assert_eq!(first[..4], MAGIC);
            server.write_all(&version).await.unwrap();
            server
        });
        let bolt = Bolt::handshake(Box::new(client)).await;
        let server = handshake.await.unwrap();
        (bolt.unwrap(), server)
    }

    #[tokio::test]
    async fn the_handshake_needs_bolt_5() {
        let (client, mut server) = duplex(1024);
        tokio::spawn(async move {
            let mut first = [0_u8; 20];
            server.read_exact(&mut first).await.unwrap();
            server.write_all(&[0, 0, 4, 4]).await.unwrap();
        });

        let result = Bolt::handshake(Box::new(client)).await;

        assert!(matches!(result, Err(BoltError::Version)));
    }

    #[tokio::test]
    async fn an_answer_in_chunks_and_after_a_sign_of_life_reads_as_one_message() {
        let (mut bolt, mut server) = connected([0, 0, 8, 5]).await;
        let mut bytes = vec![0, 0];
        bytes.extend(frame(
            &success(map([("fields", Value::List(vec![Value::from("n")]))])),
            3,
        ));
        server.write_all(&bytes).await.unwrap();
        bolt.pending = 1;

        let response = bolt.read().await.unwrap();

        let Response::Success(data) = response else {
            panic!("{response:?}")
        };
        assert_eq!(
            data.get("fields")
                .and_then(Value::as_list)
                .map(<[Value]>::len),
            Some(1)
        );
        assert_eq!(bolt.pending(), 0);
    }

    #[tokio::test]
    async fn a_read_that_stops_keeps_the_bytes_that_came() {
        let (mut bolt, mut server) = connected([0, 0, 8, 5]).await;
        let message = frame(
            &Value::Struct {
                tag: RECORD,
                fields: vec![Value::List(vec![Value::Integer(7)])],
            },
            64,
        );
        // Only the first half of the message comes before the read stops.
        server.write_all(&message[..3]).await.unwrap();
        let stopped = tokio::time::timeout(std::time::Duration::from_millis(50), bolt.read()).await;
        server.write_all(&message[3..]).await.unwrap();

        let response = bolt.read().await.unwrap();

        assert!(stopped.is_err(), "the first read waits");
        assert_eq!(response, Response::Record(vec![Value::Integer(7)]));
    }

    #[tokio::test]
    async fn a_failure_has_the_code_of_each_bolt_version() {
        let (mut bolt, mut server) = connected([0, 0, 8, 5]).await;
        for key in ["neo4j_code", "code"] {
            let failure = Value::Struct {
                tag: FAILURE,
                fields: vec![map([
                    (key, Value::from("Neo.ClientError.Statement.SyntaxError")),
                    ("message", Value::from("Invalid input")),
                ])],
            };
            server.write_all(&frame(&failure, 64)).await.unwrap();

            let response = bolt.read().await.unwrap();

            assert_eq!(
                response,
                Response::Failure(Failure {
                    code: "Neo.ClientError.Statement.SyntaxError".to_owned(),
                    message: "Invalid input".to_owned(),
                })
            );
        }
    }

    #[tokio::test]
    async fn a_reset_reads_each_open_answer() {
        let (mut bolt, mut server) = connected([0, 0, 8, 5]).await;
        bolt.run("RETURN 1", map([]), map([]));
        bolt.pull(100);
        bolt.flush().await.unwrap();
        let server_task = tokio::spawn(async move {
            let mut answers = frame(&success(map([])), 64);
            answers.extend(frame(
                &Value::Struct {
                    tag: RECORD,
                    fields: vec![Value::List(vec![])],
                },
                64,
            ));
            answers.extend(frame(
                &Value::Struct {
                    tag: IGNORED,
                    fields: vec![],
                },
                64,
            ));
            answers.extend(frame(&success(map([])), 64));
            server.write_all(&answers).await.unwrap();
            server
        });

        bolt.reset().await.unwrap();

        assert_eq!(bolt.pending(), 0);
        let _server = server_task.await.unwrap();
    }

    #[tokio::test]
    async fn a_closed_connection_is_broken() {
        let (mut bolt, server) = connected([0, 0, 8, 5]).await;
        drop(server);

        let error = bolt.read().await.unwrap_err();

        assert!(matches!(error, BoltError::Io(_)), "{error:?}");
        assert!(bolt.is_broken());
        assert!(bolt.flush().await.is_err());
    }

    #[tokio::test]
    async fn bolt_5_0_sends_the_password_in_hello_and_newer_versions_in_logon() {
        for (minor, messages) in [(0_u8, 1_usize), (8, 2)] {
            let (mut bolt, mut server) = connected([0, 0, minor, 5]).await;
            let server_task = tokio::spawn(async move {
                let mut answers = Vec::new();
                for _ in 0..messages {
                    answers.extend(frame(
                        &success(map([("server", Value::from("Neo4j/5.26.0"))])),
                        64,
                    ));
                }
                server.write_all(&answers).await.unwrap();
                // Read the requests until the end of the last message, also if they
                // come in more than one part.
                let mut sent = Vec::new();
                let mut part = [0_u8; 4096];
                while take_messages(&sent) < messages {
                    let count = server.read(&mut part).await.unwrap();
                    sent.extend_from_slice(&part[..count]);
                }
                sent
            });

            let info = bolt
                .hello("tabloxide-test", Some(("neo4j", "s3cret")))
                .await
                .unwrap();

            let sent = server_task.await.unwrap();
            assert_eq!(
                info.get("server").and_then(Value::as_str),
                Some("Neo4j/5.26.0")
            );
            // The first message is HELLO. It has one chunk after its 2-byte size.
            let size = usize::from(u16::from_be_bytes([sent[0], sent[1]]));
            let hello = &sent[2..2 + size];
            let in_hello = hello.windows(6).any(|window| window == b"s3cret");
            assert_eq!(in_hello, minor == 0, "Bolt 5.{minor}");
            assert!(sent.windows(6).any(|window| window == b"s3cret"));
        }
    }
}
