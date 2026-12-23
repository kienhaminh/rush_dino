//! Reading media files for the pages that show them: pictures, sound, video, PDFs and Office
//! files. Nothing here draws; every function that decodes belongs on a background thread.

pub mod office;
pub mod pdf;
pub mod picture;
pub mod sound;
