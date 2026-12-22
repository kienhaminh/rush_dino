//! Throwaway: does a live web page, and a board of many live pages, work inside a GPUI window?
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod spike;

fn main() {
    #[cfg(target_os = "macos")]
    spike::run();
    #[cfg(not(target_os = "macos"))]
    eprintln!("This check only runs on macOS.");
}
