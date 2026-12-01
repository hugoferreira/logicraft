//! Hosted storage for user model libraries and SD card images.

pub(crate) mod model_library;
pub mod sdcard;

pub(crate) fn application_data_directory() -> Option<std::path::PathBuf> {
    let env_path = |key| {
        std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .map(std::path::PathBuf::from)
    };
    Some(if cfg!(target_os = "macos") {
        env_path("HOME")?.join("Library/Application Support/Logicraft")
    } else if cfg!(target_os = "windows") {
        env_path("APPDATA")?.join("Logicraft")
    } else {
        env_path("XDG_DATA_HOME")
            .or_else(|| env_path("HOME").map(|path| path.join(".local/share")))?
            .join("logicraft")
    })
}
