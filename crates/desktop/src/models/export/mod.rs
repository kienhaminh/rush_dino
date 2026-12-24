//! What My Space makes is plain text files. This writes them as the files other apps know: a
//! table as an Excel workbook, a document as a Word file, a deck as a PowerPoint one, and a page
//! as a single file that holds all it loads.
pub mod docx;
mod package;
pub mod page;
pub mod paper;
pub mod pptx;
pub mod xlsx;
