#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error(transparent)]
    Store(#[from] tracks_store::StoreError),

    #[error("sync document: {0}")]
    Document(#[from] automerge::AutomergeError),

    #[error("{context}: {source}")]
    Io {
        context: String,
        source: std::io::Error,
    },

    #[error("{0}")]
    Remote(String),

    #[error("not signed in to Google Drive")]
    NotSignedIn,
}

impl SyncError {
    pub(crate) fn io(context: impl Into<String>) -> impl FnOnce(std::io::Error) -> Self {
        let context = context.into();
        move |source| Self::Io { context, source }
    }
}
