use std::fmt;

/// The part of the harness that refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The emulator endpoint gate.
    Gate,
    /// Container creation or cleanup.
    Containers,
    /// The fixture root, roster or lifecycle.
    Fixture,
    /// Evidence packaging, including the secret scan.
    Evidence,
    /// Capability-file creation or removal.
    Capability,
    /// Spawning, signalling or reaping a child.
    Process,
    /// A malformed or unexpected protocol frame.
    Protocol,
    /// Data-port transport, serialization or request-ID tracking.
    DataPort,
    /// The outer watchdog expired.
    Watchdog,
    /// A deliberately injected self-test failure.
    Injected,
    /// S2d's private control channel: a transport failure, a command the
    /// server refused (its exact code), a bounded wait that ended, or a
    /// command the harness refused to send.
    Control,
    /// The child refused its startup with a typed refusal (decision 22(c));
    /// the code and status are attached.
    Refused,
}

/// A harness failure. The harness composes every message itself and never
/// puts a capability token or a key into one.
pub struct HarnessError {
    kind: Kind,
    message: String,
    pid: Option<u32>,
    code: Option<String>,
    status: Option<u16>,
}

impl HarnessError {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            pid: None,
            code: None,
            status: None,
        }
    }

    /// The exact code the server answered with: a control refusal's code, or
    /// a startup refusal's.
    #[must_use]
    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    /// A startup refusal's HTTP status (decision 22(c)).
    #[must_use]
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }

    pub fn code(&self) -> Option<&str> {
        self.code.as_deref()
    }

    pub fn status(&self) -> Option<u16> {
        self.status
    }

    pub fn io(kind: Kind, what: &str, error: &std::io::Error) -> Self {
        Self::new(kind, format!("{what}: {error}"))
    }

    /// Names the owned child a failure concerns.
    #[must_use]
    pub fn with_pid(mut self, pid: u32) -> Self {
        self.pid = Some(pid);
        self
    }

    #[must_use]
    pub fn context(mut self, context: &str) -> Self {
        self.message = format!("{context}: {}", self.message);
        self
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn pid(&self) -> Option<u32> {
        self.pid
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.kind)?;
        match (&self.code, self.status) {
            (Some(code), Some(status)) => write!(f, " ({code}, {status})")?,
            (Some(code), None) => write!(f, " ({code})")?,
            _ => {}
        }
        write!(f, ": {}", self.message)?;
        if let Some(pid) = self.pid {
            write!(f, " (pid {pid})")?;
        }
        Ok(())
    }
}

impl fmt::Debug for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for HarnessError {}

pub type HarnessResult<T> = Result<T, HarnessError>;
