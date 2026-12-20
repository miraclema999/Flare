use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    InvalidValue { field: &'static str, detail: String },
    InvalidShape { field: &'static str, detail: String },
    Backend(String),
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn invalid(field: &'static str, detail: impl Into<String>) -> Self {
        Self::InvalidValue { field, detail: detail.into() }
    }

    pub fn shape(field: &'static str, detail: impl Into<String>) -> Self {
        Self::InvalidShape { field, detail: detail.into() }
    }

    pub fn backend(detail: impl Into<String>) -> Self {
        Self::Backend(detail.into())
    }
}

impl Display for Error {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidValue { field, detail } => write!(formatter, "{field}: {detail}"),
            Self::InvalidShape { field, detail } => write!(formatter, "{field}: {detail}"),
            Self::Backend(detail) => write!(formatter, "backend: {detail}"),
            Self::Cancelled => write!(formatter, "analysis cancelled"),
        }
    }
}

impl std::error::Error for Error {}
