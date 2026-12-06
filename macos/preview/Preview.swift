// SPDX-License-Identifier: Apache-2.0
// Quick Look (space bar) preview of a DWG or DXF drawing: the picture the drawing carries (ORS.33).
// NOT BUILT OR RUN YET: needs Xcode on the owner's Mac (macos/preview/build-preview.sh).
import QuickLook
import UniformTypeIdentifiers

final class PreviewProvider: QLPreviewProvider, QLPreviewingController {
    func providePreview(for request: QLFilePreviewRequest) async throws -> QLPreviewReply {
        guard let png = DrawingPicture.png(of: request.fileURL, maxSide: 1024) else { throw DrawingPicture.NoPicture() }
        let reply = QLPreviewReply(dataOfContentType: .png, contentSize: CGSize(width: 512, height: 384)) { _ in png }
        reply.title = request.fileURL.lastPathComponent
        return reply
    }
}
