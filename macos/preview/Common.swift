// SPDX-License-Identifier: Apache-2.0
// Shared by both Quick Look extensions (ORS.33): the picture of a drawing file, from the Rust library (cc_preview.h).
// NOT BUILT OR RUN YET: needs Xcode on the owner's Mac (macos/preview/build-preview.sh).
import Foundation

enum DrawingPicture {
    struct NoPicture: Error {}

    /// The PNG for a file: the library reads the whole file (DWG: only the part the header points at is needed, but the files are read
    /// memory-mapped, so only the pages touched are loaded).
    static func png(of url: URL, maxSide: Int) -> Data? {
        guard let data = try? Data(contentsOf: url, options: .alwaysMapped) else { return nil }
        // a very large DXF keeps its picture near the end: hand over the last 16 MB only
        let slice = data.count > (256 << 20) ? data.suffix(16 << 20) : data
        return slice.withUnsafeBytes { raw -> Data? in
            guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return nil }
            var n = 0
            guard let p = cc_preview_png(base, slice.count, max(maxSide, 16), &n), n > 0 else { return nil }
            defer { cc_preview_free(p, n) }
            return Data(bytes: p, count: n)
        }
    }
}
