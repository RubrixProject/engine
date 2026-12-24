use std::fmt;

/// What went wrong on the card. One type for everything, so that callers never see wgpu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The backend or the card is not there, or cannot do what we need.
    Missing(String),
    /// A shader does not compile. File and line are those of the part it was put together from.
    Shader { file: String, line: u32, message: String },
    /// We asked for something that is not allowed: a mistake in our code, not in the computer.
    Invalid { what: String, message: String },
    /// No memory left for this, on the card or in the computer.
    OutOfMemory { what: String },
    /// The card or its driver stopped. Everything made with this device is gone. Open a new one.
    Lost(String),
    /// The card did not finish in time.
    Timeout,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Missing(why) => f.write_str(why),
            Error::Shader { file, line, message } => write!(f, "{file}:{line}: {message}"),
            Error::Invalid { what, message } => write!(f, "{what}: {message}"),
            Error::OutOfMemory { what } => write!(f, "{what}: no memory left"),
            Error::Lost(why) => write!(f, "the graphics card stopped answering ({why}). Everything on it is lost"),
            Error::Timeout => f.write_str("the graphics card did not finish in time"),
        }
    }
}

impl std::error::Error for Error {}

impl Error {
    pub(crate) fn invalid(what: &str, message: impl Into<String>) -> Error {
        Error::Invalid { what: what.to_owned(), message: message.into() }
    }

    /// The whole chain of causes, because the first one alone rarely says anything.
    pub(crate) fn from_wgpu(what: &str, error: &wgpu::Error) -> Error {
        if let wgpu::Error::OutOfMemory { .. } = error {
            return Error::OutOfMemory { what: what.to_owned() };
        }
        let mut message = error.to_string();
        let mut cause = std::error::Error::source(error);
        while let Some(inner) = cause {
            let text = inner.to_string();
            if !message.contains(&text) {
                message.push_str(": ");
                message.push_str(&text);
            }
            cause = inner.source();
        }
        Error::Invalid { what: what.to_owned(), message }
    }
}
