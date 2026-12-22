//! Reading media files for the pages that show them: pictures, sound, video and PDFs. Nothing
//! here draws; every function that decodes belongs on a background thread.

pub mod pdf;
pub mod picture;
pub mod sound;
