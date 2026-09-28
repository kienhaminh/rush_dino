import AppKit
import PDFKit
import UniformTypeIdentifiers

/// Extracts the text of a file the operator uploads to a Project's Library.
enum LibraryUploadText {
    private static let documentTypes: [String: NSAttributedString.DocumentType] = [
        "doc": .docFormat,
        "docx": .officeOpenXML,
        "odt": .openDocument,
        "rtf": .rtf,
        "html": .html,
        "htm": .html,
    ]

    static var contentTypes: [UTType] {
        (["pdf"] + documentTypes.keys).compactMap { UTType(filenameExtension: $0) }
    }

    @MainActor
    static func extract(from url: URL) async throws -> String {
        let ext = url.pathExtension.lowercased()
        if ext == "pdf" {
            return try await Task.detached(priority: .userInitiated) {
                guard let document = PDFDocument(url: url) else { throw ExtractionError.unreadable(url) }
                return document.string ?? ""
            }.value
        }
        guard let type = documentTypes[ext] else { throw ExtractionError.unsupported(url) }
        let text = try NSAttributedString(
            url: url, options: [.documentType: type], documentAttributes: nil
        )
        return text.string
    }

    enum ExtractionError: LocalizedError {
        case unreadable(URL)
        case unsupported(URL)

        var errorDescription: String? {
            switch self {
            case .unreadable(let url): "\(url.lastPathComponent) could not be read"
            case .unsupported(let url): "\(url.lastPathComponent) is not a PDF, Word, OpenDocument, RTF or HTML file"
            }
        }
    }
}
