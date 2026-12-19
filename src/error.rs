use lofty::error::FileParseError;

/// Errors shared across metadata and file operations in the CLI.
#[derive(Debug)]
pub enum AppError {
    /// A filesystem operation failed.
    Io,
    /// A path could not be derived or converted as expected.
    Path,
    /// Reading tag metadata failed.
    ReadTag,
    /// Writing tag metadata failed.
    WriteTag,
}

/// Convenient result alias for crate-local operations.
pub type Result<T> = std::result::Result<T, AppError>;

impl From<std::num::ParseIntError> for AppError {
    fn from(_err: std::num::ParseIntError) -> AppError {
        AppError::ReadTag
    }
}

impl From<std::io::Error> for AppError {
    fn from(_err: std::io::Error) -> AppError {
        AppError::Io
    }
}

impl From<FileParseError> for AppError {
    fn from(_err: FileParseError) -> AppError {
        AppError::ReadTag
    }
}

impl From<std::path::StripPrefixError> for AppError {
    fn from(_err: std::path::StripPrefixError) -> AppError {
        AppError::Path
    }
}
