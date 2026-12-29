/// Versioned commands. The database is in the app's private directory.
pub fn dispatch(directory: String, request: String) -> String {
    crate::service::execute(directory, request)
}
