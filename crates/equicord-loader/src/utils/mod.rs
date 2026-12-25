pub mod arguments;
pub mod arm64;
pub mod flow;
pub mod fnv;
pub mod hook;
pub mod image;
pub mod intern;
pub mod leaked_text;
pub mod ops;
#[cfg(test)]
pub mod pins;
pub mod sys;

pub(crate) fn find_ffmpeg() -> Option<std::path::PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|path| path.is_absolute())
        .map(|path| path.join(name))
        .find(|path| path.is_file())
}
