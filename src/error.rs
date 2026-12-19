use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("spec is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),

    #[error("spec root must be an object")]
    NotAnObject,

    #[error("{path}: {message}")]
    Invalid { path: String, message: String },

    /// A feature openapi-typescript handles that this generator does not yet. Failing loudly
    /// beats an output that quietly differs from openapi-typescript's.
    #[error("{path}: {feature} is not supported yet")]
    Unsupported { path: String, feature: &'static str },

    #[error("duplicate operationId \"{0}\"")]
    DuplicateOperationId(String),
}

impl Error {
    pub fn invalid(path: &str, message: impl Into<String>) -> Error {
        Error::Invalid {
            path: path.to_owned(),
            message: message.into(),
        }
    }
}
